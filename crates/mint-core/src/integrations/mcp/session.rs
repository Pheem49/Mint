use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};

use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::{MintConfig, load_config};

use super::calls::{PROGRESS_SUBSCRIBERS, call_mcp_tool_async};
use super::config_store::configured_mcp_servers;
use super::config_store::mcp_tool_allowed;
use super::{
    MAX_BUFFERED_NOTIFICATIONS, MCP_ASYNC_RUNTIME, MCP_OAUTH_TIMEOUT, MCP_TIMEOUT, McpError,
    McpServer, block_on_mcp,
};
use super::{calls, catalog};

/// Live MCP server sessions, keyed by server name. Held as `Arc<Mutex<_>>` per
/// session (rather than one lock guarding the whole map for a call's full
/// duration) so calls to *different* servers don't serialize behind each
/// other — only calls to the *same* server do, which matches the natural
/// constraint of one stdio pipe pair per child process.
pub(super) static SESSIONS: LazyLock<Mutex<HashMap<String, Arc<Mutex<McpSession>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
// Startup can involve a slow initialize/OAuth exchange. Serialize only callers
// starting the same server, never unrelated sessions.
pub(super) static SESSION_STARTS: LazyLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn call_mcp_tool(
    config: &MintConfig,
    server_name: &str,
    tool_name: &str,
    arguments: Value,
) -> Result<Value, McpError> {
    if !mcp_tool_allowed(config, server_name, tool_name) {
        return Err(McpError::NotAllowed {
            server: server_name.into(),
            tool: tool_name.into(),
        });
    }
    let config = config.clone();
    let server_name = server_name.to_owned();
    let tool_name = tool_name.to_owned();
    block_on_mcp(async move {
        call_mcp_tool_async(&config, &server_name, &tool_name, arguments, "", |_| {}).await
    })
}

/// Lists the resources a configured MCP server exposes (`resources/list`).
pub fn list_server_resources(config: &MintConfig, server_name: &str) -> Result<Value, McpError> {
    with_session(config, server_name, |session| {
        session.request("resources/list", json!({}))
    })
}

/// Reads one resource from a configured MCP server (`resources/read`).
pub fn read_server_resource(
    config: &MintConfig,
    server_name: &str,
    uri: &str,
) -> Result<Value, McpError> {
    with_session(config, server_name, |session| {
        session.request("resources/read", json!({ "uri": uri }))
    })
}

/// Lists the prompts a configured MCP server exposes (`prompts/list`).
pub fn list_server_prompts(config: &MintConfig, server_name: &str) -> Result<Value, McpError> {
    with_session(config, server_name, |session| {
        session.request("prompts/list", json!({}))
    })
}

/// Fetches one prompt from a configured MCP server (`prompts/get`).
pub fn get_server_prompt(
    config: &MintConfig,
    server_name: &str,
    name: &str,
    arguments: Value,
) -> Result<Value, McpError> {
    with_session(config, server_name, |session| {
        session.request(
            "prompts/get",
            json!({ "name": name, "arguments": arguments }),
        )
    })
}

/// Drains (and clears) server-initiated notifications received on the given
/// server's session since the last call — e.g. `notifications/tools/list_changed`.
/// Returns an empty `Vec` if there's no live session for `server_name`.
pub fn drain_mcp_notifications(server_name: &str) -> Vec<Value> {
    // Never keep the registry locked while waiting for a session: raw
    // requests can hold that session while a checked writer needs the registry.
    let session = SESSIONS.lock().unwrap().get(server_name).cloned();
    match session {
        Some(session) => session
            .lock()
            .unwrap()
            .notifications
            .lock()
            .unwrap()
            .drain(..)
            .collect(),
        None => Vec::new(),
    }
}

/// Re-runs a configured server's OAuth flow in the foreground, for servers
/// (like `@pouyanafisi/gmail-mcp`) that expose a conventional `<command>
/// <args...> auth` invocation separate from normal stdio-MCP mode — the fix
/// for a stale/expired token that the persistent JSON-RPC session has no way
/// to trigger on its own. Output streams live to stdout/stderr as the child
/// runs (so the user sees the OAuth URL and any success/failure message);
/// any OAuth-looking URL is also auto-opened in the browser, same as the
/// persistent session's own detection.
///
/// Drops any existing persistent session first, since the stale one would
/// otherwise keep holding whatever process/tokens were there before.
pub fn reauth_mcp_server(server_name: &str) -> Result<bool, McpError> {
    let config = load_config()?;
    let servers = configured_mcp_servers(&config)?;
    let server = servers
        .get(server_name)
        .ok_or_else(|| McpError::MissingServer(server_name.to_string()))?;

    close_mcp_session(server_name);

    if server.is_remote() {
        return Ok(true);
    }

    let mut args = server.args.clone();
    args.push("auth".to_string());

    let mut child = Command::new(&server.command)
        .args(&args)
        .envs(&server.env)
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|source| McpError::Start {
            command: server.command.clone(),
            source,
        })?;

    let stdout_handle = child
        .stdout
        .take()
        .map(|out| std::thread::spawn(move || stream_and_watch_for_oauth_url(out)));
    let stderr_handle = child
        .stderr
        .take()
        .map(|err| std::thread::spawn(move || stream_and_watch_for_oauth_url(err)));

    let status = child.wait().map_err(|source| McpError::Start {
        command: server.command.clone(),
        source,
    })?;
    if let Some(handle) = stdout_handle {
        let _ = handle.join();
    }
    if let Some(handle) = stderr_handle {
        let _ = handle.join();
    }

    Ok(status.success())
}

/// Echoes every line from a reauth child process's stdout/stderr to this
/// process's own stdout (so the user sees the tool's own OAuth prompts and
/// completion message), opening the browser the same way the persistent
/// session's reader threads do when an OAuth-looking URL appears.
fn stream_and_watch_for_oauth_url(pipe: impl std::io::Read) {
    for line in BufReader::new(pipe).lines().map_while(Result::ok) {
        println!("{line}");
        if let Some(url) = find_url(&line) {
            println!(
                "\n\x1b[1;33m[MCP Authorization Needed]\x1b[0m Opening browser to authenticate: {}\n",
                url
            );
            let _ = open_url_in_browser(&url);
        }
    }
}

/// Closes and removes one server's persistent session, if one is running.
pub fn close_mcp_session(server_name: &str) {
    // Release the registry before taking a session lock. Dispatch checks the
    // registry while holding stdin; legacy resource reads can hold both locks.
    let session = SESSIONS.lock().unwrap().remove(server_name);
    if let Some(session) = session {
        session.lock().unwrap().close();
    }
}

/// Closes and removes every server's persistent session.
pub fn close_all_mcp_sessions() {
    let sessions = SESSIONS
        .lock()
        .unwrap()
        .drain()
        .map(|(_, s)| s)
        .collect::<Vec<_>>();
    for session in sessions {
        session.lock().unwrap().close();
    }
}

/// Whether `server_name/tool_name` is covered by `allowedMcpTools` (an exact
/// tool entry, `"*"` for the server, or a `"*"` server key). The orchestration
/// layer uses this to skip the approval prompt for an already-trusted server.

pub fn call_configured_mcp_tool(
    server_name: &str,
    tool_name: &str,
    arguments: Value,
) -> Result<Value, McpError> {
    call_mcp_tool(&load_config()?, server_name, tool_name, arguments)
}

/// Serialize `servers` back into `config.extra["mcpServers"]` (no save).

pub(super) fn find_url(line: &str) -> Option<String> {
    if serde_json::from_str::<Value>(line)
        .ok()
        .is_some_and(|value| value.get("result").is_some() && value.get("id").is_some())
    {
        return None;
    }
    let start_idx = line.find("http://").or_else(|| line.find("https://"))?;
    let rest = &line[start_idx..];
    let end_idx = rest
        .find(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == '<' || c == '>')
        .unwrap_or(rest.len());
    let url = rest[..end_idx].to_string();

    let lower = url.to_lowercase();
    if lower.contains("registry.npmjs.org")
        || lower.contains("npmjs.com")
        || lower.contains("github.com/modelcontextprotocol")
    {
        return None;
    }

    if lower.contains("oauth")
        || lower.contains("auth")
        || lower.contains("login")
        || lower.contains("google.com")
        || lower.contains("authorize")
    {
        Some(url)
    } else {
        None
    }
}

fn open_url_in_browser(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        if Command::new("xdg-open").arg(url).spawn().is_ok() {
            return Ok(());
        }
        if Command::new("wslview").arg(url).spawn().is_ok() {
            return Ok(());
        }
        if Command::new("gio").args(["open", url]).spawn().is_ok() {
            return Ok(());
        }
        if Command::new("sensible-browser").arg(url).spawn().is_ok() {
            return Ok(());
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no browser launcher found (xdg-open, wslview, gio, sensible-browser)",
        ))
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(url).spawn().map(|_| ())
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()
            .map(|_| ())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = url;
        Ok(())
    }
}

pub fn list_server_tools(config: &MintConfig, server_name: &str) -> Result<Value, McpError> {
    let config = config.clone();
    let server = server_name.to_owned();
    block_on_mcp(async move {
        calls::McpScope::new("")
            .run(catalog::list_tools(&config, &server, ""), MCP_TIMEOUT)
            .await
    })
}

/// Just the tool *names* a server exposes — for a UI "discover tools" picker
/// that feeds the `allowedMcpTools` allowlist. Loads config itself so hosts can
/// call it with only a name.
pub fn mcp_server_tool_names(server_name: &str) -> Result<Vec<String>, McpError> {
    let config = load_config()?;
    let result = list_server_tools(&config, server_name)?;
    Ok(result
        .get("tools")
        .and_then(Value::as_array)
        .map(|tools| {
            tools
                .iter()
                .filter_map(|t| t.get("name").and_then(Value::as_str).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default())
}

/// A persistent MCP stdio connection: the child process stays alive across
/// calls instead of being spawned and killed for every single request, and a
/// single background reader thread (spawned once, not once per call) routes
/// each incoming line to whichever in-flight request it answers.
pub(super) struct McpStdioSession {
    pub(super) process: Child,
    pub(super) stdin: Arc<Mutex<ChildStdin>>,
    pub(super) connected: Arc<AtomicBool>,
    pub(super) catalog_generation: Arc<AtomicU64>,
    pub(super) next_id: AtomicU64,
    pub(super) pending: Arc<Mutex<HashMap<u64, mpsc::Sender<Value>>>>,
    /// Server-initiated messages (a `method` but no `id`), e.g.
    /// `notifications/tools/list_changed` — captured rather than dropped, even
    /// though nothing consumes them yet (see `drain_mcp_notifications`). Bounded
    /// to the last `MAX_BUFFERED_NOTIFICATIONS`.
    pub(super) notifications: Arc<Mutex<VecDeque<Value>>>,
    /// Set by *this session's* reader threads when they see an OAuth URL, so the
    /// next `request()` waits `MCP_OAUTH_TIMEOUT` instead of `MCP_TIMEOUT`.
    /// Per-session (not a process global) so one server's auth flow can't skew
    /// another server's request timeouts.
    pub(super) oauth_pending: Arc<AtomicBool>,
}

pub(super) struct McpRemoteSession {
    #[allow(dead_code)]
    pub(super) url: String,
    pub(super) post_endpoint: Arc<Mutex<String>>,
    pub(super) headers: BTreeMap<String, String>,
    pub(super) client: reqwest::Client,
    pub(super) next_id: AtomicU64,
    pub(super) pending: Arc<Mutex<HashMap<u64, mpsc::Sender<Value>>>>,
    pub(super) notifications: Arc<Mutex<VecDeque<Value>>>,
    pub(super) is_active: Arc<AtomicBool>,
    pub(super) catalog_generation: Arc<AtomicU64>,
    pub(super) server_info: Option<Value>,
    pub(super) abort_handle: Option<tokio::task::AbortHandle>,
}

pub(super) fn resolve_endpoint(base_url: &str, endpoint: &str) -> String {
    let endpoint = endpoint.trim();
    if endpoint.starts_with("http://") || endpoint.starts_with("https://") {
        return endpoint.to_string();
    }
    if let Ok(base) = reqwest::Url::parse(base_url) {
        if let Ok(joined) = base.join(endpoint) {
            return joined.to_string();
        }
    }
    if endpoint.starts_with('/') {
        if let Ok(base) = reqwest::Url::parse(base_url) {
            let origin = format!("{}://{}", base.scheme(), base.host_str().unwrap_or(""));
            let port = base.port().map(|p| format!(":{p}")).unwrap_or_default();
            return format!("{origin}{port}{endpoint}");
        }
    }
    format!(
        "{}/{}",
        base_url.trim_end_matches('/'),
        endpoint.trim_start_matches('/')
    )
}

impl McpRemoteSession {
    pub(super) fn start(server: &McpServer) -> Result<Self, McpError> {
        let url = server
            .remote_url()
            .ok_or_else(|| McpError::Remote("missing remote URL".into()))?
            .to_string();

        let mut client_builder = reqwest::Client::builder().connect_timeout(MCP_TIMEOUT);
        let mut header_map = reqwest::header::HeaderMap::new();
        let headers = server.headers.clone().unwrap_or_default();
        for (k, v) in &headers {
            if let (Ok(name), Ok(val)) = (
                reqwest::header::HeaderName::from_bytes(k.as_bytes()),
                reqwest::header::HeaderValue::from_str(v),
            ) {
                header_map.insert(name, val);
            }
        }
        client_builder = client_builder.default_headers(header_map);
        let client = client_builder
            .build()
            .map_err(|e| McpError::Remote(format!("failed to build HTTP client: {e}")))?;

        let post_endpoint = Arc::new(Mutex::new(url.clone()));
        let pending: Arc<Mutex<HashMap<u64, mpsc::Sender<Value>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let notifications: Arc<Mutex<VecDeque<Value>>> = Arc::new(Mutex::new(VecDeque::new()));
        let is_active = Arc::new(AtomicBool::new(true));
        let catalog_generation = Arc::new(AtomicU64::new(0));

        let sse_url = url.clone();
        let sse_client = client.clone();
        let sse_post_endpoint = Arc::clone(&post_endpoint);
        let sse_pending = Arc::clone(&pending);
        let sse_notifications = Arc::clone(&notifications);
        let sse_is_active = Arc::clone(&is_active);

        let (notify_endpoint_tx, notify_endpoint_rx) = mpsc::channel::<()>();
        let notify_endpoint_tx = Arc::new(Mutex::new(Some(notify_endpoint_tx)));

        let connect_res = block_on_mcp(async move {
            tokio::time::timeout(
                MCP_TIMEOUT,
                sse_client
                    .get(&sse_url)
                    .header(reqwest::header::ACCEPT, "text/event-stream")
                    .send(),
            )
            .await
            .ok()
            .and_then(Result::ok)
        });

        let mut abort_handle = None;

        if let Some(resp) = connect_res {
            if resp.status().is_success() {
                let base_url = url.clone();
                let post_ep = Arc::clone(&sse_post_endpoint);
                let reader_pending = Arc::clone(&sse_pending);
                let reader_notifications = Arc::clone(&sse_notifications);
                let stream_active = Arc::clone(&sse_is_active);
                let reader_generation = Arc::clone(&catalog_generation);
                let ep_tx = Arc::clone(&notify_endpoint_tx);

                let handle = MCP_ASYNC_RUNTIME.spawn(async move {
                    let mut stream = resp.bytes_stream();
                    let mut buffer = Vec::new();
                    let mut current_event: Option<String> = None;
                    let mut current_data: Vec<String> = Vec::new();

                    while let Some(chunk_res) = stream.next().await {
                        let bytes = match chunk_res {
                            Ok(b) => b,
                            Err(_) => break,
                        };
                        buffer.extend_from_slice(&bytes);

                        while let Some(pos) = buffer.iter().position(|&b| b == b'\n') {
                            let line = String::from_utf8_lossy(&buffer[..pos])
                                .trim_end_matches('\r')
                                .to_string();
                            buffer.drain(..=pos);

                            if line.is_empty() {
                                if !current_data.is_empty() {
                                    let data = current_data.join("\n");
                                    if current_event.as_deref() == Some("endpoint") {
                                        let resolved = resolve_endpoint(&base_url, &data);
                                        *post_ep.lock().unwrap() = resolved;
                                        if let Some(tx) = ep_tx.lock().unwrap().take() {
                                            let _ = tx.send(());
                                        }
                                    } else if let Ok(value) = serde_json::from_str::<Value>(&data) {
                                        match classify_mcp_line(&value) {
                                            McpLine::Response(id, response) => {
                                                if let Some(sender) =
                                                    reader_pending.lock().unwrap().remove(&id)
                                                {
                                                    let _ = sender.send(response);
                                                }
                                            }
                                            McpLine::Notification(notification) => {
                                                dispatch_notification(
                                                    &reader_generation,
                                                    &reader_notifications,
                                                    notification,
                                                );
                                            }
                                            McpLine::Other => {}
                                        }
                                    }
                                }
                                current_event = None;
                                current_data.clear();
                            } else if let Some(rest) = line.strip_prefix("event:") {
                                current_event = Some(rest.trim().to_string());
                            } else if let Some(rest) = line.strip_prefix("data:") {
                                current_data.push(rest.trim_start().to_string());
                            }
                        }
                    }
                    stream_active.store(false, Ordering::Relaxed);
                });
                abort_handle = Some(handle.abort_handle());

                let _ = notify_endpoint_rx.recv_timeout(Duration::from_millis(1500));
            }
        }

        let mut session = McpRemoteSession {
            url,
            post_endpoint,
            headers,
            client,
            next_id: AtomicU64::new(2),
            pending,
            notifications,
            is_active,
            catalog_generation,
            server_info: None,
            abort_handle,
        };

        let init_response = session.request(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "mint", "version": env!("CARGO_PKG_VERSION") }
            }),
        )?;

        session.server_info = init_response.get("serverInfo").cloned();

        let _ = session.notify("notifications/initialized", None);

        Ok(session)
    }

    pub(super) fn is_alive(&mut self) -> bool {
        self.is_active.load(Ordering::Relaxed)
    }

    pub(super) fn close(&mut self) {
        self.is_active.store(false, Ordering::Relaxed);
        if let Some(handle) = self.abort_handle.take() {
            handle.abort();
        }
    }

    pub(super) fn notify(&mut self, method: &str, params: Option<Value>) -> Result<(), McpError> {
        let post_url = self.post_endpoint.lock().unwrap().clone();
        let mut payload = json!({
            "jsonrpc": "2.0",
            "method": method,
        });
        if let Some(p) = params {
            payload["params"] = p;
        }
        let client = self.client.clone();
        let headers = self.headers.clone();

        let _ = block_on_mcp(async move {
            let mut req = client.post(&post_url).timeout(MCP_TIMEOUT).json(&payload);
            for (k, v) in &headers {
                req = req.header(k, v);
            }
            let _ = req.send().await;
        });
        Ok(())
    }

    pub(super) fn request(&mut self, method: &str, params: Value) -> Result<Value, McpError> {
        if !self.is_active.load(Ordering::Relaxed) {
            return Err(McpError::Remote(
                "Remote MCP session is disconnected".into(),
            ));
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = mpsc::channel();
        self.pending.lock().unwrap().insert(id, sender);

        let post_url = self.post_endpoint.lock().unwrap().clone();
        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });

        let client = self.client.clone();
        let headers = self.headers.clone();

        let post_result = block_on_mcp(async move {
            let mut req = client.post(&post_url).timeout(MCP_TIMEOUT).json(&payload);
            for (k, v) in &headers {
                req = req.header(k, v);
            }
            req.send().await
        });

        let response = match post_result {
            Ok(resp) => resp,
            Err(e) => {
                self.pending.lock().unwrap().remove(&id);
                return Err(McpError::Remote(format!("HTTP POST request failed: {e}")));
            }
        };

        if !response.status().is_success() {
            let status = response.status();
            let body = block_on_mcp(async move { response.text().await.unwrap_or_default() });
            self.pending.lock().unwrap().remove(&id);
            return Err(McpError::Remote(format!("HTTP error {status}: {body}")));
        }

        let body_text = block_on_mcp(async move { response.text().await.unwrap_or_default() });
        if !body_text.trim().is_empty() {
            if let Ok(val) = serde_json::from_str::<Value>(&body_text) {
                if val.get("id").and_then(Value::as_u64) == Some(id) {
                    self.pending.lock().unwrap().remove(&id);
                    if let Some(err) = val.get("error") {
                        return Err(McpError::Tool(err.clone()));
                    }
                    return Ok(val.get("result").cloned().unwrap_or(Value::Null));
                }
            }
        }

        let res = receiver.recv_timeout(MCP_TIMEOUT).map_err(|_| {
            self.pending.lock().unwrap().remove(&id);
            McpError::Timeout
        })?;

        if let Some(error) = res.get("error") {
            return Err(McpError::Tool(error.clone()));
        }
        Ok(res.get("result").cloned().unwrap_or(Value::Null))
    }
}

/// How one incoming line from an MCP server's stdout should be routed.
/// A free function (not inlined into the reader loop) specifically so it's
/// unit-testable without a real subprocess.
#[derive(Debug, PartialEq)]
pub(super) enum McpLine {
    /// A response to a specific in-flight request (has a numeric `id`).
    Response(u64, Value),
    /// A server-initiated message with no `id` (has a `method`).
    Notification(Value),
    /// Anything else (malformed, or an id-less/method-less object).
    Other,
}

pub(super) fn classify_mcp_line(value: &Value) -> McpLine {
    if let Some(id) = value.get("id").and_then(Value::as_u64) {
        return McpLine::Response(id, value.clone());
    }
    if value.get("method").and_then(Value::as_str).is_some() {
        return McpLine::Notification(value.clone());
    }
    McpLine::Other
}

/// Appends a server notification, evicting the oldest so the queue never grows
/// past `MAX_BUFFERED_NOTIFICATIONS`. Free function so the eviction is testable
/// without a live subprocess.
pub(super) fn dispatch_notification(
    generation: &AtomicU64,
    queue: &Mutex<VecDeque<Value>>,
    notification: Value,
) {
    if notification["method"] == "notifications/tools/list_changed" {
        generation.fetch_add(1, Ordering::AcqRel);
    }
    buffer_notification(queue, notification);
}

pub(super) fn buffer_notification(queue: &Mutex<VecDeque<Value>>, notification: Value) {
    if notification.get("method").and_then(Value::as_str) == Some("notifications/progress")
        && let Some(token) = notification
            .pointer("/params/progressToken")
            .and_then(Value::as_str)
        && let Some(sender) = PROGRESS_SUBSCRIBERS.lock().unwrap().get(token)
    {
        let _ = sender.try_send(notification.clone());
    }
    let mut queue = queue.lock().unwrap();
    while queue.len() >= MAX_BUFFERED_NOTIFICATIONS {
        queue.pop_front();
    }
    queue.push_back(notification);
}

impl McpStdioSession {
    pub(super) fn start(server: &McpServer) -> Result<Self, McpError> {
        let mut process = Command::new(&server.command)
            .args(&server.args)
            .envs(&server.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|source| McpError::Start {
                command: server.command.clone(),
                source,
            })?;

        let oauth_pending: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));

        if let Some(stderr) = process.stderr.take() {
            let stderr_oauth = Arc::clone(&oauth_pending);
            std::thread::spawn(move || {
                let reader = BufReader::new(stderr);
                for line in reader.lines().map_while(Result::ok) {
                    if let Some(url) = find_url(&line) {
                        println!(
                            "\n\x1b[1;33m[MCP Authorization Needed]\x1b[0m Opening browser to authenticate: {}\n",
                            url
                        );
                        stderr_oauth.store(true, Ordering::Relaxed);
                        let _ = open_url_in_browser(&url);
                    }
                }
            });
        }

        let stdin = process.stdin.take().ok_or(McpError::MissingStdin)?;
        let stdout = process.stdout.take().ok_or(McpError::MissingStdout)?;

        let pending: Arc<Mutex<HashMap<u64, mpsc::Sender<Value>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let notifications: Arc<Mutex<VecDeque<Value>>> = Arc::new(Mutex::new(VecDeque::new()));

        let reader_pending = Arc::clone(&pending);
        let reader_notifications = Arc::clone(&notifications);
        let reader_oauth = Arc::clone(&oauth_pending);
        let connected = Arc::new(AtomicBool::new(true));
        let reader_connected = Arc::clone(&connected);
        let catalog_generation = Arc::new(AtomicU64::new(0));
        let reader_generation = Arc::clone(&catalog_generation);
        std::thread::spawn(move || {
            // Isolates a panic in the read loop (e.g. a poisoned `pending`/
            // `notifications` lock from some other unrelated failure) so it's
            // logged with context instead of just the default panic hook's
            // generic message — otherwise every request still waiting on this
            // session silently sits out its full timeout with no clue why the
            // server stopped answering.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if let Some(url) = find_url(&line) {
                        println!(
                            "\n\x1b[1;33m[MCP Authorization Needed]\x1b[0m Opening browser to authenticate: {}\n",
                            url
                        );
                        reader_oauth.store(true, Ordering::Relaxed);
                        let _ = open_url_in_browser(&url);
                    }
                    let Ok(value) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    match classify_mcp_line(&value) {
                        McpLine::Response(id, response) => {
                            if let Some(sender) = reader_pending.lock().unwrap().remove(&id) {
                                let _ = sender.send(response);
                            }
                        }
                        McpLine::Notification(notification) => {
                            dispatch_notification(
                                &reader_generation,
                                &reader_notifications,
                                notification,
                            );
                        }
                        McpLine::Other => {}
                    }
                }
            }));
            reader_connected.store(false, Ordering::Release);
            if let Err(payload) = result {
                let message = crate::channels::panic_payload_message(&payload);
                crate::log_background_warning(format!(
                    "[mint] MCP stdout reader thread panicked: {message}"
                ));
            }
        });

        let mut session = McpStdioSession {
            process,
            stdin: Arc::new(Mutex::new(stdin)),
            connected,
            catalog_generation,
            next_id: AtomicU64::new(2), // 1 is reserved for `initialize` below.
            pending,
            notifications,
            oauth_pending,
        };

        // Some servers (e.g. `@pouyanafisi/gmail-mcp`) don't tolerate
        // `notifications/initialized` arriving before they've actually sent
        // their `initialize` response, and silently stop answering every
        // request afterward if we don't wait here — so, unlike a regular
        // `request()` call, register id 1 and block on it before sending the
        // `initialized` notification.
        let (sender, receiver) = mpsc::channel();
        session.pending.lock().unwrap().insert(1, sender);
        session.write(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "mint", "version": env!("CARGO_PKG_VERSION") }
            }
        }))?;
        if receiver.recv_timeout(MCP_TIMEOUT).is_err() {
            session.pending.lock().unwrap().remove(&1);
            return Err(McpError::Timeout);
        }
        session.write(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))?;

        Ok(session)
    }

    /// Whether the child process is still running.
    pub(super) fn is_alive(&mut self) -> bool {
        matches!(self.process.try_wait(), Ok(None))
    }

    pub(super) fn write(&mut self, message: &Value) -> Result<(), McpError> {
        let mut stdin = self.stdin.lock().unwrap();
        writeln!(stdin, "{message}").map_err(McpError::Write)?;
        stdin.flush().map_err(McpError::Write)
    }

    pub(super) fn request(&mut self, method: &str, params: Value) -> Result<Value, McpError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = mpsc::channel();
        self.pending.lock().unwrap().insert(id, sender);

        if let Err(error) = self.write(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        })) {
            self.pending.lock().unwrap().remove(&id);
            return Err(error);
        }

        let timeout = if self.oauth_pending.load(Ordering::Relaxed) {
            MCP_OAUTH_TIMEOUT
        } else {
            MCP_TIMEOUT
        };
        let response = receiver.recv_timeout(timeout).map_err(|_| {
            self.pending.lock().unwrap().remove(&id);
            McpError::Timeout
        })?;
        self.oauth_pending.store(false, Ordering::Relaxed);
        if let Some(error) = response.get("error") {
            return Err(McpError::Tool(error.clone()));
        }
        Ok(response.get("result").cloned().unwrap_or(Value::Null))
    }
}

pub(super) enum McpSessionBackend {
    Stdio(McpStdioSession),
    Remote(McpRemoteSession),
}

pub(super) struct McpSession {
    pub(super) backend: McpSessionBackend,
    pub(super) notifications: Arc<Mutex<VecDeque<Value>>>,
    pub(super) config_key: String,
    pub(super) catalog: Arc<tokio::sync::Mutex<Option<catalog::Catalog>>>,
}

/// Pins both discovery and dispatch to one live catalog generation.
#[derive(Clone)]
pub(crate) struct SessionBinding {
    pub(super) server: String,
    pub(super) session: Arc<Mutex<McpSession>>,
    pub(super) generation: u64,
    pub(super) generation_counter: Arc<AtomicU64>,
}
impl SessionBinding {
    pub(crate) fn check(&self) -> Result<(), McpError> {
        self.check_fast()?;
        let mut session = self.session.lock().unwrap();
        if !session.is_alive() {
            return Err(McpError::Preflight(
                "Session disconnected; rediscover tools before dispatch".into(),
            ));
        }
        Ok(())
    }
    pub(super) fn check_fast(&self) -> Result<(), McpError> {
        let registered = SESSIONS.lock().unwrap().get(&self.server).cloned();
        if !registered.is_some_and(|s| Arc::ptr_eq(&s, &self.session)) {
            return Err(McpError::Preflight(
                "Session was replaced; rediscover tools before dispatch".into(),
            ));
        }
        if self.generation_counter.load(Ordering::Acquire) != self.generation {
            return Err(McpError::Preflight(
                "Session or catalog changed; rediscover tools before dispatch".into(),
            ));
        }
        Ok(())
    }
    pub(crate) fn same_session(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.session, &other.session) && self.generation == other.generation
    }
}

impl McpSession {
    pub(super) fn request(&mut self, method: &str, params: Value) -> Result<Value, McpError> {
        match &mut self.backend {
            McpSessionBackend::Stdio(s) => s.request(method, params),
            McpSessionBackend::Remote(s) => s.request(method, params),
        }
    }

    pub(super) fn is_alive(&mut self) -> bool {
        match &mut self.backend {
            McpSessionBackend::Stdio(s) => s.is_alive(),
            McpSessionBackend::Remote(s) => s.is_alive(),
        }
    }

    pub(super) fn close(&mut self) {
        match &mut self.backend {
            McpSessionBackend::Stdio(s) => {
                let _ = s.process.kill();
            }
            McpSessionBackend::Remote(s) => {
                s.close();
            }
        }
    }

    #[cfg(test)]
    pub(super) fn process_id(&mut self) -> Option<u32> {
        match &mut self.backend {
            McpSessionBackend::Stdio(s) => Some(s.process.id()),
            McpSessionBackend::Remote(_) => None,
        }
    }

    #[cfg(test)]
    pub(super) fn kill_process(&mut self) {
        match &mut self.backend {
            McpSessionBackend::Stdio(s) => {
                let _ = s.process.kill();
                let _ = s.process.wait();
            }
            McpSessionBackend::Remote(s) => s.close(),
        }
    }

    #[cfg(test)]
    pub(super) fn oauth_pending(&self) -> Option<Arc<AtomicBool>> {
        match &self.backend {
            McpSessionBackend::Stdio(s) => Some(Arc::clone(&s.oauth_pending)),
            McpSessionBackend::Remote(_) => None,
        }
    }
}

impl Drop for McpSession {
    fn drop(&mut self) {
        self.close();
    }
}

pub fn test_remote_mcp_connection(
    url: &str,
    headers: Option<BTreeMap<String, String>>,
) -> Result<Value, McpError> {
    let url = url.trim();
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(McpError::Remote(
            "URL must start with http:// or https://".to_string(),
        ));
    }

    let server = McpServer {
        command: String::new(),
        args: Vec::new(),
        env: BTreeMap::new(),
        icon: None,
        disabled: false,
        url: Some(url.to_string()),
        headers,
        transport: Some("sse".to_string()),
        timeout_secs: None,
    };

    let mut session = McpRemoteSession::start(&server)?;
    let tools_res = session
        .request("tools/list", json!({}))
        .unwrap_or(json!({ "tools": [] }));
    let tools = tools_res
        .get("tools")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let tools_count = tools.len();

    let server_info = session.server_info.clone().unwrap_or(json!({
        "name": "Remote MCP Server",
        "version": "1.0"
    }));

    Ok(json!({
        "ok": true,
        "server_info": server_info,
        "tools_count": tools_count,
        "tools": tools
    }))
}

/// Gets the live session for `server_name`, transparently (re)spawning one if
/// there isn't one yet or the previous process has exited. This lazy
/// respawn-on-next-use *is* the reconnect mechanism — there's no
/// exponential-backoff retry loop within a single call; if the respawn itself
/// fails, that error just propagates like any other `McpError::Start`.
pub(super) fn get_or_start_session(
    config: &MintConfig,
    server_name: &str,
) -> Result<Arc<Mutex<McpSession>>, McpError> {
    let servers = configured_mcp_servers(config)?;
    let server = servers
        .get(server_name)
        .ok_or_else(|| McpError::MissingServer(server_name.into()))?;

    let config_key = serde_json::to_string(&json!([
        server.command,
        server.args,
        server.env,
        server.url,
        server.headers,
        server.transport
    ]))
    .unwrap();
    let start_lock = SESSION_STARTS
        .lock()
        .unwrap()
        .entry(server_name.into())
        .or_default()
        .clone();
    let _starting = start_lock.lock().unwrap();

    if server.disabled {
        // Turned off in Settings after a session was already running — kill it
        // so a stale process doesn't linger past the toggle.
        let session = SESSIONS.lock().unwrap().remove(server_name);
        if let Some(session) = session {
            session.lock().unwrap().close();
        }
        return Err(McpError::Disabled(server_name.into()));
    }

    let existing = SESSIONS.lock().unwrap().get(server_name).cloned();
    if let Some(session) = existing {
        let mut current = session.lock().unwrap();
        if current.config_key == config_key && current.is_alive() {
            drop(current);
            return Ok(session);
        }
        current.close();
    }

    let session = if server.is_remote() {
        let remote = McpRemoteSession::start(server)?;
        let notifications = Arc::clone(&remote.notifications);
        Arc::new(Mutex::new(McpSession {
            backend: McpSessionBackend::Remote(remote),
            notifications,
            config_key,
            catalog: Arc::new(tokio::sync::Mutex::new(None)),
        }))
    } else {
        let stdio = McpStdioSession::start(server)?;
        let notifications = Arc::clone(&stdio.notifications);
        Arc::new(Mutex::new(McpSession {
            backend: McpSessionBackend::Stdio(stdio),
            notifications,
            config_key,
            catalog: Arc::new(tokio::sync::Mutex::new(None)),
        }))
    };
    SESSIONS
        .lock()
        .unwrap()
        .insert(server_name.to_string(), Arc::clone(&session));
    Ok(session)
}

/// Runs `f` against `server_name`'s persistent session, only holding the
/// per-session lock (not the whole `SESSIONS` map) for the request's
/// duration, so concurrent calls to *other* servers aren't blocked by it.
pub(super) fn with_session<T>(
    config: &MintConfig,
    server_name: &str,
    f: impl FnOnce(&mut McpSession) -> Result<T, McpError>,
) -> Result<T, McpError> {
    let session = get_or_start_session(config, server_name)?;
    let mut guard = session.lock().unwrap();
    f(&mut guard)
}
