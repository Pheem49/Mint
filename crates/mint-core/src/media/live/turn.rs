//! Transcript and tool activity of the Live turn in progress, saved as one interaction.

use serde_json::Value;
use std::path::Path;

#[derive(Debug, Default, Clone)]
pub(crate) struct LiveTurnAccumulator {
    pub(crate) user_segments: Vec<String>,
    pub(crate) assistant_segments: Vec<String>,
    pub(crate) tool_activity: Vec<crate::orchestration::AgentProgress>,
}

impl LiveTurnAccumulator {
    pub(crate) fn is_empty(&self) -> bool {
        self.user_segments.iter().all(|s| s.trim().is_empty())
            && self.assistant_segments.iter().all(|s| s.trim().is_empty())
            && self.tool_activity.is_empty()
    }

    pub(crate) fn should_flush_before_user_transcript(&self) -> bool {
        !self.assistant_segments.iter().all(|s| s.trim().is_empty())
            || !self.tool_activity.is_empty()
    }

    pub(crate) fn push_user_transcript(&mut self, text: &str) {
        if !text.is_empty() {
            self.user_segments.push(text.to_string());
        }
    }

    pub(crate) fn push_assistant_transcript(&mut self, text: &str) {
        if !text.is_empty() {
            self.assistant_segments.push(text.to_string());
        }
    }

    pub(crate) fn record_tool_call(
        &mut self,
        call_id: Option<String>,
        action: &str,
        input: Value,
        result: &str,
        elapsed_ms: Option<u64>,
        is_error: bool,
    ) {
        self.tool_activity
            .push(crate::orchestration::AgentProgress::ToolStart {
                call_id: call_id.clone(),
                action: action.to_string(),
                input: input.clone(),
                subagent: None,
            });
        self.tool_activity
            .push(crate::orchestration::AgentProgress::ToolEnd {
                elapsed_ms,
                call_id,
                status: Some(if is_error {
                    crate::integrations::mcp_result::ToolStatus::Failed
                } else {
                    crate::integrations::mcp_result::ToolStatus::Success
                }),
                action: action.to_string(),
                input,
                result: result.to_string(),
                subagent: None,
            });
    }

    /// Keeps a tool's images with the saved turn, as chat does.
    pub(crate) fn record_artifacts(
        &mut self,
        call_id: &str,
        artifacts: Vec<crate::integrations::mcp_result::McpArtifact>,
        warnings: Vec<String>,
    ) {
        if !artifacts.is_empty() {
            self.tool_activity
                .push(crate::orchestration::AgentProgress::ToolArtifacts {
                    call_id: call_id.to_string(),
                    artifacts,
                    warnings,
                });
        }
    }

    pub(crate) fn flush_to_memory(
        &mut self,
        memory: &crate::MemoryStore,
        chat_id: &str,
        workspace_root: &Path,
        provider: &str,
        model: &str,
    ) -> Option<i64> {
        if self.is_empty() {
            self.user_segments.clear();
            self.assistant_segments.clear();
            return None;
        }
        let scoped_id =
            crate::memory::scoped_chat_id(chat_id, Some(workspace_root.to_string_lossy().as_ref()));
        let mut user_text = self.user_segments.concat().trim().to_string();
        if user_text.is_empty() {
            user_text = "[Voice]".to_string();
        }
        let mut ai_text = self.assistant_segments.concat().trim().to_string();
        if ai_text.is_empty() && !self.tool_activity.is_empty() {
            ai_text = "✓ Completed voice tool action.".to_string();
        }
        let activity = std::mem::take(&mut self.tool_activity);
        self.user_segments.clear();
        self.assistant_segments.clear();

        let interaction_id = memory
            .add_interaction_for_chat(&scoped_id, &user_text, &ai_text, provider, model)
            .ok()?;
        if !activity.is_empty()
            && let Ok(activity_json) = serde_json::to_string(&activity)
        {
            let _ = memory.set_interaction_agent_activity_json(interaction_id, &activity_json);
        }
        Some(interaction_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn live_turn_accumulator_flushes_transcripts_and_tool_activity_to_memory_store() {
        let db_path = std::env::temp_dir().join(format!(
            "mint-live-turn-test-{}.sqlite3",
            uuid::Uuid::new_v4()
        ));
        let memory = crate::MemoryStore::open(&db_path);
        let workspace = std::path::Path::new("/tmp/mint-live-test-ws");
        let chat_id = "chat-live-1";
        let model = "gemini-2.5-flash-native-audio-preview-12-2025";

        let mut turn = LiveTurnAccumulator::default();
        assert!(turn.is_empty());
        assert_eq!(
            turn.flush_to_memory(&memory, chat_id, workspace, "gemini", model),
            None
        );

        turn.push_user_transcript("ช่วยดูไฟล์ ");
        turn.push_user_transcript("README ให้หน่อย");
        turn.record_tool_call(
            Some("call-1".to_string()),
            "read_file",
            json!({ "path": "README.md" }),
            "file contents here",
            Some(12),
            false,
        );
        turn.push_assistant_transcript("อ่านไฟล์ README ");
        turn.push_assistant_transcript("เรียบร้อยแล้วครับ");

        let interaction_id = turn
            .flush_to_memory(&memory, chat_id, workspace, "gemini", model)
            .expect("should persist non-empty turn");
        assert!(interaction_id > 0);
        assert!(turn.is_empty(), "accumulator must reset after flush");

        let scoped_id =
            crate::memory::scoped_chat_id(chat_id, Some(workspace.to_string_lossy().as_ref()));
        let snapshot = memory
            .conversation_snapshot(&scoped_id, None, 10)
            .expect("snapshot");
        assert_eq!(snapshot.interactions.len(), 1);
        let saved = &snapshot.interactions[0];
        assert_eq!(saved.user_text, "ช่วยดูไฟล์ README ให้หน่อย");
        assert_eq!(saved.ai_text, "อ่านไฟล์ README เรียบร้อยแล้วครับ");
        assert_eq!(saved.provider, "gemini");
        assert_eq!(saved.model, model);
        let activity = saved
            .agent_activity
            .as_ref()
            .and_then(|v| v.as_array())
            .expect("agent_activity should be saved as array");
        assert_eq!(activity.len(), 2, "expected ToolStart and ToolEnd");
        let _ = std::fs::remove_file(&db_path);
    }

    #[test]
    fn live_turn_accumulator_flushes_previous_turn_when_new_user_speech_arrives_after_assistant_reply()
     {
        let db_path = std::env::temp_dir().join(format!(
            "mint-live-turn-barge-test-{}.sqlite3",
            uuid::Uuid::new_v4()
        ));
        let memory = crate::MemoryStore::open(&db_path);
        let workspace = std::path::Path::new("/tmp/mint-live-barge-ws");
        let chat_id = "chat-live-barge";
        let model = "gemini-2.5-flash-native-audio-preview-12-2025";

        let mut turn = LiveTurnAccumulator::default();
        turn.push_user_transcript("สวัสดีครับ");
        turn.push_assistant_transcript("สวัสดีครับ มีอะไรให้ช่วยไหมครับ");

        // User starts speaking Turn 2 before `interrupted`/`turnComplete` arrives:
        assert!(
            turn.should_flush_before_user_transcript(),
            "once assistant has replied/acted, a new user utterance after assistant output should flush Turn 1 first"
        );
        let first_id = turn
            .flush_to_memory(&memory, chat_id, workspace, "gemini", model)
            .expect("should flush Turn 1");
        assert!(first_id > 0);

        turn.push_user_transcript("เดี๋ยวก่อนนะ ขอเปลี่ยนคำถาม");
        assert!(
            !turn.should_flush_before_user_transcript(),
            "consecutive user fragments in Turn 2 must accumulate together"
        );
        turn.push_assistant_transcript("ได้ครับ ว่ามาได้เลย");
        let second_id = turn
            .flush_to_memory(&memory, chat_id, workspace, "gemini", model)
            .expect("should flush Turn 2");
        assert!(second_id > first_id);

        let scoped_id =
            crate::memory::scoped_chat_id(chat_id, Some(workspace.to_string_lossy().as_ref()));
        let snapshot = memory
            .conversation_snapshot(&scoped_id, None, 10)
            .expect("snapshot");
        assert_eq!(snapshot.interactions.len(), 2);
        assert_eq!(snapshot.interactions[0].user_text, "สวัสดีครับ");
        assert_eq!(snapshot.interactions[0].ai_text, "สวัสดีครับ มีอะไรให้ช่วยไหมครับ");
        assert_eq!(snapshot.interactions[1].user_text, "เดี๋ยวก่อนนะ ขอเปลี่ยนคำถาม");
        assert_eq!(snapshot.interactions[1].ai_text, "ได้ครับ ว่ามาได้เลย");
        let _ = std::fs::remove_file(&db_path);
    }
}
