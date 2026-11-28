use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{
    WorkspaceFileChange, get_current_branch, get_head_hash, is_git_repo,
    read_workspace_git_diff_against,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeInfo {
    pub task_id: String,
    pub repo_root: PathBuf,
    pub worktree_path: PathBuf,
    pub branch_name: String,
    pub base_branch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MergeOutcome {
    pub merged_commit: String,
    pub files_changed: usize,
    pub cleaned_up: bool,
}

fn sanitize_task_id(task_id: &str) -> String {
    let cleaned: String = task_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('-');
    if trimmed.is_empty() {
        "task".to_string()
    } else {
        trimmed.to_string()
    }
}

fn resolve_repo_root(path: &Path) -> Result<PathBuf, String> {
    if !is_git_repo(path) {
        return Err(format!("{} is not inside a Git repository", path.display()));
    }
    let output = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(path)
        .output()
        .map_err(|e| format!("Failed to resolve git root: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Ok(PathBuf::from(raw))
}

fn ensure_worktree_excluded(repo_root: &Path) -> Result<(), String> {
    let out = Command::new("git")
        .args(["rev-parse", "--git-common-dir"])
        .current_dir(repo_root)
        .output()
        .map_err(|e| format!("Failed to locate git common dir: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let git_dir = if Path::new(&raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        repo_root.join(raw)
    };
    let info_dir = git_dir.join("info");
    fs::create_dir_all(&info_dir).map_err(|e| format!("Failed to create git info dir: {e}"))?;
    let exclude_path = info_dir.join("exclude");
    let existing = fs::read_to_string(&exclude_path).unwrap_or_default();
    let pattern = ".mint/worktrees/";
    if !existing.lines().any(|line| line.trim() == pattern) {
        let mut updated = existing;
        if !updated.is_empty() && !updated.ends_with('\n') {
            updated.push('\n');
        }
        updated.push_str(pattern);
        updated.push('\n');
        fs::write(&exclude_path, updated)
            .map_err(|e| format!("Failed to update git exclude: {e}"))?;
    }
    Ok(())
}

/// Create an isolated `git worktree` under `<repo_root>/.mint/worktrees/<task_id>`
/// on branch `mint/task-<task_id>`.
pub fn create_worktree(
    repo_root: &Path,
    task_id: &str,
    base_branch: Option<&str>,
) -> Result<WorktreeInfo, String> {
    let repo_root = resolve_repo_root(repo_root)?;
    ensure_worktree_excluded(&repo_root)?;

    let safe_id = sanitize_task_id(task_id);
    let branch_name = format!("mint/task-{safe_id}");
    let worktree_path = repo_root.join(".mint").join("worktrees").join(&safe_id);
    if let Some(parent) = worktree_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create worktrees directory: {e}"))?;
    }

    let base = match base_branch {
        Some(b) if !b.trim().is_empty() => b.trim().to_string(),
        _ => get_current_branch(&repo_root)
            .filter(|b| !b.is_empty() && b != "HEAD")
            .unwrap_or_else(|| "HEAD".to_string()),
    };

    let output = Command::new("git")
        .args([
            "worktree",
            "add",
            "-b",
            &branch_name,
            &worktree_path.to_string_lossy(),
            &base,
        ])
        .current_dir(&repo_root)
        .output()
        .map_err(|e| format!("Failed to run git worktree add: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(format!("git worktree add failed: {stderr}"));
    }

    Ok(WorktreeInfo {
        task_id: safe_id,
        repo_root,
        worktree_path,
        branch_name,
        base_branch: base,
    })
}

/// Read all changes (committed + uncommitted + untracked) in `worktree_path` relative to `base_branch`.
pub fn worktree_diff(
    worktree_path: &Path,
    base_branch: &str,
) -> Result<Vec<WorkspaceFileChange>, String> {
    if !worktree_path.exists() {
        return Ok(Vec::new());
    }
    read_workspace_git_diff_against(worktree_path, base_branch)
}

fn commit_uncommitted_in_worktree(worktree_path: &Path, message: &str) -> Result<bool, String> {
    let status = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(worktree_path)
        .output()
        .map_err(|e| format!("Failed to check worktree status: {e}"))?;
    if !status.status.success() {
        return Err(String::from_utf8_lossy(&status.stderr).trim().to_string());
    }
    if String::from_utf8_lossy(&status.stdout).trim().is_empty() {
        return Ok(false);
    }

    let add = Command::new("git")
        .args(["add", "-A"])
        .current_dir(worktree_path)
        .output()
        .map_err(|e| format!("Failed to stage worktree changes: {e}"))?;
    if !add.status.success() {
        return Err(String::from_utf8_lossy(&add.stderr).trim().to_string());
    }

    let commit = Command::new("git")
        .args([
            "-c",
            "user.name=Mint Agent",
            "-c",
            "user.email=mint-agent@local",
            "commit",
            "-m",
            message,
        ])
        .current_dir(worktree_path)
        .output()
        .map_err(|e| format!("Failed to commit worktree changes: {e}"))?;
    if !commit.status.success() {
        return Err(String::from_utf8_lossy(&commit.stderr).trim().to_string());
    }
    Ok(true)
}

/// Commit any pending changes in `worktree_path`, merge `branch` into `target_branch`
/// in `repo_root`, and remove the worktree + temporary branch on success.
/// On merge conflict, aborts the merge cleanly and leaves the worktree intact.
pub fn merge_worktree(
    repo_root: &Path,
    worktree_path: &Path,
    branch: &str,
    target_branch: &str,
) -> Result<MergeOutcome, String> {
    if worktree_path.exists() {
        let _ = commit_uncommitted_in_worktree(
            worktree_path,
            &format!("mint: background task changes ({branch})"),
        )?;
    }

    let diff_count = if worktree_path.exists() {
        worktree_diff(worktree_path, target_branch)
            .map(|d| d.len())
            .unwrap_or(0)
    } else {
        0
    };

    if target_branch != "HEAD" {
        let current = get_current_branch(repo_root).unwrap_or_default();
        if current != target_branch {
            let co = Command::new("git")
                .args(["checkout", target_branch])
                .current_dir(repo_root)
                .output()
                .map_err(|e| format!("Failed to checkout target branch {target_branch}: {e}"))?;
            if !co.status.success() {
                return Err(format!(
                    "Cannot checkout target branch {target_branch}: {}",
                    String::from_utf8_lossy(&co.stderr).trim()
                ));
            }
        }
    }

    let merge = Command::new("git")
        .args([
            "-c",
            "user.name=Mint Agent",
            "-c",
            "user.email=mint-agent@local",
            "merge",
            "--no-ff",
            "-m",
            &format!("Merge background task {branch}"),
            branch,
        ])
        .current_dir(repo_root)
        .output()
        .map_err(|e| format!("Failed to run git merge: {e}"))?;

    if !merge.status.success() {
        let _ = Command::new("git")
            .args(["merge", "--abort"])
            .current_dir(repo_root)
            .output();
        let detail = String::from_utf8_lossy(&merge.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&merge.stdout).trim().to_string();
        return Err(format!(
            "Merge conflict or error (aborted cleanly; worktree preserved): {detail} {stdout}"
        ));
    }

    let merged_commit = get_head_hash(repo_root).unwrap_or_default();
    let cleaned_up = remove_worktree(repo_root, worktree_path, branch).is_ok();

    Ok(MergeOutcome {
        merged_commit,
        files_changed: diff_count,
        cleaned_up,
    })
}

/// Force-remove a worktree directory and delete its temporary task branch.
pub fn remove_worktree(repo_root: &Path, worktree_path: &Path, branch: &str) -> Result<(), String> {
    if worktree_path.exists() {
        let out = Command::new("git")
            .args([
                "worktree",
                "remove",
                "--force",
                &worktree_path.to_string_lossy(),
            ])
            .current_dir(repo_root)
            .output();
        if !matches!(out, Ok(ref o) if o.status.success()) {
            let _ = fs::remove_dir_all(worktree_path);
        }
    }
    let _ = Command::new("git")
        .args(["worktree", "prune"])
        .current_dir(repo_root)
        .output();

    if !branch.trim().is_empty() {
        let _ = Command::new("git")
            .args(["branch", "-D", branch])
            .current_dir(repo_root)
            .output();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn init_repo(dir: &Path) {
        fs::create_dir_all(dir).unwrap();
        let run = |args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(dir)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        run(&["init", "-b", "main"]);
        run(&["config", "user.name", "Tester"]);
        run(&["config", "user.email", "tester@example.com"]);
        fs::write(dir.join("README.md"), "# Hello\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-m", "init"]);
    }

    #[test]
    fn create_diff_merge_and_cleanup_worktree_round_trip() {
        let root = std::env::temp_dir().join(format!("mint-wt-merge-{}", uuid::Uuid::new_v4()));
        init_repo(&root);

        let wt = create_worktree(&root, "t1", None).expect("create worktree");
        assert!(wt.worktree_path.exists());
        assert_eq!(wt.branch_name, "mint/task-t1");
        assert_eq!(wt.base_branch, "main");

        // Main repo status must remain clean because .mint/worktrees/ is excluded.
        let main_status = Command::new("git")
            .args(["status", "--porcelain"])
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(
            String::from_utf8_lossy(&main_status.stdout)
                .trim()
                .is_empty(),
            "main repo should stay clean"
        );

        // Edit file inside worktree; main repo stays untouched.
        fs::write(wt.worktree_path.join("feature.txt"), "new feature\n").unwrap();
        assert!(!root.join("feature.txt").exists());

        let changes = worktree_diff(&wt.worktree_path, &wt.base_branch).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].path, "feature.txt");

        let outcome =
            merge_worktree(&root, &wt.worktree_path, &wt.branch_name, &wt.base_branch).unwrap();
        assert!(outcome.cleaned_up);
        assert!(!outcome.merged_commit.is_empty());
        assert!(root.join("feature.txt").exists());
        assert!(!wt.worktree_path.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn merge_conflict_aborts_cleanly_and_preserves_worktree() {
        let root = std::env::temp_dir().join(format!("mint-wt-conflict-{}", uuid::Uuid::new_v4()));
        init_repo(&root);

        let wt = create_worktree(&root, "t2", None).expect("create worktree");
        fs::write(wt.worktree_path.join("README.md"), "worktree edit\n").unwrap();

        // Conflicting edit on main
        fs::write(root.join("README.md"), "main edit\n").unwrap();
        Command::new("git")
            .args(["add", "README.md"])
            .current_dir(&root)
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", "main change"])
            .current_dir(&root)
            .output()
            .unwrap();

        let err = merge_worktree(&root, &wt.worktree_path, &wt.branch_name, &wt.base_branch)
            .expect_err("expected conflict");
        assert!(err.contains("conflict") || err.contains("Merge"));
        // Worktree preserved and main repo is not stuck in MERGE_HEAD
        assert!(wt.worktree_path.exists());
        assert_eq!(
            fs::read_to_string(root.join("README.md")).unwrap(),
            "main edit\n"
        );

        remove_worktree(&root, &wt.worktree_path, &wt.branch_name).unwrap();
        assert!(!wt.worktree_path.exists());
        let _ = fs::remove_dir_all(&root);
    }
}
