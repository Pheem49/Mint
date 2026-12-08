//! Live subagent lifecycle & transcript watcher for external CLI bridges (`agy`, etc.).
//!
//! External CLI agents like Antigravity (`agy --output-format stream-json`) spawn
//! background subagents via `step_type: "subagent"` and write each subagent's own
//! tool calls and final reply to its `log_uri` (`transcript.jsonl`). This module
//! translates those events into Mint's standard [`ChatStreamEvent`] seam so CLI TUI
//! (Swarm Panel), Desktop UI, and Web UI all render external subagents identically
//! to native Mint subagents.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::{Map, Value};

use super::ChatStreamEvent;
use super::cli_bridge::normalize_cli_tool;

const MAX_SUMMARY_CHARS: usize = 240;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SyncSubagentDone {
    pub success: bool,
    pub elapsed_ms: Option<u64>,
    pub summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SubagentSpawnEvent {
    pub step_index: u64,
    pub sub_idx: usize,
    pub role: String,
    pub profile: String,
    pub task: String,
    pub conversation_id: Option<String>,
    pub log_uri: Option<String>,
    pub synchronous_done: Option<SyncSubagentDone>,
}

#[derive(Debug, Clone)]
struct PendingSubagentTool {
    call_id: String,
    action: String,
    input: Value,
    started_at: Instant,
}

#[derive(Debug)]
struct TrackedSubagent {
    label: String,
    conversation_id: Option<String>,
    log_path: Option<PathBuf>,
    started_at: Instant,
    bytes_read: u64,
    steps: u32,
    tool_seq: u64,
    pending_tools: VecDeque<PendingSubagentTool>,
    pending_send_message: Option<String>,
    finished: bool,
}

#[derive(Debug, Default)]
pub(crate) struct ExternalSubagentWatcher {
    subagents: Vec<TrackedSubagent>,
    /// Maps `(step_index, sub_idx)` from parent stdout to index in `self.subagents`.
    by_step_slot: HashMap<(u64, usize), usize>,
    /// Maps `conversation_id` to index in `self.subagents`.
    by_conversation_id: HashMap<String, usize>,
    parent_conversation_id: Option<String>,
    parent_transcript_path: Option<PathBuf>,
    parent_bytes_read: u64,
}

impl ExternalSubagentWatcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn has_active(&self) -> bool {
        self.subagents.iter().any(|s| !s.finished)
    }

    pub fn set_parent_conversation(&mut self, conversation_id: String) {
        let trimmed = conversation_id.trim();
        if trimmed.is_empty() {
            return;
        }
        if self.parent_conversation_id.is_none() {
            self.parent_conversation_id = Some(trimmed.to_string());
        }
    }

    /// Registers a subagent launch or update from `agy`'s `step_type: "subagent"` stream event.
    ///
    /// - On first sight (`ACTIVE` or `DONE` if `ACTIVE` was missed), emits
    ///   [`ChatStreamEvent::ExternalSubagentStarted`].
    /// - On `DONE`, attaches `conversation_id` and `log_uri` so [`Self::poll_transcripts`]
    ///   can tail the subagent's live tool activity and completion.
    /// - If `synchronous_done` is `Some(...)` (e.g. a failed launch or synchronous
    ///   `browser_subagent`), immediately emits [`ChatStreamEvent::ExternalSubagentFinished`].
    pub fn register_spawn(&mut self, event: SubagentSpawnEvent) -> Vec<ChatStreamEvent> {
        let SubagentSpawnEvent {
            step_index,
            sub_idx,
            role,
            profile,
            task,
            conversation_id,
            log_uri,
            synchronous_done,
        } = event;
        let mut events = Vec::new();
        let slot = (step_index, sub_idx);

        let idx = if let Some(&existing) = self.by_step_slot.get(&slot) {
            existing
        } else {
            let base = if !role.trim().is_empty() {
                role.trim().to_string()
            } else if !profile.trim().is_empty() {
                profile.trim().to_string()
            } else {
                "subagent".to_string()
            };
            let label = self.unique_label(&base);
            let idx = self.subagents.len();
            self.subagents.push(TrackedSubagent {
                label: label.clone(),
                conversation_id: None,
                log_path: None,
                started_at: Instant::now(),
                bytes_read: 0,
                steps: 0,
                tool_seq: 0,
                pending_tools: VecDeque::new(),
                pending_send_message: None,
                finished: false,
            });
            self.by_step_slot.insert(slot, idx);
            events.push(ChatStreamEvent::ExternalSubagentStarted {
                subagent: label,
                profile: profile.trim().to_string(),
                task: task.trim().to_string(),
            });
            idx
        };

        if let Some(conv_id) = conversation_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            self.subagents[idx].conversation_id = Some(conv_id.clone());
            self.by_conversation_id.insert(conv_id, idx);
        }

        if let Some(uri) = log_uri.as_deref() {
            if let Some(path) = decode_file_uri(uri) {
                self.infer_parent_transcript_path(&path);
                self.subagents[idx].log_path = Some(path);
            }
        }

        if let Some(SyncSubagentDone {
            success,
            elapsed_ms: elapsed_override,
            summary,
        }) = synchronous_done
        {
            if !self.subagents[idx].finished {
                let status = if success { "completed" } else { "failed" };
                let elapsed_ms = elapsed_override
                    .unwrap_or_else(|| self.subagents[idx].started_at.elapsed().as_millis() as u64);
                let preview = summary
                    .as_deref()
                    .map(summarize_preview)
                    .unwrap_or_default();
                self.finish_index(idx, status, Some(elapsed_ms), preview, &mut events);
            }
        }

        events
    }

    /// Incrementally tails active subagent `transcript.jsonl` files (and the parent
    /// transcript if available) to emit live subagent tool calls and completion events.
    pub fn poll_transcripts(&mut self) -> Vec<ChatStreamEvent> {
        let mut events = Vec::new();
        for idx in 0..self.subagents.len() {
            if self.subagents[idx].finished {
                continue;
            }
            let Some(path) = self.subagents[idx].log_path.clone() else {
                continue;
            };
            let new_lines = read_new_complete_lines(&path, &mut self.subagents[idx].bytes_read);
            for line in new_lines {
                self.process_subagent_transcript_line(idx, &line, &mut events);
                if self.subagents[idx].finished {
                    break;
                }
            }
        }
        self.poll_parent_transcript(&mut events);
        events
    }

    /// Triggered when parent stdout reports `step_type: "system_message"` (which `agy`
    /// emits whenever a background subagent delivers its completion message).
    pub fn on_parent_system_message(&mut self) -> Vec<ChatStreamEvent> {
        self.poll_transcripts()
    }

    /// Handles `manage_subagents` calls (`kill` / `kill_all`) so killed subagents are
    /// immediately marked cancelled instead of lingering in the Swarm Panel.
    pub fn on_manage_subagents(&mut self, input: &Value) -> Vec<ChatStreamEvent> {
        let mut events = Vec::new();
        let action = input
            .get("Action")
            .or_else(|| input.get("action"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if action.eq_ignore_ascii_case("kill_all") {
            for idx in 0..self.subagents.len() {
                if !self.subagents[idx].finished {
                    self.finish_index(
                        idx,
                        "cancelled",
                        None,
                        "Cancelled by parent agent".to_string(),
                        &mut events,
                    );
                }
            }
        } else if action.eq_ignore_ascii_case("kill") {
            if let Some(ids) = input
                .get("ConversationIds")
                .or_else(|| input.get("conversation_ids"))
                .and_then(Value::as_array)
            {
                for id in ids.iter().filter_map(Value::as_str) {
                    if let Some(&idx) = self.by_conversation_id.get(id) {
                        if !self.subagents[idx].finished {
                            self.finish_index(
                                idx,
                                "cancelled",
                                None,
                                "Cancelled by parent agent".to_string(),
                                &mut events,
                            );
                        }
                    }
                }
            }
        }
        events
    }

    /// Final sweep when the parent CLI process exits so no subagent stays stuck Running.
    pub fn finish_all_remaining(&mut self, exited_ok: bool) -> Vec<ChatStreamEvent> {
        let mut events = self.poll_transcripts();
        let status = if exited_ok { "completed" } else { "failed" };
        for idx in 0..self.subagents.len() {
            if !self.subagents[idx].finished {
                let preview = self.subagents[idx]
                    .pending_send_message
                    .take()
                    .map(|m| summarize_preview(&m))
                    .unwrap_or_default();
                self.finish_index(idx, status, None, preview, &mut events);
            }
        }
        events
    }

    fn unique_label(&self, base: &str) -> String {
        if !self.subagents.iter().any(|s| s.label == base) {
            return base.to_string();
        }
        let mut n = 2usize;
        loop {
            let candidate = format!("{base} #{n}");
            if !self.subagents.iter().any(|s| s.label == candidate) {
                return candidate;
            }
            n += 1;
        }
    }

    fn infer_parent_transcript_path(&mut self, subagent_log_path: &Path) {
        if self.parent_transcript_path.is_some() {
            return;
        }
        let Some(parent_id) = self.parent_conversation_id.as_deref() else {
            return;
        };
        // Subagent log lives at `<brain_root>/<sub_conv_id>/.system_generated/logs/transcript.jsonl`.
        // Parent log lives at   `<brain_root>/<parent_conv_id>/.system_generated/logs/transcript.jsonl`.
        let Some(logs_dir) = subagent_log_path.parent() else {
            return;
        };
        let Some(sysgen_dir) = logs_dir.parent() else {
            return;
        };
        let Some(sub_conv_dir) = sysgen_dir.parent() else {
            return;
        };
        let Some(brain_root) = sub_conv_dir.parent() else {
            return;
        };
        self.parent_transcript_path = Some(
            brain_root
                .join(parent_id)
                .join(".system_generated")
                .join("logs")
                .join("transcript.jsonl"),
        );
    }

    fn process_subagent_transcript_line(
        &mut self,
        idx: usize,
        line: &str,
        events: &mut Vec<ChatStreamEvent>,
    ) {
        let Ok(val) = serde_json::from_str::<Value>(line) else {
            return;
        };
        let step_type = val.get("type").and_then(Value::as_str).unwrap_or("");
        let status = val.get("status").and_then(Value::as_str).unwrap_or("");

        match step_type {
            "PLANNER_RESPONSE" => {
                let tool_calls = val
                    .get("tool_calls")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();

                if !tool_calls.is_empty() {
                    self.close_all_pending_tools(idx, true, "Completed", events);
                    for tc in tool_calls {
                        let raw_name = tc
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("cli_tool");
                        let raw_args = tc.get("args").unwrap_or(&Value::Null);
                        let decoded_args = decode_transcript_tool_args(raw_args);

                        if raw_name.eq_ignore_ascii_case("send_message") {
                            if let Some(msg) = decoded_args
                                .get("Message")
                                .or_else(|| decoded_args.get("message"))
                                .and_then(Value::as_str)
                            {
                                self.subagents[idx].pending_send_message = Some(msg.to_string());
                            }
                            continue;
                        }

                        let (action, input) = normalize_cli_tool(raw_name, &decoded_args);
                        let sub = &mut self.subagents[idx];
                        sub.steps += 1;
                        sub.tool_seq += 1;
                        let call_id = format!(
                            "agy-sub-{}-{}",
                            sub.conversation_id.as_deref().unwrap_or(&sub.label),
                            sub.tool_seq
                        );
                        let label = sub.label.clone();
                        sub.pending_tools.push_back(PendingSubagentTool {
                            call_id: call_id.clone(),
                            action: action.clone(),
                            input: input.clone(),
                            started_at: Instant::now(),
                        });
                        events.push(ChatStreamEvent::ExternalToolStart {
                            call_id,
                            action,
                            input,
                            subagent: Some(label),
                        });
                    }
                } else if status.eq_ignore_ascii_case("DONE") {
                    self.close_all_pending_tools(idx, true, "Completed", events);
                    let content = val
                        .get("content")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    let summary = self.subagents[idx]
                        .pending_send_message
                        .take()
                        .unwrap_or_else(|| content.to_string());
                    if !summary.is_empty() || self.subagents[idx].steps > 0 {
                        self.finish_index(
                            idx,
                            "completed",
                            None,
                            summarize_preview(&summary),
                            events,
                        );
                    }
                } else if status.eq_ignore_ascii_case("ERROR")
                    || status.eq_ignore_ascii_case("FAILED")
                {
                    let err = val
                        .get("content")
                        .and_then(Value::as_str)
                        .unwrap_or("Subagent failed");
                    self.finish_index(idx, "failed", None, summarize_preview(err), events);
                }
            }
            "GENERIC" => {
                let raw_content = val.get("content").and_then(Value::as_str).unwrap_or("");
                let cleaned = strip_transcript_timestamps(raw_content);
                let ok = !status.eq_ignore_ascii_case("ERROR")
                    && !status.eq_ignore_ascii_case("FAILED");

                if !self.subagents[idx].pending_tools.is_empty() {
                    let result = if cleaned.is_empty() {
                        if ok {
                            "Completed".to_string()
                        } else {
                            "error: tool failed".to_string()
                        }
                    } else {
                        cleaned
                    };
                    self.close_next_pending_tool(idx, ok, result, events);
                } else if let Some(sent_msg) = self.subagents[idx].pending_send_message.take() {
                    if ok {
                        self.finish_index(
                            idx,
                            "completed",
                            None,
                            summarize_preview(&sent_msg),
                            events,
                        );
                    }
                }
            }
            _ => {}
        }
    }

    fn poll_parent_transcript(&mut self, events: &mut Vec<ChatStreamEvent>) {
        if !self.has_active() {
            return;
        }
        let Some(path) = self.parent_transcript_path.clone() else {
            return;
        };
        let new_lines = read_new_complete_lines(&path, &mut self.parent_bytes_read);
        for line in new_lines {
            let Ok(val) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if val.get("type").and_then(Value::as_str) != Some("SYSTEM_MESSAGE") {
                continue;
            }
            let Some(content) = val.get("content").and_then(Value::as_str) else {
                continue;
            };
            if let Some((sender_id, message_body)) = parse_system_message_sender(content) {
                if let Some(&idx) = self.by_conversation_id.get(sender_id) {
                    if !self.subagents[idx].finished {
                        self.finish_index(
                            idx,
                            "completed",
                            None,
                            summarize_preview(message_body),
                            events,
                        );
                    }
                }
            }
        }
    }

    fn close_next_pending_tool(
        &mut self,
        idx: usize,
        success: bool,
        result: String,
        events: &mut Vec<ChatStreamEvent>,
    ) {
        let Some(tool) = self.subagents[idx].pending_tools.pop_front() else {
            return;
        };
        let label = self.subagents[idx].label.clone();
        events.push(ChatStreamEvent::ExternalToolEnd {
            call_id: tool.call_id,
            action: tool.action,
            input: tool.input,
            result,
            success,
            elapsed_ms: Some(tool.started_at.elapsed().as_millis() as u64),
            subagent: Some(label),
        });
    }

    fn close_all_pending_tools(
        &mut self,
        idx: usize,
        success: bool,
        result: &str,
        events: &mut Vec<ChatStreamEvent>,
    ) {
        while !self.subagents[idx].pending_tools.is_empty() {
            self.close_next_pending_tool(idx, success, result.to_string(), events);
        }
    }

    fn finish_index(
        &mut self,
        idx: usize,
        status: &str,
        elapsed_override: Option<u64>,
        summary_preview: String,
        events: &mut Vec<ChatStreamEvent>,
    ) {
        if self.subagents[idx].finished {
            return;
        }
        let ok = status == "completed";
        let fallback = if ok {
            "Completed".to_string()
        } else {
            format!("Subagent {status}")
        };
        self.close_all_pending_tools(idx, ok, &fallback, events);
        let sub = &mut self.subagents[idx];
        sub.finished = true;
        let elapsed_ms =
            elapsed_override.unwrap_or_else(|| sub.started_at.elapsed().as_millis() as u64);
        events.push(ChatStreamEvent::ExternalSubagentFinished {
            subagent: sub.label.clone(),
            status: status.to_string(),
            elapsed_ms,
            steps: sub.steps,
            summary_preview,
        });
    }
}

/// Decodes `agy` `transcript.jsonl` tool_call `args` maps where individual values
/// are serialized as JSON strings (e.g. `{"Path": "\"/a/b.rs\"", "StartLine": "1"}`).
pub(crate) fn decode_transcript_tool_args(raw: &Value) -> Value {
    let Value::Object(map) = raw else {
        return raw.clone();
    };
    let mut out = Map::with_capacity(map.len());
    for (key, value) in map {
        let decoded = match value {
            Value::String(s) => serde_json::from_str::<Value>(s).unwrap_or_else(|_| value.clone()),
            other => other.clone(),
        };
        out.insert(key.clone(), decoded);
    }
    Value::Object(out)
}

/// Decodes a `file:///...` URI into a local filesystem path.
pub(crate) fn decode_file_uri(uri: &str) -> Option<PathBuf> {
    let trimmed = uri.trim();
    let raw_path = if let Some(rest) = trimmed.strip_prefix("file://localhost") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix("file://") {
        rest
    } else if trimmed.starts_with('/') {
        trimmed
    } else {
        return None;
    };

    let decoded = percent_decode(raw_path);
    #[cfg(windows)]
    let normalized = {
        let bytes = decoded.as_bytes();
        if bytes.len() >= 3 && bytes[0] == b'/' && bytes[2] == b':' {
            &decoded[1..]
        } else {
            decoded.as_str()
        }
    };
    #[cfg(not(windows))]
    let normalized = decoded.as_str();

    if normalized.is_empty() {
        None
    } else {
        Some(PathBuf::from(normalized))
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn read_new_complete_lines(path: &Path, offset: &mut u64) -> Vec<String> {
    let Ok(mut file) = File::open(path) else {
        return Vec::new();
    };
    let Ok(meta) = file.metadata() else {
        return Vec::new();
    };
    if meta.len() <= *offset {
        return Vec::new();
    }
    if file.seek(SeekFrom::Start(*offset)).is_err() {
        return Vec::new();
    }
    let mut buf = Vec::new();
    if file.read_to_end(&mut buf).is_err() || buf.is_empty() {
        return Vec::new();
    }

    // Only consume up to the last newline so a concurrently written partial JSON line
    // is deferred until the next poll tick.
    let Some(last_nl) = buf.iter().rposition(|&b| b == b'\n') else {
        return Vec::new();
    };
    let complete = &buf[..=last_nl];
    *offset += complete.len() as u64;

    String::from_utf8_lossy(complete)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

fn strip_transcript_timestamps(content: &str) -> String {
    let lines: Vec<&str> = content
        .lines()
        .skip_while(|l| {
            let t = l.trim();
            t.starts_with("Created At:") || t.starts_with("Completed At:") || t.is_empty()
        })
        .collect();
    lines.join("\n").trim().to_string()
}

fn parse_system_message_sender(content: &str) -> Option<(&str, &str)> {
    let marker = "[Message] ";
    let start = content.find(marker)? + marker.len();
    let rest = &content[start..];
    let sender_idx = rest.find("sender=")?;
    let after_sender = &rest[sender_idx + "sender=".len()..];
    let sender_end = after_sender.find(char::is_whitespace)?;
    let sender = &after_sender[..sender_end];
    if sender.is_empty() {
        return None;
    }
    let content_marker = "content=";
    let body = if let Some(c_idx) = after_sender.find(content_marker) {
        let raw_body = &after_sender[c_idx + content_marker.len()..];
        raw_body
            .split("</SYSTEM_MESSAGE>")
            .next()
            .unwrap_or(raw_body)
            .trim()
    } else {
        ""
    };
    Some((sender, body))
}

fn summarize_preview(text: &str) -> String {
    let single: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = single.chars().collect();
    if chars.len() > MAX_SUMMARY_CHARS {
        let mut s: String = chars[..MAX_SUMMARY_CHARS.saturating_sub(1)]
            .iter()
            .collect();
        s.push('…');
        s
    } else {
        single
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn decodes_transcript_tool_args_and_file_uris() {
        let raw = json!({
            "Path": "\"/home/user/Cargo.toml\"",
            "StartLine": "1",
            "EndLine": "5"
        });
        let decoded = decode_transcript_tool_args(&raw);
        assert_eq!(decoded["Path"], "/home/user/Cargo.toml");
        assert_eq!(decoded["StartLine"], 1);
        assert_eq!(decoded["EndLine"], 5);

        let path = decode_file_uri("file:///tmp/my%20dir/transcript.jsonl").unwrap();
        assert_eq!(path, PathBuf::from("/tmp/my dir/transcript.jsonl"));
    }

    #[test]
    fn watcher_tracks_parallel_subagents_live_tools_and_completion() {
        let tmp = std::env::temp_dir().join(format!(
            "mint-agy-subagent-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let sub_dir = tmp.join("sub-1/.system_generated/logs");
        let parent_dir = tmp.join("parent-1/.system_generated/logs");
        std::fs::create_dir_all(&sub_dir).unwrap();
        std::fs::create_dir_all(&parent_dir).unwrap();
        let sub_log = sub_dir.join("transcript.jsonl");
        let parent_log = parent_dir.join("transcript.jsonl");

        let mut watcher = ExternalSubagentWatcher::new();
        watcher.set_parent_conversation("parent-1".into());

        // 1. ACTIVE spawn -> emits ExternalSubagentStarted
        let evs = watcher.register_spawn(SubagentSpawnEvent {
            step_index: 2,
            sub_idx: 0,
            role: "Standards Reviewer".into(),
            profile: "research".into(),
            task: "Review coding standards".into(),
            conversation_id: None,
            log_uri: None,
            synchronous_done: None,
        });
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            ChatStreamEvent::ExternalSubagentStarted { subagent, profile, .. }
            if subagent == "Standards Reviewer" && profile == "research"
        ));

        // 2. DONE spawn -> attaches conversation_id & log_uri without duplicate start
        let uri = format!("file://{}", sub_log.display());
        let evs = watcher.register_spawn(SubagentSpawnEvent {
            step_index: 2,
            sub_idx: 0,
            role: "Standards Reviewer".into(),
            profile: "research".into(),
            task: "Review coding standards".into(),
            conversation_id: Some("sub-1".into()),
            log_uri: Some(uri),
            synchronous_done: None,
        });
        assert!(evs.is_empty());
        assert!(watcher.has_active());

        // 3. Subagent writes 2 parallel read_file tool calls in one PLANNER_RESPONSE
        std::fs::write(
            &sub_log,
            concat!(
                "{\"step_index\":1,\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\",\"tool_calls\":[{\"name\":\"read_file\",\"args\":{\"Path\":\"\\\"/repo/Cargo.toml\\\"\",\"StartLine\":\"1\",\"EndLine\":\"5\"}},{\"name\":\"read_file\",\"args\":{\"Path\":\"\\\"/repo/README.md\\\"\",\"StartLine\":\"1\",\"EndLine\":\"10\"}}]}\n",
                "{\"step_index\":2,\"type\":\"GENERIC\",\"status\":\"DONE\",\"content\":\"Created At: x\\nCompleted At: y\\nShowing lines 1-5\"}\n",
                "{\"step_index\":3,\"type\":\"GENERIC\",\"status\":\"DONE\",\"content\":\"Created At: x\\nCompleted At: y\\nShowing lines 1-10\"}\n"
            ),
        )
        .unwrap();

        let evs = watcher.poll_transcripts();
        assert_eq!(evs.len(), 4);
        assert!(matches!(
            &evs[0],
            ChatStreamEvent::ExternalToolStart { action, subagent, input, .. }
            if action == "read_file"
                && subagent.as_deref() == Some("Standards Reviewer")
                && input["path"] == "/repo/Cargo.toml"
        ));
        assert!(matches!(
            &evs[1],
            ChatStreamEvent::ExternalToolStart { action, subagent, input, .. }
            if action == "read_file"
                && subagent.as_deref() == Some("Standards Reviewer")
                && input["path"] == "/repo/README.md"
        ));
        assert!(matches!(
            &evs[2],
            ChatStreamEvent::ExternalToolEnd { action, subagent, success: true, input, result, .. }
            if action == "read_file"
                && subagent.as_deref() == Some("Standards Reviewer")
                && input["path"] == "/repo/Cargo.toml"
                && result == "Showing lines 1-5"
        ));
        assert!(matches!(
            &evs[3],
            ChatStreamEvent::ExternalToolEnd { action, subagent, success: true, input, result, .. }
            if action == "read_file"
                && subagent.as_deref() == Some("Standards Reviewer")
                && input["path"] == "/repo/README.md"
                && result == "Showing lines 1-10"
        ));

        // 4. Parent transcript receives SYSTEM_MESSAGE from sub-1 -> finishes subagent
        std::fs::write(
            &parent_log,
            "{\"step_index\":5,\"type\":\"SYSTEM_MESSAGE\",\"status\":\"DONE\",\"content\":\"<SYSTEM_MESSAGE>\\n[Message] timestamp=2026-12-08T13:53:56Z sender=sub-1 priority=MESSAGE_PRIORITY_HIGH content=0 hard violations found.\\n</SYSTEM_MESSAGE>\"}\n",
        )
        .unwrap();

        let evs = watcher.on_parent_system_message();
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            ChatStreamEvent::ExternalSubagentFinished { subagent, status, steps, summary_preview, .. }
            if subagent == "Standards Reviewer"
                && status == "completed"
                && *steps == 2
                && summary_preview == "0 hard violations found."
        ));
        assert!(!watcher.has_active());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
