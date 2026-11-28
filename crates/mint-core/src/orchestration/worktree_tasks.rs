use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use tokio::task::JoinHandle;

use crate::git::{
    MergeOutcome, WorkspaceFileChange, create_worktree, merge_worktree, remove_worktree,
    worktree_diff,
};
use crate::memory::{BackgroundTaskRecord, BackgroundTaskStatus, MemoryStore};
use crate::{AgentApproval, ApprovalOutcome, MintConfig};

use super::orchestrate_agent_loop;

static ACTIVE_WORKTREE_TASKS: LazyLock<Mutex<HashMap<String, JoinHandle<()>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static ACTIVE_WORKTREE_REPOS: LazyLock<Mutex<HashMap<String, PathBuf>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static FINISHED_NOTICES: LazyLock<Mutex<Vec<String>>> = LazyLock::new(|| Mutex::new(Vec::new()));

pub fn active_count_for(repo_root: &Path) -> usize {
    let target = repo_root
        .canonicalize()
        .unwrap_or_else(|_| repo_root.to_path_buf());
    ACTIVE_WORKTREE_REPOS
        .lock()
        .map(|map| {
            map.values()
                .filter(|root| {
                    *root == &target || root.starts_with(&target) || target.starts_with(root)
                })
                .count()
        })
        .unwrap_or(0)
}

pub fn take_finished_notices() -> Vec<String> {
    FINISHED_NOTICES
        .lock()
        .map(|mut notices| std::mem::take(&mut *notices))
        .unwrap_or_default()
}

pub(crate) fn push_finished_notice(notice: String) {
    if let Ok(mut notices) = FINISHED_NOTICES.lock() {
        notices.push(notice);
    }
}

/// Build a proactive morning briefing prompt for `cron` jobs covering recent commits,
/// pending worktree tasks, and repository health (silent unless actionable).
pub fn morning_briefing_prompt() -> &'static str {
    "Review recent git commits (last 24h), any pending Autonomous Worktree Tasks in this workspace, and run quick project health checks. Provide a concise actionable briefing highlighting only changes, completed/failed tasks, or broken checks."
}

fn short_task_id() -> String {
    let raw = uuid::Uuid::new_v4().to_string().replace('-', "");
    raw[..10].to_string()
}

fn path_inside_worktree(worktree_root: &Path, target_path: &str) -> bool {
    let candidate = Path::new(target_path);
    let resolved = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        worktree_root.join(candidate)
    };
    let canonical_root = worktree_root
        .canonicalize()
        .unwrap_or_else(|_| worktree_root.to_path_buf());
    let canonical_target = resolved.canonicalize().unwrap_or(resolved);
    canonical_target.starts_with(&canonical_root)
}

fn worktree_approval(
    worktree_root: &Path,
    approval: &AgentApproval,
) -> Result<ApprovalOutcome, String> {
    match approval {
        AgentApproval::RunShell { command, .. } => {
            let lower = command.trim().to_ascii_lowercase();
            if lower.contains("git push") || lower.contains("rm -rf /") {
                Ok(ApprovalOutcome::Denied)
            } else {
                Ok(ApprovalOutcome::Approved)
            }
        }
        AgentApproval::WriteFile { path, .. }
        | AgentApproval::ApplyPatch { path, .. }
        | AgentApproval::SkillWrite { path, .. }
        | AgentApproval::NoteWrite { path, .. } => {
            if path_inside_worktree(worktree_root, path) {
                Ok(ApprovalOutcome::Approved)
            } else {
                Ok(ApprovalOutcome::Denied)
            }
        }
        AgentApproval::AskUser { .. } | AgentApproval::UserApproval { .. } => {
            Ok(ApprovalOutcome::Denied)
        }
        _ => Ok(ApprovalOutcome::Approved),
    }
}

fn scoped_worktree_config(base: &MintConfig, worktree_path: &Path) -> MintConfig {
    let mut cfg = base.clone();
    let wt = worktree_path.to_path_buf();
    if !cfg.allowed_read_paths.iter().any(|p| p == &wt) {
        cfg.allowed_read_paths.push(wt.clone());
    }
    if !cfg.allowed_write_paths.iter().any(|p| p == &wt) {
        cfg.allowed_write_paths.push(wt);
    }
    cfg
}

/// Start an autonomous agent task in an isolated `git worktree` and track it in SQLite.
pub fn start_worktree_task(
    repo_root: &Path,
    prompt: &str,
    config: &MintConfig,
    base_branch: Option<&str>,
) -> Result<BackgroundTaskRecord, String> {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return Err("Task prompt cannot be empty".to_string());
    }

    let task_id = short_task_id();
    let wt = create_worktree(repo_root, &task_id, base_branch)?;
    let chat_id = format!("worktree::{task_id}");

    let record = BackgroundTaskRecord {
        id: task_id.clone(),
        chat_id: chat_id.clone(),
        repo_root: wt.repo_root.to_string_lossy().into_owned(),
        worktree_path: wt.worktree_path.to_string_lossy().into_owned(),
        branch_name: wt.branch_name.clone(),
        base_branch: wt.base_branch.clone(),
        prompt: trimmed.to_string(),
        status: BackgroundTaskStatus::Running,
        summary: None,
        error: None,
        created_at: String::new(),
        updated_at: String::new(),
    };

    let store = MemoryStore::open_default().map_err(|e| e.to_string())?;
    store
        .insert_background_task(&record)
        .map_err(|e| e.to_string())?;
    let persisted = store
        .get_background_task(&task_id)
        .map_err(|e| e.to_string())?
        .unwrap_or(record);

    let scoped_cfg = scoped_worktree_config(config, &wt.worktree_path);
    let wt_path = wt.worktree_path.clone();
    let repo_canonical = wt
        .repo_root
        .canonicalize()
        .unwrap_or_else(|_| wt.repo_root.clone());
    let prompt_owned = trimmed.to_string();
    let task_id_for_job = task_id.clone();
    let branch_for_notice = wt.branch_name.clone();

    if let Ok(mut repos) = ACTIVE_WORKTREE_REPOS.lock() {
        repos.insert(task_id.clone(), repo_canonical);
    }

    let handle = tokio::spawn(async move {
        let wt_for_approve = wt_path.clone();
        let outcome = orchestrate_agent_loop(
            &scoped_cfg,
            &prompt_owned,
            &wt_path,
            None,
            None,
            None,
            Some(&chat_id),
            None,
            None,
            None,
            true,
            false,
            move |approval| worktree_approval(&wt_for_approve, approval),
            |_progress| {},
            |_chunk| {},
        )
        .await;

        if let Ok(store) = MemoryStore::open_default() {
            match outcome {
                Ok(res) => {
                    let summary = res.summary.trim();
                    let summary_opt = if summary.is_empty() {
                        Some("Completed worktree task.".to_string())
                    } else {
                        Some(summary.to_string())
                    };
                    let _ = store.update_background_task_status(
                        &task_id_for_job,
                        BackgroundTaskStatus::NeedsReview,
                        summary_opt.as_deref(),
                        None,
                    );
                    push_finished_notice(format!(
                        "Worktree task {task_id_for_job} ({branch_for_notice}) ready for review — use /tasks diff {task_id_for_job} or /tasks merge {task_id_for_job}."
                    ));
                }
                Err(err) => {
                    let _ = store.update_background_task_status(
                        &task_id_for_job,
                        BackgroundTaskStatus::Failed,
                        None,
                        Some(&err.to_string()),
                    );
                    push_finished_notice(format!(
                        "Worktree task {task_id_for_job} ({branch_for_notice}) failed: {err}"
                    ));
                }
            }
        }

        if let Ok(mut map) = ACTIVE_WORKTREE_TASKS.lock() {
            map.remove(&task_id_for_job);
        }
        if let Ok(mut repos) = ACTIVE_WORKTREE_REPOS.lock() {
            repos.remove(&task_id_for_job);
        }
    });

    if let Ok(mut map) = ACTIVE_WORKTREE_TASKS.lock() {
        map.insert(task_id, handle);
    }

    Ok(persisted)
}

pub fn list_worktree_tasks(repo_root: Option<&Path>) -> Result<Vec<BackgroundTaskRecord>, String> {
    let store = MemoryStore::open_default().map_err(|e| e.to_string())?;
    let root_str = repo_root.map(|p| p.to_string_lossy().into_owned());
    store
        .list_background_tasks(root_str.as_deref())
        .map_err(|e| e.to_string())
}

pub fn get_worktree_task_diff(task_id: &str) -> Result<Vec<WorkspaceFileChange>, String> {
    let store = MemoryStore::open_default().map_err(|e| e.to_string())?;
    let task = store
        .get_background_task(task_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Background task '{task_id}' not found"))?;
    worktree_diff(Path::new(&task.worktree_path), &task.base_branch)
}

pub fn cancel_worktree_task(task_id: &str) -> Result<bool, String> {
    let store = MemoryStore::open_default().map_err(|e| e.to_string())?;
    let Some(task) = store
        .get_background_task(task_id)
        .map_err(|e| e.to_string())?
    else {
        return Ok(false);
    };
    let _ = crate::cancel_agent(&task.chat_id);
    if let Ok(mut map) = ACTIVE_WORKTREE_TASKS.lock()
        && let Some(handle) = map.remove(task_id)
    {
        handle.abort();
    }
    if let Ok(mut repos) = ACTIVE_WORKTREE_REPOS.lock() {
        repos.remove(task_id);
    }
    let _ = store.update_background_task_status(
        task_id,
        BackgroundTaskStatus::Failed,
        task.summary.as_deref(),
        Some("Cancelled by user"),
    );
    Ok(true)
}

pub fn merge_worktree_task(task_id: &str) -> Result<MergeOutcome, String> {
    let store = MemoryStore::open_default().map_err(|e| e.to_string())?;
    let task = store
        .get_background_task(task_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Background task '{task_id}' not found"))?;
    if task.status == BackgroundTaskStatus::Running {
        return Err("Task is still running; wait for completion or cancel first".to_string());
    }
    let outcome = merge_worktree(
        &PathBuf::from(&task.repo_root),
        &PathBuf::from(&task.worktree_path),
        &task.branch_name,
        &task.base_branch,
    )?;
    store
        .update_background_task_status(
            task_id,
            BackgroundTaskStatus::Merged,
            task.summary.as_deref(),
            None,
        )
        .map_err(|e| e.to_string())?;
    Ok(outcome)
}

pub fn discard_worktree_task(task_id: &str) -> Result<(), String> {
    let store = MemoryStore::open_default().map_err(|e| e.to_string())?;
    let task = store
        .get_background_task(task_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Background task '{task_id}' not found"))?;
    let _ = cancel_worktree_task(task_id);
    remove_worktree(
        Path::new(&task.repo_root),
        Path::new(&task.worktree_path),
        &task.branch_name,
    )?;
    store
        .update_background_task_status(
            task_id,
            BackgroundTaskStatus::Discarded,
            task.summary.as_deref(),
            None,
        )
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worktree_approval_allows_edits_inside_worktree_and_denies_outside_or_push() {
        let wt = std::env::temp_dir().join(format!("mint-wt-approve-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&wt).unwrap();

        let inside = AgentApproval::WriteFile {
            path: "src/lib.rs".into(),
            content: String::new(),
            diff: String::new(),
        };
        assert_eq!(
            worktree_approval(&wt, &inside).unwrap(),
            ApprovalOutcome::Approved
        );

        let outside = AgentApproval::WriteFile {
            path: "/etc/passwd".into(),
            content: String::new(),
            diff: String::new(),
        };
        assert_eq!(
            worktree_approval(&wt, &outside).unwrap(),
            ApprovalOutcome::Denied
        );

        let push = AgentApproval::RunShell {
            command: "git push origin main".into(),
            mode: "workspace".into(),
            background: false,
        };
        assert_eq!(
            worktree_approval(&wt, &push).unwrap(),
            ApprovalOutcome::Denied
        );

        let _ = std::fs::remove_dir_all(&wt);
    }
}
