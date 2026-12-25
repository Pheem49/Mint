//! CLI session ID cache (in-memory + SQLite read/write-through via `MemoryStore`).

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use serde_json::Value;

use super::persistent_agy::{evict_persistent_agy_session, evict_persistent_agy_sessions_for_chat};
use crate::memory::CliBridgeSessionKey as CliSessionKey;
use crate::{ChatRequest, MemoryStore, MintConfig};

/// Tracks the most recent external CLI session ID per [`CliSessionKey`] in RAM
/// as a read/write-through cache backed by `MemoryStore` (`cli_bridge_sessions`
/// SQLite table) so follow-up steps, follow-up turns, and server/TUI restarts
/// can resume the CLI's native session (`agy --resume`, `opencode --session`,
/// `claude --resume`, `codex exec resume`) and preserve its KV cache.
pub(super) static CLI_BRIDGE_SESSIONS: LazyLock<Mutex<HashMap<CliSessionKey, String>>> =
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

pub(super) fn cli_session_cache_key(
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

pub(super) fn remember_cli_session_id_with_store(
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

pub(super) fn remember_cli_session_id(key: &CliSessionKey, session_id: &str) {
    let store = default_session_store();
    remember_cli_session_id_with_store(key, session_id, store.as_ref());
}

pub(super) fn lookup_cli_session_id_with_store(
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

pub(super) fn lookup_cli_session_id(key: &CliSessionKey) -> Option<String> {
    let store = default_session_store();
    lookup_cli_session_id_with_store(key, store.as_ref())
}

/// How much of the conversation a resumed session is caught up with.
const MISSED_TURNS_LIMIT: usize = 6;
const MISSED_TURN_MAX_CHARS: usize = 1500;

/// Prefixes `resume_prompt` with what was said since the session last answered,
/// for turns that went to another model or session.
pub(super) fn with_missed_turns(key: &CliSessionKey, resume_prompt: &str) -> String {
    let turns = default_session_store()
        .and_then(|store| {
            store
                .turns_missed_by_cli_bridge_session(key, MISSED_TURNS_LIMIT)
                .ok()
        })
        .unwrap_or_default();
    if turns.is_empty() {
        return resume_prompt.to_string();
    }
    let clip = |text: &str| crate::orchestration::truncate_for_context(text, MISSED_TURN_MAX_CHARS);
    let transcript = turns
        .iter()
        .map(|(user, reply)| format!("User: {}\nAssistant: {}", clip(user), clip(reply)))
        .collect::<Vec<_>>()
        .join("\n\n");
    format!(
        "Earlier in this conversation, after your last reply, another model answered \
         these turns. Treat them as part of the conversation:\n{transcript}\n\n{resume_prompt}"
    )
}

/// Called after a successful turn: the session now knows the conversation so far.
pub(super) fn mark_cli_session_synced(key: &CliSessionKey) {
    if let Some(store) = default_session_store()
        && let Err(error) = store.mark_cli_bridge_session_synced(key)
    {
        crate::log_background_warning(format!(
            "Could not update the CLI bridge session for chat '{}': {error}",
            key.chat_id
        ));
    }
}

pub(super) fn clear_cli_session_key_with_store(key: &CliSessionKey, store: Option<&MemoryStore>) {
    evict_persistent_agy_session(key);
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

pub(super) fn clear_cli_session_key(key: &CliSessionKey) {
    let store = default_session_store();
    clear_cli_session_key_with_store(key, store.as_ref());
}

pub(super) fn clear_cli_session_for_chat_with_store(chat_id: &str, store: Option<&MemoryStore>) {
    let trimmed = chat_id.trim();
    if trimmed.is_empty() {
        return;
    }
    evict_persistent_agy_sessions_for_chat(trimmed);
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
