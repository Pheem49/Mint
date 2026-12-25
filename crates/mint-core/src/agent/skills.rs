use std::{fs, path::Path};

use thiserror::Error;

use crate::{LearnedSkill, MemoryError, MemoryStore};

const MAX_SKILL_BYTES: u64 = 256 * 1024;
const MAX_CONTEXT_BYTES: usize = 64 * 1024;

#[derive(Debug, Error)]
pub enum SkillError {
    #[error("unable to resolve skill file {path}: {source}")]
    Resolve {
        path: String,
        source: std::io::Error,
    },
    #[error("skill path is not a file: {0}")]
    NotFile(String),
    #[error("skill file is too large ({0} bytes); limit is {MAX_SKILL_BYTES} bytes")]
    TooLarge(u64),
    #[error("Mint learn supports .md and .txt files only")]
    UnsupportedExtension,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Memory(#[from] MemoryError),
}

pub fn learn_skill(path: &Path) -> Result<LearnedSkill, SkillError> {
    let path = path.canonicalize().map_err(|source| SkillError::Resolve {
        path: path.display().to_string(),
        source,
    })?;
    let metadata = fs::metadata(&path)?;
    if !metadata.is_file() {
        return Err(SkillError::NotFile(path.display().to_string()));
    }
    if metadata.len() > MAX_SKILL_BYTES {
        return Err(SkillError::TooLarge(metadata.len()));
    }
    if !path
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|extension| matches!(extension.to_ascii_lowercase().as_str(), "md" | "txt"))
    {
        return Err(SkillError::UnsupportedExtension);
    }
    let content = fs::read_to_string(&path)?;
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("skill");
    Ok(MemoryStore::open_default()?.add_learned_skill(name, &path.to_string_lossy(), &content)?)
}

pub fn load_agent_rules_file(file_path: &Path, list: &mut Vec<LearnedSkill>) {
    if file_path.is_file() {
        if let Ok(content) = fs::read_to_string(file_path) {
            let name = file_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("AGENTS.md")
                .to_string();
            let description = parse_skill_description(&content)
                .or_else(|| Some("Workspace instructions and rules".to_string()));
            list.push(LearnedSkill {
                id: 0,
                name,
                source_path: file_path.to_string_lossy().to_string(),
                content,
                created_at: String::new(),
                description,
                is_workspace: false,
            });
        }
    }
}

pub fn learned_skills_context(
    workspace_root: Option<&Path>,
    chat_id: Option<&str>,
) -> Result<String, SkillError> {
    learned_skills_context_with_history(workspace_root, chat_id, "")
}

pub fn learned_skills_context_with_history(
    workspace_root: Option<&Path>,
    chat_id: Option<&str>,
    history: &str,
) -> Result<String, SkillError> {
    let memory = MemoryStore::open_default()?;
    let skills = crate::skill_inventory::skills_for_context(&memory, workspace_root)?;
    skills_context_from_with_history(&memory, skills, workspace_root, chat_id, history)
}

#[cfg(test)]
fn skills_context_from(
    memory: &MemoryStore,
    skills: Vec<LearnedSkill>,
    _workspace_root: Option<&Path>,
    chat_id: Option<&str>,
) -> Result<String, SkillError> {
    skills_context_from_with_history(memory, skills, _workspace_root, chat_id, "")
}

fn skills_context_from_with_history(
    memory: &MemoryStore,
    skills: Vec<LearnedSkill>,
    _workspace_root: Option<&Path>,
    chat_id: Option<&str>,
    history: &str,
) -> Result<String, SkillError> {
    let mut unique_skills = std::collections::BTreeMap::new();
    for mut skill in skills {
        let path = Path::new(&skill.source_path);
        if let Ok(canonical) = path.canonicalize() {
            skill.source_path = canonical.to_string_lossy().into_owned();
        }
        unique_skills.insert(skill.source_path.clone(), skill);
    }
    let mut catalog = String::from(
        "Choose only skills relevant to the task by their name and description. Before using an UNREAD skill, execute read_file on its Path without line limits. Do not read unrelated skills. READ means the exact unchanged content is retained in this request.\n\n",
    );
    let mut retained = String::new();
    for skill in unique_skills.into_values() {
        // Rules apply to every task; they are not optional skills.
        if is_rules_file(Path::new(&skill.source_path)) {
            if let Ok(content) = fs::read_to_string(&skill.source_path) {
                retained.push_str(&format!(
                    "Workspace instructions: {}\n{}\n\n",
                    skill.source_path, content
                ));
            }
            continue;
        }
        let current = fs::read_to_string(&skill.source_path).ok();
        let saved = match chat_id {
            Some(id) => memory.skill_read_content(id, &skill.source_path)?,
            None => None,
        };
        let available = current
            .as_ref()
            .filter(|content| saved.as_ref() == Some(*content));
        let body = available.map(|content| {
            format!(
                "Loaded skill: {}\nPath: {}\n{}\n\n",
                skill.name, skill.source_path, content
            )
        });
        // Never mark a skill READ if its full contents won't be sent to the model.
        let visible = available.is_some_and(|content| {
            history.contains(&format!("[Loaded skill: {}]\n{}", skill.name, content))
        });
        let replayable = body
            .as_ref()
            .is_some_and(|body| retained.len() + body.len() <= MAX_CONTEXT_BYTES);
        let loaded = visible || replayable;
        if replayable && !visible {
            retained.push_str(body.as_ref().unwrap());
        }
        let description = current
            .as_deref()
            .and_then(parse_skill_description)
            .or(skill.description)
            .unwrap_or_else(|| "No description provided".into());
        catalog.push_str(&format!(
            "Skill: {}\nDescription: {}\nPath: {}\nStatus: {}\n\n",
            skill.name,
            description,
            skill.source_path,
            if loaded {
                "READ — full unchanged content retained in this request."
            } else {
                "UNREAD — read this file through read_file before using it."
            }
        ));
    }
    Ok(format!("{catalog}\n{retained}"))
}

pub(super) fn is_rules_file(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|name| name.to_str()),
        Some("AGENTS.md" | "CLAUDE.md" | ".cursorrules" | "copilot-instructions.md")
    ) || path
        .parent()
        .is_some_and(|parent| parent.ends_with(".cursor/rules"))
}

/// Skill sources and their installed resources change persistent instructions.
/// Include taught source files even when they use an ordinary filename or have
/// been deleted and are about to be recreated. Lookup failures fail closed.
pub(crate) fn skill_edit_requires_approval(root: &Path, path: &Path) -> Result<bool, SkillError> {
    if is_skill_tree_path(root, path) {
        return Ok(true);
    }
    skill_edit_requires_approval_with_memory(&MemoryStore::open_default()?, root, path)
}

fn is_skill_tree_path(root: &Path, path: &Path) -> bool {
    if path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| matches!(name.to_ascii_lowercase().as_str(), "skill.md" | "skill.txt"))
    {
        return true;
    }
    let mut directories = vec![root.join(".agents/skills"), root.join("skills")];
    if let Some(home) = dirs::home_dir() {
        directories.push(home.join(".config/mint/mint-skills"));
    }
    directories.into_iter().any(|directory| {
        path.starts_with(&directory)
            || directory
                .canonicalize()
                .is_ok_and(|canonical| path.starts_with(canonical))
    })
}

fn skill_edit_requires_approval_with_memory(
    memory: &MemoryStore,
    root: &Path,
    path: &Path,
) -> Result<bool, SkillError> {
    if is_skill_tree_path(root, path) {
        return Ok(true);
    }
    let target = path.canonicalize().unwrap_or_else(|_| path.to_owned());
    // Match the complete registry, including sources outside the workspace.
    Ok(memory
        .learned_skill_sources()?
        .into_iter()
        .any(|source_path| {
            let source = Path::new(&source_path);
            source.canonicalize().unwrap_or_else(|_| source.to_owned()) == target
        }))
}

/// Resolve only a file the skill catalog actually advertises, including taught/global skills.
pub fn skill_for_read_path(root: &Path, path: &str) -> Option<LearnedSkill> {
    let canonical = root.join(path).canonicalize().ok()?;
    if is_rules_file(&canonical) {
        return None;
    }
    let memory = MemoryStore::open_default().ok()?;
    crate::skill_inventory::list_available_skills(&memory, Some(root))
        .ok()?
        .into_iter()
        .map(|entry| entry.skill)
        .find(|skill| {
            Path::new(&skill.source_path).canonicalize().ok().as_ref() == Some(&canonical)
        })
        .map(|mut skill| {
            skill.source_path = canonical.to_string_lossy().into_owned();
            skill
        })
}

/// Full skill reads intentionally don't use the normal 240-line source preview.
/// The receipt is saved only after a real, capability-checked read succeeds.
pub fn read_skill_file(
    memory: &MemoryStore,
    skill: &LearnedSkill,
    chat_id: &str,
    config: &crate::MintConfig,
) -> Result<String, SkillError> {
    let path = crate::assert_path_capability(
        Path::new(&skill.source_path),
        crate::Capability::Read,
        config,
    )
    .map_err(|error| std::io::Error::other(error.to_string()))?;
    let metadata = fs::metadata(&path)?;
    if metadata.len() > MAX_SKILL_BYTES {
        return Err(SkillError::TooLarge(metadata.len()));
    }
    let content = fs::read_to_string(&path)?;
    if content.len() as u64 > MAX_SKILL_BYTES {
        return Err(SkillError::TooLarge(content.len() as u64));
    }
    memory.record_skill_read(chat_id, &path.to_string_lossy(), &content)?;
    Ok(format!("[Loaded skill: {}]\n{}", skill.name, content))
}

/// Splits leading YAML frontmatter (`---\n...\n---`) from a skill document.
/// Returns `(frontmatter, body)` if a valid frontmatter block is present.
fn split_skill_frontmatter(content: &str) -> Option<(&str, &str)> {
    let trimmed = content.trim_start_matches('\u{feff}').trim_start();
    let after_open = trimmed
        .strip_prefix("---\r\n")
        .or_else(|| trimmed.strip_prefix("---\n"))?;

    let mut offset = 0;
    for line in after_open.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\r', '\n']);
        if bare.trim() == "---" {
            let frontmatter = &after_open[..offset];
            let body = &after_open[offset + line.len()..];
            return Some((frontmatter, body));
        }
        offset += line.len();
    }
    // Handle closing `---` at EOF with no trailing newline.
    let tail = &after_open[offset..];
    if tail.trim() == "---" {
        return Some((&after_open[..offset], ""));
    }
    None
}

/// Strips leading YAML frontmatter from a skill's raw markdown content so UI
/// previews show clean instructions without duplicating metadata.
pub fn strip_skill_frontmatter(content: &str) -> &str {
    match split_skill_frontmatter(content) {
        Some((_, body)) => body.trim_start_matches(['\r', '\n']),
        None => content.trim_start_matches('\u{feff}').trim(),
    }
}

/// Unescapes `\"` and `\\` inside a YAML double-quoted scalar in a single pass
/// so sequences like `\\"` become `\"` rather than `"`.
pub fn unescape_yaml_double_quoted(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

pub fn parse_skill_description(content: &str) -> Option<String> {
    let (frontmatter, _) = split_skill_frontmatter(content)?;
    for line in frontmatter.lines() {
        let line = line.trim();
        if let Some(desc) = line.strip_prefix("description:") {
            let val = desc.trim();
            if val.len() >= 2 && val.starts_with('"') && val.ends_with('"') {
                let inner = &val[1..val.len() - 1];
                return Some(unescape_yaml_double_quoted(inner));
            }
            if val.len() >= 2 && val.starts_with('\'') && val.ends_with('\'') {
                let inner = &val[1..val.len() - 1];
                return Some(inner.replace("''", "'"));
            }
            return Some(val.to_string());
        }
    }
    None
}

pub fn load_skills_from_dir(dir: &Path, list: &mut Vec<LearnedSkill>) {
    if !dir.is_dir() {
        return;
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                for filename in &["SKILL.md", "SKILL.txt", "skill.md", "skill.txt"] {
                    let skill_file = path.join(filename);
                    if skill_file.is_file() {
                        if let Ok(content) = fs::read_to_string(&skill_file) {
                            let name = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("skill")
                                .to_string();
                            let description = parse_skill_description(&content);
                            list.push(LearnedSkill {
                                id: 0,
                                name,
                                source_path: skill_file.to_string_lossy().to_string(),
                                content,
                                created_at: String::new(),
                                description,
                                is_workspace: false,
                            });
                        }
                        break;
                    }
                }
            } else if path.is_file()
                && let Some(ext) = path.extension().and_then(|e| e.to_str())
                && matches!(ext.to_ascii_lowercase().as_str(), "md" | "txt")
                && let Ok(content) = fs::read_to_string(&path)
            {
                let name = path
                    .file_stem()
                    .and_then(|n| n.to_str())
                    .unwrap_or("skill")
                    .to_string();
                let description = parse_skill_description(&content);
                list.push(LearnedSkill {
                    id: 0,
                    name,
                    source_path: path.to_string_lossy().to_string(),
                    content,
                    created_at: String::new(),
                    description,
                    is_workspace: false,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (std::path::PathBuf, MemoryStore, Vec<LearnedSkill>) {
        let root = std::env::temp_dir().join(format!(
            "mint-skill-context-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let directory = root.join(".agents/skills/review");
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("SKILL.md"),
            "---\ndescription: Review code\n---\nReview every changed function.",
        )
        .unwrap();
        let mut skills = Vec::new();
        load_skills_from_dir(&root.join(".agents/skills"), &mut skills);
        let memory = MemoryStore::open(root.join("memory.sqlite"));
        (root, memory, skills)
    }

    #[test]
    fn protects_skill_resources_and_flat_skills_but_not_ordinary_source_files() {
        let (root, memory, _) = fixture();
        for path in [
            ".agents/skills/build/scripts/build.sh",
            "skills/deploy.md",
            "skills/example/skill.txt",
            ".codex/skills/example/SKILL.md",
        ] {
            assert!(
                skill_edit_requires_approval_with_memory(&memory, &root, &root.join(path)).unwrap(),
                "{path}"
            );
        }
        assert!(
            !skill_edit_requires_approval_with_memory(&memory, &root, &root.join("src/skills.rs"))
                .unwrap()
        );
    }

    #[test]
    fn edits_to_taught_skill_sources_require_approval_outside_skill_directories() {
        let (root, memory, _) = fixture();
        let path = root.join("playbook.md");
        fs::write(&path, "Reusable instructions").unwrap();
        memory
            .add_learned_skill("playbook", &path.to_string_lossy(), "Reusable instructions")
            .unwrap();
        assert!(skill_edit_requires_approval_with_memory(&memory, &root, &path).unwrap());
        fs::remove_file(&path).unwrap();
        // A registered source remains protected when recreated.
        assert!(skill_edit_requires_approval_with_memory(&memory, &root, &path).unwrap());
        assert!(
            !skill_edit_requires_approval_with_memory(&memory, &root, &root.join("app.rs"))
                .unwrap()
        );
    }

    #[test]
    fn conversation_history_does_not_mark_unread_skills_as_loaded() {
        let (root, memory, skills) = fixture();
        memory
            .add_interaction_for_chat("session-a", "hello", "hello", "", "")
            .unwrap();
        let context = skills_context_from(&memory, skills, Some(&root), Some("session-a")).unwrap();
        assert!(context.contains("Status: UNREAD"), "{context}");
        assert!(!context.contains("Review every changed function."));
    }

    #[test]
    fn global_skills_are_catalog_entries_not_preloaded_bodies() {
        let (root, memory, skills) = fixture();
        let context = skills_context_from(&memory, skills, None, Some("session-a")).unwrap();
        assert!(context.contains("Description: Review code"), "{context}");
        assert!(context.contains("Path:"));
        assert!(!context.contains("Review every changed function."));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn successful_reads_are_scoped_to_session_and_changed_files_need_new_reads() {
        let (root, memory, skills) = fixture();
        let skill = &skills[0];
        memory
            .record_skill_read("session-a", &skill.source_path, &skill.content)
            .unwrap();
        let loaded =
            skills_context_from(&memory, skills.clone(), Some(&root), Some("session-a")).unwrap();
        assert!(loaded.contains("Status: READ"), "{loaded}");
        assert!(loaded.contains("Review every changed function."));
        let other =
            skills_context_from(&memory, skills.clone(), Some(&root), Some("session-b")).unwrap();
        assert!(other.contains("Status: UNREAD"));
        assert!(!other.contains("Review every changed function."));
        fs::write(
            &skill.source_path,
            "---\ndescription: Review code\n---\nNew instructions.",
        )
        .unwrap();
        let changed =
            skills_context_from(&memory, skills.clone(), Some(&root), Some("session-a")).unwrap();
        assert!(changed.contains("Status: UNREAD"), "{changed}");
        assert!(!changed.contains("Review every changed function."));
        memory.clear_interactions_for_chat("session-a").unwrap();
        assert!(
            memory
                .skill_read_content("session-a", &skill.source_path)
                .unwrap()
                .is_none()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn full_read_returns_all_lines_and_records_only_successful_reads() {
        let (root, memory, mut skills) = fixture();
        let content = (1..=300)
            .map(|i| format!("Instruction {i}\n"))
            .collect::<String>();
        fs::write(&skills[0].source_path, &content).unwrap();
        let config = crate::MintConfig {
            allowed_read_paths: vec![root.clone()],
            blocked_paths: vec![],
            ..Default::default()
        };
        let result = read_skill_file(&memory, &skills[0], "session-a", &config).unwrap();
        assert!(result.contains("Instruction 300\n"));
        assert_eq!(
            memory
                .skill_read_content("session-a", &skills[0].source_path)
                .unwrap(),
            Some(content)
        );
        let denied = crate::MintConfig {
            allowed_read_paths: vec![],
            blocked_paths: vec![root.clone()],
            ..config.clone()
        };
        assert!(read_skill_file(&memory, &skills[0], "denied", &denied).is_err());
        assert!(
            memory
                .skill_read_content("denied", &skills[0].source_path)
                .unwrap()
                .is_none()
        );
        // Missing paths do not become receipts either.
        skills[0].source_path = root.join("missing.md").to_string_lossy().into_owned();
        assert!(read_skill_file(&memory, &skills[0], "missing", &config).is_err());
        assert!(
            memory
                .skill_read_content("missing", &skills[0].source_path)
                .unwrap()
                .is_none()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn receipts_not_included_in_context_are_not_marked_read() {
        let (root, memory, skills) = fixture();
        let large = "x".repeat(MAX_CONTEXT_BYTES + 1);
        fs::write(&skills[0].source_path, &large).unwrap();
        memory
            .record_skill_read("a", &skills[0].source_path, &large)
            .unwrap();
        let context = skills_context_from(&memory, skills, Some(&root), Some("a")).unwrap();
        assert!(context.contains("Status: UNREAD"));
        assert!(!context.contains(&large));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn project_rules_are_present_without_being_optional_skills() {
        let (root, memory, mut skills) = fixture();
        fs::write(root.join("AGENTS.md"), "Always preserve user changes.").unwrap();
        load_agent_rules_file(&root.join("AGENTS.md"), &mut skills);
        let context = skills_context_from(&memory, skills, Some(&root), Some("a")).unwrap();
        assert!(context.contains("Always preserve user changes."));
        assert!(!context.contains("Skill: AGENTS.md"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reading_one_skill_does_not_mark_another_read_and_receipts_survive_reopen() {
        let (root, memory, mut skills) = fixture();
        let other = root.join("skills/build/SKILL.md");
        fs::create_dir_all(other.parent().unwrap()).unwrap();
        fs::write(
            &other,
            "---\ndescription: Build projects\n---\nRun the build.",
        )
        .unwrap();
        load_skills_from_dir(&root.join("skills"), &mut skills);
        let config = crate::MintConfig {
            allowed_read_paths: vec![root.clone()],
            blocked_paths: vec![],
            ..Default::default()
        };
        read_skill_file(&memory, &skills[0], "a", &config).unwrap();
        let reopened = MemoryStore::open(root.join("memory.sqlite"));
        let context = skills_context_from(&reopened, skills, Some(&root), Some("a")).unwrap();
        assert!(context.contains("Review every changed function."));
        assert!(!context.contains("Run the build."));
        let build = context.split("Skill: build\n").nth(1).unwrap();
        assert!(
            build
                .split("\n\n")
                .next()
                .unwrap()
                .contains("Status: UNREAD")
        );
        memory.delete_chat_session("a").unwrap();
        assert!(
            reopened
                .skill_read_content(
                    "a",
                    &root
                        .join(".agents/skills/review/SKILL.md")
                        .to_string_lossy()
                )
                .unwrap()
                .is_none()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn test_fs_skills_loading() {
        let test_dir = std::env::temp_dir().join("mint_skills_test_unique_dir");
        let _ = std::fs::remove_dir_all(&test_dir);
        let workspace_path = test_dir.join(".agents").join("skills");
        std::fs::create_dir_all(&workspace_path).unwrap();

        // Write a file skill
        let file_skill_path = workspace_path.join("rust-style.md");
        std::fs::write(&file_skill_path, "Use 4 spaces for Rust indent.").unwrap();

        // Write a directory skill
        let dir_skill_path = workspace_path.join("js-style");
        std::fs::create_dir_all(&dir_skill_path).unwrap();
        std::fs::write(dir_skill_path.join("SKILL.md"), "Use 2 spaces for JS.").unwrap();

        let mut list = Vec::new();
        load_skills_from_dir(&workspace_path, &mut list);

        let _ = std::fs::remove_dir_all(&test_dir);

        assert_eq!(list.len(), 2);

        let rust_skill = list.iter().find(|s| s.name == "rust-style").unwrap();
        assert_eq!(rust_skill.content, "Use 4 spaces for Rust indent.");

        let js_skill = list.iter().find(|s| s.name == "js-style").unwrap();
        assert_eq!(js_skill.content, "Use 2 spaces for JS.");
    }
    #[test]
    fn large_skill_already_visible_in_request_is_read_without_cached_replay() {
        let (root, memory, skills) = fixture();
        let content = "instruction\n".repeat(8000);
        fs::write(&skills[0].source_path, &content).unwrap();
        memory
            .record_skill_read("a", &skills[0].source_path, &content)
            .unwrap();
        let history = format!("[Loaded skill: {}]\n{}", skills[0].name, content);
        let context = skills_context_from_with_history(
            &memory,
            skills.clone(),
            Some(&root),
            Some("a"),
            &history,
        )
        .unwrap();
        assert!(context.contains("Status: READ"));
        let lost = skills_context_from_with_history(
            &memory,
            skills,
            Some(&root),
            Some("a"),
            "summary only",
        )
        .unwrap();
        assert!(lost.contains("Status: UNREAD"));
    }

    #[test]
    fn strip_frontmatter_and_unescape_description() {
        let raw = "---\nname: code-review\ndescription: \"Review changes or asks to \\\"review since X\\\".\"\n---\n\n# Code Review\n\nStep 1.\n---\nStep 2.\n";
        assert_eq!(
            parse_skill_description(raw).as_deref(),
            Some("Review changes or asks to \"review since X\".")
        );
        assert_eq!(
            unescape_yaml_double_quoted(r#"C:\\foo\\"bar\""#),
            r#"C:\foo\"bar""#
        );
        assert_eq!(
            strip_skill_frontmatter(raw),
            "# Code Review\n\nStep 1.\n---\nStep 2.\n"
        );
    }

    #[test]
    fn strip_frontmatter_handles_crlf_and_plain_body() {
        let crlf = "---\r\nname: demo\r\n---\r\n\r\nBody line";
        assert_eq!(strip_skill_frontmatter(crlf), "Body line");
        assert_eq!(
            strip_skill_frontmatter("No frontmatter here."),
            "No frontmatter here."
        );
    }
}
