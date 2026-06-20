//! Request-id span support.
//!
//! Builds a `tower_http::trace::TraceLayer` whose per-request span carries an
//! `x-request-id`. Combined with `SetRequestIdLayer`/`PropagateRequestIdLayer`
//! in `routes::mod`, every log line for a request shares the same id, and that
//! id is echoed back to the client.

use axum::http::Request;
use tower_http::trace::{DefaultOnRequest, DefaultOnResponse, MakeSpan, TraceLayer};
use tracing::{Level, Span};

const REQUEST_ID_HEADER: &str = "x-request-id";

/// A `MakeSpan` implementation that includes the request id (if present) in the
/// span fields.
#[derive(Clone, Copy)]
pub struct RequestIdSpan;

impl<B> MakeSpan<B> for RequestIdSpan {
    fn make_span(&mut self, request: &Request<B>) -> Span {
        let request_id = request
            .headers()
            .get(REQUEST_ID_HEADER)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("unknown");

        tracing::info_span!(
            "http_request",
            method = %request.method(),
            uri = %request.uri(),
            request_id = %request_id,
        )
    }
}

/// Construct the HTTP tracing layer used by the router.
pub fn trace_layer() -> TraceLayer<
    tower_http::classify::SharedClassifier<tower_http::classify::ServerErrorsAsFailures>,
    RequestIdSpan,
> {
    TraceLayer::new_for_http()
        .make_span_with(RequestIdSpan)
        // Emit "started"/"finished" lines at INFO so they show with the default
        // `info` filter. on_response also logs the status and latency.
        .on_request(DefaultOnRequest::new().level(Level::INFO))
        .on_response(DefaultOnResponse::new().level(Level::INFO))
}
