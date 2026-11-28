use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::interactions::normalize_sqlite_utc_timestamp;
use super::{MemoryError, MemoryStore};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundTaskStatus {
    Queued,
    Running,
    NeedsReview,
    Merged,
    Failed,
    Discarded,
}

impl BackgroundTaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::NeedsReview => "needs_review",
            Self::Merged => "merged",
            Self::Failed => "failed",
            Self::Discarded => "discarded",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            "queued" => Self::Queued,
            "running" => Self::Running,
            "needs_review" => Self::NeedsReview,
            "merged" => Self::Merged,
            "discarded" => Self::Discarded,
            _ => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundTaskRecord {
    pub id: String,
    pub chat_id: String,
    pub repo_root: String,
    pub worktree_path: String,
    pub branch_name: String,
    pub base_branch: String,
    pub prompt: String,
    pub status: BackgroundTaskStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

fn background_task_row(row: &rusqlite::Row<'_>) -> Result<BackgroundTaskRecord, rusqlite::Error> {
    let status_raw: String = row.get(7)?;
    let created_raw: String = row.get(10)?;
    let updated_raw: String = row.get(11)?;
    Ok(BackgroundTaskRecord {
        id: row.get(0)?,
        chat_id: row.get(1)?,
        repo_root: row.get(2)?,
        worktree_path: row.get(3)?,
        branch_name: row.get(4)?,
        base_branch: row.get(5)?,
        prompt: row.get(6)?,
        status: BackgroundTaskStatus::parse(&status_raw),
        summary: row.get(8)?,
        error: row.get(9)?,
        created_at: normalize_sqlite_utc_timestamp(&created_raw),
        updated_at: normalize_sqlite_utc_timestamp(&updated_raw),
    })
}

impl MemoryStore {
    pub fn insert_background_task(&self, record: &BackgroundTaskRecord) -> Result<(), MemoryError> {
        let connection = self.connection()?;
        connection.execute(
            "INSERT INTO background_tasks (
                id, chat_id, repo_root, worktree_path, branch_name, base_branch,
                prompt, status, summary, error
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                record.id,
                record.chat_id,
                record.repo_root,
                record.worktree_path,
                record.branch_name,
                record.base_branch,
                record.prompt,
                record.status.as_str(),
                record.summary,
                record.error,
            ],
        )?;
        Ok(())
    }

    pub fn update_background_task_status(
        &self,
        id: &str,
        status: BackgroundTaskStatus,
        summary: Option<&str>,
        error: Option<&str>,
    ) -> Result<bool, MemoryError> {
        let connection = self.connection()?;
        let affected = connection.execute(
            "UPDATE background_tasks
             SET status = ?2,
                 summary = COALESCE(?3, summary),
                 error = ?4,
                 updated_at = CURRENT_TIMESTAMP
             WHERE id = ?1",
            params![id, status.as_str(), summary, error],
        )?;
        Ok(affected > 0)
    }

    pub fn get_background_task(
        &self,
        id: &str,
    ) -> Result<Option<BackgroundTaskRecord>, MemoryError> {
        let connection = self.connection()?;
        let row = connection
            .query_row(
                "SELECT id, chat_id, repo_root, worktree_path, branch_name, base_branch,
                        prompt, status, summary, error, created_at, updated_at
                 FROM background_tasks
                 WHERE id = ?1",
                params![id],
                background_task_row,
            )
            .optional()?;
        Ok(row)
    }

    pub fn list_background_tasks(
        &self,
        repo_root: Option<&str>,
    ) -> Result<Vec<BackgroundTaskRecord>, MemoryError> {
        let connection = self.connection()?;
        let mut items = Vec::new();
        if let Some(root) = repo_root {
            let mut stmt = connection.prepare(
                "SELECT id, chat_id, repo_root, worktree_path, branch_name, base_branch,
                        prompt, status, summary, error, created_at, updated_at
                 FROM background_tasks
                 WHERE repo_root = ?1
                 ORDER BY updated_at DESC, rowid DESC",
            )?;
            let rows = stmt.query_map(params![root], background_task_row)?;
            for row in rows {
                items.push(row?);
            }
        } else {
            let mut stmt = connection.prepare(
                "SELECT id, chat_id, repo_root, worktree_path, branch_name, base_branch,
                        prompt, status, summary, error, created_at, updated_at
                 FROM background_tasks
                 ORDER BY updated_at DESC, rowid DESC",
            )?;
            let rows = stmt.query_map([], background_task_row)?;
            for row in rows {
                items.push(row?);
            }
        }
        Ok(items)
    }

    pub fn delete_background_task(&self, id: &str) -> Result<bool, MemoryError> {
        let connection = self.connection()?;
        let affected =
            connection.execute("DELETE FROM background_tasks WHERE id = ?1", params![id])?;
        Ok(affected > 0)
    }
}
