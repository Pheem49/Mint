//! Keeps the reason a media provider gives when it rejects a request.
//!
//! `reqwest::Response::error_for_status` drops the response body, which is where
//! providers say which quota, billing or input rule was hit.

use reqwest::{Response, StatusCode};
use serde_json::Value;
use thiserror::Error;

const MAX_REASON_CHARS: usize = 800;

/// A non-success HTTP response from a media provider.
#[derive(Debug, Error)]
#[error("{0}")]
pub struct ApiError(String);

pub(crate) trait EnsureSuccess: Sized {
    /// Passes a successful response through; otherwise reads the body into an [`ApiError`].
    async fn ensure_success(self) -> Result<Response, ApiError>;
}

impl EnsureSuccess for Response {
    async fn ensure_success(self) -> Result<Response, ApiError> {
        let status = self.status();
        if status.is_success() {
            return Ok(self);
        }
        // Host only: download URLs can carry signed query strings.
        let host = self.url().host_str().unwrap_or_default().to_owned();
        let body = self.text().await.unwrap_or_default();
        Err(ApiError(describe_api_error(status, &host, &body)))
    }
}

/// Formats a status and response body as one line: `HTTP <status> from <host>: <reason>`.
pub fn describe_api_error(status: StatusCode, host: &str, body: &str) -> String {
    let mut message = format!("HTTP {status}");
    if !host.is_empty() {
        message.push_str(" from ");
        message.push_str(host);
    }

    let reason = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|json| reason_from_json(&json))
        .unwrap_or_else(|| body.to_owned());
    let reason = reason.split_whitespace().collect::<Vec<_>>().join(" ");
    if reason.is_empty() {
        return message;
    }

    message.push_str(": ");
    message.extend(reason.chars().take(MAX_REASON_CHARS));
    if reason.chars().count() > MAX_REASON_CHARS {
        message.push('…');
    }
    message
}

/// Reads the message field used by Google/OpenAI (`error.message`), Ideogram
/// (`error`), Replicate/BFL (`detail`) and Stability (`message`, `errors`).
fn reason_from_json(json: &Value) -> Option<String> {
    ["/error/message", "/error", "/detail", "/message"]
        .iter()
        .find_map(|path| json.pointer(path).and_then(Value::as_str))
        .map(str::to_owned)
        .or_else(|| {
            let errors = json.get("errors")?.as_array()?;
            let joined = errors
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("; ");
            (!joined.is_empty()).then_some(joined)
        })
}
