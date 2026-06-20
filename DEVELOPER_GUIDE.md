# Developer Guide

This guide explains how the service is structured, the conventions it follows,
and how to extend it. Read [`README.md`](./README.md) first for the high-level
overview and quick start; this document is the deeper reference for contributors.

---

## Table of contents

1. [Architecture & request lifecycle](#1-architecture--request-lifecycle)
2. [Module map](#2-module-map)
3. [Conventions (read before writing code)](#3-conventions-read-before-writing-code)
4. [The response envelope](#4-the-response-envelope)
5. [Error handling](#5-error-handling)
6. [Authentication & authorization](#6-authentication--authorization)
7. [Configuration](#7-configuration)
8. [Logging, tracing & body masking](#8-logging-tracing--body-masking)
9. [Database & migrations](#9-database--migrations)
10. [Recipes](#10-recipes)
11. [Testing](#11-testing)
12. [Running, building & Docker](#12-running-building--docker)
13. [Common pitfalls](#13-common-pitfalls)

---

## 1. Architecture & request lifecycle

The service is a single binary crate organized in **layers**, each with a clear
responsibility and a one-directional dependency flow:

```
routes (HTTP handlers)        ← transport: extract input, return ApiResponse
   │  calls
services (business logic)     ← transport-agnostic; argon2, JWT, etc.
   │  calls
db (repositories)             ← the ONLY place SQL lives
   │
domain (models)               ← plain types shared by all layers
```

Cross-cutting concerns (auth, logging, config, errors, response shape) live
beside the layers in `middleware/`, `config.rs`, `error.rs`, `response.rs`,
`telemetry.rs`, and `state.rs`.

**Why `lib.rs` + `main.rs`:** the router is built by `build_app()` in
`lib.rs`, so integration tests can construct the whole app in-process without
binding a socket. `main.rs` is only the bootstrap wiring.

### Inbound request flow (outermost → innermost)

A request passes through the Tower layer stack defined in
`routes/mod.rs::router`, in this order:

```
SetRequestId → trace (span) → CORS → timeout → compression
  → body logging → [route group guard] → handler
```

- **SetRequestId / PropagateRequestId** — assign and echo `x-request-id`.
- **trace** — opens an `http_request` span carrying method, uri, request id, and
  selected request headers; emits `started`/`finished` events at INFO, each
  tagged with `direction` (response adds `status` + `latency_ms`).
- **body logging** (innermost) — sees the decompressed request body and the
  pre-compression response body, so masking reflects the real bytes; emits
  `request_body` / `response_body` when `APP__LOG__BODIES=true`.
- **route group guard** — JWT (via the `AuthUser` extractor) or API key (via the
  `require_api_key` layer), depending on the route group.

The handler returns either an `ApiResponse<T>` (success) or an `AppError`
(failure); both render the same JSON envelope on the way out.

---

## 2. Module map

| Path | Responsibility |
|------|----------------|
| `src/main.rs` | Bootstrap: env → config → tracing → metrics → db → migrate → serve → graceful shutdown |
| `src/lib.rs` | Module declarations, `install_metrics_recorder()`, `build_app()` |
| `src/config.rs` | Layered `AppConfig` (defaults → file → `APP__*` env) |
| `src/state.rs` | `AppState` (db pool, config, metrics handle); `FromRef` sub-state |
| `src/error.rs` | `AppError` enum + `IntoResponse` (envelope, prefixed codes) |
| `src/response.rs` | `ApiResponse<T>`, `Envelope<T>`, `StatusInfo` |
| `src/telemetry.rs` | Tracing subscriber init (pretty/JSON) |
| `src/domain/` | `User`, `Role`, `Claims`, `UserView` |
| `src/db/` | `create_pool`, `run_migrations`, `user_repo` (SQL) |
| `src/services/` | `auth_service` (password hashing, JWT encode/decode) |
| `src/middleware/` | `jwt` (extractor), `api_key` (layer), `request_id` (span), `body_logging` |
| `src/routes/` | `health`, `metrics`, `auth`; assembly + layers in `mod.rs` |
| `migrations/` | SQL migrations, embedded and run at startup |

---

## 3. Conventions (read before writing code)

1. **Handlers are thin.** Parse/validate input, call a service or repo, wrap the
   result in `ApiResponse`. No business logic, no SQL in handlers.
2. **All SQL lives in `db/*_repo.rs`.** Nothing else touches `sqlx::query*`.
3. **Fallible code returns `AppResult<T>`** (`Result<T, AppError>`). Use `?` and
   let `AppError`'s `From` impls convert `sqlx::Error`, `validator::ValidationErrors`,
   and `anyhow::Error`.
4. **Never serialize internal types directly.** Expose a `*View` type (e.g.
   `UserView`) that omits secrets like `password_hash`.
5. **Success responses use `ApiResponse::ok/created/new`.** Don't return bare
   `Json<T>` — that bypasses the envelope.
6. **Validate request bodies** with `validator` derive + `payload.validate()?`.
7. **Run `cargo fmt` and `cargo clippy -- -D warnings`** before committing; CI
   treats warnings as errors.
8. **Add a unit test** for any non-trivial pure function (masking, hashing,
   token logic) next to it in a `#[cfg(test)] mod tests`.

---

## 4. The response envelope

Every API response — success or error — has this shape:

```json
{
  "status": { "code": "SU200", "message": "Success", "description": "" },
  "data": {} 
}
```

`code` = two-letter category prefix + HTTP status number:

| Prefix | Meaning          | Example          |
|--------|------------------|------------------|
| `SU`   | success (2xx)    | `SU200`, `SU201` |
| `BR`   | bad request      | `BR400`          |
| `UN`   | unauthorized     | `UN401`          |
| `FB`   | forbidden        | `FB403`          |
| `NF`   | not found        | `NF404`          |
| `CF`   | conflict         | `CF409`          |
| `VA`   | validation error | `VA422`          |
| `IE`   | internal error   | `IE500`          |

**Successes** (`src/response.rs`):

```rust
ApiResponse::ok(data)                       // SU200
ApiResponse::created(data)                  // SU201
ApiResponse::ok(data).description("...")    // builder
ApiResponse::new(StatusCode::ACCEPTED, "SU202", "Accepted", data)
```

**Errors** render the same envelope with `data: null`; see §5.

**Not enveloped:** `/health`, `/ready` (probes) and `/metrics` (Prometheus
text) — they follow their own conventions on purpose.

---

## 5. Error handling

`AppError` (`src/error.rs`) is the single error type returned by handlers. Each
variant maps to an HTTP status, a prefixed code, and a message via
`status_info()`. Its `IntoResponse` builds the envelope and logs:

- **5xx** → logged at `error` with full detail; client sees a generic
  `"an internal error occurred"` (no leaks).
- **4xx** → logged at `debug`; client sees the specific `description`.

Variants and when to use them:

| Variant | Code | Use when |
|---------|------|----------|
| `Unauthorized` | `UN401` | missing/invalid credentials |
| `Forbidden` | `FB403` | authenticated but not allowed |
| `NotFound(String)` | `NF404` | resource/route doesn't exist |
| `BadRequest(String)` | `BR400` | malformed but well-typed input |
| `Conflict` | `CF409` | uniqueness / state conflict |
| `Validation(..)` | `VA422` | from `validator` (auto via `?`) |
| `Database(..)` | `IE500` | from `sqlx::Error` (auto via `?`) |
| `Internal(..)` | `IE500` | from `anyhow::Error` (auto via `?`) |

To add a category, add a variant, extend `status_info()`, and (if it carries a
client-visible message) make sure `description` uses `self.to_string()` rather
than a generic string.

Unknown routes hit the `not_found` fallback in `routes/mod.rs`, returning
`NF404` in the envelope.

---

## 6. Authentication & authorization

Two **independent** guards — mix and match per endpoint:

### JWT (per-handler, end-user identity)

Add the `AuthUser` extractor to a handler signature; a missing/invalid
`Authorization: Bearer <jwt>` yields `UN401` automatically:

```rust
pub async fn me(State(state): State<AppState>, user: AuthUser) -> AppResult<ApiResponse<UserView>> {
    let found = user_repo::find_by_id(&state.db, user.claims.sub).await?.ok_or(AppError::Unauthorized)?;
    Ok(ApiResponse::ok(found.into()))
}
```

Role checks: `user.require_admin()?` returns `FB403` for non-admins.

### API key (per route group, service-to-service)

Attach the `require_api_key` layer to a route group; it compares `x-api-key`
against `config.api_key` in constant time:

```rust
let service = Router::new()
    .route("/internal/ping", get(handler))
    .route_layer(axum::middleware::from_fn_with_state(state.clone(), require_api_key));
```

**Endpoint can have either, both, or neither.** "Both" = take `AuthUser` *and*
apply the api-key layer (defense in depth). If you ever need "JWT **or** API key
on the same endpoint", that's a different shape (a single combined extractor) —
build a new extractor rather than stacking these two.

Token issuing/verifying lives in `services/auth_service.rs` (argon2 +
jsonwebtoken) and is shared by the login route and the JWT extractor.

---

## 7. Configuration

`AppConfig` (`src/config.rs`) is loaded in layers:

1. built-in defaults (`set_default`)
2. optional `config/local.toml`
3. environment variables prefixed `APP__`, `__` = nesting separator

So `APP__SERVER__PORT=9000` overrides `server.port`. `.env` is auto-loaded by
`dotenvy` at startup (it does **not** override real env vars). See
[`.env.example`](./.env.example) for every key.

To add a setting: add the field to the relevant struct, give it a default in
`load()`, document it in `.env.example`, and read it from `state.config`.

---

## 8. Logging, tracing & body masking

- **Init** in `telemetry.rs`; format is `pretty` (dev) or `json` (prod) via
  `APP__LOG__FORMAT`. Filter via `APP__LOG__LEVEL` or `RUST_LOG`
  (`RUST_LOG` wins).
- **Per-request spans** (`middleware/request_id.rs`) carry `method`, `uri`,
  `request_id`, and a curated set of request headers (see below). Span fields
  nest under `span` in JSON output (`| json` exposes them as `span_*` in Loki).
- **Request/response lines** log at INFO with a top-level `direction` field
  (`"request"` / `"response"`); the response line also carries numeric `status`
  and `latency_ms`.
- **Body logging** (`middleware/body_logging.rs`) is **off by default** (on in
  the docker-compose stack via `APP__LOG__BODIES=true`). When on it adds
  `request_body` / `request_headers` and `response_body` / `response_headers`,
  with sensitive fields masked to `***`.

### Header span fields

`make_span` promotes a curated allowlist of headers to span fields so each is a
distinct, queryable key. Add a `(field, header)` pair to `TRACED_HEADERS` to
capture another; sensitive headers are masked via `is_sensitive`.

| Span field | Header | Notes |
|------------|--------|-------|
| `span_request_id` | `x-request-id` | Client value preserved; UUID if absent. |
| `span_user_agent` | `user-agent` | |
| `span_forwarded_for` | `x-forwarded-for` | |
| `span_host` | `host` | |
| `span_referer` | `referer` | |
| `span_content_type` | `content-type` | |
| `span_api_key_present` | `x-api-key` | **Presence boolean only** — never the value. |

> The API key is a secret: record presence (a boolean), never the raw value.
> Any header added to `TRACED_HEADERS` is masked to `***` if it matches
> `is_sensitive`.

### Masking rules

`is_sensitive` (in `body_logging.rs`, shared with the header-span capture):
exact key match in `SENSITIVE_EXACT`, plus keys ending in `_token` / `_secret`,
plus any key containing `password`. This masks `access_token` while leaving
`token_type` visible. To add fields, edit `SENSITIVE_EXACT`.

Safety guarantees of body logging:
- Only bodies with a known `size_hint` upper bound ≤ 1 MiB are buffered;
  larger/streaming bodies pass through untouched and are logged as skipped.
- Only `application/json` is parsed/masked; other content types are logged as a
  size note, never dumped verbatim.
- The original bytes are always forwarded unchanged.

### Centralized logging (Loki + Grafana)

The JSON logs are shipped to Loki and viewed in Grafana via the
`observability` compose profile — collector configs, the provisioned dashboard,
LogQL examples, and field reference live in
[`observability/README.md`](observability/README.md).

```bash
docker compose --profile full --profile observability up -d --build
# Grafana: http://localhost:3001  (Explore -> Loki, or the "Skeleton — Logs" dashboard)
```

---

## 9. Database & migrations

- Pool created in `db::create_pool`; migrations embedded via `sqlx::migrate!`
  and run at startup in `db::run_migrations`.
- Migration files: `migrations/NNNN_description.sql`, applied in order. Add a new
  file with the next number; never edit an applied migration — add a new one.
- Repositories (`db/user_repo.rs`) hold all SQL. Map rows to domain types with
  `sqlx::FromRow` and `sqlx::Type`.

Optional, for compile-time-checked queries with `sqlx::query!`, install
`sqlx-cli` and run against a live DB:

```bash
cargo install sqlx-cli --no-default-features --features postgres
export DATABASE_URL=postgres://postgres:postgres@localhost:5432/skeleton
sqlx migrate run          # apply migrations manually
cargo sqlx prepare        # generate offline query metadata
```

(The current repos use the runtime `query_as` form, which needs no offline prep.)

---

## 10. Recipes

### Add a new JWT-protected endpoint

1. **Domain** (if new data): add a model in `src/domain/` and a `*View` for
   output.
2. **Repository:** add functions in a `db/<thing>_repo.rs` (create the file and
   `pub mod` it in `db/mod.rs`).
3. **Service** (if non-trivial logic): add to `src/services/`.
4. **Route:** create `routes/<thing>.rs` with a handler returning
   `AppResult<ApiResponse<View>>`; take `AuthUser` to require JWT.
5. **Wire it:** `pub mod <thing>;` in `routes/mod.rs`, then add the route to the
   `protected` group.

```rust
// routes/orders.rs
pub async fn list(State(state): State<AppState>, user: AuthUser)
    -> AppResult<ApiResponse<Vec<OrderView>>> {
    let orders = order_repo::list_for_user(&state.db, user.claims.sub).await?;
    Ok(ApiResponse::ok(orders.into_iter().map(Into::into).collect()))
}
```

```rust
// routes/mod.rs
let protected = Router::new()
    .route("/me", get(auth::me))
    .route("/orders", get(orders::list));   // ← added
```

### Add an API-key-only endpoint

Put the handler in a group with the `require_api_key` layer (don't take
`AuthUser`):

```rust
let service = Router::new()
    .route("/internal/ping", get(|| async { "pong" }))
    .route("/webhooks/stripe", post(webhooks::stripe))   // ← added
    .route_layer(axum::middleware::from_fn_with_state(state.clone(), require_api_key));
```

### Add a request with validation

```rust
#[derive(Deserialize, Validate)]
pub struct CreateThing {
    #[validate(length(min = 1, max = 100))]
    pub name: String,
}

pub async fn create(State(state): State<AppState>, Json(p): Json<CreateThing>)
    -> AppResult<ApiResponse<ThingView>> {
    p.validate()?;                       // → VA422 on failure
    let thing = thing_repo::create(&state.db, &p.name).await?;
    Ok(ApiResponse::created(thing.into()))
}
```

### Emit a custom metric

```rust
metrics::counter!("orders_created_total").increment(1);
metrics::histogram!("order_value").record(amount);
```

Counters/histograms show up at `/metrics`.

---

## 11. Testing

- **Unit tests** live next to the code in `#[cfg(test)] mod tests` — see
  `services/auth_service.rs` (hashing/JWT) and `middleware/body_logging.rs`
  (masking). Pure functions should be tested here; no DB needed.
- **Run:** `cargo test`. No database is required for the current unit tests.
- **Integration tests** (future): create `tests/` and build the app with
  `skeleton::build_app(state)`, then drive it with `tower::ServiceExt::oneshot`
  (the `http-body-util` and `tower` dev-deps are already present). Use a test
  Postgres (e.g. `docker compose up -d postgres`) for DB-backed tests.

Manual end-to-end smoke test: see the curl block in `README.md`.

---

## 12. Running, building & Docker

```bash
cp .env.example .env
docker compose up -d postgres     # just the DB for local dev
cargo run                         # builds, migrates, serves on :8080

cargo fmt                         # format
cargo clippy --all-targets -- -D warnings   # lint (warnings = errors)
cargo test                        # tests
```

Full stack in containers:

```bash
docker compose --profile full up --build

# ...plus the logging stack (Loki + Grafana + Alloy), Grafana on :3001:
docker compose --profile full --profile observability up -d --build
```

The `Dockerfile` is a multi-stage build producing a slim, non-root runtime
image. Graceful shutdown drains in-flight requests on SIGINT/SIGTERM. The
observability stack is documented in
[`observability/README.md`](observability/README.md).

---

## 13. Common pitfalls

- **Returning `Json<T>` from a handler** bypasses the envelope. Always wrap in
  `ApiResponse`.
- **Putting SQL in a handler/service.** Keep it in a repository.
- **Serializing a model with secrets** (e.g. `User` with `password_hash`). Use a
  `*View`.
- **Forgetting `payload.validate()?`** — the `Validate` derive does nothing
  until you call it.
- **Editing an already-applied migration.** Add a new migration instead.
- **Leaking internal error detail.** Map unexpected failures to
  `AppError::Internal`/`Database`; they render as generic `IE500`.
- **Address already in use on `:8080`.** A previous `cargo run` is still
  bound — stop it (`lsof -ti tcp:8080 | xargs kill`) before relaunching.
- **Body logging in prod.** It buffers bodies and costs CPU/memory; keep
  `APP__LOG__BODIES=false` outside debugging.
```
