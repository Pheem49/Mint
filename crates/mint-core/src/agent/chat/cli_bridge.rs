//! Unified CLI subprocess adapter for provider CLIs (`codex`, `gemini`, `claude`, `opencode`).
//!
//! Lets Mint Agent route chat completions through locally authenticated provider CLIs
//! without requiring separate metered API keys, streaming stdout JSON/NDJSON events
//! back through Mint's standard [`ChatStreamEvent`] + [`ProviderReply`] seam.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64_STANDARD};
use serde_json::{Map, Value, json};

use super::cli_subagents::{ExternalSubagentWatcher, SubagentSpawnEvent, SyncSubagentDone};
use super::{ProviderReply, message_text, split_data_uri};
use crate::memory::CliBridgeSessionKey as CliSessionKey;
use crate::{ChatError, ChatRequest, ChatRole, ChatStreamEvent, ContentBlock, MemoryStore, MintConfig};

static TEMP_IMAGE_SEQ: AtomicU64 = AtomicU64::new(1);

/// Tracks the most recent external CLI session ID per [`CliSessionKey`] in RAM
/// as a read/write-through cache backed by `MemoryStore` (`cli_bridge_sessions`
/// SQLite table) so follow-up steps, follow-up turns, and server/TUI restarts
/// can resume the CLI's native session (`agy --resume`, `opencode --session`,
/// `claude --resume`, `codex exec resume`) and preserve its KV cache.
static CLI_BRIDGE_SESSIONS: LazyLock<Mutex<HashMap<CliSessionKey, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn default_session_store() -> Option<MemoryStore> {
    if cfg!(test) {
        return None;
    }
    match MemoryStore::open_default() {
        Ok(store) => Some(store),
        Err(error) => {
            crate::log_background_warning(format!(
                "Could not open MemoryStore for CLI bridge sessions: {error}"
            ));
            None
        }
    }
}

fn resolve_resumable_cli_binary(provider: &str) -> Option<&'static str> {
    match provider {
        "opencode" => Some("opencode"),
        "anthropic" => Some("claude"),
        "openai" => Some("codex"),
        "gemini" => {
            let resolved = crate::provider_auth::resolve_installed_cli_binary("gemini")
                .map(|(bin, _)| bin)
                .unwrap_or("agy");
            (resolved == "agy").then_some("agy")
        }
        _ => None,
    }
}

fn cli_session_cache_key(
    provider: &str,
    config: &MintConfig,
    request: &ChatRequest,
) -> Option<CliSessionKey> {
    let cid = request.chat_id.as_deref()?.trim();
    if cid.is_empty() {
        return None;
    }
    let binary = resolve_resumable_cli_binary(provider)?;
    let model = match provider {
        // `agy --resume <id> --model <new_model>` natively supports switching
        // model and thinking effort within the same conversation while
        // preserving KV cache, so keep `model` wildcarded for `agy`.
        "gemini" if binary == "agy" => String::new(),
        "openai" => config.openai_model.trim().to_string(),
        "anthropic" => config.anthropic_model.trim().to_string(),
        "opencode" => config.opencode_model.trim().to_string(),
        _ => String::new(),
    };
    Some(CliSessionKey {
        provider: provider.to_string(),
        binary: binary.to_string(),
        model,
        workspace: request
            .workspace_path
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_string(),
        read_only: request.plan_mode,
        chat_id: cid.to_string(),
    })
}

fn remember_cli_session_id_with_store(
    key: &CliSessionKey,
    session_id: &str,
    store: Option<&MemoryStore>,
) {
    let sid = session_id.trim();
    if sid.is_empty() {
        return;
    }
    if let Ok(mut guard) = CLI_BRIDGE_SESSIONS.lock() {
        guard.insert(key.clone(), sid.to_string());
    }
    if let Some(store) = store
        && let Err(error) = store.upsert_cli_bridge_session(key, sid)
    {
        crate::log_background_warning(format!(
            "Could not persist CLI bridge session for chat '{}': {error}",
            key.chat_id
        ));
    }
}

fn remember_cli_session_id(key: &CliSessionKey, session_id: &str) {
    let store = default_session_store();
    remember_cli_session_id_with_store(key, session_id, store.as_ref());
}

fn lookup_cli_session_id_with_store(
    key: &CliSessionKey,
    store: Option<&MemoryStore>,
) -> Option<String> {
    if let Some(hit) = CLI_BRIDGE_SESSIONS
        .lock()
        .ok()
        .and_then(|guard| guard.get(key).cloned())
    {
        return Some(hit);
    }
    let store = store?;
    match store.get_cli_bridge_session(key) {
        Ok(Some(sid)) => {
            if let Ok(mut guard) = CLI_BRIDGE_SESSIONS.lock() {
                guard.insert(key.clone(), sid.clone());
            }
            Some(sid)
        }
        Ok(None) => None,
        Err(error) => {
            crate::log_background_warning(format!(
                "Could not read persisted CLI bridge session for chat '{}': {error}",
                key.chat_id
            ));
            None
        }
    }
}

fn lookup_cli_session_id(key: &CliSessionKey) -> Option<String> {
    let store = default_session_store();
    lookup_cli_session_id_with_store(key, store.as_ref())
}

fn clear_cli_session_key_with_store(key: &CliSessionKey, store: Option<&MemoryStore>) {
    if let Ok(mut guard) = CLI_BRIDGE_SESSIONS.lock() {
        guard.remove(key);
    }
    if let Some(store) = store
        && let Err(error) = store.delete_cli_bridge_session(key)
    {
        crate::log_background_warning(format!(
            "Could not delete persisted CLI bridge session for chat '{}': {error}",
            key.chat_id
        ));
    }
}

fn clear_cli_session_key(key: &CliSessionKey) {
    let store = default_session_store();
    clear_cli_session_key_with_store(key, store.as_ref());
}

fn clear_cli_session_for_chat_with_store(chat_id: &str, store: Option<&MemoryStore>) {
    let trimmed = chat_id.trim();
    if trimmed.is_empty() {
        return;
    }
    let suffix = format!("::{trimmed}");
    if let Ok(mut guard) = CLI_BRIDGE_SESSIONS.lock() {
        guard.retain(|k, _| k.chat_id != trimmed && !k.chat_id.ends_with(&suffix));
    }
    if let Some(store) = store
        && let Err(error) = store.delete_cli_bridge_sessions_for_chat(trimmed)
    {
        crate::log_background_warning(format!(
            "Could not delete persisted CLI bridge sessions for chat '{trimmed}': {error}"
        ));
    }
}

/// Clears all cached and persisted external CLI session IDs associated with
/// `chat_id` (exact or workspace-scoped suffix), used on history truncation,
/// chat clear/deletion, and git step rewind so stale CLI conversations are
/// never resumed.
pub(crate) fn clear_cli_session_for_chat(chat_id: &str) {
    let store = default_session_store();
    clear_cli_session_for_chat_with_store(chat_id, store.as_ref());
}

pub(crate) fn extract_cli_session_id(provider: &str, val: &Value) -> Option<String> {
    let raw = match provider {
        "opencode" => val
            .get("sessionID")
            .or_else(|| val.pointer("/part/sessionID"))
            .and_then(Value::as_str),
        "anthropic" => val.get("session_id").and_then(Value::as_str),
        "openai" => val
            .get("thread_id")
            .or_else(|| val.get("session_id"))
            .and_then(Value::as_str),
        "gemini" => val
            .get("conversation_id")
            .or_else(|| val.pointer("/step_update/conversation_id"))
            .or_else(|| val.pointer("/result/conversation_id"))
            .and_then(Value::as_str),
        _ => None,
    };
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// RAII guard that removes temporary materialized image files once a CLI turn finishes.
pub(crate) struct TempCliImages {
    paths: Vec<PathBuf>,
}

impl TempCliImages {
    fn new() -> Self {
        Self { paths: Vec::new() }
    }

    fn materialize_data_uri(&mut self, data_uri: &str) -> Option<PathBuf> {
        let (mime, b64) = split_data_uri(data_uri, "image/").ok()?;
        let bytes = BASE64_STANDARD.decode(b64.trim()).ok()?;
        let ext = match mime.to_ascii_lowercase().as_str() {
            "image/png" => "png",
            "image/jpeg" | "image/jpg" => "jpg",
            "image/webp" => "webp",
            "image/gif" => "gif",
            "image/bmp" => "bmp",
            _ => "png",
        };
        let seq = TEMP_IMAGE_SEQ.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("mint-cli-img-{}-{seq}.{ext}", std::process::id()));
        std::fs::write(&path, bytes).ok()?;
        self.paths.push(path.clone());
        Some(path)
    }

    fn paths(&self) -> &[PathBuf] {
        &self.paths
    }
}

impl Drop for TempCliImages {
    fn drop(&mut self) {
        for path in &self.paths {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Builds a single self-contained prompt from `ChatRequest` (including system
/// instruction, multi-turn conversation history, and materialized image attachments)
/// for CLI backends.
pub(crate) fn format_cli_prompt(request: &ChatRequest) -> (String, TempCliImages) {
    let mut parts = Vec::new();
    let mut temp_images = TempCliImages::new();
    let mut image_idx = 0usize;

    let sys = request.system_instruction.trim();
    if !sys.is_empty() {
        parts.push(format!("System instructions:\n{sys}"));
    }

    if let Some(messages) = &request.messages {
        if !messages.is_empty() {
            let mut transcript = Vec::new();
            for msg in messages {
                let role_label = match msg.role {
                    ChatRole::System => "System",
                    ChatRole::User => "User",
                    ChatRole::Assistant => "Assistant",
                    ChatRole::Tool => "Tool",
                };
                let mut text = message_text(msg);
                let mut msg_image_notes = Vec::new();
                for block in &msg.content {
                    if let ContentBlock::Image { data_uri } = block {
                        if let Some(path) = temp_images.materialize_data_uri(data_uri) {
                            image_idx += 1;
                            msg_image_notes.push(format!(
                                "[Attached Image #{image_idx}: @{}]",
                                path.display()
                            ));
                        }
                    }
                }
                if !msg_image_notes.is_empty() {
                    if !text.trim().is_empty() {
                        text.push('\n');
                    }
                    text.push_str(&msg_image_notes.join("\n"));
                }
                if !text.trim().is_empty() {
                    transcript.push(format!("[{role_label}]\n{text}"));
                }
            }
            if !transcript.is_empty() {
                parts.push(transcript.join("\n\n"));
            }
        }
    }

    if parts.is_empty() || request.messages.is_none() {
        if !request.message.trim().is_empty() {
            parts.push(request.message.clone());
        }
    }

    // Fallback for single-turn requests that pass `image_data_uri` directly
    // (whitespace-separated data URIs) instead of `ContentBlock::Image`.
    if image_idx == 0 {
        if let Some(raw_uris) = request.image_data_uri.as_deref() {
            let mut notes = Vec::new();
            for uri in raw_uris.split_whitespace() {
                if let Some(path) = temp_images.materialize_data_uri(uri) {
                    image_idx += 1;
                    notes.push(format!(
                        "[Attached Image #{image_idx}: @{}]",
                        path.display()
                    ));
                }
            }
            if !notes.is_empty() {
                parts.push(notes.join("\n"));
            }
        }
    }

    if image_idx > 0 {
        if sys.contains("view_image") {
            parts.push(
                "Note (Mint CLI Bridge): The attached image file(s) listed above (e.g. `@/tmp/mint-cli-img-...`) are temporary files that exist ONLY during this CLI turn and are deleted as soon as you exit. Inspect them NOW using your own native CLI file/image reading tool (e.g. `read_file` / `Read`) BEFORE outputting your Mint JSON response. Do NOT return a Mint `view_image` JSON action for `mint-cli-img-*` paths."
                    .to_string(),
            );
        } else {
            parts.push(
                "Note: The user attached local image file(s) listed above (e.g. `@/path/to/image`). Inspect those image file(s) directly with your file/image reading tool before answering."
                    .to_string(),
            );
        }
    }

    if sys.contains("ask_user") {
        parts.push(
            "Note (Mint CLI Bridge): Native CLI interactive question tools (`question`, `AskUserQuestion`, `ask_question`, `request_user_input`) are disabled in this headless bridge. Whenever you need to ask the user a question or present choices before acting, DO NOT guess and DO NOT mutate files yet — stop immediately and reply ONLY with a Mint `ask_user` JSON action: {\"thought\":\"why you are asking\",\"action\":\"ask_user\",\"input\":{\"query\":\"short question\",\"header\":\"optional tag\",\"multiSelect\":false,\"options\":[{\"label\":\"choice 1\",\"description\":\"optional detail\"}]}} (or pass \"questions\":[...] for multiple sequential questions, up to 5 options each)."
                .to_string(),
        );
    }

    (parts.join("\n\n"), temp_images)
}

/// Parses a single JSON/NDJSON line from a provider CLI into an optional text delta.
pub(crate) fn extract_cli_json_delta(provider: &str, line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
        // Plain text fallback for CLIs that output non-JSON lines.
        return Some(format!("{trimmed}\n"));
    };

    match provider {
        "openai" => {
            // Codex CLI `--json` NDJSON format:
            // {"type":"item.completed","item":{"type":"agent_message","text":"..."}}
            // or {"type":"response.output_text.delta","delta":"..."}
            if let Some(delta) = val.get("delta").and_then(Value::as_str) {
                if !delta.is_empty() {
                    return Some(delta.to_string());
                }
            }
            if val.get("type").and_then(Value::as_str) == Some("item.completed") {
                if let Some(item) = val.get("item") {
                    if item.get("type").and_then(Value::as_str) == Some("agent_message") {
                        if let Some(text) = item.get("text").and_then(Value::as_str) {
                            if !text.is_empty() {
                                return Some(text.to_string());
                            }
                        }
                    }
                }
            }
            None
        }
        "gemini" => {
            // Antigravity CLI (`agy -p ... --output-format stream-json`):
            // {"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"..."}}
            if val.get("event").and_then(Value::as_str) == Some("step_update") {
                if let Some(step) = val.get("step_update") {
                    if step.get("step_type").and_then(Value::as_str) == Some("agent_response") {
                        if let Some(delta) = step.get("text_delta").and_then(Value::as_str) {
                            if !delta.is_empty() {
                                return Some(delta.to_string());
                            }
                        }
                    }
                }
                return None;
            }
            // Ignore agy lifecycle/summary events so final text is not duplicated.
            if val.get("event").is_some() {
                return None;
            }

            // Gemini CLI (`gemini -p ... --output-format stream-json`):
            // {"type":"message","role":"assistant","content":"...","delta":true}
            // or {"response":"..."}
            if val.get("type").and_then(Value::as_str) == Some("message")
                && val.get("role").and_then(Value::as_str) == Some("assistant")
            {
                if let Some(content) = val.get("content").and_then(Value::as_str) {
                    if !content.is_empty() {
                        return Some(content.to_string());
                    }
                }
            }
            if let Some(resp) = val.get("response").and_then(Value::as_str) {
                if !resp.is_empty() {
                    return Some(resp.to_string());
                }
            }
            None
        }
        "anthropic" => {
            // Claude Code CLI `--output-format stream-json`:
            // {"type":"assistant","message":{"content":[{"type":"text","text":"..."}]}}
            // or {"type":"result","result":"..."}
            if val.get("type").and_then(Value::as_str) == Some("assistant") {
                if let Some(blocks) = val
                    .get("message")
                    .and_then(|m| m.get("content"))
                    .and_then(Value::as_array)
                {
                    let text: String = blocks
                        .iter()
                        .filter_map(|b| b.get("text").and_then(Value::as_str))
                        .collect();
                    if !text.is_empty() {
                        return Some(text);
                    }
                }
            }
            None
        }
        "opencode" => {
            // OpenCode CLI `--format json`:
            // {"type":"text","part":{"text":"..."}}
            if val.get("type").and_then(Value::as_str) == Some("text") {
                if let Some(text) = val
                    .get("part")
                    .and_then(|p| p.get("text"))
                    .and_then(Value::as_str)
                {
                    if !text.is_empty() {
                        return Some(text.to_string());
                    }
                }
            }
            None
        }
        _ => None,
    }
}

/// Normalized interactive question intercepted from a headless CLI subprocess's
/// native question tool (`question`, `AskUserQuestion`, `ask_question`,
/// `request_user_input`) so Mint can present its own `ask_user` picker.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CliInterceptedQuestion {
    pub(crate) questions: Vec<Value>,
}

impl CliInterceptedQuestion {
    pub(crate) fn to_mint_ask_user_decision_json(&self) -> String {
        let input = if self.questions.len() == 1 {
            let q = &self.questions[0];
            let mut obj = Map::new();
            if let Some(text) = q.get("question").and_then(Value::as_str) {
                obj.insert("query".to_string(), Value::String(text.to_string()));
            }
            if let Some(header) = q.get("header").and_then(Value::as_str)
                && !header.trim().is_empty()
            {
                obj.insert("header".to_string(), Value::String(header.to_string()));
            }
            if q.get("multiSelect").and_then(Value::as_bool).unwrap_or(false) {
                obj.insert("multiSelect".to_string(), Value::Bool(true));
            }
            if let Some(opts) = q.get("options").and_then(Value::as_array)
                && !opts.is_empty()
            {
                obj.insert("options".to_string(), Value::Array(opts.clone()));
            }
            Value::Object(obj)
        } else {
            json!({ "questions": self.questions })
        };
        json!({
            "thought": "Asking the user for clarification before proceeding.",
            "action": "ask_user",
            "input": input,
        })
        .to_string()
    }
}

const CLI_QUESTION_MAX_OPTIONS: usize = 5;

fn is_cli_question_tool_name(raw_name: &str) -> bool {
    let lower = raw_name.trim().to_ascii_lowercase();
    let base = lower.rsplit(':').next().unwrap_or(&lower);
    let base = base.rsplit('/').next().unwrap_or(base);
    matches!(
        base,
        "question"
            | "askuserquestion"
            | "ask_user_question"
            | "ask_question"
            | "askquestion"
            | "request_user_input"
            | "requestuserinput"
            | "ask_user"
            | "askuser"
    )
}

fn normalize_cli_question_item(item: &Value) -> Option<Value> {
    let obj = item.as_object()?;
    let question_text = ["question", "query", "title", "prompt", "text"]
        .iter()
        .find_map(|k| {
            obj.get(*k)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })?;

    let header = ["header", "tag", "label"]
        .iter()
        .find_map(|k| {
            obj.get(*k)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .map(str::to_string);

    let multi_select = [
        "multiSelect",
        "multi_select",
        "is_multi_select",
        "isMultiSelect",
        "multiple",
    ]
    .iter()
    .find_map(|k| obj.get(*k).and_then(Value::as_bool))
    .unwrap_or(false);

    let options: Vec<Value> = obj
        .get("options")
        .or_else(|| obj.get("choices"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|opt| {
                    if let Some(s) = opt.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        let (clean, rec) = crate::AskUserOption::strip_recommended_tag(s);
                        if rec {
                            return Some(json!({ "label": clean, "recommended": true }));
                        }
                        return Some(json!({ "label": clean }));
                    }
                    let o = opt.as_object()?;
                    let label = ["label", "title", "text", "name", "value"]
                        .iter()
                        .find_map(|k| {
                            o.get(*k)
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                        })?;
                    let description = ["description", "detail", "subtitle"]
                        .iter()
                        .find_map(|k| {
                            o.get(*k)
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                        });
                    let mut out = Map::new();
                    let explicit_rec = o
                        .get("recommended")
                        .or_else(|| o.get("isRecommended"))
                        .or_else(|| o.get("is_recommended"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let (clean_label, inferred_rec) = crate::AskUserOption::strip_recommended_tag(label);
                    out.insert("label".to_string(), Value::String(clean_label));
                    if let Some(desc) = description {
                        out.insert("description".to_string(), Value::String(desc.to_string()));
                    }
                    if explicit_rec || inferred_rec {
                        out.insert("recommended".to_string(), Value::Bool(true));
                    }
                    Some(Value::Object(out))
                })
                .take(CLI_QUESTION_MAX_OPTIONS)
                .collect()
        })
        .unwrap_or_default();

    let mut normalized = Map::new();
    normalized.insert(
        "question".to_string(),
        Value::String(question_text.to_string()),
    );
    if let Some(h) = header {
        normalized.insert("header".to_string(), Value::String(h));
    }
    if multi_select {
        normalized.insert("multiSelect".to_string(), Value::Bool(true));
    }
    if !options.is_empty() {
        normalized.insert("options".to_string(), Value::Array(options));
    }
    Some(Value::Object(normalized))
}

/// Extracts and normalizes a CLI native question tool payload (`question`,
/// `AskUserQuestion`, `ask_question`, `request_user_input`, `ask_user`) into a
/// [`CliInterceptedQuestion`]. Returns `None` for non-question tools or empty payloads.
pub(crate) fn extract_cli_question_request(
    raw_name: &str,
    raw_input: &Value,
) -> Option<CliInterceptedQuestion> {
    if !is_cli_question_tool_name(raw_name) {
        return None;
    }
    // Some CLIs stringify JSON tool arguments (e.g. OpenAI/Codex function calls).
    let parsed_owned;
    let effective_input = if let Some(s) = raw_input.as_str() {
        parsed_owned = serde_json::from_str::<Value>(s).ok()?;
        &parsed_owned
    } else {
        raw_input
    };

    let mut questions = Vec::new();
    if let Some(arr) = effective_input.get("questions").and_then(Value::as_array) {
        for item in arr {
            if let Some(norm) = normalize_cli_question_item(item) {
                questions.push(norm);
            }
        }
    } else if let Some(norm) = normalize_cli_question_item(effective_input) {
        questions.push(norm);
    }

    if questions.is_empty() {
        None
    } else {
        Some(CliInterceptedQuestion { questions })
    }
}

/// Typed event emitted from the CLI subprocess stdout reader thread to the async
/// stream consumer in [`stream_cli_reply`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CliStreamChunk {
    TextDelta(String),
    ToolStart {
        call_id: String,
        action: String,
        input: Value,
    },
    ToolEnd {
        call_id: String,
        action: String,
        input: Value,
        result: String,
        success: bool,
        elapsed_ms: Option<u64>,
    },
    ThoughtStep {
        id: String,
        thought: String,
        elapsed_ms: Option<u64>,
    },
    ParentConversation(String),
    SubagentSpawn(SubagentSpawnEvent),
    ParentSystemMessage,
    AskUserIntercepted(CliInterceptedQuestion),
    FatalError(String),
}

#[derive(Debug, Clone)]
struct PendingCliTool {
    action: String,
    input: Value,
    before_content: Option<String>,
}

const MAX_DIFF_SNAPSHOT_BYTES: u64 = 512 * 1024;
const MAX_CACHED_SNAPSHOTS: usize = 32;
const MAX_CACHED_SNAPSHOT_TOTAL_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug)]
enum RaceBaseline {
    Created,
    Modified(String),
    NoOp,
}

fn normalize_cache_path(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        if let Ok(canon_parent) = std::fs::canonicalize(parent) {
            return canon_parent.join(name);
        }
    }
    path.to_path_buf()
}

fn read_text_file_bounded(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_DIFF_SNAPSHOT_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// Tracks in-flight CLI subprocess tool calls so repeated `ACTIVE` heartbeats are
/// deduplicated, `ToolEnd` always carries the matching normalized action/input,
/// file edits (`agy`, etc.) that omit diff payloads still surface inline diffs
/// (even when `ACTIVE` arrives after the file is already written on disk),
/// and per-step reasoning intervals are timed cleanly between tool calls.
#[derive(Debug)]
pub(crate) struct CliToolTracker {
    pending: HashMap<String, PendingCliTool>,
    workspace: Option<PathBuf>,
    git_root: Option<PathBuf>,
    initially_dirty_paths: HashSet<PathBuf>,
    last_known_content: HashMap<PathBuf, String>,
    last_known_bytes: usize,
    step_started_at: Instant,
    thought_seq: u64,
}

impl Default for CliToolTracker {
    fn default() -> Self {
        Self::with_workspace(None)
    }
}

impl CliToolTracker {
    fn with_workspace(workspace: Option<PathBuf>) -> Self {
        let mut tracker = Self {
            pending: HashMap::new(),
            workspace: workspace.clone(),
            git_root: None,
            initially_dirty_paths: HashSet::new(),
            last_known_content: HashMap::new(),
            last_known_bytes: 0,
            step_started_at: Instant::now(),
            thought_seq: 0,
        };
        if let Some(ws) = workspace.as_deref() {
            tracker.seed_git_baseline(ws);
        }
        tracker
    }

    /// Detects the workspace's git root once per turn and snapshots any files
    /// that already have uncommitted changes so `HEAD` fallback never conflates
    /// pre-existing user edits with agent edits.
    fn seed_git_baseline(&mut self, workspace: &Path) {
        let top_out = match Command::new("git")
            .arg("-C")
            .arg(workspace)
            .args(["rev-parse", "--show-toplevel"])
            .output()
        {
            Ok(out) if out.status.success() => out,
            _ => return,
        };
        let top_str = String::from_utf8_lossy(&top_out.stdout).trim().to_string();
        if top_str.is_empty() {
            return;
        }
        let git_root = normalize_cache_path(Path::new(&top_str));
        self.git_root = Some(git_root.clone());

        let status_out = match Command::new("git")
            .arg("-C")
            .arg(&git_root)
            .args(["status", "--porcelain", "-z"])
            .output()
        {
            Ok(out) if out.status.success() => out,
            _ => return,
        };

        let mut entries = status_out.stdout.split(|&b| b == 0).peekable();
        while let Some(raw) = entries.next() {
            if raw.len() < 4 {
                continue;
            }
            let x = raw[0];
            let y = raw[1];
            let rel_bytes = &raw[3..];
            if matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C') {
                // Rename/copy emits a second NUL-terminated path for the original name.
                let _ = entries.next();
            }
            let Ok(rel) = std::str::from_utf8(rel_bytes) else {
                continue;
            };
            let full = normalize_cache_path(&git_root.join(rel));
            self.initially_dirty_paths.insert(full.clone());
            if let Some(content) = read_text_file_bounded(&full) {
                self.remember_snapshot(full, content);
            }
        }
    }

    fn remember_snapshot(&mut self, path: PathBuf, content: String) {
        let new_len = content.len();
        if new_len as u64 > MAX_DIFF_SNAPSHOT_BYTES {
            return;
        }
        if let Some(prev) = self.last_known_content.get(&path) {
            let projected = self.last_known_bytes.saturating_sub(prev.len()) + new_len;
            if projected > MAX_CACHED_SNAPSHOT_TOTAL_BYTES {
                return;
            }
            self.last_known_bytes = projected;
            self.last_known_content.insert(path, content);
            return;
        }
        if self.last_known_content.len() >= MAX_CACHED_SNAPSHOTS
            || self.last_known_bytes + new_len > MAX_CACHED_SNAPSHOT_TOTAL_BYTES
        {
            return;
        }
        self.last_known_bytes += new_len;
        self.last_known_content.insert(path, content);
    }

    fn git_head_content(&self, norm_path: &Path) -> Option<String> {
        let git_root = self.git_root.as_deref()?;
        let rel = norm_path.strip_prefix(git_root).ok()?;
        let rel_posix = rel
            .components()
            .filter_map(|c| c.as_os_str().to_str())
            .collect::<Vec<_>>()
            .join("/");
        if rel_posix.is_empty() {
            return None;
        }
        let spec = format!("HEAD:{rel_posix}");
        let out = Command::new("git")
            .arg("-C")
            .arg(git_root)
            .args(["show", &spec])
            .output()
            .ok()?;
        if !out.status.success() || out.stdout.len() as u64 > MAX_DIFF_SNAPSHOT_BYTES {
            return None;
        }
        String::from_utf8(out.stdout).ok()
    }

    /// Resolves a baseline when `ACTIVE` arrived after the file was already written
    /// on disk (`before == after`) or when `ACTIVE` was omitted.
    fn resolve_race_baseline(
        &self,
        action: &str,
        norm_path: Option<&Path>,
        after: &str,
    ) -> RaceBaseline {
        let Some(norm_path) = norm_path else {
            return RaceBaseline::NoOp;
        };
        if let Some(cached) = self.last_known_content.get(norm_path) {
            return if cached != after {
                RaceBaseline::Modified(cached.clone())
            } else {
                RaceBaseline::NoOp
            };
        }
        let Some(git_root) = self.git_root.as_deref() else {
            return RaceBaseline::NoOp;
        };
        if !norm_path.starts_with(git_root) {
            return RaceBaseline::NoOp;
        }
        if self.initially_dirty_paths.contains(norm_path) {
            // Dirty before the turn and evicted/skipped from cache: do not fall back to HEAD.
            return RaceBaseline::NoOp;
        }
        if let Some(head) = self.git_head_content(norm_path) {
            return if head != after {
                RaceBaseline::Modified(head)
            } else {
                RaceBaseline::NoOp
            };
        }
        if action == "write_file" {
            RaceBaseline::Created
        } else {
            RaceBaseline::NoOp
        }
    }

    fn next_thought_step(
        &mut self,
        prefix: &str,
        thought: String,
        explicit_elapsed_ms: Option<u64>,
    ) -> CliStreamChunk {
        self.thought_seq += 1;
        let elapsed_ms =
            explicit_elapsed_ms.or_else(|| Some(self.step_started_at.elapsed().as_millis() as u64));
        self.step_started_at = Instant::now();
        CliStreamChunk::ThoughtStep {
            id: format!("{prefix}-thought-{}", self.thought_seq),
            thought,
            elapsed_ms,
        }
    }

    fn resolve_tool_path(&self, input: &Value) -> Option<PathBuf> {
        let raw = input.get("path").and_then(Value::as_str)?.trim();
        if raw.is_empty() {
            return None;
        }
        let p = PathBuf::from(raw);
        if p.is_absolute() {
            Some(p)
        } else if let Some(ws) = &self.workspace {
            Some(ws.join(p))
        } else {
            Some(p)
        }
    }

    fn read_snapshot(&self, input: &Value) -> Option<String> {
        let path = self.resolve_tool_path(input)?;
        read_text_file_bounded(&path)
    }

    fn enrich_edit_diff(
        &mut self,
        action: &str,
        input: &mut Value,
        before_content: Option<String>,
        result: &mut String,
    ) {
        if !matches!(action, "edit_file" | "write_file") {
            return;
        }
        let already_has_diff = input.get("hunks").is_some()
            || input.get("fileContent").is_some()
            || input.get("target").is_some()
            || input.get("replacement").is_some();
        if already_has_diff {
            if let Some(path) = self.resolve_tool_path(input) {
                let norm = normalize_cache_path(&path);
                if let Some(after) = read_text_file_bounded(&norm) {
                    self.remember_snapshot(norm, after);
                }
            }
            return;
        }
        let Some(path) = self.resolve_tool_path(input) else {
            return;
        };
        let norm_path = normalize_cache_path(&path);
        let Some(after) = read_text_file_bounded(&norm_path) else {
            return;
        };
        let path_label = input
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or("file")
            .to_string();

        let effective = match before_content {
            None if action == "write_file" => RaceBaseline::Created,
            None => self.resolve_race_baseline(action, Some(&norm_path), &after),
            Some(before) if before != after => RaceBaseline::Modified(before),
            Some(_) => self.resolve_race_baseline(action, Some(&norm_path), &after),
        };

        // Always update the in-turn cache with the post-tool content so subsequent
        // edits to the same file diff incrementally against this step.
        self.remember_snapshot(norm_path, after.clone());

        let before = match effective {
            RaceBaseline::Created => {
                if let Some(obj) = input.as_object_mut() {
                    obj.insert("fileContent".to_string(), Value::String(after.clone()));
                }
                let diff_str: String = after.lines().map(|l| format!("+{l}\n")).collect();
                if !diff_str.trim().is_empty() {
                    *result = diff_str.trim_end().to_string();
                }
                return;
            }
            RaceBaseline::NoOp => return,
            RaceBaseline::Modified(before) => before,
        };

        let diff = similar::TextDiff::from_lines(&before, &after);
        let mut hunks = Vec::new();
        let mut old_all = Vec::new();
        let mut new_all = Vec::new();
        for group in diff.grouped_ops(0) {
            let mut old_lines = Vec::new();
            let mut new_lines = Vec::new();
            for op in group {
                for change in diff.iter_changes(&op) {
                    let line = change.value().trim_end_matches(['\r', '\n']);
                    match change.tag() {
                        similar::ChangeTag::Delete => old_lines.push(line.to_string()),
                        similar::ChangeTag::Insert => new_lines.push(line.to_string()),
                        similar::ChangeTag::Equal => {}
                    }
                }
            }
            if !old_lines.is_empty() || !new_lines.is_empty() {
                let old_text = old_lines.join("\n");
                let new_text = new_lines.join("\n");
                if !old_text.is_empty() {
                    old_all.push(old_text.clone());
                }
                if !new_text.is_empty() {
                    new_all.push(new_text.clone());
                }
                hunks.push(json!({ "oldText": old_text, "newText": new_text }));
            }
        }

        if !hunks.is_empty() {
            if let Some(obj) = input.as_object_mut() {
                obj.insert("hunks".to_string(), Value::Array(hunks));
                if !old_all.is_empty() {
                    obj.insert("target".to_string(), Value::String(old_all.join("\n")));
                }
                if !new_all.is_empty() {
                    obj.insert("replacement".to_string(), Value::String(new_all.join("\n")));
                }
            }
            let unified = diff
                .unified_diff()
                .context_radius(2)
                .header(&path_label, &path_label)
                .to_string();
            if !unified.trim().is_empty() {
                *result = unified.trim_end().to_string();
            }
        }
    }

    fn start(&mut self, call_id: String, action: String, input: Value) -> Option<CliStreamChunk> {
        if self.pending.contains_key(&call_id) {
            return None;
        }
        let before_content = if matches!(action.as_str(), "edit_file" | "write_file") {
            self.read_snapshot(&input)
        } else {
            if action == "read_file" {
                if let Some(path) = self.resolve_tool_path(&input) {
                    let norm = normalize_cache_path(&path);
                    if !self.last_known_content.contains_key(&norm) {
                        if let Some(content) = read_text_file_bounded(&norm) {
                            self.remember_snapshot(norm, content);
                        }
                    }
                }
            }
            None
        };
        self.pending.insert(
            call_id.clone(),
            PendingCliTool {
                action: action.clone(),
                input: input.clone(),
                before_content,
            },
        );
        Some(CliStreamChunk::ToolStart {
            call_id,
            action,
            input,
        })
    }

    fn finish(
        &mut self,
        call_id: String,
        fallback_action: Option<String>,
        fallback_input: Option<Value>,
        mut result: String,
        success: bool,
        elapsed_ms: Option<u64>,
    ) -> Vec<CliStreamChunk> {
        let mut out = Vec::new();
        let (action, mut input, before_content) = if let Some(prev) = self.pending.remove(&call_id)
        {
            (prev.action, prev.input, prev.before_content)
        } else {
            let action = fallback_action.unwrap_or_else(|| "cli_tool".to_string());
            let input = fallback_input.unwrap_or_else(|| json!({}));
            out.push(CliStreamChunk::ToolStart {
                call_id: call_id.clone(),
                action: action.clone(),
                input: input.clone(),
            });
            (action, input, None)
        };
        if success {
            self.enrich_edit_diff(&action, &mut input, before_content, &mut result);
        }
        self.step_started_at = Instant::now();
        out.push(CliStreamChunk::ToolEnd {
            call_id,
            action,
            input,
            result,
            success,
            elapsed_ms,
        });
        out
    }

    fn flush_unfinished(&mut self, exited_ok: bool) -> Vec<CliStreamChunk> {
        self.pending
            .drain()
            .map(|(call_id, tool)| CliStreamChunk::ToolEnd {
                call_id,
                action: tool.action,
                input: tool.input,
                result: if exited_ok {
                    "Completed".to_string()
                } else {
                    "error: CLI process exited before tool completed".to_string()
                },
                success: exited_ok,
                elapsed_ms: None,
            })
            .collect()
    }
}

fn first_string_field<'a>(obj: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    for &key in keys {
        if let Some(s) = obj.get(key).and_then(Value::as_str) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    None
}

/// Returns true for raster image paths whose `read_file` / `view_file` events
/// should be normalized to Mint's canonical `view_image` action. `.svg` is
/// intentionally excluded because agents frequently read/edit SVG XML as text.
pub(crate) fn is_raster_image_path(path: &str) -> bool {
    let trimmed = path.trim();
    let without_query = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    let ext = std::path::Path::new(without_query)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase());
    matches!(
        ext.as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp")
    )
}

/// Normalizes external CLI tool names and parameter keys (`agy`, `claude`,
/// `codex`, `gemini`) into Mint's canonical tool schema so CLI TUI, Desktop UI,
/// and Web UI render them identically to native Mint tools.
pub(crate) fn normalize_cli_tool(raw_name: &str, raw_params: &Value) -> (String, Value) {
    let trimmed = raw_name.trim();
    let lower = trimmed.to_ascii_lowercase();
    let mut normalized = match raw_params {
        Value::Object(map) => map.clone(),
        _ => Map::new(),
    };

    let copy_first =
        |src: &Map<String, Value>, dst: &mut Map<String, Value>, dest: &str, keys: &[&str]| {
            if !dst.contains_key(dest) {
                if let Some(val) = first_string_field(src, keys) {
                    dst.insert(dest.to_string(), Value::String(val.to_string()));
                }
            }
        };

    let src_snapshot = normalized.clone();
    let action = match lower.as_str() {
        "view_image" => {
            copy_first(
                &src_snapshot,
                &mut normalized,
                "path",
                &[
                    "path",
                    "Path",
                    "AbsolutePath",
                    "file_path",
                    "File",
                    "target_file",
                ],
            );
            "view_image".to_string()
        }
        "read_file" | "view_file" | "read" | "view_file_outline" | "view_code_item" => {
            copy_first(
                &src_snapshot,
                &mut normalized,
                "path",
                &[
                    "path",
                    "Path",
                    "AbsolutePath",
                    "file_path",
                    "filePath",
                    "File",
                    "target_file",
                ],
            );
            let copy_line_num =
                |src: &Map<String, Value>, dst: &mut Map<String, Value>, dest: &str, keys: &[&str]| {
                    if !dst.contains_key(dest) {
                        for &k in keys {
                            if let Some(n) = src.get(k).and_then(|v| {
                                v.as_u64()
                                    .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
                            }) {
                                dst.insert(dest.to_string(), Value::from(n));
                                break;
                            }
                        }
                    }
                };
            copy_line_num(
                &src_snapshot,
                &mut normalized,
                "startLine",
                &["startLine", "start_line", "StartLine"],
            );
            copy_line_num(
                &src_snapshot,
                &mut normalized,
                "endLine",
                &["endLine", "end_line", "EndLine"],
            );
            let has_line_range = [
                "start_line",
                "end_line",
                "startLine",
                "endLine",
                "StartLine",
                "EndLine",
            ]
            .iter()
            .any(|key| src_snapshot.get(*key).is_some_and(|v| !v.is_null()));
            let is_image_read = matches!(lower.as_str(), "read_file" | "view_file" | "read")
                && !has_line_range
                && normalized
                    .get("path")
                    .and_then(Value::as_str)
                    .is_some_and(is_raster_image_path);
            if is_image_read {
                "view_image".to_string()
            } else {
                "read_file".to_string()
            }
        }
        "list_dir" | "list_directory" | "list_files" | "ls" | "list" => {
            copy_first(
                &src_snapshot,
                &mut normalized,
                "path",
                &[
                    "path",
                    "DirectoryPath",
                    "directory",
                    "dir",
                    "SearchDirectory",
                ],
            );
            "list_dir".to_string()
        }
        "find_by_name" | "find_files" | "glob" => {
            copy_first(
                &src_snapshot,
                &mut normalized,
                "path",
                &["path", "SearchDirectory", "directory"],
            );
            copy_first(
                &src_snapshot,
                &mut normalized,
                "pattern",
                &["pattern", "Pattern", "glob"],
            );
            "find_files".to_string()
        }
        "grep_search" | "grep" | "search_files" => {
            copy_first(
                &src_snapshot,
                &mut normalized,
                "query",
                &["query", "Query", "pattern", "Pattern"],
            );
            copy_first(
                &src_snapshot,
                &mut normalized,
                "path",
                &["path", "SearchPath", "directory"],
            );
            "grep_search".to_string()
        }
        "replace_file_content"
        | "multi_replace_file_content"
        | "edit_file"
        | "edit"
        | "multiedit"
        | "sed_file"
        | "notebook_edit"
        | "apply_patch"
        | "patch" => {
            copy_first(
                &src_snapshot,
                &mut normalized,
                "path",
                &[
                    "path",
                    "TargetFile",
                    "Path",
                    "file_path",
                    "filePath",
                    "target_file",
                    "NotebookPath",
                ],
            );
            // Normalize edit hunks so CLI TUI (`diff_text`) and Desktop/Web (`agentActivity.ts`)
            // can render colored inline diff previews and `+N -M` stats.
            let mut hunks = Vec::new();
            if let Some(chunks) = src_snapshot
                .get("ReplacementChunks")
                .or_else(|| src_snapshot.get("edits"))
                .and_then(Value::as_array)
            {
                for chunk in chunks {
                    let old_text = chunk
                        .get("TargetContent")
                        .or_else(|| chunk.get("old_string"))
                        .or_else(|| chunk.get("oldString"))
                        .or_else(|| chunk.get("oldText"))
                        .or_else(|| chunk.get("target"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let new_text = chunk
                        .get("ReplacementContent")
                        .or_else(|| chunk.get("new_string"))
                        .or_else(|| chunk.get("newString"))
                        .or_else(|| chunk.get("newText"))
                        .or_else(|| chunk.get("replacement"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if !old_text.is_empty() || !new_text.is_empty() {
                        hunks.push(json!({ "oldText": old_text, "newText": new_text }));
                    }
                }
            } else {
                let old_text = first_string_field(
                    &src_snapshot,
                    &[
                        "TargetContent",
                        "Target",
                        "target",
                        "old_string",
                        "oldString",
                        "oldText",
                        "old_text",
                    ],
                )
                .unwrap_or("");
                let new_text = first_string_field(
                    &src_snapshot,
                    &[
                        "ReplacementContent",
                        "Replacement",
                        "replacement",
                        "new_string",
                        "newString",
                        "newText",
                        "new_text",
                    ],
                )
                .unwrap_or("");
                if !old_text.is_empty() || !new_text.is_empty() {
                    hunks.push(json!({ "oldText": old_text, "newText": new_text }));
                }
            }
            if !hunks.is_empty() {
                let joined_old = hunks
                    .iter()
                    .filter_map(|h| h.get("oldText").and_then(Value::as_str))
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                let joined_new = hunks
                    .iter()
                    .filter_map(|h| h.get("newText").and_then(Value::as_str))
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                if !normalized.contains_key("hunks") {
                    normalized.insert("hunks".to_string(), Value::Array(hunks));
                }
                if !normalized.contains_key("target") && !joined_old.is_empty() {
                    normalized.insert("target".to_string(), Value::String(joined_old));
                }
                if !normalized.contains_key("replacement") && !joined_new.is_empty() {
                    normalized.insert("replacement".to_string(), Value::String(joined_new));
                }
            }
            "edit_file".to_string()
        }
        "write_to_file" | "write_file" | "write" => {
            copy_first(
                &src_snapshot,
                &mut normalized,
                "path",
                &[
                    "path",
                    "TargetFile",
                    "Path",
                    "file_path",
                    "filePath",
                    "target_file",
                ],
            );
            copy_first(
                &src_snapshot,
                &mut normalized,
                "fileContent",
                &[
                    "fileContent",
                    "file_content",
                    "CodeContent",
                    "Content",
                    "content",
                ],
            );
            "write_file".to_string()
        }
        "run_command" | "run_shell" | "run_shell_command" | "bash" | "command_execution" => {
            copy_first(
                &src_snapshot,
                &mut normalized,
                "command",
                &["command", "CommandLine", "cmd", "script"],
            );
            "run_shell".to_string()
        }
        "search_web" | "web_search" | "websearch" => {
            copy_first(
                &src_snapshot,
                &mut normalized,
                "query",
                &["query", "Query", "search_term"],
            );
            "web_search".to_string()
        }
        _ => {
            copy_first(
                &src_snapshot,
                &mut normalized,
                "path",
                &["path", "Path", "TargetFile", "file_path", "DirectoryPath"],
            );
            copy_first(
                &src_snapshot,
                &mut normalized,
                "command",
                &["command", "CommandLine", "cmd"],
            );
            if trimmed.is_empty() {
                "cli_tool".to_string()
            } else {
                trimmed.to_string()
            }
        }
    };

    (action, Value::Object(normalized))
}

fn summarize_cli_tool_result(
    action: &str,
    input: &Value,
    raw_output: Option<&str>,
    success: bool,
) -> String {
    if let Some(out) = raw_output.map(str::trim).filter(|s| !s.is_empty()) {
        return out.to_string();
    }
    let target = input
        .get("path")
        .or_else(|| input.get("command"))
        .or_else(|| input.get("query"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if !success {
        return if target.is_empty() {
            format!("error: {action} failed")
        } else {
            format!("error: {action} failed on {target}")
        };
    }
    if target.is_empty() {
        format!("{action} completed")
    } else {
        format!("{action}: {target}")
    }
}

fn extract_error_text(val: &Value) -> Option<String> {
    for candidate in [
        val.get("error").and_then(Value::as_str),
        val.get("error")
            .and_then(|e| e.get("message"))
            .and_then(Value::as_str),
        val.pointer("/error/data/message").and_then(Value::as_str),
        val.pointer("/part/error/message").and_then(Value::as_str),
        val.pointer("/part/error").and_then(Value::as_str),
        val.get("message").and_then(Value::as_str),
        val.get("result").and_then(Value::as_str),
    ] {
        if let Some(text) = candidate.map(str::trim).filter(|s| !s.is_empty()) {
            return Some(text.to_string());
        }
    }
    None
}

fn extract_cli_json_error(provider: &str, val: &Value) -> Option<String> {
    match provider {
        "gemini" => {
            if let Some(ev) = val.get("event").and_then(Value::as_str) {
                if ev.eq_ignore_ascii_case("error") {
                    return extract_error_text(val)
                        .or_else(|| Some("CLI reported an error".to_string()));
                }
                if ev.eq_ignore_ascii_case("result") {
                    let is_err = val.get("is_error").and_then(Value::as_bool) == Some(true)
                        || val
                            .get("status")
                            .and_then(Value::as_str)
                            .is_some_and(|s| {
                                s.eq_ignore_ascii_case("error") || s.eq_ignore_ascii_case("failed")
                            })
                        || val
                            .get("error")
                            .and_then(Value::as_str)
                            .is_some_and(|s| !s.trim().is_empty());
                    if is_err {
                        return extract_error_text(val)
                            .or_else(|| Some("CLI returned an error result".to_string()));
                    }
                }
                if ev == "step_update" {
                    if let Some(step) = val.get("step_update") {
                        let is_agent_response = step.get("step_type").and_then(Value::as_str)
                            == Some("agent_response");
                        let failed_state = step
                            .get("state")
                            .and_then(Value::as_str)
                            .is_some_and(|s| {
                                s.eq_ignore_ascii_case("ERROR") || s.eq_ignore_ascii_case("FAILED")
                            });
                        if is_agent_response && failed_state {
                            return extract_error_text(step)
                                .or_else(|| Some("CLI agent response failed".to_string()));
                        }
                    }
                }
            }
            match val.get("type").and_then(Value::as_str) {
                Some("error") => {
                    return extract_error_text(val)
                        .or_else(|| Some("CLI reported an error".to_string()));
                }
                Some("result") => {
                    let is_err = val.get("is_error").and_then(Value::as_bool) == Some(true)
                        || val
                            .get("status")
                            .and_then(Value::as_str)
                            .is_some_and(|s| {
                                s.eq_ignore_ascii_case("error") || s.eq_ignore_ascii_case("failed")
                            });
                    if is_err {
                        return extract_error_text(val)
                            .or_else(|| Some("CLI returned an error result".to_string()));
                    }
                }
                _ => {}
            }
            None
        }
        "anthropic" => match val.get("type").and_then(Value::as_str) {
            Some("error") => {
                extract_error_text(val).or_else(|| Some("Claude CLI reported an error".to_string()))
            }
            Some("result") if val.get("is_error").and_then(Value::as_bool) == Some(true) => {
                extract_error_text(val)
                    .or_else(|| Some("Claude CLI returned an error result".to_string()))
            }
            _ => None,
        },
        "openai" => match val.get("type").and_then(Value::as_str) {
            Some("error") | Some("turn.failed") => {
                extract_error_text(val).or_else(|| Some("Codex CLI turn failed".to_string()))
            }
            _ => None,
        },
        "opencode" => match val.get("type").and_then(Value::as_str) {
            Some("error") => extract_error_text(val)
                .or_else(|| Some("OpenCode CLI reported an error".to_string())),
            _ => None,
        },
        _ => None,
    }
}

fn format_cli_failure_error(
    binary: &str,
    exit_code: Option<i32>,
    fatal_error: Option<&str>,
    stderr: &str,
    last_plain_stdout: Option<&str>,
) -> String {
    let detail = fatal_error
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let trimmed = stderr.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        })
        .or_else(|| last_plain_stdout.map(str::trim).filter(|s| !s.is_empty()))
        .map(str::to_string)
        .unwrap_or_else(|| match exit_code {
            Some(code) => format!("exited with status {code}"),
            None => "exited unsuccessfully".to_string(),
        });

    let lower = detail.to_ascii_lowercase();
    let is_auth_error = lower.contains("oauth session expired")
        || lower.contains("failed to authenticate")
        || lower.contains("authentication failed")
        || lower.contains("not logged in")
        || lower.contains("unauthenticated")
        || lower.contains("unauthorized")
        || lower.contains("token expired")
        || lower.contains("login required");

    let hint = if is_auth_error {
        let bin_name = Path::new(binary)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(binary)
            .to_ascii_lowercase();
        match bin_name.as_str() {
            "agy" => {
                " (Sign in again in Antigravity or run 'agy' in a terminal; if another IDE/CLI session refreshed the token concurrently, retrying usually works.)"
            }
            "claude" => " (Run 'claude login' in a terminal to sign in again.)",
            "codex" => " (Run 'codex login' in a terminal to sign in again.)",
            "gemini" => " (Run 'gemini' in a terminal to sign in again.)",
            "opencode" => " (Run 'opencode auth' in a terminal to configure or refresh your provider credentials.)",
            _ => " (Sign in to the CLI again and retry.)",
        }
    } else if crate::orchestration::is_rate_limit_error(&detail) {
        " (Usage or rate limit reached — check /usage or Usage Analytics for reset time, wait for the quota window to reset, or switch model/provider.)"
    } else {
        ""
    };

    format!("CLI '{binary}' failed: {detail}{hint}")
}

/// Parses a single stdout line from a provider CLI into zero or more typed
/// [`CliStreamChunk`] events (text deltas and normalized external tool lifecycle).
pub(crate) fn extract_cli_stream_events(
    provider: &str,
    line: &str,
    tracker: &mut CliToolTracker,
) -> Vec<CliStreamChunk> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
        return vec![CliStreamChunk::TextDelta(format!("{trimmed}\n"))];
    };

    if let Some(err) = extract_cli_json_error(provider, &val) {
        return vec![CliStreamChunk::FatalError(err)];
    }

    let mut events = Vec::new();

    match provider {
        "gemini" => {
            // Antigravity CLI (`agy --output-format stream-json`):
            // {"event":"init","conversation_id":"..."}
            if val.get("event").and_then(Value::as_str) == Some("init") {
                if let Some(conv_id) = val.get("conversation_id").and_then(Value::as_str) {
                    if !conv_id.trim().is_empty() {
                        events.push(CliStreamChunk::ParentConversation(conv_id.to_string()));
                    }
                }
                return events;
            }
            // {"event":"step_update","step_update":{"step_index":2,"state":"ACTIVE"|"DONE","step_type":"tool"|"subagent"|"system_message"|"agent_response",...}}
            if val.get("event").and_then(Value::as_str) == Some("step_update") {
                if let Some(step) = val.get("step_update") {
                    if let Some(conv_id) = step.get("conversation_id").and_then(Value::as_str) {
                        if !conv_id.trim().is_empty() {
                            events.push(CliStreamChunk::ParentConversation(conv_id.to_string()));
                        }
                    }
                    match step.get("step_type").and_then(Value::as_str) {
                        Some("subagent") => {
                            let step_idx =
                                step.get("step_index").and_then(Value::as_u64).unwrap_or(0);
                            let tool_name = step
                                .get("tool_name")
                                .and_then(Value::as_str)
                                .unwrap_or("invoke_subagent");
                            let state = step.get("state").and_then(Value::as_str).unwrap_or("");
                            let is_terminal = matches!(
                                state,
                                "DONE" | "COMPLETED" | "ERROR" | "FAILED" | "CANCELLED"
                            );
                            let is_error = matches!(state, "ERROR" | "FAILED" | "CANCELLED")
                                || step.get("error").is_some();
                            let elapsed_ms = step
                                .get("duration_seconds")
                                .and_then(Value::as_f64)
                                .map(|s| (s.max(0.0) * 1000.0).round() as u64);
                            let is_sync_subagent = tool_name == "browser_subagent";

                            if let Some(subagents) = step
                                .get("subagent_info")
                                .and_then(|si| si.get("subagents"))
                                .and_then(Value::as_array)
                                .filter(|arr| !arr.is_empty())
                            {
                                for (sub_idx, sub) in subagents.iter().enumerate() {
                                    let role = sub
                                        .get("role")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .to_string();
                                    let profile = sub
                                        .get("type_name")
                                        .and_then(Value::as_str)
                                        .unwrap_or(tool_name)
                                        .to_string();
                                    let task = sub
                                        .get("initial_prompt")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .to_string();
                                    let conversation_id = sub
                                        .get("conversation_id")
                                        .and_then(Value::as_str)
                                        .map(str::to_owned);
                                    let log_uri = sub
                                        .get("log_uri")
                                        .and_then(Value::as_str)
                                        .map(str::to_owned);
                                    let synchronous_done = if is_error {
                                        let err_msg = step
                                            .get("error")
                                            .and_then(Value::as_str)
                                            .map(str::to_owned);
                                        Some(SyncSubagentDone {
                                            success: false,
                                            elapsed_ms,
                                            summary: err_msg,
                                        })
                                    } else if is_terminal
                                        && (is_sync_subagent
                                            || (conversation_id.is_none() && log_uri.is_none()))
                                    {
                                        let out = step
                                            .get("tool_info")
                                            .and_then(|ti| ti.get("output"))
                                            .and_then(Value::as_str)
                                            .map(str::to_owned);
                                        Some(SyncSubagentDone {
                                            success: true,
                                            elapsed_ms,
                                            summary: out,
                                        })
                                    } else {
                                        None
                                    };
                                    events.push(CliStreamChunk::SubagentSpawn(SubagentSpawnEvent {
                                        step_index: step_idx,
                                        sub_idx,
                                        role,
                                        profile,
                                        task,
                                        conversation_id,
                                        log_uri,
                                        synchronous_done,
                                    }));
                                }
                            } else {
                                // Fallback for `browser_subagent` or subagent steps without `subagent_info.subagents`.
                                let params = step
                                    .get("tool_info")
                                    .and_then(|ti| ti.get("parameters"))
                                    .unwrap_or(&Value::Null);
                                let role = params
                                    .get("Role")
                                    .or_else(|| params.get("TaskName"))
                                    .or_else(|| params.get("role"))
                                    .and_then(Value::as_str)
                                    .unwrap_or(tool_name)
                                    .to_string();
                                let profile = params
                                    .get("TypeName")
                                    .or_else(|| params.get("type_name"))
                                    .and_then(Value::as_str)
                                    .unwrap_or(tool_name)
                                    .to_string();
                                let task = params
                                    .get("Prompt")
                                    .or_else(|| params.get("Task"))
                                    .or_else(|| params.get("prompt"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let synchronous_done = if is_terminal {
                                    let msg = step
                                        .get("error")
                                        .and_then(Value::as_str)
                                        .or_else(|| {
                                            step.get("tool_info")
                                                .and_then(|ti| ti.get("output"))
                                                .and_then(Value::as_str)
                                        })
                                        .map(str::to_owned);
                                    Some(SyncSubagentDone {
                                        success: !is_error,
                                        elapsed_ms,
                                        summary: msg,
                                    })
                                } else {
                                    None
                                };
                                events.push(CliStreamChunk::SubagentSpawn(SubagentSpawnEvent {
                                    step_index: step_idx,
                                    sub_idx: 0,
                                    role,
                                    profile,
                                    task,
                                    conversation_id: None,
                                    log_uri: None,
                                    synchronous_done,
                                }));
                            }
                            return events;
                        }
                        Some("system_message") => {
                            events.push(CliStreamChunk::ParentSystemMessage);
                            return events;
                        }
                        Some("tool") => {
                            let step_idx =
                                step.get("step_index").and_then(Value::as_u64).unwrap_or(0);
                            let call_id = format!("agy-step-{step_idx}");
                            let raw_name = step
                                .get("tool_name")
                                .and_then(Value::as_str)
                                .or_else(|| {
                                    step.get("tool_info")
                                        .and_then(|ti| ti.get("name"))
                                        .and_then(Value::as_str)
                                })
                                .unwrap_or("cli_tool");
                            let raw_params = step
                                .get("tool_info")
                                .and_then(|ti| ti.get("parameters"))
                                .unwrap_or(&Value::Null);
                            if let Some(question) = extract_cli_question_request(raw_name, raw_params) {
                                events.push(CliStreamChunk::AskUserIntercepted(question));
                                return events;
                            }
                            let (action, input) = normalize_cli_tool(raw_name, raw_params);
                            let state = step.get("state").and_then(Value::as_str).unwrap_or("");
                            match state {
                                "ACTIVE" | "RUNNING" | "PENDING" => {
                                    if let Some(ev) = tracker.start(call_id, action, input) {
                                        events.push(ev);
                                    }
                                }
                                "DONE" | "COMPLETED" | "ERROR" | "FAILED" | "CANCELLED" => {
                                    let success = matches!(state, "DONE" | "COMPLETED")
                                        && step.get("error").is_none();
                                    let elapsed_ms = step
                                        .get("duration_seconds")
                                        .and_then(Value::as_f64)
                                        .map(|s| (s.max(0.0) * 1000.0).round() as u64);
                                    let raw_output =
                                        step.get("error").and_then(Value::as_str).or_else(|| {
                                            step.get("tool_info")
                                                .and_then(|ti| ti.get("output"))
                                                .and_then(Value::as_str)
                                        });
                                    let result = summarize_cli_tool_result(
                                        &action, &input, raw_output, success,
                                    );
                                    events.extend(tracker.finish(
                                        call_id,
                                        Some(action),
                                        Some(input),
                                        result,
                                        success,
                                        elapsed_ms,
                                    ));
                                }
                                _ => {}
                            }
                            return events;
                        }
                        Some("agent_response") => {
                            if let Some(delta) = step.get("text_delta").and_then(Value::as_str) {
                                if !delta.is_empty() {
                                    events.push(CliStreamChunk::TextDelta(delta.to_string()));
                                }
                            }
                            if step.get("state").and_then(Value::as_str) == Some("DONE") {
                                let thinking_tokens = step
                                    .pointer("/usage/thinking_tokens")
                                    .and_then(Value::as_u64)
                                    .unwrap_or(0);
                                if thinking_tokens > 0 {
                                    let step_idx =
                                        step.get("step_index").and_then(Value::as_u64).unwrap_or(0);
                                    let elapsed_ms = step
                                        .get("duration_seconds")
                                        .and_then(Value::as_f64)
                                        .map(|s| (s.max(0.0) * 1000.0).round() as u64);
                                    events.push(CliStreamChunk::ThoughtStep {
                                        id: format!("agy-thought-{step_idx}"),
                                        thought: format!(
                                            "Internal reasoning: {thinking_tokens} thinking tokens"
                                        ),
                                        elapsed_ms,
                                    });
                                }
                            }
                            return events;
                        }
                        _ => return events,
                    }
                }
                return events;
            }
            if val.get("event").is_some() {
                return events;
            }

            // Gemini CLI (`gemini --output-format stream-json`):
            // {"type":"tool_use","tool_id":"...","tool_name":"...","parameters":{...}}
            // {"type":"tool_result","tool_id":"...","status":"success","output":"..."}
            // {"type":"thought","content":"..."} or {"type":"message","thought":true,"content":"..."}
            match val.get("type").and_then(Value::as_str) {
                Some("thought") => {
                    let text = val
                        .get("content")
                        .or_else(|| val.get("text"))
                        .or_else(|| val.get("thought"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    if !text.is_empty() {
                        events.push(tracker.next_thought_step(
                            "gemini-cli",
                            text.to_string(),
                            None,
                        ));
                    }
                    return events;
                }
                Some("message") if val.get("thought").and_then(Value::as_bool) == Some(true) => {
                    let text = val
                        .get("content")
                        .or_else(|| val.get("text"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    if !text.is_empty() {
                        events.push(tracker.next_thought_step(
                            "gemini-cli",
                            text.to_string(),
                            None,
                        ));
                    }
                    return events;
                }
                Some("tool_use") => {
                    let call_id = val
                        .get("tool_id")
                        .or_else(|| val.get("id"))
                        .and_then(Value::as_str)
                        .unwrap_or("gemini-tool")
                        .to_string();
                    let raw_name = val
                        .get("tool_name")
                        .or_else(|| val.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or("cli_tool");
                    let raw_params = val
                        .get("parameters")
                        .or_else(|| val.get("args"))
                        .unwrap_or(&Value::Null);
                    if let Some(question) = extract_cli_question_request(raw_name, raw_params) {
                        events.push(CliStreamChunk::AskUserIntercepted(question));
                        return events;
                    }
                    let (action, input) = normalize_cli_tool(raw_name, raw_params);
                    if let Some(ev) = tracker.start(call_id, action, input) {
                        events.push(ev);
                    }
                    return events;
                }
                Some("tool_result") => {
                    let call_id = val
                        .get("tool_id")
                        .or_else(|| val.get("id"))
                        .and_then(Value::as_str)
                        .unwrap_or("gemini-tool")
                        .to_string();
                    let success = val
                        .get("status")
                        .and_then(Value::as_str)
                        .map(|s| {
                            !s.eq_ignore_ascii_case("error") && !s.eq_ignore_ascii_case("failed")
                        })
                        .unwrap_or(true);
                    let raw_output = val.get("output").and_then(Value::as_str);
                    let result = raw_output
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| {
                            if success {
                                "Completed".to_string()
                            } else {
                                "error: tool failed".to_string()
                            }
                        });
                    events.extend(tracker.finish(call_id, None, None, result, success, None));
                    return events;
                }
                _ => {}
            }
        }
        "anthropic" => {
            // Claude Code CLI (`claude --output-format stream-json --verbose`):
            // assistant content blocks may include {"type":"tool_use","id":"...","name":"...","input":{...}}
            // user content blocks may include {"type":"tool_result","tool_use_id":"...","content":"...","is_error":false}
            match val.get("type").and_then(Value::as_str) {
                Some("assistant") => {
                    if let Some(blocks) = val
                        .get("message")
                        .and_then(|m| m.get("content"))
                        .and_then(Value::as_array)
                    {
                        for block in blocks {
                            match block.get("type").and_then(Value::as_str) {
                                Some("thinking") => {
                                    let text = block
                                        .get("thinking")
                                        .or_else(|| block.get("text"))
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .trim();
                                    if !text.is_empty() {
                                        events.push(tracker.next_thought_step(
                                            "claude",
                                            text.to_string(),
                                            None,
                                        ));
                                    }
                                }
                                Some("tool_use") => {
                                    let call_id = block
                                        .get("id")
                                        .and_then(Value::as_str)
                                        .unwrap_or("claude-tool")
                                        .to_string();
                                    let raw_name = block
                                        .get("name")
                                        .and_then(Value::as_str)
                                        .unwrap_or("cli_tool");
                                    let raw_input = block.get("input").unwrap_or(&Value::Null);
                                    if let Some(question) =
                                        extract_cli_question_request(raw_name, raw_input)
                                    {
                                        events.push(CliStreamChunk::AskUserIntercepted(question));
                                        return events;
                                    }
                                    let (action, input) = normalize_cli_tool(raw_name, raw_input);
                                    if let Some(ev) = tracker.start(call_id, action, input) {
                                        events.push(ev);
                                    }
                                }
                                Some("text") | None => {
                                    if let Some(text) = block.get("text").and_then(Value::as_str) {
                                        if !text.is_empty() {
                                            events
                                                .push(CliStreamChunk::TextDelta(text.to_string()));
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    return events;
                }
                Some("user") => {
                    if let Some(blocks) = val
                        .get("message")
                        .and_then(|m| m.get("content"))
                        .and_then(Value::as_array)
                    {
                        for block in blocks {
                            if block.get("type").and_then(Value::as_str) == Some("tool_result") {
                                let call_id = block
                                    .get("tool_use_id")
                                    .and_then(Value::as_str)
                                    .unwrap_or("claude-tool")
                                    .to_string();
                                let success = !block
                                    .get("is_error")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                                let raw_output: Option<String> =
                                    block.get("content").and_then(|c| {
                                        if let Some(s) = c.as_str() {
                                            Some(s.to_string())
                                        } else if let Some(arr) = c.as_array() {
                                            let joined = arr
                                                .iter()
                                                .filter_map(|part| {
                                                    part.get("text")
                                                        .and_then(Value::as_str)
                                                        .or_else(|| part.as_str())
                                                })
                                                .collect::<Vec<_>>()
                                                .join("\n");
                                            if joined.trim().is_empty() {
                                                None
                                            } else {
                                                Some(joined)
                                            }
                                        } else {
                                            None
                                        }
                                    });
                                let result = raw_output
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string)
                                    .unwrap_or_else(|| {
                                        if success {
                                            "Completed".to_string()
                                        } else {
                                            "error: tool failed".to_string()
                                        }
                                    });
                                events.extend(
                                    tracker.finish(call_id, None, None, result, success, None),
                                );
                            }
                        }
                    }
                    return events;
                }
                _ => {}
            }
        }
        "openai" => {
            // Codex CLI (`codex exec --json`):
            // {"type":"item.started","item":{"id":"...","type":"command_execution","command":"..."}}
            // {"type":"item.completed","item":{"id":"...","type":"command_execution","command":"...","exit_code":0,"aggregated_output":"..."}}
            // {"type":"item.completed","item":{"id":"...","type":"file_change","changes":[{"path":"...","kind":"update"|"add"}]}}
            let ev_type = val.get("type").and_then(Value::as_str);
            if let Some(item) = val.get("item") {
                let item_type = item.get("type").and_then(Value::as_str);
                let item_id = item
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("codex-item")
                    .to_string();
                if ev_type == Some("item.completed") && item_type == Some("reasoning") {
                    let text = item
                        .get("text")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .or_else(|| {
                            item.get("summary")
                                .and_then(Value::as_array)
                                .map(|parts| {
                                    parts
                                        .iter()
                                        .filter_map(|p| {
                                            p.get("text")
                                                .and_then(Value::as_str)
                                                .or_else(|| p.as_str())
                                        })
                                        .collect::<Vec<_>>()
                                        .join("\n")
                                        .trim()
                                        .to_string()
                                })
                                .filter(|s| !s.is_empty())
                        });
                    if let Some(thought) = text {
                        events.push(tracker.next_thought_step("codex", thought, None));
                    }
                    return events;
                }
                if ev_type == Some("item.started") || ev_type == Some("item.completed") {
                    let candidate_name = item
                        .get("tool")
                        .or_else(|| item.get("name"))
                        .or_else(|| item.get("type"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let candidate_input = item
                        .get("arguments")
                        .or_else(|| item.get("input"))
                        .or_else(|| item.get("parameters"))
                        .unwrap_or(item);
                    if let Some(question) =
                        extract_cli_question_request(candidate_name, candidate_input)
                    {
                        events.push(CliStreamChunk::AskUserIntercepted(question));
                        return events;
                    }
                }
                if ev_type == Some("item.started") && item_type == Some("command_execution") {
                    let (action, input) = normalize_cli_tool("command_execution", item);
                    if let Some(ev) = tracker.start(item_id, action, input) {
                        events.push(ev);
                    }
                    return events;
                }
                if ev_type == Some("item.completed") && item_type == Some("command_execution") {
                    let (action, input) = normalize_cli_tool("command_execution", item);
                    let exit_code = item.get("exit_code").and_then(Value::as_i64).unwrap_or(0);
                    let success = exit_code == 0;
                    let output = item
                        .get("aggregated_output")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let result = if output.trim().is_empty() {
                        format!("exit: {exit_code}")
                    } else {
                        format!("exit: {exit_code}\n{}", output.trim())
                    };
                    events.extend(tracker.finish(
                        item_id,
                        Some(action),
                        Some(input),
                        result,
                        success,
                        None,
                    ));
                    return events;
                }
                if ev_type == Some("item.completed") && item_type == Some("file_change") {
                    if let Some(changes) = item.get("changes").and_then(Value::as_array) {
                        for (idx, change) in changes.iter().enumerate() {
                            if let Some(path) = change.get("path").and_then(Value::as_str) {
                                let kind = change
                                    .get("kind")
                                    .and_then(Value::as_str)
                                    .unwrap_or("update");
                                let action = if kind.eq_ignore_ascii_case("add")
                                    || kind.eq_ignore_ascii_case("create")
                                {
                                    "write_file".to_string()
                                } else {
                                    "edit_file".to_string()
                                };
                                let input = json!({ "path": path });
                                let cid = format!("{item_id}-{idx}");
                                let result = summarize_cli_tool_result(&action, &input, None, true);
                                events.extend(tracker.finish(
                                    cid,
                                    Some(action),
                                    Some(input),
                                    result,
                                    true,
                                    None,
                                ));
                            }
                        }
                    }
                    return events;
                }
            }
        }
        "opencode" => {
            // OpenCode CLI (`opencode run --format json --thinking`):
            // {"type":"reasoning","part":{"type":"reasoning","text":"...","time":{"start":...,"end":...}}}
            // {"type":"tool_use","part":{"id":"call_...","tool":"read","state":{"status":"completed","input":{...},"output":"...","time":{"start":...,"end":...}}}}
            // {"type":"text","part":{"type":"text","text":"..."}}
            // {"type":"step_start"|"step_finish","part":{...}}
            match val.get("type").and_then(Value::as_str) {
                Some("reasoning") => {
                    if let Some(part) = val.get("part") {
                        let text = part
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim();
                        if !text.is_empty() {
                            let elapsed_ms = part.get("time").and_then(|t| {
                                let start = t.get("start").and_then(Value::as_u64)?;
                                let end = t.get("end").and_then(Value::as_u64)?;
                                Some(end.saturating_sub(start))
                            });
                            events.push(tracker.next_thought_step(
                                "opencode",
                                text.to_string(),
                                elapsed_ms,
                            ));
                        }
                    }
                    return events;
                }
                Some("tool_use") => {
                    if let Some(part) = val.get("part") {
                        let call_id = part
                            .get("id")
                            .or_else(|| part.get("callID"))
                            .or_else(|| part.get("partID"))
                            .and_then(Value::as_str)
                            .unwrap_or("opencode-tool")
                            .to_string();
                        let raw_name = part
                            .get("tool")
                            .or_else(|| part.get("name"))
                            .and_then(Value::as_str)
                            .unwrap_or("cli_tool");
                        let state = part.get("state");
                        let status = state
                            .and_then(|s| s.get("status"))
                            .and_then(Value::as_str)
                            .unwrap_or("completed");
                        let raw_input = state
                            .and_then(|s| s.get("input"))
                            .unwrap_or(&Value::Null);
                        if let Some(question) = extract_cli_question_request(raw_name, raw_input) {
                            events.push(CliStreamChunk::AskUserIntercepted(question));
                            return events;
                        }
                        let (action, input) = normalize_cli_tool(raw_name, raw_input);

                        match status.to_ascii_lowercase().as_str() {
                            "pending" | "running" | "in_progress" => {
                                if let Some(ev) = tracker.start(call_id, action, input) {
                                    events.push(ev);
                                }
                            }
                            "completed" | "done" | "error" | "failed" | "cancelled" => {
                                let success = matches!(
                                    status.to_ascii_lowercase().as_str(),
                                    "completed" | "done"
                                ) && state.and_then(|s| s.get("error")).is_none();
                                let elapsed_ms = state.and_then(|s| s.get("time")).and_then(|t| {
                                    let start = t.get("start").and_then(Value::as_u64)?;
                                    let end = t.get("end").and_then(Value::as_u64)?;
                                    Some(end.saturating_sub(start))
                                });
                                let raw_output = state
                                    .and_then(|s| s.get("error").and_then(Value::as_str))
                                    .or_else(|| {
                                        state.and_then(|s| s.get("output").and_then(Value::as_str))
                                    });
                                let result = summarize_cli_tool_result(
                                    &action, &input, raw_output, success,
                                );
                                events.extend(tracker.finish(
                                    call_id,
                                    Some(action),
                                    Some(input),
                                    result,
                                    success,
                                    elapsed_ms,
                                ));
                            }
                            _ => {}
                        }
                    }
                    return events;
                }
                Some("step_start") | Some("step_finish") => {
                    return events;
                }
                _ => {}
            }
        }
        _ => {}
    }

    if let Some(delta) = extract_cli_json_delta(provider, line) {
        events.push(CliStreamChunk::TextDelta(delta));
    }
    events
}

/// Buffers per-step text emitted by an external CLI subprocess so intermediate
/// narrations before tool calls (or between multi-step reasoning turns) are
/// flushed live as [`ChatStreamEvent::ExternalStatusNote`] in the activity
/// timeline rather than concatenated onto the final reply at the end of the run.
#[derive(Debug, Default)]
struct CliTextBuffer {
    pending: String,
    last_flushed: String,
    step_sealed: bool,
}

impl CliTextBuffer {
    fn push_delta(&mut self, delta: &str) -> Option<String> {
        let flushed = if self.step_sealed && !self.pending.trim().is_empty() {
            self.flush_as_note()
        } else {
            None
        };
        self.step_sealed = false;
        self.pending.push_str(delta);
        flushed
    }

    fn flush_before_tool(&mut self) -> Option<String> {
        self.step_sealed = false;
        self.flush_as_note()
    }

    fn mark_step_boundary(&mut self) {
        if !self.pending.trim().is_empty() {
            self.step_sealed = true;
        }
    }

    fn flush_as_note(&mut self) -> Option<String> {
        let trimmed = self.pending.trim();
        if trimmed.is_empty() {
            self.pending.clear();
            return None;
        }
        let note = trimmed.to_string();
        self.last_flushed = note.clone();
        self.pending.clear();
        Some(note)
    }

    fn finish(self) -> String {
        let trimmed = self.pending.trim_end();
        if !trimmed.is_empty() {
            trimmed.to_string()
        } else {
            self.last_flushed
        }
    }
}

/// Executes a provider CLI subprocess and streams output deltas via `on_event`.
///
/// When `request.cli_resume_prompt` is set and a cached CLI session exists for
/// `(provider, chat_id)` (e.g. immediately after `ask_user`), attempts to resume
/// that session (`opencode --session`, `claude --resume`, `codex exec resume`)
/// with the concise follow-up prompt to preserve KV cache and file-read context.
/// If the resumed invocation fails, transparently clears the cached session and
/// retries once with the full prompt.
fn format_resumed_cli_prompt_with_images(
    resume_prompt: &str,
    request: &ChatRequest,
) -> (String, TempCliImages) {
    let mut temp_images = TempCliImages::new();
    let mut parts = vec![resume_prompt.to_string()];
    let mut image_idx = 0usize;
    if let Some(raw_uris) = request.image_data_uri.as_deref() {
        let mut notes = Vec::new();
        for uri in raw_uris.split_whitespace() {
            if let Some(path) = temp_images.materialize_data_uri(uri) {
                image_idx += 1;
                notes.push(format!(
                    "[Attached Image #{image_idx}: @{}]",
                    path.display()
                ));
            }
        }
        if !notes.is_empty() {
            parts.push(notes.join("\n"));
        }
    }
    if image_idx > 0 {
        if request.system_instruction.contains("view_image") {
            parts.push(
                "Note (Mint CLI Bridge): The attached image file(s) listed above (e.g. `@/tmp/mint-cli-img-...`) are temporary files that exist ONLY during this CLI turn and are deleted as soon as you exit. Inspect them NOW using your own native CLI file/image reading tool (e.g. `read_file` / `Read`) BEFORE outputting your Mint JSON response. Do NOT return a Mint `view_image` JSON action for `mint-cli-img-*` paths."
                    .to_string(),
            );
        } else {
            parts.push(
                "Note: The user attached local image file(s) listed above (e.g. `@/path/to/image`). Inspect those image file(s) directly with your file/image reading tool before answering."
                    .to_string(),
            );
        }
    }
    (parts.join("\n\n"), temp_images)
}

pub(super) async fn stream_cli_reply<F>(
    provider: &str,
    config: &MintConfig,
    request: &ChatRequest,
    on_event: &mut F,
) -> Result<ProviderReply, ChatError>
where
    F: FnMut(ChatStreamEvent),
{
    let session_key = cli_session_cache_key(provider, config, request);
    let resume_candidate = request
        .cli_resume_prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|resume_prompt| {
            let key = session_key.as_ref()?;
            lookup_cli_session_id(key).map(|sid| (key.clone(), sid, resume_prompt.to_string()))
        });

    if let Some((key, session_id, resume_prompt)) = resume_candidate {
        let (resumed_prompt, temp_images) =
            format_resumed_cli_prompt_with_images(&resume_prompt, request);
        let resumed = run_cli_subprocess_once(
            provider,
            config,
            request,
            &resumed_prompt,
            temp_images.paths(),
            Some(&session_id),
            Some(&key),
            on_event,
        )
        .await;
        drop(temp_images);
        match resumed {
            Ok(reply) => return Ok(reply),
            Err(_) => {
                // Resumed session may have been invalidated by an earlier kill/abort/restart;
                // clear it and fall back cleanly to a fresh CLI run with full context.
                clear_cli_session_key(&key);
            }
        }
    }

    let (prompt, temp_images) = format_cli_prompt(request);
    let result = run_cli_subprocess_once(
        provider,
        config,
        request,
        &prompt,
        temp_images.paths(),
        None,
        session_key.as_ref(),
        on_event,
    )
    .await;
    drop(temp_images);
    result
}

fn format_cli_spawn_error(
    binary: &str,
    provider: &str,
    error: &std::io::Error,
) -> String {
    let is_arg_too_long = error.raw_os_error() == Some(7)
        || error
            .to_string()
            .to_ascii_lowercase()
            .contains("argument list too long");
    if is_arg_too_long {
        format!(
            "Failed to launch CLI binary '{binary}' for provider '{provider}': {error}. \
             The prompt exceeded the OS command-line argument length limit — try compacting history or starting a new chat."
        )
    } else {
        format!(
            "Failed to launch CLI binary '{binary}' for provider '{provider}': {error}. \
             Install '{binary}' and sign in, or switch Auth Method in Settings."
        )
    }
}

async fn run_cli_subprocess_once<F>(
    provider: &str,
    config: &MintConfig,
    request: &ChatRequest,
    prompt: &str,
    temp_image_paths: &[PathBuf],
    resume_session_id: Option<&str>,
    session_key: Option<&CliSessionKey>,
    on_event: &mut F,
) -> Result<ProviderReply, ChatError>
where
    F: FnMut(ChatStreamEvent),
{
    let (binary, model, args) = build_cli_command_with_images(
        provider,
        config,
        request,
        prompt,
        temp_image_paths,
        resume_session_id,
    )?;
    let stdin_prompt = matches!(binary.as_str(), "agy" | "claude" | "codex" | "opencode")
        .then(|| prompt.to_string());
    let resolved_binary = crate::provider_auth::resolve_installed_cli_binary(provider)
        .filter(|(bin, _)| *bin == binary)
        .map(|(_, path)| path.to_string_lossy().to_string())
        .unwrap_or_else(|| binary.clone());
    let workspace = request
        .workspace_path
        .clone()
        .filter(|s| !s.trim().is_empty());
    let provider_owned = provider.to_string();
    let session_key_owned = session_key.cloned();

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<CliStreamChunk>();

    let binary_for_task = resolved_binary;
    let runner = tokio::task::spawn_blocking(move || -> Result<CliUsageTokens, String> {
        let mut cmd = Command::new(&binary_for_task);
        cmd.args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if stdin_prompt.is_some() {
            cmd.stdin(Stdio::piped());
        }
        if let Some(ws) = &workspace {
            cmd.current_dir(ws);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format_cli_spawn_error(&binary_for_task, &provider_owned, &e))?;

        if let Some(prompt_text) = stdin_prompt
            && let Some(mut stdin) = child.stdin.take()
        {
            std::thread::spawn(move || {
                use std::io::Write as _;
                let _ = stdin.write_all(prompt_text.as_bytes());
                let _ = stdin.flush();
            });
        }

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| format!("CLI '{binary_for_task}' did not expose stdout"))?;
        let stderr = child.stderr.take();

        let stderr_handle = std::thread::spawn(move || {
            let mut buf = String::new();
            if let Some(err) = stderr {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    if !buf.is_empty() {
                        buf.push('\n');
                    }
                    buf.push_str(&line);
                }
            }
            buf
        });

        let mut emitted_structured_text_since_error = false;
        let mut fatal_error: Option<String> = None;
        let mut last_plain_stdout: Option<String> = None;
        let mut usage_tokens = CliUsageTokens::default();
        let mut tool_tracker =
            CliToolTracker::with_workspace(workspace.as_deref().map(PathBuf::from));
        let mut intercepted_question = false;
        'stdout_lines: for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let trimmed = line.trim();
            let parsed_json = serde_json::from_str::<Value>(trimmed).ok();
            if let Some(ref val) = parsed_json {
                usage_tokens.update_from_json(val);
                if let Some(ref key) = session_key_owned
                    && let Some(sid) = extract_cli_session_id(&provider_owned, val)
                {
                    remember_cli_session_id(key, &sid);
                }
            } else if !trimmed.is_empty() {
                last_plain_stdout = Some(trimmed.to_string());
            }
            for chunk in extract_cli_stream_events(&provider_owned, &line, &mut tool_tracker) {
                match &chunk {
                    CliStreamChunk::AskUserIntercepted(_) => {
                        let _ = tx.send(chunk);
                        intercepted_question = true;
                        let _ = child.kill();
                        break 'stdout_lines;
                    }
                    CliStreamChunk::FatalError(err) => {
                        fatal_error = Some(err.clone());
                        emitted_structured_text_since_error = false;
                    }
                    CliStreamChunk::TextDelta(_) if parsed_json.is_some() => {
                        emitted_structured_text_since_error = true;
                    }
                    _ => {}
                }
                let _ = tx.send(chunk);
            }
        }
        let status = child
            .wait()
            .map_err(|e| format!("Failed waiting for CLI '{binary_for_task}': {e}"))?;
        for chunk in tool_tracker.flush_unfinished(status.success() || intercepted_question) {
            let _ = tx.send(chunk);
        }
        let stderr_text = stderr_handle.join().unwrap_or_default();

        if !intercepted_question && !status.success() {
            return Err(format_cli_failure_error(
                &binary_for_task,
                status.code(),
                fatal_error.as_deref(),
                &stderr_text,
                last_plain_stdout.as_deref(),
            ));
        }
        if !intercepted_question {
            if let Some(err) = fatal_error.as_deref() {
                if !emitted_structured_text_since_error {
                    return Err(format_cli_failure_error(
                        &binary_for_task,
                        status.code(),
                        Some(err),
                        &stderr_text,
                        last_plain_stdout.as_deref(),
                    ));
                }
            }
        }
        Ok(usage_tokens)
    });

    let mut text_buffer = CliTextBuffer::default();
    let mut emitted_step_thought = false;
    let mut intercepted_question: Option<CliInterceptedQuestion> = None;
    let mut subagent_watcher = ExternalSubagentWatcher::new();
    let mut subagent_poll = tokio::time::interval(std::time::Duration::from_millis(250));
    subagent_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            biased;
            maybe_chunk = rx.recv() => {
                let Some(chunk) = maybe_chunk else {
                    break;
                };
                match chunk {
                    CliStreamChunk::TextDelta(delta) => {
                        if let Some(note) = text_buffer.push_delta(&delta) {
                            on_event(ChatStreamEvent::ExternalStatusNote { text: note });
                        }
                    }
                    CliStreamChunk::ToolStart {
                        call_id,
                        action,
                        input,
                    } => {
                        if let Some(note) = text_buffer.flush_before_tool() {
                            on_event(ChatStreamEvent::ExternalStatusNote { text: note });
                        }
                        on_event(ChatStreamEvent::ExternalToolStart {
                            call_id,
                            action,
                            input,
                            subagent: None,
                        });
                    }
                    CliStreamChunk::ToolEnd {
                        call_id,
                        action,
                        input,
                        result,
                        success,
                        elapsed_ms,
                    } => {
                        if let Some(note) = text_buffer.flush_before_tool() {
                            on_event(ChatStreamEvent::ExternalStatusNote { text: note });
                        }
                        if action == "manage_subagents" {
                            for ev in subagent_watcher.on_manage_subagents(&input) {
                                on_event(ev);
                            }
                        }
                        on_event(ChatStreamEvent::ExternalToolEnd {
                            call_id,
                            action,
                            input,
                            result,
                            success,
                            elapsed_ms,
                            subagent: None,
                        });
                    }
                    CliStreamChunk::ThoughtStep {
                        id,
                        thought,
                        elapsed_ms,
                    } => {
                        text_buffer.mark_step_boundary();
                        emitted_step_thought = true;
                        let formatted = if thought.starts_with("Internal reasoning:") {
                            format!("{thought} ({model})")
                        } else {
                            thought
                        };
                        on_event(ChatStreamEvent::ExternalThought {
                            id,
                            thought: formatted,
                            elapsed_ms,
                        });
                    }
                    CliStreamChunk::ParentConversation(conv_id) => {
                        subagent_watcher.set_parent_conversation(conv_id);
                    }
                    CliStreamChunk::SubagentSpawn(spawn_event) => {
                        let sub_events = subagent_watcher.register_spawn(spawn_event);
                        if !sub_events.is_empty() {
                            if let Some(note) = text_buffer.flush_before_tool() {
                                on_event(ChatStreamEvent::ExternalStatusNote { text: note });
                            }
                            for ev in sub_events {
                                on_event(ev);
                            }
                        }
                    }
                    CliStreamChunk::ParentSystemMessage => {
                        let sub_events = subagent_watcher.on_parent_system_message();
                        if !sub_events.is_empty() {
                            if let Some(note) = text_buffer.flush_before_tool() {
                                on_event(ChatStreamEvent::ExternalStatusNote { text: note });
                            }
                            for ev in sub_events {
                                on_event(ev);
                            }
                        }
                    }
                    CliStreamChunk::AskUserIntercepted(question) => {
                        if let Some(note) = text_buffer.flush_before_tool() {
                            on_event(ChatStreamEvent::ExternalStatusNote { text: note });
                        }
                        if intercepted_question.is_none() {
                            intercepted_question = Some(question);
                        }
                    }
                    CliStreamChunk::FatalError(_) => {}
                }
            }
            _ = subagent_poll.tick(), if subagent_watcher.has_active() => {
                let sub_events = subagent_watcher.poll_transcripts();
                if !sub_events.is_empty() {
                    if sub_events.iter().any(|ev| matches!(ev, ChatStreamEvent::ExternalSubagentFinished { .. })) {
                        if let Some(note) = text_buffer.flush_before_tool() {
                            on_event(ChatStreamEvent::ExternalStatusNote { text: note });
                        }
                    }
                    for ev in sub_events {
                        on_event(ev);
                    }
                }
            }
        }
    }

    let runner_res = runner.await;
    let exited_ok = matches!(&runner_res, Ok(Ok(_)));
    for ev in subagent_watcher.finish_all_remaining(exited_ok) {
        on_event(ev);
    }

    let usage = match runner_res {
        Ok(Ok(usage)) => usage,
        Ok(Err(msg)) => return Err(ChatError::Api(msg)),
        Err(e) => return Err(ChatError::Api(format!("CLI runner panicked: {e}"))),
    };

    let final_text = if let Some(question) = intercepted_question {
        question.to_mint_ask_user_decision_json()
    } else {
        let text = text_buffer.finish();
        if text.trim().is_empty() {
            return Err(ChatError::MissingResponseText);
        }
        on_event(ChatStreamEvent::TextDelta {
            delta: text.clone(),
        });
        text
    };

    let thought = if emitted_step_thought {
        None
    } else {
        usage.thinking_tokens.map(|tokens| {
            let summary = format!("Internal reasoning: {tokens} thinking tokens ({model})");
            on_event(ChatStreamEvent::ReasoningDelta {
                delta: summary.clone(),
            });
            summary
        })
    };

    Ok(ProviderReply {
        model,
        text: final_text,
        thought,
        thinking_blocks: None,
        tool_calls: None,
        stop_reason: Some("stop".to_string()),
        input_tokens: usage.input_tokens,
        output_tokens: usage.output_tokens,
        cached_tokens: usage.cached_tokens,
        thinking_tokens: usage.thinking_tokens,
    })
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct CliUsageTokens {
    input_tokens: Option<u32>,
    output_tokens: Option<u32>,
    cached_tokens: Option<u32>,
    thinking_tokens: Option<u32>,
    /// True once an `agy` `step_update` event with `usage` has been accumulated
    /// for this invocation. `agy`'s final `result.usage` is cumulative across
    /// all resumed turns in the conversation (`num_turns > 1`), so ignoring it
    /// when step-level usage was already seen prevents quadratic double-counting.
    saw_agy_step_usage: bool,
}

impl CliUsageTokens {
    fn update_from_json(&mut self, val: &Value) {
        // OpenCode CLI emits per-step token accounting under `part.tokens`:
        // {"type":"step_finish","part":{"tokens":{"input":219,"output":21,"reasoning":21,"cache":{"read":13696,"write":0}}}}
        if let Some(oc_tokens) = val.pointer("/part/tokens") {
            let cache_read = oc_tokens.pointer("/cache/read").and_then(Value::as_u64);
            let cache_write = oc_tokens.pointer("/cache/write").and_then(Value::as_u64);
            if let Some(cr) = cache_read {
                if cr > 0 || self.cached_tokens.is_none() {
                    self.cached_tokens = Some(cr.min(u32::MAX as u64) as u32);
                }
            }
            let total_input = [
                oc_tokens.get("input").and_then(Value::as_u64),
                cache_read,
                cache_write,
            ]
            .into_iter()
            .flatten()
            .reduce(u64::saturating_add);
            if let Some(i) = total_input {
                self.input_tokens = Some(i.min(u32::MAX as u64) as u32);
            }
            if let Some(o) = oc_tokens.get("output").and_then(Value::as_u64) {
                let prev = self.output_tokens.unwrap_or(0) as u64;
                self.output_tokens = Some(prev.saturating_add(o).min(u32::MAX as u64) as u32);
            }
            if let Some(r) = oc_tokens.get("reasoning").and_then(Value::as_u64) {
                if r > 0 {
                    let prev = self.thinking_tokens.unwrap_or(0) as u64;
                    self.thinking_tokens = Some(prev.saturating_add(r).min(u32::MAX as u64) as u32);
                }
            }
            return;
        }

        // Antigravity CLI (`agy --output-format stream-json`) emits per-step usage
        // on `step_update.usage` (for THIS invocation only, where `input_tokens`
        // excludes `cache_read_tokens`) and cumulative conversation-wide usage on
        // `result.usage` (summing all previous `--resume` turns). Accumulate
        // `step_update.usage` and skip `result.usage` once step usage is seen.
        if val.get("event").and_then(Value::as_str) == Some("step_update")
            && val
                .pointer("/step_update/state")
                .and_then(Value::as_str)
                .is_none_or(|s| s == "DONE")
            && let Some(u) = val.pointer("/step_update/usage")
        {
            self.saw_agy_step_usage = true;
            let cache_read = u
                .get("cache_read_tokens")
                .and_then(Value::as_u64)
                .or_else(|| u.get("cached_tokens").and_then(Value::as_u64));
            if let Some(cr) = cache_read {
                let prev = self.cached_tokens.unwrap_or(0) as u64;
                self.cached_tokens = Some(prev.saturating_add(cr).min(u32::MAX as u64) as u32);
            }
            let raw_input = u.get("input_tokens").and_then(Value::as_u64);
            let step_input = if u.get("cache_read_tokens").is_some() {
                [raw_input, cache_read]
                    .into_iter()
                    .flatten()
                    .reduce(u64::saturating_add)
            } else {
                raw_input
            };
            if let Some(i) = step_input {
                let prev = self.input_tokens.unwrap_or(0) as u64;
                self.input_tokens = Some(prev.saturating_add(i).min(u32::MAX as u64) as u32);
            }
            if let Some(o) = u.get("output_tokens").and_then(Value::as_u64) {
                let prev = self.output_tokens.unwrap_or(0) as u64;
                self.output_tokens = Some(prev.saturating_add(o).min(u32::MAX as u64) as u32);
            }
            if let Some(t) = u.get("thinking_tokens").and_then(Value::as_u64)
                && t > 0
            {
                let prev = self.thinking_tokens.unwrap_or(0) as u64;
                self.thinking_tokens = Some(prev.saturating_add(t).min(u32::MAX as u64) as u32);
            }
            return;
        }
        if val.get("event").and_then(Value::as_str) == Some("result") && self.saw_agy_step_usage {
            return;
        }

        let Some(u) = val
            .pointer("/result/usage")
            .or_else(|| val.pointer("/step_update/usage"))
            .or_else(|| val.pointer("/message/usage"))
            .or_else(|| val.get("usage"))
            .or_else(|| val.get("stats"))
        else {
            return;
        };

        let cached = u
            .get("cached_tokens")
            .and_then(Value::as_u64)
            .or_else(|| u.get("cache_read_tokens").and_then(Value::as_u64))
            .or_else(|| u.get("cache_read_input_tokens").and_then(Value::as_u64))
            .or_else(|| u.get("cached_input_tokens").and_then(Value::as_u64))
            .or_else(|| u.get("cachedContentTokenCount").and_then(Value::as_u64))
            .or_else(|| u.get("cached").and_then(Value::as_u64))
            .or_else(|| {
                u.pointer("/prompt_tokens_details/cached_tokens")
                    .and_then(Value::as_u64)
            })
            .or_else(|| {
                u.pointer("/input_tokens_details/cached_tokens")
                    .and_then(Value::as_u64)
            });
        if let Some(c) = cached {
            if c > 0 || self.cached_tokens.is_none() {
                self.cached_tokens = Some(c.min(u32::MAX as u64) as u32);
            }
        }

        let is_exclusive_cache_shape = u.get("cache_read_input_tokens").is_some()
            || u.get("cache_creation_input_tokens").is_some()
            || u.get("cache_read_tokens").is_some();
        let input = if is_exclusive_cache_shape {
            [
                "input_tokens",
                "cache_read_tokens",
                "cache_read_input_tokens",
                "cache_creation_input_tokens",
            ]
            .into_iter()
            .filter_map(|k| u.get(k).and_then(Value::as_u64))
            .reduce(u64::saturating_add)
        } else {
            u.get("input_tokens")
                .and_then(Value::as_u64)
                .or_else(|| u.get("prompt_tokens").and_then(Value::as_u64))
                .or_else(|| u.get("promptTokenCount").and_then(Value::as_u64))
        };
        if let Some(i) = input {
            self.input_tokens = Some(i.min(u32::MAX as u64) as u32);
        }

        if let Some(o) = u
            .get("output_tokens")
            .and_then(Value::as_u64)
            .or_else(|| u.get("completion_tokens").and_then(Value::as_u64))
            .or_else(|| u.get("candidatesTokenCount").and_then(Value::as_u64))
        {
            self.output_tokens = Some(o.min(u32::MAX as u64) as u32);
        }

        let thinking = u
            .get("thinking_tokens")
            .and_then(Value::as_u64)
            .or_else(|| u.get("thoughts_token_count").and_then(Value::as_u64))
            .or_else(|| u.get("thoughtsTokenCount").and_then(Value::as_u64))
            .or_else(|| u.get("reasoning_tokens").and_then(Value::as_u64))
            .or_else(|| {
                u.pointer("/completion_tokens_details/reasoning_tokens")
                    .and_then(Value::as_u64)
            })
            .or_else(|| {
                u.pointer("/output_tokens_details/reasoning_tokens")
                    .and_then(Value::as_u64)
            });
        if let Some(t) = thinking {
            if t > 0 {
                self.thinking_tokens = Some(t.min(u32::MAX as u64) as u32);
            }
        }
    }
}

#[cfg(test)]
fn build_cli_command(
    provider: &str,
    config: &MintConfig,
    request: &ChatRequest,
    prompt: &str,
) -> Result<(String, String, Vec<String>), ChatError> {
    build_cli_command_with_images(provider, config, request, prompt, &[], None)
}

fn build_cli_command_with_images(
    provider: &str,
    config: &MintConfig,
    request: &ChatRequest,
    prompt: &str,
    temp_image_paths: &[PathBuf],
    resume_session_id: Option<&str>,
) -> Result<(String, String, Vec<String>), ChatError> {
    let read_only = request.plan_mode
        || crate::swarm::current_permissions().is_some_and(|p| !p.is_write_capable());
    match provider {
        "openai" => {
            let model = config.openai_model.clone();
            let mut args = vec!["exec".to_string()];
            if let Some(sid) = resume_session_id.map(str::trim).filter(|s| !s.is_empty()) {
                args.push("resume".to_string());
                args.push(sid.to_string());
            }
            args.push("--json".to_string());
            args.push("--skip-git-repo-check".to_string());
            if read_only {
                args.push("--sandbox".to_string());
                args.push("read-only".to_string());
            }
            if !model.trim().is_empty() {
                args.push("-m".to_string());
                args.push(model.clone());
            }
            // Read prompt from stdin (`-`) for both `codex exec` and `codex exec resume`
            // to avoid OS argv length limits (`E2BIG`).
            args.push("-".to_string());
            Ok(("codex".to_string(), model, args))
        }
        "gemini" => {
            let resolved = crate::provider_auth::resolve_installed_cli_binary("gemini")
                .map(|(bin, _)| bin)
                .unwrap_or("agy");
            if resolved == "agy" {
                // Deliver the prompt to `agy` over stdin instead of `-p <prompt>`
                // so large prompts (>128 KiB Linux MAX_ARG_STRLEN) never fail with
                // `Argument list too long (os error 7)`.
                let mut args = vec!["--output-format".to_string(), "stream-json".to_string()];
                if let Some(sid) = resume_session_id.map(str::trim).filter(|s| !s.is_empty()) {
                    args.push("--resume".to_string());
                    args.push(sid.to_string());
                }
                if read_only {
                    args.push("--mode".to_string());
                    args.push("plan".to_string());
                }
                let (thinking_enabled, effort) =
                    super::effective_thinking(config, request, &config.gemini_model);
                let display_model = if let Some(agy_model) =
                    crate::slash::models::resolve_agy_model_with_effort(
                        &config.gemini_model,
                        thinking_enabled,
                        &effort,
                    ) {
                    args.push("--model".to_string());
                    args.push(agy_model.clone());
                    agy_model
                } else {
                    "agy".to_string()
                };
                Ok(("agy".to_string(), display_model, args))
            } else {
                let model = config.gemini_model.clone();
                let mut args = vec![
                    "-p".to_string(),
                    prompt.to_string(),
                    "--output-format".to_string(),
                    "stream-json".to_string(),
                ];
                if !model.trim().is_empty() {
                    args.push("-m".to_string());
                    args.push(model.clone());
                }
                Ok(("gemini".to_string(), model, args))
            }
        }
        "anthropic" => {
            let model = config.anthropic_model.clone();
            // Deliver prompt via stdin (`-p` without a positional prompt arg)
            // to avoid OS argv length limits (`E2BIG`).
            let mut args = vec![
                "-p".to_string(),
                "--output-format".to_string(),
                "stream-json".to_string(),
                "--verbose".to_string(),
            ];
            if let Some(sid) = resume_session_id.map(str::trim).filter(|s| !s.is_empty()) {
                args.push("--resume".to_string());
                args.push(sid.to_string());
            }
            if read_only {
                args.push("--permission-mode".to_string());
                args.push("plan".to_string());
            }
            if !model.trim().is_empty() {
                args.push("--model".to_string());
                args.push(model.clone());
            }
            Ok(("claude".to_string(), model, args))
        }
        "opencode" => {
            let model = config.opencode_model.trim().to_string();
            let display_model = if model.is_empty() {
                "opencode".to_string()
            } else {
                model.clone()
            };
            let mut args = vec![
                "run".to_string(),
                "--format".to_string(),
                "json".to_string(),
                "--archived".to_string(),
            ];
            if let Some(sid) = resume_session_id.map(str::trim).filter(|s| !s.is_empty()) {
                args.push("--session".to_string());
                args.push(sid.to_string());
            }
            let (thinking_enabled, _effort) =
                super::effective_thinking(config, request, &display_model);
            if thinking_enabled {
                args.push("--thinking".to_string());
            }
            if read_only {
                args.push("--agent".to_string());
                args.push("plan".to_string());
            } else {
                args.push("--auto".to_string());
            }
            if !model.is_empty() {
                args.push("--model".to_string());
                args.push(model);
            }
            for img_path in temp_image_paths {
                args.push("--file".to_string());
                args.push(img_path.display().to_string());
            }
            // `opencode run` reads the message from stdin when no positional
            // `<message...>` argument is passed, avoiding OS argv limits (`E2BIG`).
            Ok(("opencode".to_string(), display_model, args))
        }
        other => Err(ChatError::UnsupportedProvider(other.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_codex_and_gemini_ndjson_events() {
        let codex_line = r#"{"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":"Hello from Codex"}}"#;
        assert_eq!(
            extract_cli_json_delta("openai", codex_line).as_deref(),
            Some("Hello from Codex")
        );

        let gemini_line =
            r#"{"type":"message","role":"assistant","content":"Hello from Gemini","delta":true}"#;
        assert_eq!(
            extract_cli_json_delta("gemini", gemini_line).as_deref(),
            Some("Hello from Gemini")
        );

        let claude_line = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Hello from Claude"}]}}"#;
        assert_eq!(
            extract_cli_json_delta("anthropic", claude_line).as_deref(),
            Some("Hello from Claude")
        );

        let agy_delta = r#"{"event":"step_update","step_update":{"step_index":1,"state":"ACTIVE","step_type":"agent_response","text_delta":"OK"}}"#;
        assert_eq!(
            extract_cli_json_delta("gemini", agy_delta).as_deref(),
            Some("OK")
        );

        let agy_result = r#"{"event":"result","result":{"status":"SUCCESS","response":"OK\n"}}"#;
        assert_eq!(extract_cli_json_delta("gemini", agy_result), None);
    }

    #[test]
    fn formats_cli_prompt_with_system_and_history() {
        let req = ChatRequest {
            message: "ignored when messages present".into(),
            system_instruction: "Be concise.".into(),
            messages: Some(vec![
                crate::ChatMessage::text(ChatRole::User, "Hi"),
                crate::ChatMessage::text(ChatRole::Assistant, "Hello!"),
            ]),
            ..Default::default()
        };
        let (prompt, _temp_images) = format_cli_prompt(&req);
        assert!(prompt.contains("System instructions:\nBe concise."));
        assert!(prompt.contains("[User]\nHi"));
        assert!(prompt.contains("[Assistant]\nHello!"));
    }

    #[test]
    fn formats_cli_prompt_materializes_and_cleans_up_attached_images() {
        let png_uri = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        let req = ChatRequest {
            message: String::new(),
            system_instruction: String::new(),
            messages: Some(vec![crate::ChatMessage {
                role: ChatRole::User,
                content: vec![
                    ContentBlock::Text {
                        text: "What is in [Image #1]?".into(),
                    },
                    ContentBlock::Image {
                        data_uri: png_uri.into(),
                    },
                ],
            }]),
            ..Default::default()
        };

        let temp_path = {
            let (prompt, temp_images) = format_cli_prompt(&req);
            assert_eq!(temp_images.paths().len(), 1);
            let p = temp_images.paths()[0].clone();
            assert!(p.exists(), "temp image should exist while guard is alive");
            assert!(prompt.contains(&format!("[Attached Image #1: @{}]", p.display())));
            assert!(prompt.contains("Inspect those image file(s)"));
            p
        };

        assert!(
            !temp_path.exists(),
            "temp image should be cleaned up when TempCliImages drops"
        );
    }

    #[test]
    fn extracts_and_normalizes_agy_tool_events_with_dedup() {
        let mut tracker = CliToolTracker::default();

        let active_1 = r#"{"event":"step_update","step_update":{"step_index":2,"state":"ACTIVE","step_type":"tool","tool_name":"replace_file_content","tool_info":{"name":"replace_file_content","parameters":{"TargetFile":"src/components/Navbar.tsx"}}}}"#;
        let evs1 = extract_cli_stream_events("gemini", active_1, &mut tracker);
        assert_eq!(evs1.len(), 1);
        match &evs1[0] {
            CliStreamChunk::ToolStart {
                call_id,
                action,
                input,
            } => {
                assert_eq!(call_id, "agy-step-2");
                assert_eq!(action, "edit_file");
                assert_eq!(
                    input.get("path").and_then(Value::as_str),
                    Some("src/components/Navbar.tsx")
                );
            }
            other => panic!("expected ToolStart, got {other:?}"),
        }

        // Repeated ACTIVE heartbeat for same step_index must be deduplicated
        let evs_dup = extract_cli_stream_events("gemini", active_1, &mut tracker);
        assert!(evs_dup.is_empty());

        let done_1 = r#"{"event":"step_update","step_update":{"step_index":2,"state":"DONE","step_type":"tool","tool_name":"replace_file_content","duration_seconds":0.492,"tool_info":{"name":"replace_file_content","parameters":{"TargetFile":"src/components/Navbar.tsx"}}}}"#;
        let evs2 = extract_cli_stream_events("gemini", done_1, &mut tracker);
        assert_eq!(evs2.len(), 1);
        match &evs2[0] {
            CliStreamChunk::ToolEnd {
                call_id,
                action,
                input,
                success,
                elapsed_ms,
                ..
            } => {
                assert_eq!(call_id, "agy-step-2");
                assert_eq!(action, "edit_file");
                assert_eq!(
                    input.get("path").and_then(Value::as_str),
                    Some("src/components/Navbar.tsx")
                );
                assert!(*success);
                assert_eq!(*elapsed_ms, Some(492));
            }
            other => panic!("expected ToolEnd, got {other:?}"),
        }
    }

    #[test]
    fn extracts_claude_and_codex_tool_events() {
        let mut tracker = CliToolTracker::default();

        // Claude Code CLI tool_use + tool_result
        let claude_use = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"npm run build"}}]}}"#;
        let evs = extract_cli_stream_events("anthropic", claude_use, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ToolStart { action, input, .. }
            if action == "run_shell" && input.get("command").and_then(Value::as_str) == Some("npm run build")
        ));

        let claude_res = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_1","content":"Build OK","is_error":false}]}}"#;
        let evs = extract_cli_stream_events("anthropic", claude_res, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ToolEnd { action, result, success: true, .. }
            if action == "run_shell" && result == "Build OK"
        ));

        // Codex CLI file_change
        let codex_edit = r#"{"type":"item.completed","item":{"id":"item_9","type":"file_change","changes":[{"path":"src/App.tsx","kind":"update"}]}}"#;
        let evs = extract_cli_stream_events("openai", codex_edit, &mut tracker);
        assert_eq!(evs.len(), 2); // synthetic ToolStart + ToolEnd
        assert!(matches!(
            &evs[1],
            CliStreamChunk::ToolEnd { action, input, success: true, .. }
            if action == "edit_file" && input.get("path").and_then(Value::as_str) == Some("src/App.tsx")
        ));
    }

    #[test]
    fn snapshots_and_computes_inline_diff_for_agy_path_only_edit() {
        let temp_file =
            std::env::temp_dir().join(format!("mint-cli-diff-test-{}.css", std::process::id()));
        std::fs::write(&temp_file, ".card {\n  aspect-ratio: 1 / 1;\n}\n").unwrap();

        let mut tracker = CliToolTracker::default();
        let active = json!({
            "event": "step_update",
            "step_update": {
                "step_index": 5,
                "state": "ACTIVE",
                "step_type": "tool",
                "tool_name": "edit_file",
                "tool_info": {
                    "name": "edit_file",
                    "parameters": { "Path": temp_file.to_string_lossy() }
                }
            }
        })
        .to_string();
        let start_evs = extract_cli_stream_events("gemini", &active, &mut tracker);
        assert_eq!(start_evs.len(), 1);

        // Simulate agy editing the file on disk between ACTIVE and DONE
        std::fs::write(
            &temp_file,
            ".card {\n  aspect-ratio: 4 / 3;\n  object-fit: cover;\n}\n",
        )
        .unwrap();

        let done = json!({
            "event": "step_update",
            "step_update": {
                "step_index": 5,
                "state": "DONE",
                "step_type": "tool",
                "tool_name": "edit_file",
                "duration_seconds": 0.2,
                "tool_info": {
                    "name": "edit_file",
                    "parameters": { "Path": temp_file.to_string_lossy() }
                }
            }
        })
        .to_string();
        let done_evs = extract_cli_stream_events("gemini", &done, &mut tracker);
        let _ = std::fs::remove_file(&temp_file);

        assert_eq!(done_evs.len(), 1);
        match &done_evs[0] {
            CliStreamChunk::ToolEnd {
                action,
                input,
                result,
                success,
                ..
            } => {
                assert_eq!(action, "edit_file");
                assert!(*success);
                let hunks = input.get("hunks").and_then(Value::as_array).expect("hunks");
                assert_eq!(hunks.len(), 1);
                assert_eq!(
                    hunks[0].get("oldText").and_then(Value::as_str),
                    Some("  aspect-ratio: 1 / 1;")
                );
                assert_eq!(
                    hunks[0].get("newText").and_then(Value::as_str),
                    Some("  aspect-ratio: 4 / 3;\n  object-fit: cover;")
                );
                assert!(result.contains("-  aspect-ratio: 1 / 1;"));
                assert!(result.contains("+  aspect-ratio: 4 / 3;"));
            }
            other => panic!("expected ToolEnd, got {other:?}"),
        }
    }

    #[test]
    fn emits_per_step_thought_for_agy_agent_response_done() {
        let mut tracker = CliToolTracker::default();
        let line = r#"{"event":"step_update","step_update":{"step_index":3,"state":"DONE","step_type":"agent_response","duration_seconds":2.248,"usage":{"input_tokens":1200,"output_tokens":77,"thinking_tokens":49}}}"#;
        let evs = extract_cli_stream_events("gemini", line, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ThoughtStep { id, thought, elapsed_ms }
            if id == "agy-thought-3"
                && thought.contains("49 thinking tokens")
                && *elapsed_ms == Some(2248)
        ));
    }

    #[test]
    fn emits_per_step_thoughts_for_claude_codex_and_gemini_cli() {
        let mut tracker = CliToolTracker::default();

        // Claude Code CLI: thinking block followed by tool_use in same assistant turn
        let claude_line = r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"Inspecting Navbar.tsx first"},{"type":"tool_use","id":"toolu_9","name":"Read","input":{"file_path":"src/Navbar.tsx"}}]}}"#;
        let evs = extract_cli_stream_events("anthropic", claude_line, &mut tracker);
        assert_eq!(evs.len(), 2);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ThoughtStep { id, thought, elapsed_ms }
            if id.starts_with("claude-thought-")
                && thought == "Inspecting Navbar.tsx first"
                && elapsed_ms.is_some()
        ));
        assert!(matches!(
            &evs[1],
            CliStreamChunk::ToolStart { action, .. } if action == "read_file"
        ));

        // Codex CLI: reasoning item
        let codex_reasoning = r#"{"type":"item.completed","item":{"id":"item_r1","type":"reasoning","text":"Checking build output before editing"}}"#;
        let evs = extract_cli_stream_events("openai", codex_reasoning, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ThoughtStep { id, thought, .. }
            if id.starts_with("codex-thought-") && thought == "Checking build output before editing"
        ));

        // Gemini CLI: explicit thought event and message with thought=true
        let gemini_thought = r#"{"type":"thought","content":"Comparing CSS grid rules"}"#;
        let evs = extract_cli_stream_events("gemini", gemini_thought, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ThoughtStep { id, thought, .. }
            if id.starts_with("gemini-cli-thought-") && thought == "Comparing CSS grid rules"
        ));

        let gemini_msg_thought = r#"{"type":"message","role":"assistant","thought":true,"content":"Planning final verification"}"#;
        let evs = extract_cli_stream_events("gemini", gemini_msg_thought, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ThoughtStep { thought, .. }
            if thought == "Planning final verification"
        ));

        // Gemini CLI tool_use + tool_result
        let gemini_use = r#"{"type":"tool_use","tool_id":"gt_1","tool_name":"read_file","parameters":{"path":"README.md"}}"#;
        let evs = extract_cli_stream_events("gemini", gemini_use, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ToolStart { call_id, action, .. }
            if call_id == "gt_1" && action == "read_file"
        ));
        let gemini_res = r#"{"type":"tool_result","tool_id":"gt_1","status":"success","output":"file contents"}"#;
        let evs = extract_cli_stream_events("gemini", gemini_res, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ToolEnd { call_id, result, success: true, .. }
            if call_id == "gt_1" && result == "file contents"
        ));

        // Codex CLI command_execution started + completed
        let codex_cmd_start = r#"{"type":"item.started","item":{"id":"cmd_1","type":"command_execution","command":"npm test"}}"#;
        let evs = extract_cli_stream_events("openai", codex_cmd_start, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ToolStart { action, .. } if action == "run_shell"
        ));
        let codex_cmd_done = r#"{"type":"item.completed","item":{"id":"cmd_1","type":"command_execution","command":"npm test","exit_code":0,"aggregated_output":"All passed"}}"#;
        let evs = extract_cli_stream_events("openai", codex_cmd_done, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ToolEnd { action, result, success: true, .. }
            if action == "run_shell" && result.contains("All passed")
        ));

        // Claude CLI tool_result with array-of-blocks content
        let claude_res_arr = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_9","content":[{"type":"text","text":"export function Navbar() {}"}],"is_error":false}]}}"#;
        let evs = extract_cli_stream_events("anthropic", claude_res_arr, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ToolEnd { result, success: true, .. }
            if result == "export function Navbar() {}"
        ));
    }

    #[test]
    fn normalize_cli_tool_maps_raster_image_reads_to_view_image_but_keeps_svg_and_line_ranges() {
        let (action, input) = normalize_cli_tool(
            "read_file",
            &json!({ "Path": "/tmp/mint-cli-img-322810-1.png" }),
        );
        assert_eq!(action, "view_image");
        assert_eq!(input["path"], "/tmp/mint-cli-img-322810-1.png");

        let (action_webp, _) =
            normalize_cli_tool("view_file", &json!({ "file_path": "public/hero.WEBP" }));
        assert_eq!(action_webp, "view_image");

        // SVG is editable XML text — must remain read_file
        let (action_svg, _) =
            normalize_cli_tool("read_file", &json!({ "path": "assets/logo.svg" }));
        assert_eq!(action_svg, "read_file");

        // Explicit line ranges stay read_file
        let (action_ranged, _) = normalize_cli_tool(
            "read_file",
            &json!({ "path": "public/hero.png", "start_line": 1, "end_line": 20 }),
        );
        assert_eq!(action_ranged, "read_file");

        // Direct view_image normalizes path key
        let (action_direct, input_direct) =
            normalize_cli_tool("view_image", &json!({ "AbsolutePath": "/tmp/shot.jpg" }));
        assert_eq!(action_direct, "view_image");
        assert_eq!(input_direct["path"], "/tmp/shot.jpg");
    }

    #[test]
    fn cli_usage_tokens_extracts_cached_and_thinking_across_cli_formats() {
        // agy resumed turn: step_update.usage is per-step (input_tokens excludes cache_read_tokens),
        // while result.usage is cumulative across all previous turns (must be ignored once step_update is seen).
        let mut agy = CliUsageTokens::default();
        agy.update_from_json(&json!({
            "event": "step_update",
            "step_update": {
                "usage": {
                    "input_tokens": 2397,
                    "output_tokens": 30,
                    "cache_read_tokens": 19044,
                    "thinking_tokens": 27
                }
            }
        }));
        agy.update_from_json(&json!({
            "event": "step_update",
            "step_update": {
                "usage": {
                    "input_tokens": 103,
                    "output_tokens": 20,
                    "cache_read_tokens": 1000,
                    "thinking_tokens": 13
                }
            }
        }));
        agy.update_from_json(&json!({
            "event": "result",
            "result": {
                "num_turns": 2,
                "usage": {
                    "input_tokens": 23601,
                    "output_tokens": 176,
                    "cache_read_tokens": 20044,
                    "thinking_tokens": 164
                }
            }
        }));
        // Total input = uncached (2397+103=2500) + cached (19044+1000=20044) = 22544
        assert_eq!(agy.input_tokens, Some(22_544));
        assert_eq!(agy.cached_tokens, Some(20_044));
        assert_eq!(agy.output_tokens, Some(50));
        assert_eq!(agy.thinking_tokens, Some(40));

        // agy fallback when only a single result.usage event is emitted (no step_update.usage).
        let mut agy_result_only = CliUsageTokens::default();
        agy_result_only.update_from_json(&json!({
            "event": "result",
            "result": {
                "usage": {
                    "input_tokens": 1200,
                    "cache_read_tokens": 800,
                    "output_tokens": 77,
                    "thinking_tokens": 49
                }
            }
        }));
        assert_eq!(agy_result_only.input_tokens, Some(2000));
        assert_eq!(agy_result_only.cached_tokens, Some(800));
        assert_eq!(agy_result_only.output_tokens, Some(77));
        assert_eq!(agy_result_only.thinking_tokens, Some(49));

        // Claude Code CLI: sums cache_read + cache_creation into total input_tokens
        let mut claude = CliUsageTokens::default();
        claude.update_from_json(&json!({
            "type": "result",
            "usage": {
                "input_tokens": 120,
                "cache_read_input_tokens": 40_000,
                "cache_creation_input_tokens": 500,
                "output_tokens": 310
            }
        }));
        assert_eq!(claude.input_tokens, Some(40_620));
        assert_eq!(claude.output_tokens, Some(310));
        assert_eq!(claude.cached_tokens, Some(40_000));

        // Codex CLI: cached_input_tokens + reasoning_tokens
        let mut codex = CliUsageTokens::default();
        codex.update_from_json(&json!({
            "type": "turn.completed",
            "usage": {
                "input_tokens": 10_000,
                "cached_input_tokens": 7_500,
                "output_tokens": 420,
                "reasoning_tokens": 180
            }
        }));
        assert_eq!(codex.input_tokens, Some(10_000));
        assert_eq!(codex.output_tokens, Some(420));
        assert_eq!(codex.cached_tokens, Some(7_500));
        assert_eq!(codex.thinking_tokens, Some(180));

        // Gemini CLI: stats block
        let mut gemini = CliUsageTokens::default();
        gemini.update_from_json(&json!({
            "type": "result",
            "stats": {
                "input_tokens": 8_000,
                "output_tokens": 300,
                "cached": 5_000,
                "thoughtsTokenCount": 95
            }
        }));
        assert_eq!(gemini.input_tokens, Some(8_000));
        assert_eq!(gemini.output_tokens, Some(300));
        assert_eq!(gemini.cached_tokens, Some(5_000));
        assert_eq!(gemini.thinking_tokens, Some(95));
    }

    #[test]
    fn recovers_diff_when_agy_active_arrives_after_disk_write_in_git_repo() {
        let dir = std::env::temp_dir().join(format!(
            "mint-cli-race-test-{}-{}",
            std::process::id(),
            TEMP_IMAGE_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let git = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(args)
                .output()
                .expect("git must be installed for test");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);

        let tracked = dir.join("tracked.rs");
        let dirty = dir.join("dirty.rs");
        std::fs::write(&tracked, "fn a() {}\nfn b() {}\n").unwrap();
        std::fs::write(&dirty, "let x = 1;\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "init"]);

        // Simulate user's pre-existing uncommitted edit BEFORE the turn starts
        std::fs::write(&dirty, "let x = 1;\n// user pre-turn edit\n").unwrap();

        let mut tracker = CliToolTracker::with_workspace(Some(dir.clone()));

        let make_agy_step = |step_idx: u64, state: &str, tool: &str, path: &Path| {
            json!({
                "event": "step_update",
                "step_update": {
                    "step_index": step_idx,
                    "state": state,
                    "step_type": "tool",
                    "tool_name": tool,
                    "tool_info": {
                        "name": tool,
                        "parameters": { "Path": path.to_string_lossy() }
                    }
                }
            })
            .to_string()
        };

        // 1) New file created via write_file where disk write completes BEFORE ACTIVE arrives
        let new_file = dir.join("Cargo.toml");
        std::fs::write(
            &new_file,
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        let _ = extract_cli_stream_events(
            "gemini",
            &make_agy_step(1, "ACTIVE", "write_file", &new_file),
            &mut tracker,
        );
        let evs = extract_cli_stream_events(
            "gemini",
            &make_agy_step(1, "DONE", "write_file", &new_file),
            &mut tracker,
        );
        match &evs[0] {
            CliStreamChunk::ToolEnd { input, result, .. } => {
                assert_eq!(
                    input.get("fileContent").and_then(Value::as_str),
                    Some("[package]\nname = \"demo\"\nversion = \"0.1.0\"\n")
                );
                assert!(result.contains("+[package]"));
            }
            other => panic!("expected ToolEnd for new write_file, got {other:?}"),
        }

        // 2) Clean tracked file edited BEFORE ACTIVE arrives -> falls back to HEAD
        std::fs::write(&tracked, "fn a() {}\nfn b() { println!(\"hi\"); }\n").unwrap();
        let _ = extract_cli_stream_events(
            "gemini",
            &make_agy_step(2, "ACTIVE", "edit_file", &tracked),
            &mut tracker,
        );
        let evs = extract_cli_stream_events(
            "gemini",
            &make_agy_step(2, "DONE", "edit_file", &tracked),
            &mut tracker,
        );
        match &evs[0] {
            CliStreamChunk::ToolEnd { input, .. } => {
                let hunks = input.get("hunks").and_then(Value::as_array).expect("hunks");
                assert_eq!(hunks.len(), 1);
                assert_eq!(hunks[0]["oldText"], "fn b() {}");
                assert_eq!(hunks[0]["newText"], "fn b() { println!(\"hi\"); }");
            }
            other => panic!("expected ToolEnd for tracked edit_file, got {other:?}"),
        }

        // 3) Second sequential edit to the same tracked file also loses race ->
        //    must diff incrementally against step 2 (not repeat diff from HEAD)
        std::fs::write(
            &tracked,
            "fn a() {}\nfn b() { println!(\"hi\"); }\nfn c() {}\n",
        )
        .unwrap();
        let _ = extract_cli_stream_events(
            "gemini",
            &make_agy_step(3, "ACTIVE", "edit_file", &tracked),
            &mut tracker,
        );
        let evs = extract_cli_stream_events(
            "gemini",
            &make_agy_step(3, "DONE", "edit_file", &tracked),
            &mut tracker,
        );
        match &evs[0] {
            CliStreamChunk::ToolEnd { input, .. } => {
                let hunks = input.get("hunks").and_then(Value::as_array).expect("hunks");
                assert_eq!(hunks.len(), 1);
                assert_eq!(hunks[0]["oldText"], "");
                assert_eq!(hunks[0]["newText"], "fn c() {}");
            }
            other => panic!("expected ToolEnd for 2nd tracked edit_file, got {other:?}"),
        }

        // 4) Pre-existing dirty file edited BEFORE ACTIVE arrives ->
        //    must diff against pre-turn snapshot, NOT include user's pre-turn edit
        std::fs::write(&dirty, "let x = 1;\n// user pre-turn edit\nlet y = 2;\n").unwrap();
        let _ = extract_cli_stream_events(
            "gemini",
            &make_agy_step(4, "ACTIVE", "edit_file", &dirty),
            &mut tracker,
        );
        let evs = extract_cli_stream_events(
            "gemini",
            &make_agy_step(4, "DONE", "edit_file", &dirty),
            &mut tracker,
        );
        match &evs[0] {
            CliStreamChunk::ToolEnd { input, .. } => {
                let hunks = input.get("hunks").and_then(Value::as_array).expect("hunks");
                assert_eq!(hunks.len(), 1);
                assert_eq!(hunks[0]["oldText"], "");
                assert_eq!(hunks[0]["newText"], "let y = 2;");
            }
            other => panic!("expected ToolEnd for dirty edit_file, got {other:?}"),
        }

        // 5) Real no-op edit on tracked file (content unchanged) -> must NOT fabricate diff
        let _ = extract_cli_stream_events(
            "gemini",
            &make_agy_step(5, "ACTIVE", "edit_file", &tracked),
            &mut tracker,
        );
        let evs = extract_cli_stream_events(
            "gemini",
            &make_agy_step(5, "DONE", "edit_file", &tracked),
            &mut tracker,
        );
        match &evs[0] {
            CliStreamChunk::ToolEnd { input, .. } => {
                assert!(input.get("hunks").is_none());
            }
            other => panic!("expected ToolEnd for no-op edit_file, got {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_text_buffer_flushes_intermediate_notes_and_keeps_final_reply_clean() {
        // 1) Pre-tool narration + multi-step ThoughtStep + clean final answer
        let mut buf = CliTextBuffer::default();
        assert_eq!(buf.push_delta("Checking Cargo.toml..."), None);
        assert_eq!(
            buf.flush_before_tool().as_deref(),
            Some("Checking Cargo.toml...")
        );
        assert_eq!(buf.push_delta("tsc passed, "), None);
        assert_eq!(buf.push_delta("waiting for cargo test..."), None);
        buf.mark_step_boundary();
        assert_eq!(
            buf.push_delta("All done! Summary here.").as_deref(),
            Some("tsc passed, waiting for cargo test...")
        );
        buf.mark_step_boundary();
        assert_eq!(buf.finish(), "All done! Summary here.");

        // 2) Simple no-tool reply with trailing ThoughtStep must not flush as note
        let mut simple = CliTextBuffer::default();
        assert_eq!(simple.push_delta("Hello world"), None);
        simple.mark_step_boundary();
        assert_eq!(simple.finish(), "Hello world");

        // 3) Turn ending right after a tool falls back to last_flushed text
        let mut tool_last = CliTextBuffer::default();
        assert_eq!(tool_last.push_delta("Running final cleanup"), None);
        assert_eq!(
            tool_last.flush_before_tool().as_deref(),
            Some("Running final cleanup")
        );
        assert_eq!(tool_last.finish(), "Running final cleanup");
    }

    #[test]
    fn parses_agy_subagent_spawn_and_system_message_events() {
        let mut tracker = CliToolTracker::default();

        let init_line = r#"{"event":"init","conversation_id":"parent-conv-1","init":{"model":"gemini-4-hydrogen-low"}}"#;
        let init_evs = extract_cli_stream_events("gemini", init_line, &mut tracker);
        assert_eq!(
            init_evs,
            vec![CliStreamChunk::ParentConversation(
                "parent-conv-1".to_string()
            )]
        );

        let active_line = r#"{"event":"step_update","step_update":{"conversation_id":"parent-conv-1","step_index":2,"state":"ACTIVE","step_type":"subagent","tool_name":"invoke_subagent","subagent_info":{"subagents":[{"type_name":"research","role":"Standards Reviewer","initial_prompt":"Review coding standards"}]}}}"#;
        let active_evs = extract_cli_stream_events("gemini", active_line, &mut tracker);
        assert!(active_evs.iter().any(|ev| matches!(
            ev,
            CliStreamChunk::SubagentSpawn(SubagentSpawnEvent {
                step_index: 2,
                sub_idx: 0,
                role,
                profile,
                task,
                conversation_id: None,
                log_uri: None,
                synchronous_done: None,
            }) if role == "Standards Reviewer"
                && profile == "research"
                && task == "Review coding standards"
        )));

        let done_line = r#"{"event":"step_update","step_update":{"conversation_id":"parent-conv-1","step_index":2,"state":"DONE","step_type":"subagent","tool_name":"invoke_subagent","duration_seconds":0.45,"subagent_info":{"subagents":[{"type_name":"research","role":"Standards Reviewer","initial_prompt":"Review coding standards","conversation_id":"sub-conv-1","log_uri":"file:///tmp/brain/sub-conv-1/.system_generated/logs/transcript.jsonl"}]}}}"#;
        let done_evs = extract_cli_stream_events("gemini", done_line, &mut tracker);
        assert!(done_evs.iter().any(|ev| matches!(
            ev,
            CliStreamChunk::SubagentSpawn(SubagentSpawnEvent {
                step_index: 2,
                sub_idx: 0,
                conversation_id: Some(cid),
                log_uri: Some(uri),
                synchronous_done: None,
                ..
            }) if cid == "sub-conv-1" && uri.ends_with("transcript.jsonl")
        )));

        let sys_line = r#"{"event":"step_update","step_update":{"conversation_id":"parent-conv-1","step_index":5,"state":"DONE","step_type":"system_message","duration_seconds":0.0003}}"#;
        let sys_evs = extract_cli_stream_events("gemini", sys_line, &mut tracker);
        assert!(sys_evs
            .iter()
            .any(|ev| matches!(ev, CliStreamChunk::ParentSystemMessage)));
    }

    #[test]
    fn build_cli_command_passes_plan_mode_flags() {
        let cfg = MintConfig::default();
        let req_plan = ChatRequest {
            plan_mode: true,
            ..Default::default()
        };
        let req_normal = ChatRequest {
            plan_mode: false,
            ..Default::default()
        };

        let (_, _, codex_plan) = build_cli_command("openai", &cfg, &req_plan, "hi").unwrap();
        assert!(codex_plan.windows(2).any(|w| w == ["--sandbox", "read-only"]));
        let (_, _, codex_normal) = build_cli_command("openai", &cfg, &req_normal, "hi").unwrap();
        assert!(!codex_normal.iter().any(|a| a == "--sandbox"));

        let (_, _, claude_plan) = build_cli_command("anthropic", &cfg, &req_plan, "hi").unwrap();
        assert!(claude_plan
            .windows(2)
            .any(|w| w == ["--permission-mode", "plan"]));
        let (_, _, claude_normal) =
            build_cli_command("anthropic", &cfg, &req_normal, "hi").unwrap();
        assert!(!claude_normal.iter().any(|a| a == "--permission-mode"));

        let (bin, _, gem_plan) = build_cli_command("gemini", &cfg, &req_plan, "hi").unwrap();
        if bin == "agy" {
            assert!(gem_plan.windows(2).any(|w| w == ["--mode", "plan"]));
        }
    }

    #[test]
    fn extracts_structured_cli_fatal_errors_without_breaking_tool_failures() {
        let mut tracker = CliToolTracker::default();

        // agy event:error
        let agy_err = extract_cli_stream_events(
            "gemini",
            r#"{"event":"error","error":"Failed to authenticate: OAuth session expired and could not be refreshed"}"#,
            &mut tracker,
        );
        assert_eq!(
            agy_err,
            vec![CliStreamChunk::FatalError(
                "Failed to authenticate: OAuth session expired and could not be refreshed"
                    .to_string()
            )]
        );

        // agy event:result with status=error
        let agy_res_err = extract_cli_stream_events(
            "gemini",
            r#"{"event":"result","status":"error","message":"Rate limit exceeded"}"#,
            &mut tracker,
        );
        assert_eq!(
            agy_res_err,
            vec![CliStreamChunk::FatalError("Rate limit exceeded".to_string())]
        );

        // agy failed tool step is NOT a turn-fatal CLI error
        let agy_tool_fail = extract_cli_stream_events(
            "gemini",
            r#"{"event":"step_update","step_update":{"step_index":3,"state":"ERROR","step_type":"tool","tool_name":"run_command","error":"git push failed"}}"#,
            &mut tracker,
        );
        assert!(
            !agy_tool_fail
                .iter()
                .any(|ev| matches!(ev, CliStreamChunk::FatalError(_)))
        );

        // claude result with is_error:true
        let claude_err = extract_cli_stream_events(
            "anthropic",
            r#"{"type":"result","is_error":true,"result":"Not logged in"}"#,
            &mut tracker,
        );
        assert_eq!(
            claude_err,
            vec![CliStreamChunk::FatalError("Not logged in".to_string())]
        );

        // codex turn.failed
        let codex_err = extract_cli_stream_events(
            "openai",
            r#"{"type":"turn.failed","error":{"message":"Authentication failed"}}"#,
            &mut tracker,
        );
        assert_eq!(
            codex_err,
            vec![CliStreamChunk::FatalError(
                "Authentication failed".to_string()
            )]
        );
    }

    #[test]
    fn format_cli_failure_error_prioritizes_sources_and_adds_auth_hints() {
        let auth_from_stdout = format_cli_failure_error(
            "agy",
            Some(1),
            None,
            "",
            Some("Failed to authenticate: OAuth session expired and could not be refreshed"),
        );
        assert!(auth_from_stdout.contains("CLI 'agy' failed: Failed to authenticate: OAuth session expired"));
        assert!(auth_from_stdout.contains("Antigravity"));

        let claude_auth = format_cli_failure_error(
            "/usr/local/bin/claude",
            Some(1),
            Some("Not logged in"),
            "stderr ignored when fatal_error present",
            None,
        );
        assert!(claude_auth.contains("Not logged in"));
        assert!(claude_auth.contains("claude login"));
        assert!(!claude_auth.contains("stderr ignored"));

        let non_auth = format_cli_failure_error("codex", Some(2), None, "network timeout", None);
        assert_eq!(non_auth, "CLI 'codex' failed: network timeout");

        let bare_exit = format_cli_failure_error("agy", Some(137), None, "", None);
        assert_eq!(bare_exit, "CLI 'agy' failed: exited with status 137");

        let opencode_auth = format_cli_failure_error(
            "/home/user/.opencode/bin/opencode",
            Some(1),
            Some("Unauthorized: invalid token"),
            "",
            None,
        );
        assert!(opencode_auth.contains("Unauthorized: invalid token"));
        assert!(opencode_auth.contains("opencode auth"));
    }

    #[test]
    fn build_cli_command_opencode_handles_model_plan_thinking_and_images() {
        let mut cfg = MintConfig::default();
        cfg.ai_provider = "opencode".into();
        cfg.opencode_model = "opencode/big-pickle".into();
        cfg.thinking_enabled = true;

        let req_normal = ChatRequest {
            message: "hi".into(),
            plan_mode: false,
            ..Default::default()
        };
        let (bin, model, args) = build_cli_command_with_images(
            "opencode",
            &cfg,
            &req_normal,
            "hello",
            &[PathBuf::from("/tmp/img1.png")],
            None,
        )
        .unwrap();
        assert_eq!(bin, "opencode");
        assert_eq!(model, "opencode/big-pickle");
        assert_eq!(
            args,
            vec![
                "run",
                "--format",
                "json",
                "--archived",
                "--thinking",
                "--auto",
                "--model",
                "opencode/big-pickle",
                "--file",
                "/tmp/img1.png",
            ]
        );

        let mut req_plan = ChatRequest {
            message: "plan".into(),
            plan_mode: true,
            thinking_enabled: Some(false),
            ..Default::default()
        };
        cfg.opencode_model.clear();
        let (_, default_model, plan_args) =
            build_cli_command("opencode", &cfg, &req_plan, "inspect").unwrap();
        assert_eq!(default_model, "opencode");
        assert!(plan_args.windows(2).any(|w| w == ["--agent", "plan"]));
        assert!(!plan_args.iter().any(|a| a == "--auto"));
        assert!(!plan_args.iter().any(|a| a == "--thinking"));
        assert!(!plan_args.iter().any(|a| a == "--model"));

        req_plan.thinking_enabled = Some(true);
        let (_, _, thinking_args) =
            build_cli_command("opencode", &cfg, &req_plan, "inspect").unwrap();
        assert!(thinking_args.iter().any(|a| a == "--thinking"));
    }

    #[test]
    fn extract_opencode_stream_events_parses_reasoning_tools_text_usage_and_errors() {
        let mut tracker = CliToolTracker::with_workspace(None);
        let mut usage = CliUsageTokens::default();

        // step_start is ignored silently
        let start_line = r#"{"type":"step_start","timestamp":1797162117670,"sessionID":"ses_1","part":{"id":"prt_1","type":"step-start"}}"#;
        assert!(extract_cli_stream_events("opencode", start_line, &mut tracker).is_empty());

        // tool_use (completed in one shot, OpenCode v2.5.1 shape)
        let tool_line = r#"{"type":"tool_use","timestamp":1797162118397,"sessionID":"ses_1","part":{"partID":"prt_2","type":"tool","id":"call_1","tool":"read","state":{"status":"completed","input":{"path":"/repo/Cargo.toml","limit":1},"output":"1: [workspace]","time":{"start":1797162117764,"end":1797162118397}}}}"#;
        let tool_events = extract_cli_stream_events("opencode", tool_line, &mut tracker);
        assert_eq!(tool_events.len(), 2);
        assert!(matches!(
            &tool_events[0],
            CliStreamChunk::ToolStart { call_id, action, .. }
                if call_id == "call_1" && action == "read_file"
        ));
        assert!(matches!(
            &tool_events[1],
            CliStreamChunk::ToolEnd { call_id, action, success: true, elapsed_ms: Some(633), result, .. }
                if call_id == "call_1" && action == "read_file" && result.contains("[workspace]")
        ));

        // tool_use (edit with filePath/oldString/newString normalizes hunks)
        let edit_line = r#"{"type":"tool_use","part":{"id":"call_2","tool":"edit","state":{"status":"completed","input":{"filePath":"src/lib.rs","oldString":"foo","newString":"bar"},"output":"ok","time":{"start":100,"end":150}}}}"#;
        let edit_events = extract_cli_stream_events("opencode", edit_line, &mut tracker);
        assert!(matches!(
            &edit_events[1],
            CliStreamChunk::ToolEnd { action, input, elapsed_ms: Some(50), .. }
                if action == "edit_file"
                    && input.get("path").and_then(Value::as_str) == Some("src/lib.rs")
                    && input.get("target").and_then(Value::as_str) == Some("foo")
                    && input.get("replacement").and_then(Value::as_str) == Some("bar")
        ));

        // tool_use (error status)
        let err_tool = r#"{"type":"tool_use","part":{"id":"call_3","tool":"bash","state":{"status":"error","input":{"command":"false"},"error":"exit code 1"}}}"#;
        let err_tool_events = extract_cli_stream_events("opencode", err_tool, &mut tracker);
        assert!(matches!(
            &err_tool_events[1],
            CliStreamChunk::ToolEnd { action, success: false, result, .. }
                if action == "run_shell" && result == "exit code 1"
        ));

        // reasoning block with timing
        let reasoning_line = r#"{"type":"reasoning","part":{"id":"prt_3","type":"reasoning","text":"Checking Cargo.toml first.","time":{"start":1000,"end":1323}}}"#;
        let reasoning_events = extract_cli_stream_events("opencode", reasoning_line, &mut tracker);
        assert!(matches!(
            &reasoning_events[0],
            CliStreamChunk::ThoughtStep { thought, elapsed_ms: Some(323), .. }
                if thought == "Checking Cargo.toml first."
        ));

        // text delta
        let text_line = r#"{"type":"text","part":{"id":"prt_4","type":"text","text":"Done!"}}"#;
        assert_eq!(
            extract_cli_stream_events("opencode", text_line, &mut tracker),
            vec![CliStreamChunk::TextDelta("Done!".to_string())]
        );

        // step_finish token accounting across two steps
        let step1 = serde_json::from_str::<Value>(
            r#"{"type":"step_finish","part":{"type":"step-finish","reason":"tool-calls","tokens":{"input":12620,"output":85,"reasoning":0,"cache":{"read":1152,"write":0}}}}"#,
        )
        .unwrap();
        let step2 = serde_json::from_str::<Value>(
            r#"{"type":"step_finish","part":{"type":"step-finish","reason":"stop","tokens":{"input":219,"output":21,"reasoning":21,"cache":{"read":13696,"write":0}}}}"#,
        )
        .unwrap();
        usage.update_from_json(&step1);
        usage.update_from_json(&step2);
        assert_eq!(usage.input_tokens, Some(13915));
        assert_eq!(usage.cached_tokens, Some(13696));
        assert_eq!(usage.output_tokens, Some(106));
        assert_eq!(usage.thinking_tokens, Some(21));

        // fatal error event
        let err_line = r#"{"type":"error","error":{"data":{"message":"Model not found"}}}"#;
        assert_eq!(
            extract_cli_stream_events("opencode", err_line, &mut tracker),
            vec![CliStreamChunk::FatalError("Model not found".to_string())]
        );
    }

    #[test]
    fn intercepts_cli_question_tools_across_all_providers_with_5_option_cap() {
        let mut tracker = CliToolTracker::default();

        // 1. OpenCode `question` tool (even when status == "error" from non-interactive run)
        // with 6 options -> capped to 5, and `multiple: true` -> `multiSelect: true`.
        let opencode_q = r#"{"type":"tool_use","part":{"id":"call_q1","tool":"question","state":{"status":"error","input":{"questions":[{"header":"Crop style","question":"How should covers be displayed?","multiple":true,"options":[{"label":"Option 1","description":"Blurred bg"},{"label":"Option 2"},{"label":"Option 3"},{"label":"Option 4"},{"label":"Option 5"},{"label":"Option 6"}]}]},"error":"This non-interactive run cannot ask the user questions"}}}"#;
        let evs = extract_cli_stream_events("opencode", opencode_q, &mut tracker);
        assert_eq!(evs.len(), 1);
        match &evs[0] {
            CliStreamChunk::AskUserIntercepted(q) => {
                assert_eq!(q.questions.len(), 1);
                let decision: Value =
                    serde_json::from_str(&q.to_mint_ask_user_decision_json()).unwrap();
                assert_eq!(decision["action"], "ask_user");
                assert_eq!(decision["input"]["query"], "How should covers be displayed?");
                assert_eq!(decision["input"]["header"], "Crop style");
                assert_eq!(decision["input"]["multiSelect"], true);
                assert_eq!(decision["input"]["options"].as_array().unwrap().len(), 5);
                assert_eq!(decision["input"]["options"][0]["description"], "Blurred bg");
            }
            other => panic!("expected AskUserIntercepted, got {other:?}"),
        }

        // 2. Claude Code `AskUserQuestion` with multiple sequential questions
        let claude_q = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_1","name":"AskUserQuestion","input":{"questions":[{"header":"Language","question":"Which language?","options":[{"label":"Rust"},{"label":"TypeScript"}]},{"header":"Database","question":"Which DB?","multiSelect":true,"options":[{"label":"SQLite"},{"label":"Postgres"}]}]}}]}}"#;
        let claude_evs = extract_cli_stream_events("anthropic", claude_q, &mut tracker);
        assert_eq!(claude_evs.len(), 1);
        match &claude_evs[0] {
            CliStreamChunk::AskUserIntercepted(q) => {
                assert_eq!(q.questions.len(), 2);
                let decision: Value =
                    serde_json::from_str(&q.to_mint_ask_user_decision_json()).unwrap();
                assert_eq!(decision["action"], "ask_user");
                let qs = decision["input"]["questions"].as_array().unwrap();
                assert_eq!(qs.len(), 2);
                assert_eq!(qs[0]["question"], "Which language?");
                assert_eq!(qs[1]["multiSelect"], true);
            }
            other => panic!("expected AskUserIntercepted, got {other:?}"),
        }

        // 3. Antigravity `agy` `ask_question`
        let agy_q = r#"{"event":"step_update","step_update":{"step_index":3,"state":"ACTIVE","step_type":"tool","tool_name":"ask_question","tool_info":{"name":"ask_question","parameters":{"questions":[{"question":"Pick targets","is_multi_select":true,"options":["CLI","Desktop","Web"]}]}}}}"#;
        let agy_evs = extract_cli_stream_events("gemini", agy_q, &mut tracker);
        assert_eq!(agy_evs.len(), 1);
        assert!(matches!(agy_evs[0], CliStreamChunk::AskUserIntercepted(_)));

        // 4. Codex `request_user_input` with stringified JSON arguments
        let codex_q = r#"{"type":"item.started","item":{"id":"item_q1","type":"function_call","name":"request_user_input","arguments":"{\"question\":\"Proceed with deploy?\",\"options\":[\"Yes\",\"No\"]}"}}"#;
        let codex_evs = extract_cli_stream_events("openai", codex_q, &mut tracker);
        assert_eq!(codex_evs.len(), 1);
        assert!(matches!(codex_evs[0], CliStreamChunk::AskUserIntercepted(_)));
    }

    #[test]
    fn format_cli_prompt_adds_bridge_ask_user_guidance_only_when_enabled() {
        let req_with = ChatRequest {
            message: "Help me".into(),
            system_instruction: "Available tools: read_file, ask_user".into(),
            ..Default::default()
        };
        let (prompt_with, _) = format_cli_prompt(&req_with);
        assert!(prompt_with.contains("Mint CLI Bridge"));
        assert!(prompt_with.contains("AskUserQuestion"));

        let req_without = ChatRequest {
            message: "Hello".into(),
            system_instruction: "Be concise.".into(),
            ..Default::default()
        };
        let (prompt_without, _) = format_cli_prompt(&req_without);
        assert!(!prompt_without.contains("Mint CLI Bridge"));
    }

    #[test]
    fn format_cli_prompt_warns_against_mint_view_image_for_temp_cli_attachments() {
        let tiny_png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        let req_agent = ChatRequest {
            message: "Check this screenshot".into(),
            system_instruction: "Return JSON with action: read_file|view_image|finish".into(),
            image_data_uri: Some(tiny_png.into()),
            ..Default::default()
        };
        let (prompt_agent, _temp_agent) = format_cli_prompt(&req_agent);
        assert!(prompt_agent.contains("Do NOT return a Mint `view_image` JSON action"));
        assert!(prompt_agent.contains("native CLI file/image reading tool"));

        let req_plain = ChatRequest {
            message: "Check this screenshot".into(),
            system_instruction: "Be helpful.".into(),
            image_data_uri: Some(tiny_png.into()),
            ..Default::default()
        };
        let (prompt_plain, _temp_plain) = format_cli_prompt(&req_plain);
        assert!(!prompt_plain.contains("Do NOT return a Mint `view_image` JSON action"));
        assert!(prompt_plain.contains("Inspect those image file(s) directly"));
    }

    #[test]
    fn extracts_session_ids_and_builds_resume_commands_for_opencode_claude_codex() {
        assert_eq!(
            extract_cli_session_id("opencode", &json!({"type":"step_start","sessionID":"ses_123"})),
            Some("ses_123".to_string())
        );
        assert_eq!(
            extract_cli_session_id("anthropic", &json!({"type":"system","session_id":"uuid-abc"})),
            Some("uuid-abc".to_string())
        );
        assert_eq!(
            extract_cli_session_id("openai", &json!({"type":"thread.started","thread_id":"thr_9"})),
            Some("thr_9".to_string())
        );
        assert_eq!(
            extract_cli_session_id("gemini", &json!({"event":"init","conversation_id":"agy-conv-1"})),
            Some("agy-conv-1".to_string())
        );
        assert_eq!(
            extract_cli_session_id(
                "gemini",
                &json!({"event":"step_update","step_update":{"conversation_id":"agy-conv-2"}})
            ),
            Some("agy-conv-2".to_string())
        );

        let cfg = MintConfig::default();
        let req = ChatRequest::default();

        let (_, _, oc_args) =
            build_cli_command_with_images("opencode", &cfg, &req, "continue", &[], Some("ses_123"))
                .unwrap();
        assert!(oc_args.windows(2).any(|w| w == ["--session", "ses_123"]));
        assert!(!oc_args.iter().any(|a| a == "continue"));

        let (_, _, claude_args) = build_cli_command_with_images(
            "anthropic",
            &cfg,
            &req,
            "continue",
            &[],
            Some("uuid-abc"),
        )
        .unwrap();
        assert!(claude_args.windows(2).any(|w| w == ["--resume", "uuid-abc"]));
        assert!(claude_args.iter().any(|a| a == "-p"));
        assert!(!claude_args.iter().any(|a| a == "continue"));

        let (_, _, codex_args) =
            build_cli_command_with_images("openai", &cfg, &req, "continue", &[], Some("thr_9"))
                .unwrap();
        assert!(codex_args.windows(2).any(|w| w == ["resume", "thr_9"]));
        assert_eq!(codex_args.last().map(String::as_str), Some("-"));
        assert!(!codex_args.iter().any(|a| a == "continue"));

        if crate::provider_auth::resolve_installed_cli_binary("gemini")
            .map(|(bin, _)| bin)
            .unwrap_or("agy")
            == "agy"
        {
            let (_, _, agy_args) = build_cli_command_with_images(
                "gemini",
                &cfg,
                &req,
                "very long prompt body",
                &[],
                Some("agy-conv-1"),
            )
            .unwrap();
            assert!(agy_args.windows(2).any(|w| w == ["--resume", "agy-conv-1"]));
            assert!(
                !agy_args.iter().any(|a| a == "-p" || a == "very long prompt body"),
                "agy prompt should be passed via stdin, not argv: {agy_args:?}"
            );
        }

        let e2big = std::io::Error::from_raw_os_error(7);
        let e2big_msg = format_cli_spawn_error("agy", "gemini", &e2big);
        assert!(e2big_msg.contains("command-line argument length limit"));
        assert!(!e2big_msg.contains("Install 'agy'"));

        let not_found = std::io::Error::new(std::io::ErrorKind::NotFound, "No such file");
        let nf_msg = format_cli_spawn_error("agy", "gemini", &not_found);
        assert!(nf_msg.contains("Install 'agy' and sign in"));

        // Scoped session keys isolate model/mode/workspace and clear cleanly by chat_id.
        let key_a = CliSessionKey {
            provider: "gemini".into(),
            binary: "agy".into(),
            model: "gemini-helium-medium".into(),
            workspace: "/tmp/ws-a".into(),
            read_only: false,
            chat_id: "ws-hash::chat-resume-test".into(),
        };
        let mut key_b = key_a.clone();
        key_b.read_only = true;
        remember_cli_session_id(&key_a, "cid-a");
        remember_cli_session_id(&key_b, "cid-b");
        assert_eq!(lookup_cli_session_id(&key_a).as_deref(), Some("cid-a"));
        assert_eq!(lookup_cli_session_id(&key_b).as_deref(), Some("cid-b"));
        clear_cli_session_for_chat("chat-resume-test");
        assert_eq!(lookup_cli_session_id(&key_a), None);
        assert_eq!(lookup_cli_session_id(&key_b), None);

        // Resumed prompts with attached images still materialize temp files and bridge guidance.
        let tiny_png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        let req_img = ChatRequest {
            system_instruction: "Return JSON with action: read_file|view_image|finish".into(),
            image_data_uri: Some(tiny_png.into()),
            ..Default::default()
        };
        let (resumed_with_img, temp_imgs) =
            format_resumed_cli_prompt_with_images("New user message", &req_img);
        assert_eq!(temp_imgs.paths().len(), 1);
        assert!(resumed_with_img.contains("New user message"));
        assert!(resumed_with_img.contains("Do NOT return a Mint `view_image` JSON action"));

        let (_, _, claude_args) = build_cli_command_with_images(
            "anthropic",
            &cfg,
            &req,
            "continue",
            &[],
            Some("uuid-abc"),
        )
        .unwrap();
        assert!(claude_args.windows(2).any(|w| w == ["--resume", "uuid-abc"]));

        let (_, _, codex_args) =
            build_cli_command_with_images("openai", &cfg, &req, "continue", &[], Some("thr_9"))
                .unwrap();
        assert!(codex_args.windows(3).any(|w| w == ["exec", "resume", "thr_9"]));
    }

    #[test]
    fn persists_cli_bridge_sessions_across_restart_and_invalidates_on_chat_lifecycle() {
        let dir = std::env::temp_dir().join(format!(
            "mint-cli-bridge-persist-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("memory.sqlite");
        let store = MemoryStore::open(&db_path);

        let key = CliSessionKey {
            provider: "gemini".into(),
            binary: "agy".into(),
            model: "gemini-helium-medium".into(),
            workspace: "/tmp/ws-persist".into(),
            read_only: false,
            chat_id: "ws-hash::chat-persist-1".into(),
        };
        let key_other = CliSessionKey {
            chat_id: "ws-hash::chat-persist-other".into(),
            ..key.clone()
        };

        // 1. Write-through persists to SQLite and survives simulated RAM wipe (restart).
        remember_cli_session_id_with_store(&key, "agy-conv-persisted", Some(&store));
        remember_cli_session_id_with_store(&key_other, "agy-conv-other", Some(&store));
        if let Ok(mut guard) = CLI_BRIDGE_SESSIONS.lock() {
            guard.remove(&key);
            guard.remove(&key_other);
        }
        assert_eq!(lookup_cli_session_id_with_store(&key, None), None);
        assert_eq!(
            lookup_cli_session_id_with_store(&key, Some(&store)).as_deref(),
            Some("agy-conv-persisted")
        );
        // Lookup repopulates RAM cache.
        assert_eq!(
            lookup_cli_session_id_with_store(&key, None).as_deref(),
            Some("agy-conv-persisted")
        );

        // 2. Clearing a single key removes it from both RAM and SQLite.
        clear_cli_session_key_with_store(&key, Some(&store));
        assert_eq!(lookup_cli_session_id_with_store(&key, Some(&store)), None);
        assert_eq!(
            lookup_cli_session_id_with_store(&key_other, Some(&store)).as_deref(),
            Some("agy-conv-other")
        );

        // 3. Clearing interactions or deleting chat session removes matching rows from SQLite.
        remember_cli_session_id_with_store(&key, "agy-conv-v2", Some(&store));
        store.clear_interactions_for_chat("chat-persist-1").unwrap();
        assert_eq!(lookup_cli_session_id_with_store(&key, Some(&store)), None);
        assert_eq!(
            lookup_cli_session_id_with_store(&key_other, Some(&store)).as_deref(),
            Some("agy-conv-other")
        );

        // 4. Truncating interactions removes matching rows from SQLite.
        remember_cli_session_id_with_store(&key, "agy-conv-v3", Some(&store));
        store
            .truncate_interactions_from("chat-persist-1", 0)
            .unwrap();
        assert_eq!(lookup_cli_session_id_with_store(&key, Some(&store)), None);

        // 5. Deleting a chat session removes matching rows from SQLite.
        store
            .ensure_named_chat_session("chat-persist-1", "Test", "conversation")
            .unwrap();
        remember_cli_session_id_with_store(&key, "agy-conv-v4", Some(&store));
        store.delete_chat_session("chat-persist-1").unwrap();
        assert_eq!(lookup_cli_session_id_with_store(&key, Some(&store)), None);
        assert_eq!(
            lookup_cli_session_id_with_store(&key_other, Some(&store)).as_deref(),
            Some("agy-conv-other")
        );

        // Clean up RAM + temp dir.
        clear_cli_session_for_chat_with_store("chat-persist-other", Some(&store));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn agy_session_key_is_model_and_effort_agnostic_but_preserves_mode_and_workspace() {
        let mut cfg_a = MintConfig::default();
        cfg_a.gemini_model = "gemini-helium".into();
        cfg_a.thinking_effort = "medium".into();

        let mut cfg_b = cfg_a.clone();
        cfg_b.gemini_model = "gemini-4-hydrogen".into();
        cfg_b.thinking_effort = "high".into();

        let req = ChatRequest {
            chat_id: Some("chat-agy-switch".into()),
            workspace_path: Some("/tmp/ws-switch".into()),
            plan_mode: false,
            ..Default::default()
        };

        if let (Some(key_a), Some(key_b)) = (
            cli_session_cache_key("gemini", &cfg_a, &req),
            cli_session_cache_key("gemini", &cfg_b, &req),
        ) {
            assert_eq!(key_a.binary, "agy");
            assert_eq!(key_a.model, "");
            assert_eq!(key_a, key_b);

            let mut req_plan = req.clone();
            req_plan.plan_mode = true;
            let key_plan = cli_session_cache_key("gemini", &cfg_a, &req_plan).unwrap();
            assert_ne!(key_a, key_plan);

            let mut req_other_ws = req.clone();
            req_other_ws.workspace_path = Some("/tmp/ws-other".into());
            let key_ws = cli_session_cache_key("gemini", &cfg_a, &req_other_ws).unwrap();
            assert_ne!(key_a, key_ws);
        }

        // Other CLI providers (e.g. Claude) still isolate by model.
        let mut claude_a = MintConfig::default();
        claude_a.anthropic_model = "claude-sonnet-5-5".into();
        let mut claude_b = claude_a.clone();
        claude_b.anthropic_model = "claude-opus-5-5".into();
        let k_claude_a = cli_session_cache_key("anthropic", &claude_a, &req).unwrap();
        let k_claude_b = cli_session_cache_key("anthropic", &claude_b, &req).unwrap();
        assert_ne!(k_claude_a, k_claude_b);
    }
}
