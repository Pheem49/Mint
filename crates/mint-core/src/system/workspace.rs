use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

const MAX_DEPTH: usize = 9;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedWorkspaceMedia {
    pub path: PathBuf,
    pub mime_type: &'static str,
    pub byte_length: u64,
}

/// Authorize one document/media file without reading its payload into memory.
pub fn prepare_media(
    root: &Path,
    relative: &str,
    config: &crate::MintConfig,
) -> Result<PreparedWorkspaceMedia, String> {
    let root = crate::assert_path_capability(root, crate::Capability::Read, config)
        .map_err(|error| error.to_string())?;
    let path = resolve(&root, relative)?;
    let path = crate::assert_path_capability(&path, crate::Capability::Read, config)
        .map_err(|error| error.to_string())?
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mime_type = match extension.as_str() {
        "pdf" => "application/pdf",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "weba" => "audio/webm",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "ogv" => "video/ogg",
        "mov" => "video/quicktime",
        _ => {
            return Err("Select a supported PDF, audio, or video file inside the workspace".into());
        }
    };
    let metadata = fs::metadata(&path).map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err("Select a media file".into());
    }
    Ok(PreparedWorkspaceMedia {
        path,
        mime_type,
        byte_length: metadata.len(),
    })
}

const MAX_PREVIEW_IMAGE_BYTES: u64 = 32 * 1024 * 1024;

/// Return image bytes over the existing IPC/API boundary, without a background service.
pub fn read_image(
    root: &Path,
    relative: &str,
    config: &crate::MintConfig,
) -> Result<String, String> {
    use base64::Engine;
    use std::io::Read;
    let root = crate::assert_path_capability(root, crate::Capability::Read, config)
        .map_err(|error| error.to_string())?;
    let path = resolve(&root, relative)?;
    crate::assert_path_capability(&path, crate::Capability::Read, config)
        .map_err(|error| error.to_string())?;
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mime = match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        _ => return Err("Select a supported image file inside the workspace".into()),
    };
    let file = fs::File::open(&path).map_err(|error| error.to_string())?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err("Select an image file".into());
    }
    if metadata.len() > MAX_PREVIEW_IMAGE_BYTES {
        return Err("Image preview supports files up to 32 MiB".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_PREVIEW_IMAGE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_PREVIEW_IMAGE_BYTES {
        return Err("Image preview supports files up to 32 MiB".into());
    }
    Ok(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}
/// Entries listed per folder. The rest are counted in `hidden`, never dropped silently.
const MAX_CHILDREN: usize = 5000;
const COLLAPSED: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "out",
    "build",
    "coverage",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceTreeEntry {
    pub name: String,
    pub path: String,
    pub kind: String,
    pub children: Vec<WorkspaceTreeEntry>,
    /// Entries of this folder left out of `children`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub hidden: usize,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSnapshot {
    pub path: String,
    pub tree: WorkspaceTreeEntry,
    pub git: crate::git::BranchInfo,
    pub revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceOperation {
    pub root: PathBuf,
    pub relative_path: String,
    pub revision: u64,
}

pub fn snapshot(operation: &WorkspaceOperation) -> Result<WorkspaceSnapshot, String> {
    let root = canonical_root(&operation.root)?;
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| root.display().to_string());
    let (children, hidden) = children(&root, &root, 0)?;
    Ok(WorkspaceSnapshot {
        path: root.display().to_string(),
        tree: WorkspaceTreeEntry {
            name,
            path: ".".into(),
            kind: "directory".into(),
            children,
            hidden,
        },
        git: crate::git::read_branch_info(&root)?,
        revision: operation.revision,
    })
}
pub fn resolve(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let root = canonical_root(root)?;
    let relative = Path::new(relative);
    if relative.as_os_str().is_empty() || relative.is_absolute() {
        return Err("workspace path must be relative".into());
    }
    if relative
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err("workspace path escapes root".into());
    }

    let candidate = root.join(relative);
    let mut existing = candidate.as_path();
    while !existing.exists() {
        existing = existing
            .parent()
            .ok_or_else(|| "workspace path escapes root".to_string())?;
    }
    let existing = existing.canonicalize().map_err(|e| e.to_string())?;
    if !existing.starts_with(&root) {
        return Err("workspace path escapes root".into());
    }
    Ok(candidate)
}
pub fn create_file(operation: &WorkspaceOperation) -> Result<WorkspaceSnapshot, String> {
    let path = resolve(&operation.root, &operation.relative_path)?;
    super::workspace_history::create(&operation.root, &path, false)?;
    snapshot(&WorkspaceOperation {
        revision: operation.revision + 1,
        ..operation.clone()
    })
}
pub fn create_folder(operation: &WorkspaceOperation) -> Result<WorkspaceSnapshot, String> {
    let path = resolve(&operation.root, &operation.relative_path)?;
    super::workspace_history::create(&operation.root, &path, true)?;
    snapshot(&WorkspaceOperation {
        revision: operation.revision + 1,
        ..operation.clone()
    })
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum SaveOutcome {
    /// `content` is the text now on disk.
    Saved { content: String },
    /// The file no longer holds the text the edit started from. Nothing was written.
    Conflict { content: String },
}

/// Save an edited text file, unless it changed since `expected` was read.
///
/// The previous version is kept in the workspace history, so the save can be
/// undone. Line endings and permissions stay as they were.
pub fn save_file(
    root: &Path,
    path: &str,
    content: &str,
    expected: &str,
    config: &crate::MintConfig,
) -> Result<SaveOutcome, String> {
    let root = canonical_root(root)?;
    let requested = Path::new(path);
    let candidate = if requested.is_absolute() {
        requested.to_path_buf()
    } else {
        resolve(&root, path)?
    };
    // Follow a link to the file itself, so the link is not replaced by a copy.
    let target = candidate
        .canonicalize()
        .map_err(|error| format!("Cannot save {path}: {error}"))?;
    if !target.starts_with(&root) {
        return Err("Only files inside the workspace can be saved".into());
    }
    for checked in [&candidate, &target] {
        crate::assert_path_capability(checked, crate::Capability::Write, config)
            .map_err(|error| error.to_string())?;
    }
    let read =
        || fs::read_to_string(&target).map_err(|error| format!("Cannot save {path}: {error}"));
    let current = read()?;
    if current != expected {
        return Ok(SaveOutcome::Conflict { content: current });
    }
    let content = with_line_endings_of(&current, content);
    if content == current {
        return Ok(SaveOutcome::Saved { content });
    }
    let pending = super::workspace_history::begin_edit(&root, &target)?;
    let current = read()?;
    if current != expected {
        return Ok(SaveOutcome::Conflict { content: current });
    }
    replace_file(&target, &content).map_err(|error| format!("Cannot save {path}: {error}"))?;
    pending.commit()?;
    Ok(SaveOutcome::Saved { content })
}

/// Text boxes turn every line ending into `\n`; put back the ones the file uses.
fn with_line_endings_of(original: &str, edited: &str) -> String {
    let windows = original.matches("\r\n").count();
    let unix = original.matches('\n').count() - windows;
    let edited = edited.replace("\r\n", "\n");
    if windows > unix {
        edited.replace('\n', "\r\n")
    } else {
        edited
    }
}

/// Write beside the file and swap it in, so a crash never leaves half a file.
fn replace_file(path: &Path, content: &str) -> std::io::Result<()> {
    use std::io::Write;
    let permissions = fs::metadata(path)?.permissions();
    if permissions.readonly() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the file is read-only",
        ));
    }
    let temp = path.with_file_name(format!(".mint-save-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(content.as_bytes())?;
        file.set_permissions(permissions)?;
        file.sync_all()?;
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

pub fn delete(operation: &WorkspaceOperation) -> Result<WorkspaceSnapshot, String> {
    let path = resolve(&operation.root, &operation.relative_path)?;
    super::workspace_history::record_trash(&operation.root, &path)?;
    snapshot(&WorkspaceOperation {
        revision: operation.revision + 1,
        ..operation.clone()
    })
}
pub fn move_item(
    operation: &WorkspaceOperation,
    destination: &str,
) -> Result<WorkspaceSnapshot, String> {
    let source = resolve(&operation.root, &operation.relative_path)?;
    let target = resolve(&operation.root, destination)?;
    super::workspace_history::move_item(&operation.root, &source, &target)?;
    snapshot(&WorkspaceOperation {
        revision: operation.revision + 1,
        ..operation.clone()
    })
}

pub fn undo_last(
    root: &Path,
    revision: u64,
    expected_id: Option<&str>,
) -> Result<WorkspaceSnapshot, String> {
    super::workspace_history::undo(root, expected_id)?
        .ok_or("There is no workspace action to undo")?;
    snapshot(&WorkspaceOperation {
        root: root.to_path_buf(),
        relative_path: "".into(),
        revision: revision + 1,
    })
}
fn canonical_root(root: &Path) -> Result<PathBuf, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    if root.is_dir() {
        Ok(root)
    } else {
        Err("workspace is not a directory".into())
    }
}
fn children(
    root: &Path,
    dir: &Path,
    depth: usize,
) -> Result<(Vec<WorkspaceTreeEntry>, usize), String> {
    if depth >= MAX_DEPTH {
        return Ok((vec![], 0));
    }
    let mut entries = fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .filter_map(|e| {
            let t = e.file_type().ok()?;
            if t.is_symlink() {
                return None;
            }
            Some((
                e.file_name().to_string_lossy().to_string(),
                e.path(),
                t.is_dir(),
            ))
        })
        .collect::<Vec<_>>();
    entries.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    let hidden = entries.len().saturating_sub(MAX_CHILDREN);
    entries.truncate(MAX_CHILDREN);
    let entries = entries
        .into_iter()
        .map(|(name, path, is_dir)| {
            let (children, hidden) = if is_dir && !COLLAPSED.contains(&name.as_str()) {
                children(root, &path, depth + 1)?
            } else {
                (vec![], 0)
            };
            Ok(WorkspaceTreeEntry {
                name,
                path: path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .to_string(),
                kind: if is_dir { "directory" } else { "file" }.into(),
                children,
                hidden,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok((entries, hidden))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn root() -> PathBuf {
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "mint-workspace-interface-{}-{suffix}",
            std::process::id()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn workspace_media_prepares_scoped_files_without_reading_large_payloads() {
        let root = root();
        let config = crate::MintConfig {
            allowed_read_paths: vec![root.clone()],
            ..Default::default()
        };
        for (name, mime) in [
            ("book.PDF", "application/pdf"),
            ("song.mp3", "audio/mpeg"),
            ("clip.webm", "video/webm"),
        ] {
            fs::write(root.join(name), [0_u8, 255, 128]).unwrap();
            let media = prepare_media(&root, name, &config).unwrap();
            assert_eq!(media.mime_type, mime);
            assert_eq!(media.byte_length, 3);
            assert_eq!(media.path, root.join(name).canonicalize().unwrap());
        }
        fs::File::create(root.join("large.mp4"))
            .unwrap()
            .set_len(1024 * 1024 * 1024)
            .unwrap();
        assert_eq!(
            prepare_media(&root, "large.mp4", &config)
                .unwrap()
                .byte_length,
            1024 * 1024 * 1024
        );
        fs::write(root.join("private.txt"), "not media").unwrap();
        assert!(prepare_media(&root, "private.txt", &config).is_err());
        assert!(prepare_media(&root, "../book.PDF", &config).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn workspace_media_rejects_links_outside_the_selected_root() {
        let root = root();
        let outside =
            std::env::temp_dir().join(format!("mint-outside-media-{}.mp4", uuid::Uuid::new_v4()));
        fs::write(&outside, [1_u8]).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("escape.mp4")).unwrap();
        let config = crate::MintConfig {
            allowed_read_paths: vec![root.clone()],
            ..Default::default()
        };
        assert!(prepare_media(&root, "escape.mp4", &config).is_err());
        fs::remove_file(outside).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn workspace_image_reads_binary_data_directly_and_rejects_unsupported_or_oversized_files() {
        let root = root();
        let config = crate::MintConfig {
            allowed_read_paths: vec![root.clone()],
            ..Default::default()
        };
        fs::write(root.join("photo.PNG"), [0_u8, 255, 128, 1]).unwrap();
        assert_eq!(
            read_image(&root, "photo.PNG", &config).unwrap(),
            "data:image/png;base64,AP+AAQ=="
        );
        fs::write(root.join("icon.svg"), "<svg/>").unwrap();
        assert_eq!(
            read_image(&root, "icon.svg", &config).unwrap(),
            "data:image/svg+xml;base64,PHN2Zy8+"
        );
        fs::write(root.join("notes.txt"), "hello").unwrap();
        assert!(read_image(&root, "notes.txt", &config).is_err());
        assert!(read_image(&root, "../photo.PNG", &config).is_err());
        assert!(read_image(&root, root.join("photo.PNG").to_str().unwrap(), &config).is_err());
        let large = fs::File::create(root.join("large.png")).unwrap();
        large.set_len(MAX_PREVIEW_IMAGE_BYTES + 1).unwrap();
        assert!(
            read_image(&root, "large.png", &config)
                .unwrap_err()
                .contains("32 MiB")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn workspace_image_rejects_symlinks_outside_its_source_root() {
        let root = root();
        let other = root
            .join("../")
            .join(format!("mint-outside-{}.png", uuid::Uuid::new_v4()));
        fs::write(&other, [1_u8, 2, 3]).unwrap();
        std::os::unix::fs::symlink(&other, root.join("escape.png")).unwrap();
        let config = crate::MintConfig {
            allowed_read_paths: vec![root.clone()],
            ..Default::default()
        };
        assert!(read_image(&root, "escape.png", &config).is_err());
        fs::remove_file(other).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn interface_workspace_operations_return_snapshots_and_advance_revision() {
        let root = root();
        let create = WorkspaceOperation {
            root: root.clone(),
            relative_path: "notes/todo.md".into(),
            revision: 4,
        };
        let folder = WorkspaceOperation {
            relative_path: "notes".into(),
            ..create.clone()
        };
        let snapshot = create_folder(&folder).unwrap();
        assert_eq!(snapshot.revision, 5);
        let file = WorkspaceOperation {
            revision: snapshot.revision,
            ..create
        };
        let snapshot = create_file(&file).unwrap();
        assert_eq!(snapshot.revision, 6);
        assert!(root.join("notes/todo.md").is_file());
        assert_eq!(
            snapshot.path,
            root.canonicalize().unwrap().display().to_string()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn interface_workspace_rejects_parent_traversal() {
        let root = root();
        let operation = WorkspaceOperation {
            root: root.clone(),
            relative_path: "../escape.txt".into(),
            revision: 0,
        };
        assert_eq!(
            create_file(&operation).unwrap_err(),
            "workspace path escapes root"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    #[test]
    fn interface_workspace_trash_preserves_file_and_folder_contents_for_restore() {
        let root = root().canonicalize().unwrap();
        fs::write(root.join("note.txt"), "keep this file").unwrap();
        fs::create_dir(root.join("notes")).unwrap();
        fs::write(root.join("notes/nested.txt"), "keep nested contents").unwrap();

        for (revision, relative_path) in ["note.txt", "notes"].into_iter().enumerate() {
            let operation = WorkspaceOperation {
                root: root.clone(),
                relative_path: relative_path.into(),
                revision: revision as u64,
            };
            let snapshot = delete(&operation).unwrap();
            assert_eq!(snapshot.revision, revision as u64 + 1);
            assert!(!root.join(relative_path).exists());
            assert!(
                !snapshot
                    .tree
                    .children
                    .iter()
                    .any(|entry| entry.name == relative_path)
            );

            let item = trash::os_limited::list()
                .unwrap()
                .into_iter()
                .find(|item| item.original_path() == root.join(relative_path))
                .expect("workspace item must be recoverable from system Trash");
            trash::os_limited::restore_all([item]).unwrap();
        }
        assert_eq!(
            fs::read_to_string(root.join("note.txt")).unwrap(),
            "keep this file"
        );
        assert_eq!(
            fs::read_to_string(root.join("notes/nested.txt")).unwrap(),
            "keep nested contents"
        );
        fs::remove_dir_all(root).unwrap();
    }
}
