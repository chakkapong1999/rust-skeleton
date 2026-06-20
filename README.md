# skeleton

A production-shaped Rust web service skeleton built on **Axum** + **SQLx
(PostgreSQL)**. It establishes the cross-cutting foundation — auth, logging,
config, persistence, and ops endpoints — so feature work drops into clear,
conventional places.

## Stack & features

- **Axum** (Tokio + Tower middleware)
- **PostgreSQL via SQLx** — async, migrations run at startup
- **JWT auth** — `AuthUser` extractor guards protected routes
- **API-key middleware** — `x-api-key` guard for service-to-service routes
- **Structured tracing** — per-request spans with request id, selected headers,
  `direction`/`status`/`latency_ms`, and optional masked request/response bodies
- **Centralized logging** — Loki + Grafana + Alloy stack (`observability` profile)
- **Layered config** — defaults → `config/local.toml` → `APP__*` env vars
- **Ops** — `/health`, `/ready`, `/metrics` (Prometheus), graceful shutdown
- **Docker** — multi-stage build + `docker-compose` with Postgres

## Project layout

```
src/
├── main.rs            entrypoint: config → telemetry → state → serve → shutdown
├── lib.rs             module decls + build_app() router factory
├── config.rs          layered AppConfig
├── error.rs           AppError + IntoResponse (consistent JSON errors)
├── state.rs           AppState (db pool, config, metrics handle)
├── telemetry.rs       tracing init
├── db/                pool + migrations + user_repo (only place with SQL)
├── domain/            User, Role, Claims
├── middleware/        jwt (extractor), api_key (layer), request_id (span + headers), body_logging
├── routes/            health, metrics, auth (+ router assembly in mod.rs)
└── services/          auth_service (argon2 hashing, JWT encode/decode)

observability/         Loki + Grafana + Alloy configs (logging stack)
```

## Running locally

```bash
cp .env.example .env                 # then edit secrets
docker compose up -d postgres        # start just Postgres
cargo run                            # builds, migrates, serves on :8080
```

Full stack in Docker (service + Postgres):

```bash
docker compose --profile full up --build
```

Logging stack (Loki + Grafana + Alloy) — collects the JSON logs into a
searchable UI at http://localhost:3001. See [observability/README.md](observability/README.md):

```bash
docker compose --profile full --profile observability up -d --build
```

## Endpoints

| Method | Path             | Auth        | Description                        |
|--------|------------------|-------------|------------------------------------|
| GET    | `/health`        | none        | Liveness                           |
| GET    | `/ready`         | none        | Readiness (pings DB)               |
| GET    | `/metrics`       | none        | Prometheus exposition              |
| POST   | `/auth/register` | none        | Create user                        |
| POST   | `/auth/login`    | none        | Issue JWT                          |
| GET    | `/me`            | Bearer JWT  | Current user profile               |
| GET    | `/internal/ping` | `x-api-key` | Service-to-service example         |

### Quick smoke test

```bash
curl localhost:8080/health

curl -X POST localhost:8080/auth/register \
  -H 'content-type: application/json' \
  -d '{"email":"a@b.com","password":"supersecret"}'

TOKEN=$(curl -s -X POST localhost:8080/auth/login \
  -H 'content-type: application/json' \
  -d '{"email":"a@b.com","password":"supersecret"}' | jq -r .data.access_token)

curl localhost:8080/me -H "authorization: Bearer $TOKEN"

curl localhost:8080/internal/ping -H "x-api-key: dev-local-api-key"
```

## Response format

Every API response (success and error) uses a consistent envelope:

```json
{
  "status": { "code": "SU200", "message": "Success", "description": "" },
  "data": {} 
}
```

`code` is a two-letter category prefix plus the HTTP status number:

| Prefix | Meaning          | Example |
|--------|------------------|---------|
| `SU`   | success (2xx)    | `SU200`, `SU201` |
| `BR`   | bad request      | `BR400` |
| `UN`   | unauthorized     | `UN401` |
| `FB`   | forbidden        | `FB403` |
| `NF`   | not found        | `NF404` |
| `CF`   | conflict         | `CF409` |
| `VA`   | validation error | `VA422` |
| `IE`   | internal error   | `IE500` |

On error, `data` is `null` and `description` carries the detail (internal errors
are deliberately generic). Successes are built with `ApiResponse::ok(..)` /
`::created(..)` (`src/response.rs`); errors render the same envelope via
`AppError`'s `IntoResponse` (`src/error.rs`).

> The infra endpoints `/health`, `/ready`, and `/metrics` are **not** enveloped —
> they follow probe/Prometheus conventions instead.

## Configuration

All settings have defaults and can be overridden by environment variables
prefixed `APP__`, using `__` to separate nested keys (e.g.
`APP__SERVER__PORT=9000`). See [`.env.example`](./.env.example) for the full
list.

## Development

```bash
cargo fmt
cargo clippy -- -D warnings
cargo test
```

See the [Developer Guide](./DEVELOPER_GUIDE.md) for architecture, conventions,
and step-by-step recipes for adding endpoints, auth, validation, and more.
