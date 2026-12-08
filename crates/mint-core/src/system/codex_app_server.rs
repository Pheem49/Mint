//! Official `codex app-server` stdio JSON-RPC 2.0 client.
//!
//! Deep module sitting behind a single entry point (`call_codex_rpc`) so
//! `slash/models.rs` (`model/list`) and `system/provider_usage.rs`
//! (`account/rateLimits/read`) can query live OpenAI Codex CLI metadata
//! strictly through the user's unmodified local `codex` binary — without
//! reading external credential files or hitting private web endpoints.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};
use thiserror::Error;

use crate::system::cli_probe::{CLI_PROBE_TIMEOUT, run_child_with_timeout};

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum CodexRpcError {
    #[error("`codex` CLI binary is not installed on PATH")]
    NotInstalled,
    #[error("{0}")]
    Unauthenticated(String),
    #[error("codex app-server RPC error ({code}): {message}")]
    RpcError { code: i64, message: String },
    #[error("codex app-server timed out")]
    Timeout,
    #[error("codex app-server protocol error: {0}")]
    Protocol(String),
    #[error("codex app-server I/O error: {0}")]
    Io(String),
}

/// Spawns the official `codex -s read-only -a never app-server` subprocess,
/// performs the JSON-RPC 2.0 `initialize` / `initialized` handshake, invokes
/// `method` with `params`, and terminates the subprocess immediately.
pub(crate) async fn call_codex_rpc(method: &str, params: Value) -> Result<Value, CodexRpcError> {
    let Some((_, binary_path)) = crate::provider_auth::resolve_installed_cli_binary("openai")
    else {
        return Err(CodexRpcError::NotInstalled);
    };
    call_codex_rpc_with_binary(binary_path, method.to_string(), params, CLI_PROBE_TIMEOUT).await
}

async fn call_codex_rpc_with_binary(
    binary_path: PathBuf,
    method: String,
    params: Value,
    timeout: Duration,
) -> Result<Value, CodexRpcError> {
    run_child_with_timeout(
        timeout,
        move |managed| {
            let mut child = Command::new(&binary_path)
                .args(["-s", "read-only", "-a", "never", "app-server"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| CodexRpcError::Io(e.to_string()))?;

            let stdin = child
                .stdin
                .take()
                .ok_or_else(|| CodexRpcError::Io("codex app-server did not expose stdin".into()))?;
            let stdout = child.stdout.take().ok_or_else(|| {
                CodexRpcError::Io("codex app-server did not expose stdout".into())
            })?;

            managed.register(child);

            let mut reader = BufReader::new(stdout);
            run_codex_rpc_over_io(&mut reader, stdin, &method, &params)
        },
        |join_err| CodexRpcError::Io(join_err.to_string()),
        || CodexRpcError::Timeout,
    )
    .await
}

/// Pure stdio JSON-RPC 2.0 transport seam for `codex app-server`.
///
/// Performs `initialize` (id=1) -> `initialized` notification -> `method` (id=2),
/// ignoring non-JSON banner lines and interleaved server notifications.
pub(crate) fn run_codex_rpc_over_io<R: BufRead, W: Write>(
    reader: &mut R,
    mut writer: W,
    method: &str,
    params: &Value,
) -> Result<Value, CodexRpcError> {
    let init_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "clientInfo": {
                "name": "mint-agent",
                "title": "Mint Agent",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "capabilities": {
                "experimentalApi": true,
            }
        }
    });
    write_json_line(&mut writer, &init_req)?;
    let _init_res = read_response_for_id(reader, 1)?;

    let initialized_note = json!({
        "jsonrpc": "2.0",
        "method": "initialized",
    });
    write_json_line(&mut writer, &initialized_note)?;

    let call_req = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": method,
        "params": params,
    });
    write_json_line(&mut writer, &call_req)?;
    read_response_for_id(reader, 2)
}

fn write_json_line<W: Write>(writer: &mut W, payload: &Value) -> Result<(), CodexRpcError> {
    let mut line =
        serde_json::to_string(payload).map_err(|e| CodexRpcError::Protocol(e.to_string()))?;
    line.push('\n');
    writer
        .write_all(line.as_bytes())
        .map_err(|e| CodexRpcError::Io(e.to_string()))?;
    writer.flush().map_err(|e| CodexRpcError::Io(e.to_string()))
}

fn read_response_for_id<R: BufRead>(
    reader: &mut R,
    expected_id: i64,
) -> Result<Value, CodexRpcError> {
    let mut buf = String::new();
    loop {
        buf.clear();
        let n = reader
            .read_line(&mut buf)
            .map_err(|e| CodexRpcError::Io(e.to_string()))?;
        if n == 0 {
            return Err(CodexRpcError::Protocol(format!(
                "unexpected EOF waiting for JSON-RPC response id={expected_id}"
            )));
        }
        let trimmed = buf.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            // Skip any non-JSON startup banner / log lines on stdout.
            continue;
        };
        let matches_id = val
            .get("id")
            .and_then(|id| {
                id.as_i64()
                    .or_else(|| id.as_str().and_then(|s| s.parse::<i64>().ok()))
            })
            .is_some_and(|id| id == expected_id);
        if !matches_id {
            // Ignore interleaved notifications (e.g. `account/updated`) or unrelated frames.
            continue;
        }

        if let Some(err) = val.get("error").filter(|e| !e.is_null()) {
            let code = err.get("code").and_then(Value::as_i64).unwrap_or(-1);
            let message = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown JSON-RPC error")
                .to_string();
            if is_unauthenticated_message(&message, code) {
                return Err(CodexRpcError::Unauthenticated(message));
            }
            return Err(CodexRpcError::RpcError { code, message });
        }

        if let Some(result) = val.get("result") {
            return Ok(result.clone());
        }

        return Err(CodexRpcError::Protocol(format!(
            "JSON-RPC response id={expected_id} missing both `result` and `error`"
        )));
    }
}

fn is_unauthenticated_message(message: &str, code: i64) -> bool {
    if code == 401 {
        return true;
    }
    let lower = message.to_ascii_lowercase();
    lower.contains("unauthenticated")
        || lower.contains("not logged in")
        || lower.contains("not signed in")
        || lower.contains("login required")
        || lower.contains("authentication required")
        || lower.contains("unauthorized")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn rpc_handshake_skips_banners_and_notifications_and_returns_result() {
        let server_stdout = concat!(
            "Codex app-server starting...\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"account/updated\",\"params\":{\"authMode\":\"chatgpt\"}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"userAgent\":\"codex-cli\"}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"rateLimits/updated\",\"params\":{}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"models\":[{\"slug\":\"gpt-6-luna\"}]}}\n"
        );
        let mut reader = Cursor::new(server_stdout.as_bytes());
        let mut written = Vec::new();

        let result = run_codex_rpc_over_io(
            &mut reader,
            &mut written,
            "model/list",
            &json!({ "includeHidden": false }),
        )
        .expect("rpc call should succeed");

        assert_eq!(result["models"][0]["slug"], "gpt-6-luna");

        let sent_lines: Vec<Value> = String::from_utf8(written)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(sent_lines.len(), 3);
        assert_eq!(sent_lines[0]["method"], "initialize");
        assert_eq!(sent_lines[0]["id"], 1);
        assert_eq!(sent_lines[0]["params"]["clientInfo"]["name"], "mint-agent");
        assert_eq!(sent_lines[1]["method"], "initialized");
        assert!(sent_lines[1].get("id").is_none());
        assert_eq!(sent_lines[2]["method"], "model/list");
        assert_eq!(sent_lines[2]["id"], 2);
        assert_eq!(sent_lines[2]["params"]["includeHidden"], false);
    }

    #[test]
    fn rpc_maps_unauthenticated_and_generic_errors() {
        let unauth_stdout = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"error\":{\"code\":-32001,\"message\":\"Not logged in: run codex login\"}}\n"
        );
        let mut reader = Cursor::new(unauth_stdout.as_bytes());
        let mut written = Vec::new();
        let err = run_codex_rpc_over_io(
            &mut reader,
            &mut written,
            "account/rateLimits/read",
            &json!({}),
        )
        .expect_err("should map unauthenticated error");
        assert!(matches!(err, CodexRpcError::Unauthenticated(_)));

        let rpc_err_stdout = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"error\":{\"code\":-32601,\"message\":\"Method not found\"}}\n"
        );
        let mut reader = Cursor::new(rpc_err_stdout.as_bytes());
        let mut written = Vec::new();
        let err = run_codex_rpc_over_io(
            &mut reader,
            &mut written,
            "account/rateLimits/read",
            &json!({}),
        )
        .expect_err("should map generic rpc error");
        assert_eq!(
            err,
            CodexRpcError::RpcError {
                code: -32601,
                message: "Method not found".into()
            }
        );
    }

    #[test]
    fn rpc_returns_protocol_error_on_premature_eof() {
        let eof_stdout = "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n";
        let mut reader = Cursor::new(eof_stdout.as_bytes());
        let mut written = Vec::new();
        let err = run_codex_rpc_over_io(&mut reader, &mut written, "model/list", &json!({}))
            .expect_err("should fail on premature EOF");
        assert!(matches!(err, CodexRpcError::Protocol(_)));
    }
}
