//! Persistent `agy --input-format stream-json --output-format stream-json` process pool.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write as _};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};

use serde_json::{Value, json};

use super::prompt::format_cli_spawn_error;
use crate::memory::CliBridgeSessionKey as CliSessionKey;
use crate::{ChatRequest, MintConfig};

/// Keeps live `agy --input-format stream-json --output-format stream-json`
/// subprocesses warm per [`CliSessionKey`] so follow-up turns and steps skip
/// cold startup, auth, eligibility checks, and telemetry shutdown timeouts.
static PERSISTENT_AGY_SESSIONS: LazyLock<
    Mutex<HashMap<CliSessionKey, Arc<tokio::sync::Mutex<PersistentAgySession>>>>,
> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) struct PersistentAgySession {
    child: Child,
    stdin: Option<ChildStdin>,
    pub(super) stdout_rx: tokio::sync::mpsc::UnboundedReceiver<String>,
    stderr_buf: Arc<Mutex<String>>,
    binary_path: String,
    model: String,
    pub(super) session_id: Option<String>,
    pub(super) alive: bool,
}

impl PersistentAgySession {
    fn spawn(
        binary_path: &str,
        args: &[String],
        workspace: Option<&str>,
        model: String,
        resume_session_id: Option<&str>,
    ) -> Result<Self, String> {
        let mut cmd = Command::new(binary_path);
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(ws) = workspace {
            cmd.current_dir(ws);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format_cli_spawn_error(binary_path, "gemini", &e))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| format!("CLI '{binary_path}' did not expose stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| format!("CLI '{binary_path}' did not expose stdout"))?;
        let stderr = child.stderr.take();

        let (stdout_tx, stdout_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if stdout_tx.send(line).is_err() {
                    break;
                }
            }
        });

        let stderr_buf = Arc::new(Mutex::new(String::new()));
        let stderr_buf_clone = Arc::clone(&stderr_buf);
        std::thread::spawn(move || {
            if let Some(err) = stderr {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    if let Ok(mut buf) = stderr_buf_clone.lock() {
                        if !buf.is_empty() {
                            buf.push('\n');
                        }
                        if buf.len() > 16 * 1024 {
                            let mut drain_to = buf.len() - 8 * 1024;
                            while !buf.is_char_boundary(drain_to) {
                                drain_to += 1;
                            }
                            buf.drain(..drain_to);
                        }
                        buf.push_str(&line);
                    }
                }
            }
        });

        Ok(Self {
            child,
            stdin: Some(stdin),
            stdout_rx,
            stderr_buf,
            binary_path: binary_path.to_string(),
            model,
            session_id: resume_session_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            alive: true,
        })
    }

    fn matches(&self, binary_path: &str, model: &str) -> bool {
        self.alive && self.binary_path == binary_path && self.model == model
    }

    pub(super) fn process_id(&self) -> u32 {
        self.child.id()
    }

    pub(super) fn has_exited(&mut self) -> bool {
        if !self.alive {
            return true;
        }
        match self.child.try_wait() {
            Ok(Some(_)) | Err(_) => {
                self.alive = false;
                true
            }
            Ok(None) => false,
        }
    }

    pub(super) fn send_user_message(&mut self, prompt: &str) -> Result<(), String> {
        if !self.alive {
            return Err("Persistent agy session is no longer alive".to_string());
        }
        let line = format_agy_stream_json_input(prompt);
        let Some(stdin) = self.stdin.as_mut() else {
            self.alive = false;
            return Err("Persistent agy stdin is closed".to_string());
        };
        stdin
            .write_all(line.as_bytes())
            .and_then(|()| stdin.flush())
            .map_err(|e| {
                self.alive = false;
                format!("Failed writing prompt to persistent agy process: {e}")
            })
    }

    pub(super) fn drain_stderr_snapshot(&self) -> String {
        self.stderr_buf
            .lock()
            .map(|b| b.clone())
            .unwrap_or_default()
    }

    pub(super) fn kill_and_reap(&mut self) {
        self.alive = false;
        let _ = self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for PersistentAgySession {
    fn drop(&mut self) {
        self.kill_and_reap();
    }
}

pub(super) fn format_agy_stream_json_input(prompt: &str) -> String {
    let payload = json!({
        "event": "user",
        "message": {
            "role": "user",
            "content": [
                { "type": "text", "text": prompt }
            ]
        }
    });
    format!("{payload}\n")
}

pub(super) fn is_agy_turn_terminal_event(val: &Value) -> bool {
    matches!(
        val.get("event").and_then(Value::as_str),
        Some("result") | Some("error")
    )
}

pub(super) fn build_persistent_agy_args(
    config: &MintConfig,
    request: &ChatRequest,
    resume_session_id: Option<&str>,
) -> (String, Vec<String>) {
    let mut args = vec![
        "--input-format".to_string(),
        "stream-json".to_string(),
        "--output-format".to_string(),
        "stream-json".to_string(),
    ];
    if let Some(sid) = resume_session_id.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--resume".to_string());
        args.push(sid.to_string());
    }
    if request.plan_mode {
        args.push("--mode".to_string());
        args.push("plan".to_string());
    }
    let (thinking_enabled, effort) =
        crate::agent::chat::effective_thinking(config, request, &config.gemini_model);
    let display_model = if let Some(agy_model) = crate::slash::models::resolve_agy_model_with_effort(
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
    (display_model, args)
}

pub(super) fn evict_persistent_agy_session(key: &CliSessionKey) {
    let removed = PERSISTENT_AGY_SESSIONS
        .lock()
        .ok()
        .and_then(|mut guard| guard.remove(key));
    if let Some(session_arc) = removed {
        if let Ok(mut session) = session_arc.try_lock() {
            session.kill_and_reap();
        } else {
            std::thread::spawn(move || {
                let mut session = session_arc.blocking_lock();
                session.kill_and_reap();
            });
        }
    }
}

pub(super) fn evict_persistent_agy_sessions_for_chat(chat_id: &str) {
    let trimmed = chat_id.trim();
    if trimmed.is_empty() {
        return;
    }
    let suffix = format!("::{trimmed}");
    let removed: Vec<Arc<tokio::sync::Mutex<PersistentAgySession>>> = PERSISTENT_AGY_SESSIONS
        .lock()
        .ok()
        .map(|mut guard| {
            let keys: Vec<CliSessionKey> = guard
                .keys()
                .filter(|k| k.chat_id == trimmed || k.chat_id.ends_with(&suffix))
                .cloned()
                .collect();
            keys.into_iter().filter_map(|k| guard.remove(&k)).collect()
        })
        .unwrap_or_default();
    for session_arc in removed {
        if let Ok(mut session) = session_arc.try_lock() {
            session.kill_and_reap();
        } else {
            std::thread::spawn(move || {
                let mut session = session_arc.blocking_lock();
                session.kill_and_reap();
            });
        }
    }
}

pub(super) fn get_or_spawn_persistent_agy_session(
    key: &CliSessionKey,
    binary_path: &str,
    model: &str,
    args: &[String],
    workspace: Option<&str>,
    resume_session_id: Option<&str>,
) -> Result<(Arc<tokio::sync::Mutex<PersistentAgySession>>, bool), String> {
    let existing = PERSISTENT_AGY_SESSIONS
        .lock()
        .ok()
        .and_then(|guard| guard.get(key).cloned());
    if let Some(session_arc) = existing {
        if let Ok(mut guard) = session_arc.try_lock() {
            if guard.matches(binary_path, model) && !guard.has_exited() {
                return Ok((session_arc.clone(), true));
            }
            guard.kill_and_reap();
        }
        if let Ok(mut map) = PERSISTENT_AGY_SESSIONS.lock() {
            map.remove(key);
        }
    }

    let fresh = PersistentAgySession::spawn(
        binary_path,
        args,
        workspace,
        model.to_string(),
        resume_session_id,
    )?;
    let arc = Arc::new(tokio::sync::Mutex::new(fresh));
    if let Ok(mut map) = PERSISTENT_AGY_SESSIONS.lock() {
        map.insert(key.clone(), Arc::clone(&arc));
    }
    Ok((arc, false))
}

pub(super) struct PersistentAgyTurnGuard<'a> {
    pub(super) key: &'a CliSessionKey,
    pub(super) completed: bool,
}

impl Drop for PersistentAgyTurnGuard<'_> {
    fn drop(&mut self) {
        if !self.completed {
            evict_persistent_agy_session(self.key);
        }
    }
}
