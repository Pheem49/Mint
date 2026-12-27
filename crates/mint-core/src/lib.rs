#![recursion_limit = "256"]

// Grouped by theme into subdirectories (agent/media/integrations/search/system)
// rather than 40 flat sibling files — browser/cron/orchestration/prompts were
// already organized this way. Each group module just declares its members;
// the `pub use group::member;` lines below re-export every member at its old
// flat path (`crate::chat`, `crate::config`, ...) so this reorganization is
// transparent to every existing `crate::chat::X` / `mint_core::chat::X`
// reference elsewhere in the workspace — nothing outside this file changed.
pub mod agent;
pub mod avatar_bridge;
pub mod browser;
pub mod companion;
pub mod coop;
pub mod cron;
pub mod eval;
pub mod git;
pub mod integrations;
pub mod live_sync;
pub mod media;
pub mod mods;
pub mod orchestration;
pub mod prompts;
pub mod search;
pub mod slash;
pub mod swarm;
pub mod system;

pub use agent::agent_loop;
pub use agent::approval_policy;
pub use agent::chat;
pub use agent::code_tools;
pub use agent::memory;
pub use agent::safety;
pub use agent::skill_inventory;
pub use agent::skills;
pub use agent::subagents;
pub use agent::tasks;
pub use agent::wiki;

pub use media::api_error;
pub use media::auto_shorts;
pub use media::image_gen;
pub use media::image_proxy;
pub use media::image_search;
pub use media::image_workflow;
pub use media::library;
pub use media::live;
pub use media::mic_transcribe;
pub use media::model_catalog;
pub use media::pictures;
pub use media::speech;
pub use media::subtitle;
pub use media::timeline;
pub use media::tts;
pub use media::video_edit;
pub use media::video_gen;

pub use integrations::bridge_health;
pub use integrations::hooks;
pub use integrations::mcp;
pub use integrations::mcp_result;
pub use integrations::webhooks;

pub use search::files;
pub use search::knowledge;
pub use search::linked_folders;
pub use search::local_embedding;
pub use search::repo_map;
pub use search::semantic;
pub use search::symbols;
pub use search::web_search;

pub use system::auth;
pub use system::bg_shell;
pub use system::calculation;
pub use system::config;
pub use system::docker_sandbox;
pub use system::provider_auth;
pub use system::provider_usage;
pub use system::release_notes;
pub use system::shell;
pub use system::stock;
pub use system::user_terminals;
pub use system::weather;
pub use system::workspace;

pub use agent_loop::{AgentActionFuture, AgentLoopError, parse_agent_json, run_agent_loop};
pub use auth::{
    AuthError, AuthUser, create_session, destroy_session, get_user, login_user,
    profile_pictures_dir, profile_pictures_dir_path, register_user, resolve_avatar_file_path,
    save_avatar_file, session_user_id, update_profile, user_db_path,
};
pub use chat::{
    ChatError, ChatMessage, ChatRequest, ChatResponse, ChatRole, ChatStreamEvent, ContentBlock,
    ToolCall, ToolSpec, send_background_chat, send_chat, send_chat_with_fallback, stream_chat,
    stream_chat_events, stream_chat_events_with_fallback, stream_chat_with_fallback,
};

pub use auto_shorts::{
    AiEditStepResult, AiEditVideoRequest, AiEditVideoResult, AutoShortsError, MakeShortsRequest,
    MakeShortsResult, ShortClipInfo, ai_edit_video, make_shorts,
};
pub use calculation::{CalculationError, CalculationReport, calculate};
pub use code_tools::{
    AppliedCodeEdit, CodeEdit, CodeEditPreview, CodeEditProposal, CodeFile, CodeInspectionError,
    CodePatchHunk, CodePlan, CodeSearchHit, RepositorySummary, apply_code_edits, build_code_patch,
    fetch_github_repo_summary, inspect_code_plan, list_code_files, parse_github_url,
    propose_code_edits, read_code_file, repository_summary, search_code,
};
pub use config::{
    AgentConfig, ConfigError, CustomProvider, CustomProviderHeader, CustomProviderModel,
    DEFAULT_WIKI_INBOX_COMPILE_THRESHOLD, MintConfig, PermissionDecision, PermissionRule,
    ToolCallingMode, config_path, initialize_config, load_config, mint_config_dir,
    permission_decision_for, save_config, set_config_value,
};
pub use cron::{
    CronError, CronJob, CronJobDraft, CronStore, localize_schedule, start_cron_scheduler,
};
pub use docker_sandbox::{docker_available, has_session, start_session, stop_session};
pub use eval::{
    BenchmarkReport, BenchmarkSuite, BenchmarkTask, TaskEvalResult, aggregate_benchmark_report,
    evaluate_task_result, load_suite_from_file, load_suite_from_json,
};
pub use files::{FileOperationError, PathKind, PathMatch, create_folder, find_paths};
pub use git::{
    BranchChange, BranchChangeOutcome, BranchInfo, Checkpoint, CommitAndPushOutcome, DiffHunk,
    WorkspaceFileChange, change_branch, checkout_remote_branch, commit_task_changes,
    commit_workspace, create_branch, create_checkpoint, create_task_branch,
    generate_commit_message, get_current_branch, get_head_hash, is_git_repo, list_checkpoints,
    push_workspace, read_branch_info, read_graph, read_workspace_git_diff, record_checkpoint,
    restore_file, rollback_checkpoint, rollback_task_changes, rollback_to_step, switch_branch,
    undo_rollback,
};
pub use hooks::{
    HookEntry, HookError, HookEvent, PreHookOutcome, add_hook, clear_hooks, list_hooks,
    remove_hook, run_post_tool_hooks, run_pre_tool_hooks,
};
pub use image_gen::{
    GeneratedImage, ImageGenError, ImageGenRequest, ImageGenResponse, generate_images,
};
pub use image_search::{ImageHit, ImageSearchError, ImageSearchReport, image_search};
pub use knowledge::{
    KnowledgeError, KnowledgeHit, KnowledgeSource, KnowledgeStore, extract_document_text,
};
pub use linked_folders::{
    LinkedFolder, LinkedFolderDraft, LinkedFolderError, LinkedFolderNote, LinkedFolderStatus,
    add_linked_folder, configured_linked_folders, linked_folder_status, list_linked_folder_notes,
    list_linked_folders, read_linked_folder_note, refresh_linked_folder, remove_linked_folder,
    save_linked_folder_note, spawn_linked_folder_note, update_linked_folder_description,
};
pub use live::{LiveEvent, LiveMode, LiveSessionHandle, start_live_session};
pub use mcp::{
    McpError, McpRegistryArgInput, McpRegistryEntry, McpRegistryEnvVar, McpServer, add_mcp_server,
    add_remote_mcp_server, allow_mcp_tool, allow_tool_in, call_configured_mcp_tool, call_mcp_tool,
    clear_mcp_servers, clear_servers_in, close_all_mcp_sessions, close_mcp_session,
    configured_mcp_servers, disallow_mcp_tool, disallow_tool_in, drain_mcp_notifications,
    expand_registry_entry, get_server_prompt, is_mcp_tool_allowed, list_mcp_servers,
    list_server_prompts, list_server_resources, list_server_tools, mcp_registry,
    mcp_registry_entry, mcp_server_tool_names, mcp_tool_allowlist, read_server_resource,
    reauth_mcp_server, remove_mcp_server, remove_server_in, set_mcp_server_disabled,
    set_server_disabled_in, test_remote_mcp_connection, update_mcp_server, update_server_in,
    upsert_server_in,
};
pub use memory::{
    BackgroundTaskRecord, BackgroundTaskStatus, CHAT_CLI_ID, ChatSession, ConversationChanges,
    ConversationSnapshot, DEFAULT_CONVERSATION_ID, Fact, InteractionMemory, LearnedSkill,
    MemoryError, MemoryStore, WorkspaceSession, generate_cli_session_id, is_cli_chat_id,
    memory_path, scoped_chat_id, subagent_name,
};
pub use mic_transcribe::{
    MicRecordingHandle, MicTranscribeError, start_recording, stop_recording, transcribe_recording,
};
pub use orchestration::{
    ActivePlan, AgentApproval, AgentProgress, AgentResult, ApprovalOutcome, AskUserOption,
    AskUserQuestion, ExecutionEvidence, ExecutionState, MCP_ALLOW_ALL_SENTINEL, OrchestrationError,
    PlanTaskItem, RunTelemetrySummary, ToolExecutionRecord, cancel_worktree_task,
    compact_agent_progress, discard_worktree_task, format_turn_failure_message,
    get_worktree_task_diff, is_dummy_value, is_rate_limit_error, list_worktree_tasks,
    merge_worktree_task, orchestrate_agent_loop, orchestrate_chat,
    orchestrate_chat_events_with_fallback, orchestrate_chat_stream,
    orchestrate_chat_stream_with_fallback, orchestrate_chat_with_fallback, start_worktree_task,
    with_turn_start_listener,
};
pub use pictures::{
    PictureEntry, PictureError, delete_saved_picture, list_saved_pictures, parse_data_uri,
    save_chat_images, save_sent_image,
};
pub use repo_map::{RepoMapSummary, generate_repo_map};
pub use safety::{
    Capability, SafetyError, SafetyTier, ShellClassification, ShellCommandMode,
    assert_path_capability, classify_shell_command, shell_mode_allowed,
};
pub use semantic::{
    SemanticChunk, SemanticError, SemanticHit, SemanticIndex, index_semantic_code,
    search_semantic_code,
};
pub use shell::{
    SandboxAvailability, ShellError, ShellOutput, run_shell_command, sandbox_availability,
};
pub use skills::{SkillError, learn_skill, learned_skills_context};
pub use speech::{
    DetectSilenceRequest, SilenceRange, SpeechError, TranscribeRequest, TranscriptSegment,
    TranscriptionResult, detect_silence, transcribe,
};
pub use stock::{StockError, StockReport, stock};
pub use subagents::{
    SubagentDefinition, SubagentDraft, delete_subagent, find_subagent, list_subagents,
    save_subagent,
};
pub use subtitle::{
    BurnSubtitleRequest, SubtitleError, SubtitleStyle, TranslateSubtitleRequest, burn_subtitles,
    generate_srt, secs_to_srt_timestamp, translate_subtitles,
};
pub use symbols::{
    CodeSymbol, SymbolError, SymbolIndex, SymbolReference, build_symbol_index, find_definition,
    find_references,
};
pub use system::discovery::{
    DetectedProvider, EnvironmentDiscovery, discover_environment, has_configured_provider,
};
pub use system::knowledge_engine::{
    TieredDocSearchResult, create_project_doc, search_project_knowledge,
};
pub use system::project_detector::{ProjectArchitectureSummary, detect_project_deep};
pub use tasks::{Task, TaskError, TaskStore};
pub use timeline::{
    RenderTimelineRequest, RenderTimelineResult, Timeline, TimelineAudio, TimelineClip,
    TimelineEffect, TimelineError, TimelineOutput, TimelineSubtitle, render_timeline,
    timeline_from_json, timeline_to_json,
};
pub use tts::{TtsUrl, google_tts_urls};
pub use video_edit::{
    CropRequest, DuckMusicRequest, ExportRequest, ExtractAudioRequest, MergeRequest,
    RemoveSilenceRequest, ReorderClipsRequest, ResizeRequest, TrimRequest, VideoEditError,
    VideoEditResult, VideoInfo, ZoomSpeakerRequest, audio_duck_music, effect_zoom_on_speaker,
    timeline_reorder, video_crop, video_export, video_extract_audio, video_load, video_merge,
    video_remove_silence, video_resize, video_trim,
};
pub use video_gen::{VideoGenError, VideoGenRequest, VideoGenResponse, generate_video};
pub use weather::{WeatherError, WeatherReport, weather};
pub use wiki::{
    MigrationReport, WikiError, WikiInboxItem, WikiOverview, WikiPage, WikiPageSummary,
    WikiProfile, WikiSearchHit, WikiStore, WikiStructuralLint, default_wiki_path,
    detect_repo_wiki_path, migrate_from_sqlite_if_needed, resolve_wiki_path,
};
pub mod api_server;
pub use api_server::start_api_server;
pub use channels::start_channels;
pub use integrations::channels;

pub static HTTP_CLIENT: std::sync::LazyLock<reqwest::Client> =
    std::sync::LazyLock::new(reqwest::Client::new);

pub static ACTIVE_AGENTS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, tokio::task::AbortHandle>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

pub fn unregister_agent(chat_id: &str, task_id: tokio::task::Id) {
    let mut agents = ACTIVE_AGENTS.lock().unwrap();
    if agents
        .get(chat_id)
        .is_some_and(|handle| handle.id() == task_id)
    {
        agents.remove(chat_id);
    }
}

pub fn cancel_agent(chat_id: &str) -> bool {
    let turns = crate::orchestration::run_control::cancel(chat_id);
    let mcp_calls = crate::mcp::cancel_mcp_calls(chat_id);
    crate::mods::shutdown_chat(chat_id);
    let mut agents = ACTIVE_AGENTS.lock().unwrap();
    if let Some(handle) = agents.remove(chat_id) {
        if mcp_calls == 0 {
            handle.abort();
        } else {
            // Give the cooperative MCP wait time to record its terminal status;
            // the abort remains a bounded fallback if the server cannot be reached.
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(1500));
                handle.abort();
            });
        }
        true
    } else {
        mcp_calls > 0 || turns > 0
    }
}

#[cfg(test)]
mod agent_registration_tests {
    #[tokio::test]
    async fn agent_registration_cleanup_keeps_a_new_run_cancellable() {
        let chat = uuid::Uuid::new_v4().to_string();
        let previous = tokio::spawn(std::future::pending::<()>());
        let next = tokio::spawn(std::future::pending::<()>());
        super::ACTIVE_AGENTS
            .lock()
            .unwrap()
            .insert(chat.clone(), next.abort_handle());
        super::unregister_agent(&chat, previous.id());
        let cancellable = super::cancel_agent(&chat);
        previous.abort();
        next.abort();
        assert!(
            cancellable,
            "completion of a cancelled run must not unregister its replacement"
        );
    }
}

pub use orchestration::approvals::ApprovalRegistry;

/// The HTTP approval registry. Native Desktop owns a separate instance of the same module.
pub static PENDING_APPROVALS: std::sync::LazyLock<ApprovalRegistry> =
    std::sync::LazyLock::new(ApprovalRegistry::default);

/// Resolve once by token. Explicitly blank answers decline; non-empty feedback wins
/// over `approved`. Unknown, consumed and cancelled tokens return `false`.
pub fn resolve_pending_approval(token: &str, approved: bool, answer: Option<String>) -> bool {
    PENDING_APPROVALS.resolve(token, approved, answer)
}

#[cfg(test)]
mod approval_resolution_tests {
    use super::*;

    #[tokio::test]
    async fn explicitly_empty_approval_answers_decline_instead_of_approving() {
        for answer in ["", " \t\n"] {
            let mut token = String::new();
            let result = PENDING_APPROVALS
                .request(|emitted| {
                    token = emitted.to_owned();
                    assert!(resolve_pending_approval(emitted, true, Some(answer.into())));
                    Ok(())
                })
                .await
                .unwrap();
            assert_eq!(result, ApprovalOutcome::Denied);
            assert!(!resolve_pending_approval(&token, true, None));
        }
    }
}

/// Plain-text notices from detached background tasks (currently just
/// [`linked_folders::spawn_linked_folder_note`]) that a UI surface can drain
/// and display whenever convenient — mirrors how `crates/mint-cli`'s `/bg`
/// job queue works, just at the process level since linked-folder notes can
/// be written from any of the CLI/desktop/web chat paths, not CLI-only code.
pub static LINKED_FOLDER_NOTICES: std::sync::LazyLock<std::sync::Mutex<Vec<String>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(Vec::new()));

pub fn push_linked_folder_notice(message: String) {
    LINKED_FOLDER_NOTICES.lock().unwrap().push(message);
}

pub fn take_linked_folder_notices() -> Vec<String> {
    std::mem::take(&mut *LINKED_FOLDER_NOTICES.lock().unwrap())
}

static STDERR_DIAGNOSTICS_SUPPRESSED: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// RAII guard returned by [`suppress_stderr_diagnostics`]. While at least one
/// guard is alive (for example, while the full-screen TUI owns the terminal),
/// [`log_background_warning`] suppresses raw `stderr` writes so background
/// tasks cannot bleed onto the alternate screen and corrupt the TUI layout.
#[derive(Debug)]
pub struct StderrDiagnosticsGuard {
    _private: (),
}

impl Drop for StderrDiagnosticsGuard {
    fn drop(&mut self) {
        STDERR_DIAGNOSTICS_SUPPRESSED.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

/// Suppresses [`log_background_warning`] writes to `stderr` until the returned
/// guard is dropped. Supports nested guards safely.
#[must_use]
pub fn suppress_stderr_diagnostics() -> StderrDiagnosticsGuard {
    STDERR_DIAGNOSTICS_SUPPRESSED.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    StderrDiagnosticsGuard { _private: () }
}

/// Returns whether background `stderr` diagnostics are currently suppressed.
pub fn stderr_diagnostics_suppressed() -> bool {
    STDERR_DIAGNOSTICS_SUPPRESSED.load(std::sync::atomic::Ordering::Acquire) > 0
}

/// Logs a non-fatal background diagnostic message to `stderr` unless a
/// full-screen UI currently holds a [`StderrDiagnosticsGuard`].
pub fn log_background_warning(message: impl std::fmt::Display) {
    if !stderr_diagnostics_suppressed() {
        eprintln!("{message}");
    }
}

#[cfg(test)]
mod linked_folder_notice_tests {
    use super::*;

    #[test]
    fn pushed_notices_are_drained_exactly_once() {
        // Isolate from other tests touching the same process-global queue.
        let _ = take_linked_folder_notices();

        push_linked_folder_notice("Saved note to Food (Food/mint-notes/2026-08-09.md)".into());
        push_linked_folder_notice(
            "Saved note to YouTube (YouTube/mint-notes/2026-08-09.md)".into(),
        );

        let notices = take_linked_folder_notices();
        assert_eq!(notices.len(), 2);
        assert!(notices[0].contains("Food"));

        // Draining empties the queue.
        assert!(take_linked_folder_notices().is_empty());
    }

    #[test]
    fn stderr_diagnostics_guard_nests_and_restores_on_drop() {
        assert!(!stderr_diagnostics_suppressed());
        {
            let _outer = suppress_stderr_diagnostics();
            assert!(stderr_diagnostics_suppressed());
            {
                let _inner = suppress_stderr_diagnostics();
                assert!(stderr_diagnostics_suppressed());
            }
            assert!(stderr_diagnostics_suppressed());
        }
        assert!(!stderr_diagnostics_suppressed());
    }
}
