//! Request-id span support.
//!
//! Builds a `tower_http::trace::TraceLayer` whose per-request span carries an
//! `x-request-id`. Combined with `SetRequestIdLayer`/`PropagateRequestIdLayer`
//! in `routes::mod`, every log line for a request shares the same id, and that
//! id is echoed back to the client.

use std::time::Duration;

use axum::http::{Request, Response};
use tower_http::trace::{MakeSpan, OnRequest, OnResponse, TraceLayer};
use tracing::field::Empty;
use tracing::Span;

use crate::middleware::body_logging::is_sensitive;

const REQUEST_ID_HEADER: &str = "x-request-id";
const API_KEY_HEADER: &str = "x-api-key";

/// Request headers surfaced as individual span fields, so each becomes its own
/// JSON key (nested under `span`, queryable in Loki/LogQL as `span_<field>`,
/// e.g. `| json | span_user_agent != ""`).
///
/// To capture another header, add a `(field, header)` pair. Sensitive headers
/// are masked via [`is_sensitive`] before being recorded, so never add a secret
/// here expecting its raw value — it is logged as `***`. For a secret you only
/// want to know the *presence* of (like `x-api-key`), record a boolean instead;
/// see `api_key_present` below.
const TRACED_HEADERS: &[(&str, &str)] = &[
    ("user_agent", "user-agent"),
    ("forwarded_for", "x-forwarded-for"),
    ("host", "host"),
    ("referer", "referer"),
    ("content_type", "content-type"),
];

/// A `MakeSpan` implementation that includes the request id and a curated set of
/// request headers (see [`TRACED_HEADERS`]) in the span fields.
#[derive(Clone, Copy)]
pub struct RequestIdSpan;

impl<B> MakeSpan<B> for RequestIdSpan {
    fn make_span(&mut self, request: &Request<B>) -> Span {
        let headers = request.headers();
        let request_id = headers
            .get(REQUEST_ID_HEADER)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("unknown");

        // Header fields are declared as `Empty` here (span field names must be
        // known at compile time) and recorded below only when present, so absent
        // headers don't clutter the log line with empty values.
        let span = tracing::info_span!(
            "http_request",
            method = %request.method(),
            uri = %request.uri(),
            request_id = %request_id,
            user_agent = Empty,
            forwarded_for = Empty,
            host = Empty,
            referer = Empty,
            content_type = Empty,
            // The API key itself is a secret and is never logged; we record only
            // whether the caller supplied one.
            api_key_present = headers.contains_key(API_KEY_HEADER),
        );

        for (field, header) in TRACED_HEADERS {
            if let Some(value) = headers.get(*header) {
                let rendered = if is_sensitive(header) {
                    "***"
                } else {
                    value.to_str().unwrap_or("<binary>")
                };
                span.record(*field, rendered);
            }
        }

        span
    }
}

/// Emits the "started processing request" line tagged with `direction=request`.
///
/// The `direction` field is top-level on the log event (not nested under the
/// span), so it is queryable in Loki as `| json | direction="request"`.
/// Mirrors the `direction` convention used by `body_logging`.
#[derive(Clone, Copy)]
pub struct OnRequestDirection;

impl<B> OnRequest<B> for OnRequestDirection {
    fn on_request(&mut self, _request: &Request<B>, _span: &Span) {
        tracing::info!(direction = "request", "started processing request");
    }
}

/// Emits the "finished processing request" line tagged with
/// `direction=response`, plus the numeric `status` and `latency_ms` fields so
/// they can be filtered and aggregated in Loki/LogQL.
#[derive(Clone, Copy)]
pub struct OnResponseDirection;

impl<B> OnResponse<B> for OnResponseDirection {
    fn on_response(self, response: &Response<B>, latency: Duration, _span: &Span) {
        tracing::info!(
            direction = "response",
            status = response.status().as_u16(),
            latency_ms = latency.as_secs_f64() * 1000.0,
            "finished processing request"
        );
    }
}

/// Construct the HTTP tracing layer used by the router.
pub fn trace_layer() -> TraceLayer<
    tower_http::classify::SharedClassifier<tower_http::classify::ServerErrorsAsFailures>,
    RequestIdSpan,
    OnRequestDirection,
    OnResponseDirection,
> {
    TraceLayer::new_for_http()
        .make_span_with(RequestIdSpan)
        // Emit "started"/"finished" lines at INFO so they show with the default
        // `info` filter, each tagged with a `direction` field. on_response also
        // logs the status and latency.
        .on_request(OnRequestDirection)
        .on_response(OnResponseDirection)
}
