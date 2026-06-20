# Observability — Loki + Grafana + Alloy + Prometheus

Centralized **logs** and **metrics** for the stack. The app writes structured
JSON logs to stdout (`APP__LOG__FORMAT=json`) which Alloy collects into Loki;
separately, `postgres_exporter` exposes PostgreSQL metrics that Prometheus
scrapes.

```
app (JSON -> stdout) ──► Grafana Alloy ──► Loki ──────┐
                         (Docker socket    (store)    │
                          discovery)                  ├──► Grafana (Explore / dashboards)
postgres ──► postgres_exporter ──► Prometheus ────────┘
             (:9187 metrics)        (scrape + store)
```

- **Loki** — log store/query engine (single-binary, filesystem backend).
- **Grafana Alloy** — log collector. Discovers containers over the Docker API
  (works on Docker Desktop for Mac/Windows and Linux) and ships their stdout to
  Loki. Replaces the now-EOL Promtail.
- **postgres_exporter** — connects to Postgres and exposes its metrics on
  `:9187` (`sslmode=disable`, since the local Postgres has no TLS).
- **Prometheus** — scrapes the exporter (see `prometheus/prometheus.yml`) and
  stores the metric time series.
- **Grafana** — UI. Loki + Prometheus datasources, a "Skeleton — Logs"
  dashboard, and a "PostgreSQL Database" dashboard (Grafana dashboard
  [9628](https://grafana.com/grafana/dashboards/9628-postgresql-database/),
  repointed to the provisioned Prometheus) are all auto-provisioned. Anonymous
  access is on (local dev only).

## Run it

```bash
# Observability stack only (collects logs from any running container):
docker compose --profile observability up -d

# App + observability together (collects the app's own logs):
docker compose --profile full --profile observability up -d --build
```

Then open Grafana: **http://localhost:3001** (host 3000 is often taken, so it's
mapped to 3001). Go to **Explore → Loki**, or open the **Skeleton — Logs**
dashboard.

| Service | URL |
|---------|-----|
| Grafana | http://localhost:3001 |
| Loki API | http://localhost:3100 |
| Alloy UI | http://localhost:12345 |
| Prometheus | http://localhost:9090 |
| postgres_exporter metrics | http://localhost:9187/metrics |

## Labels (kept intentionally thin)

Only low-cardinality fields are Loki labels: `service`, `container`,
`compose_project`, `job`, and `level` (parsed from the JSON). Everything else
(`request_id`, `status`, `latency`, `target`, …) stays in the log line and is
parsed at **query time** with `| json`. This avoids the classic Loki
high-cardinality label explosion.

## Request headers in logs

Selected request headers are attached to each request's trace span by
`src/middleware/request_id.rs`, so they appear as structured fields on every log
line for that request. After `| json` in LogQL they are exposed as `span_*`
keys (span fields nest under `span`, which `| json` flattens with `_`):

| Field | Source header | Notes |
|-------|---------------|-------|
| `span_request_id` | `x-request-id` | Client value is preserved; a UUID is generated if absent. |
| `span_user_agent` | `user-agent` | |
| `span_forwarded_for` | `x-forwarded-for` | Client IP behind a proxy. |
| `span_host` | `host` | |
| `span_referer` | `referer` | |
| `span_content_type` | `content-type` | |
| `span_api_key_present` | `x-api-key` | Boolean **presence only** — the key value is a secret and is never logged. |

**Adding another header:** add a `(field, header)` pair to `TRACED_HEADERS` in
`src/middleware/request_id.rs`. Sensitive headers (matched by `is_sensitive`,
shared with the body-logging masker) are recorded as `***`, so don't expect a
secret's raw value. To track only whether a secret was sent, record a boolean
like `api_key_present` instead.

## Request vs response lines

Each request produces two log lines, distinguished by a top-level `direction`
field (the same convention `body_logging` uses). Unlike the header fields above,
`direction` is on the event itself, so it is **not** prefixed with `span_`:

| Field | On | Notes |
|-------|----|-------|
| `direction="request"` | start line | "started processing request" |
| `direction="response"` | finish line | carries `status` + `latency_ms` |
| `status` | response | HTTP status code (number). |
| `latency_ms` | response | Handler latency in milliseconds (number, sub-ms precision). |

```logql
# Only the response lines
{service="service"} | json | direction="response"

# Slow responses (> 250 ms)
{service="service"} | json | direction="response" | latency_ms > 250

# 95th percentile latency over 5m
quantile_over_time(0.95, {service="service"} | json | direction="response" | unwrap latency_ms [5m])
```

## Request / response bodies

When `APP__LOG__BODIES=true` (set by default in the `docker compose`
`service`), the `body_logging` middleware records the bodies as **separate**
fields on the two lines:

| Field | On | Notes |
|-------|----|-------|
| `request_body` | request line | JSON, with sensitive fields masked as `***`. |
| `request_headers` | request line | All headers; sensitive ones masked. |
| `response_body` | response line | JSON, with sensitive fields masked. |
| `response_headers` | response line | All headers; sensitive ones masked. |

Only `application/json` bodies up to 1 MiB are captured; larger, streaming, or
non-JSON bodies are logged as a short note instead of dumped. Secrets
(`password`, `token`, `authorization`, `x-api-key`, …) are replaced with `***`
by the shared masker in `src/middleware/body_logging.rs`.

```logql
# Requests whose body mentions a given email
{service="service"} | json | direction="request" | request_body =~ ".*alice@example.com.*"

# Response bodies for failed requests
{service="service"} | json | direction="response" | status >= 400 | line_format "{{.response_body}}"
```

> Body logging buffers each body in memory — fine for dev, but disable it
> (`APP__LOG__BODIES=false`) for high-throughput or production workloads.

## Example LogQL queries

```logql
# All logs from the app service
{service="service"}

# Errors only
{service="service"} | level="ERROR"

# Follow one request end-to-end by its id
{service="service"} | json | span_request_id="trace-abc-777"

# Requests from a given client IP (behind a proxy)
{service="service"} | json | span_forwarded_for="203.0.113.7"

# Only calls that carried an API key, that failed
{service="service"} | json | span_api_key_present="true" | status >= 400

# Request rate by status code (last 5m windows)
sum by (status) (count_over_time({service="service"} | json [5m]))

# Top user agents
topk(10, sum by (span_user_agent) (count_over_time({service="service"} | json [1h])))
```

## Production notes

This is tuned for local dev. Before production:

- Loki uses the local filesystem + `inmemory` ring. Use object storage (S3/GCS)
  and run components for HA. See `loki/loki-config.yml`.
- Disable Grafana anonymous auth (`GF_AUTH_ANONYMOUS_ENABLED`) and set an admin
  password / SSO.
- Mounting `/var/run/docker.sock` (read-only) into Alloy grants broad host
  visibility; on real hosts prefer a dedicated log path or the Loki push API.
