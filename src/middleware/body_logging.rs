//! Request/response body logging with sensitive-data masking.
//!
//! Enabled by `log.bodies` (env `APP__LOG__BODIES=true`). When on, this
//! middleware buffers JSON request and response bodies, logs them (together
//! with the headers) with sensitive fields replaced by `***`, then rebuilds the
//! body unchanged so the handler/client see the original bytes. Sensitive
//! headers (`Authorization`, `x-api-key`, `Cookie`, ...) are masked too.
//!
//! Safety constraints:
//! - Only bodies whose `size_hint` upper bound is known and up to
//!   [`MAX_BUFFER_BYTES`] are buffered. Larger or unsized (streaming/chunked)
//!   bodies are passed through untouched and logged as skipped — this
//!   guarantees we never lose or truncate a body. Using `size_hint` (rather
//!   than the `Content-Length` header) is what lets us log handler responses,
//!   which are sized in memory but have no length header at this stage.
//! - Only `application/json` bodies are parsed and masked; other content types
//!   are logged as a size/type note, never dumped verbatim.
//! - The logged preview is capped at [`MAX_PREVIEW_BYTES`]; the rebuilt body
//!   always uses the full original bytes.
//!
//! Placed as the innermost layer (see `routes::router`) so it observes the
//! decompressed request body and the pre-compression response body.

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderMap, Request, Response};
use axum::middleware::Next;
use http_body::Body as HttpBody;
use serde_json::Value;

use crate::state::AppState;

/// Largest body we will buffer for logging. Bodies above this (or without a
/// `Content-Length`) are streamed through without being logged.
const MAX_BUFFER_BYTES: u64 = 1024 * 1024; // 1 MiB

/// Cap on the masked string actually written to the log line.
const MAX_PREVIEW_BYTES: usize = 8 * 1024; // 8 KiB

/// JSON keys / header names (matched case-insensitively) whose values are
/// replaced with `***`. Matching is by exact name plus the suffix rules in
/// [`is_sensitive`] — so real secrets like `access_token` are masked while
/// harmless lookalikes such as `token_type` are not.
const SENSITIVE_EXACT: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "secret",
    "client_secret",
    "private_key",
    "token",
    "access_token",
    "refresh_token",
    "id_token",
    "auth_token",
    "jwt",
    "authorization",
    "proxy-authorization",
    "api_key",
    "apikey",
    "api-key",
    "x-api-key",
    "cookie",
    "set-cookie",
    "card_number",
    "cardnumber",
    "credit_card",
    "cvv",
    "cvc",
    "ssn",
];

/// Middleware: log request and response bodies with masking when enabled.
pub async fn log_bodies(
    State(state): State<AppState>,
    request: Request<Body>,
    next: Next,
) -> Response<Body> {
    if !state.config.log.bodies {
        return next.run(request).await;
    }

    // --- request ---
    let (parts, body) = request.into_parts();
    let headers = render_headers(&parts.headers);
    let (body, body_str) = capture(&parts.headers, body).await;
    // `request_body` / `request_headers` are named per-direction so each is its
    // own JSON key, queryable in Loki as `| json | request_body=~"..."`.
    tracing::info!(
        direction = "request",
        method = %parts.method,
        uri = %parts.uri,
        request_headers = %headers,
        request_body = %body_str,
        "http request"
    );
    let request = Request::from_parts(parts, body);

    // --- run the handler ---
    let response = next.run(request).await;

    // --- response ---
    let (parts, body) = response.into_parts();
    let headers = render_headers(&parts.headers);
    let (body, body_str) = capture(&parts.headers, body).await;
    tracing::info!(
        direction = "response",
        status = %parts.status,
        response_headers = %headers,
        response_body = %body_str,
        "http response"
    );
    Response::from_parts(parts, body)
}

/// Buffer (when safe) and produce the loggable body string, returning the body
/// to forward downstream and its rendered/masked representation.
async fn capture(headers: &HeaderMap, body: Body) -> (Body, String) {
    match buffer_for_logging(body).await {
        Buffered::Captured(bytes) => {
            let rendered = render(headers, &bytes);
            (Body::from(bytes), rendered)
        }
        Buffered::Skipped(reason, body) => (body, reason),
    }
}

enum Buffered {
    /// Body was fully read into memory; carries the original bytes.
    Captured(Bytes),
    /// Body was left as-is; carries a reason and the untouched body.
    Skipped(String, Body),
}

/// Buffer a body only when its size is known and safe; otherwise return it
/// untouched. The upper bound comes from `size_hint`, so sized in-memory
/// responses (which carry no `Content-Length` yet) are still captured, while
/// streaming/unsized bodies are left alone.
async fn buffer_for_logging(body: Body) -> Buffered {
    match body.size_hint().upper() {
        None => Buffered::Skipped("<not logged: streaming/unknown size>".into(), body),
        Some(0) => Buffered::Captured(Bytes::new()),
        Some(n) if n > MAX_BUFFER_BYTES => {
            Buffered::Skipped(format!("<not logged: {n} bytes exceeds limit>"), body)
        }
        Some(_) => match axum::body::to_bytes(body, MAX_BUFFER_BYTES as usize).await {
            Ok(bytes) => Buffered::Captured(bytes),
            // size_hint lied / read failed: we cannot rebuild, so surface an
            // empty body rather than risk corrupting a half-read stream.
            Err(_) => Buffered::Skipped("<not logged: body read error>".into(), Body::empty()),
        },
    }
}

/// Produce the loggable string for a captured body, masking JSON and capping size.
fn render(headers: &HeaderMap, bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return "<empty>".into();
    }

    let is_json = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|ct| ct.contains("application/json"))
        .unwrap_or(false);

    if !is_json {
        return format!("<non-json body, {} bytes>", bytes.len());
    }

    let rendered = match serde_json::from_slice::<Value>(bytes) {
        Ok(mut value) => {
            mask(&mut value);
            value.to_string()
        }
        Err(_) => format!("<invalid json, {} bytes>", bytes.len()),
    };

    truncate(rendered)
}

/// Render headers as a compact `name=value` list, masking sensitive ones.
fn render_headers(headers: &HeaderMap) -> String {
    headers
        .iter()
        .map(|(name, value)| {
            let value = if is_sensitive(name.as_str()) {
                "***"
            } else {
                value.to_str().unwrap_or("<binary>")
            };
            format!("{}={}", name.as_str(), value)
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// Recursively replace sensitive object values with `***`.
fn mask(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, val) in map.iter_mut() {
                if is_sensitive(key) {
                    *val = Value::String("***".into());
                } else {
                    mask(val);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(mask),
        _ => {}
    }
}

/// Whether a JSON key or header name should have its value masked in logs.
/// Shared with the trace-span header capture so masking stays defined in one
/// place.
pub(crate) fn is_sensitive(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    SENSITIVE_EXACT.contains(&key.as_str())
        || key.ends_with("_token")
        || key.ends_with("_secret")
        || key.contains("password")
}

fn truncate(mut s: String) -> String {
    if s.len() > MAX_PREVIEW_BYTES {
        s.truncate(MAX_PREVIEW_BYTES);
        s.push_str("...(truncated)");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json_headers() -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(CONTENT_TYPE, "application/json".parse().unwrap());
        h
    }

    #[test]
    fn masks_sensitive_fields() {
        let body = br#"{"email":"a@b.com","password":"hunter2","nested":{"access_token":"abc"}}"#;
        let out = render(&json_headers(), body);
        assert!(out.contains("a@b.com"));
        assert!(!out.contains("hunter2"));
        assert!(!out.contains("abc"));
        assert_eq!(out.matches("***").count(), 2);
    }

    #[test]
    fn masks_inside_arrays() {
        let body = br#"[{"pwd":"x"},{"pwd":"y"}]"#;
        let out = render(&json_headers(), body);
        assert!(!out.contains("\"x\""));
        assert!(!out.contains("\"y\""));
    }

    #[test]
    fn does_not_mask_token_type() {
        let body = br#"{"access_token":"abc","token_type":"Bearer","expires_in":3600}"#;
        let out = render(&json_headers(), body);
        assert!(!out.contains("abc")); // access_token masked
        assert!(out.contains("Bearer")); // token_type NOT masked
        assert!(out.contains("3600"));
    }

    #[test]
    fn masks_sensitive_headers() {
        let mut h = HeaderMap::new();
        h.insert("authorization", "Bearer xyz".parse().unwrap());
        h.insert("x-api-key", "secret-key".parse().unwrap());
        h.insert("user-agent", "curl/8".parse().unwrap());
        let out = render_headers(&h);
        assert!(out.contains("authorization=***"));
        assert!(out.contains("x-api-key=***"));
        assert!(out.contains("user-agent=curl/8"));
        assert!(!out.contains("xyz"));
        assert!(!out.contains("secret-key"));
    }

    #[test]
    fn non_json_is_not_dumped() {
        let mut h = HeaderMap::new();
        h.insert(CONTENT_TYPE, "text/plain".parse().unwrap());
        let out = render(&h, b"secret stuff here");
        assert!(out.contains("non-json"));
        assert!(!out.contains("secret stuff"));
    }
}
