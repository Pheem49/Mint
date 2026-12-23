use std::fs;
use std::path::PathBuf;

use crate::agent::memory::MemoryStore;

use super::{WikiStore, migrate_from_sqlite_if_needed};

fn temp_dir(label: &str) -> PathBuf {
    let unique = format!(
        "mint-wiki-test-{}-{}-{}",
        label,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    std::env::temp_dir().join(unique)
}

#[test]
fn scaffolds_obsidian_ready_structure() {
    let dir = temp_dir("scaffold");
    let wiki = WikiStore::open(&dir).expect("open wiki");
    assert!(dir.join("SCHEMA.md").is_file());
    assert!(dir.join("profile.md").is_file());
    assert!(dir.join("index.md").is_file());
    assert!(dir.join("log.md").is_file());
    assert!(dir.join("raw").is_dir());
    assert!(dir.join("inbox").is_dir());
    assert!(dir.join("inbox/subagents").is_dir());
    assert!(dir.join("pages").is_dir());
    assert!(dir.join("projects").is_dir());
    assert!(wiki.read_schema().unwrap().contains("LLM Wiki"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rejects_path_traversal() {
    let dir = temp_dir("sandbox");
    let wiki = WikiStore::open(&dir).expect("open wiki");
    assert!(wiki.read_page("../outside.md", None).is_err());
    assert!(
        wiki.write_page("../escape.md", "Bad", &[], "", "nope", "update")
            .is_err()
    );
    assert!(wiki.delete_page("profile.md").is_err());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn write_read_search_and_index_sync_including_thai() {
    let dir = temp_dir("crud-thai");
    let wiki = WikiStore::open(&dir).expect("open wiki");

    wiki.write_profile("Pheem", "ตอบเป็นภาษาไทยแบบกระชับ")
        .expect("write profile");
    let profile = wiki.read_profile().expect("read profile");
    assert_eq!(profile.name, "Pheem");
    assert!(profile.preferences.contains("ภาษาไทย"));

    wiki.write_page(
        "pages/architecture.md",
        "Mint Architecture",
        &["rust".into(), "wiki".into()],
        "Deep module design for Mint CLI",
        "Uses [[pages/preferences]] and SQLite WAL for chat history. ระบบความจำแบบ LLM Wiki",
        "ingest",
    )
    .expect("write page");

    let index = wiki.read_index_for_prompt(None, 4000);
    assert!(index.contains("[[pages/architecture|Mint Architecture]]"));

    let thai_hits = wiki.search("ความจำ", None, 5).expect("search thai");
    assert_eq!(thai_hits.len(), 1);
    assert_eq!(thai_hits[0].path, "pages/architecture.md");

    let log = wiki.read_log(5).expect("read log");
    assert!(log.iter().any(|l| l.contains("ingest | Mint Architecture")));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn subagent_inbox_quarantine_and_lint() {
    let dir = temp_dir("subagent-lint");
    let wiki = WikiStore::open(&dir).expect("open wiki");

    wiki.append_inbox("chat-1", None, Some("/repo/app"), "Main agent note")
        .expect("main inbox");
    wiki.append_inbox(
        "subagent::coder",
        Some("coder"),
        Some("/repo/app"),
        "Subagent finding",
    )
    .expect("subagent inbox");

    let inbox = wiki.list_inbox().expect("list inbox");
    assert_eq!(inbox.len(), 2);
    assert_eq!(wiki.main_inbox_count(), 1);
    assert!(inbox.iter().any(|i| i.agent_id.as_deref() == Some("coder")));

    wiki.write_page(
        "pages/a.md",
        "Page A",
        &[],
        "Links to missing page",
        "See [[pages/missing-target]] for details.",
        "update",
    )
    .expect("page a");
    let lint = wiki.lint_structural(None).expect("lint");
    assert_eq!(lint.total_pages, 1);
    assert_eq!(lint.pending_inbox, 2);
    assert_eq!(lint.broken_links.len(), 1);
    assert_eq!(lint.broken_links[0].1, "pages/missing-target");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn repo_local_mint_wiki_override_is_discovered() {
    let global_dir = temp_dir("global");
    let repo_dir = temp_dir("repo");
    let repo_wiki_dir = repo_dir.join(".mint").join("wiki");
    let repo_wiki = WikiStore::open(&repo_wiki_dir).expect("open repo wiki");
    repo_wiki
        .write_page(
            "pages/deploy.md",
            "Deploy Guide",
            &["ops".into()],
            "How to deploy this repo",
            "Run cargo build --release before publishing.",
            "update",
        )
        .expect("write repo page");

    let global_wiki = WikiStore::open(&global_dir).expect("open global wiki");
    let ws = repo_dir.to_string_lossy().to_string();
    let pages = global_wiki.list_pages(Some(&ws)).expect("list pages");
    assert!(
        pages
            .iter()
            .any(|p| p.is_repo_local && p.path == "repo:pages/deploy.md")
    );

    let hits = global_wiki
        .search("cargo build", Some(&ws), 5)
        .expect("search repo");
    assert_eq!(hits.len(), 1);
    assert!(hits[0].is_repo_local);

    let _ = fs::remove_dir_all(&global_dir);
    let _ = fs::remove_dir_all(&repo_dir);
}

#[test]
fn migrates_legacy_sqlite_profile_and_facts_once() {
    let dir = temp_dir("migrate");
    let db_path = dir.join("legacy.sqlite");
    let wiki_dir = dir.join("wiki");

    let memory = MemoryStore::open(&db_path);
    memory.set_profile("name", "Alice").unwrap();
    memory.set_profile("preferences", "Be concise").unwrap();
    memory
        .add_fact("user", None, "Lives in Bangkok", None, None)
        .unwrap();
    memory
        .add_fact(
            "project",
            Some("/work/mint-cli"),
            "Uses Rust 2024",
            None,
            None,
        )
        .unwrap();
    memory
        .add_fact_for_agent(
            "user",
            None,
            "Subagent draft",
            None,
            None,
            Some("researcher"),
        )
        .unwrap();

    let wiki = WikiStore::open(&wiki_dir).expect("open wiki");
    let report = migrate_from_sqlite_if_needed(&wiki, &memory).expect("migrate");
    assert!(!report.already_migrated);
    assert!(report.profile_migrated);
    assert_eq!(report.facts_migrated, 2);
    assert_eq!(report.quarantined_migrated, 1);

    let profile = wiki.read_profile().unwrap();
    assert_eq!(profile.name, "Alice");
    assert_eq!(profile.preferences, "Be concise");

    let pages = wiki.list_pages(None).unwrap();
    assert!(pages.iter().any(|p| p.path == "pages/user-notes.md"));
    assert!(
        pages
            .iter()
            .any(|p| p.path == "projects/mint-cli/overview.md")
    );

    let inbox = wiki.list_inbox().unwrap();
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].agent_id.as_deref(), Some("researcher"));

    // Second call must be a no-op
    let second = migrate_from_sqlite_if_needed(&wiki, &memory).expect("second migrate");
    assert!(second.already_migrated);

    let _ = fs::remove_dir_all(&dir);
}
