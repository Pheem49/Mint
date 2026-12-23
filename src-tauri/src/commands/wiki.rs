use std::path::Path;

use mint_core::{WikiOverview, WikiPage, WikiProfile, WikiStore, load_config};

#[tauri::command]
pub(crate) async fn wiki_overview(workspace: Option<String>) -> Result<WikiOverview, String> {
    tokio::task::spawn_blocking(move || {
        let wiki = WikiStore::open_default().map_err(|e| e.to_string())?;
        wiki.overview(workspace.as_deref())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn wiki_read_page(
    path: String,
    workspace: Option<String>,
) -> Result<WikiPage, String> {
    tokio::task::spawn_blocking(move || {
        let wiki = WikiStore::open_default().map_err(|e| e.to_string())?;
        wiki.read_page(&path, workspace.as_deref())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn wiki_write_page(
    path: String,
    title: Option<String>,
    tags: Option<Vec<String>>,
    summary: Option<String>,
    body: Option<String>,
    raw_content: Option<String>,
) -> Result<WikiPage, String> {
    tokio::task::spawn_blocking(move || {
        let wiki = WikiStore::open_default().map_err(|e| e.to_string())?;
        if let Some(raw) = raw_content {
            wiki.write_raw_page(&path, &raw).map_err(|e| e.to_string())
        } else {
            wiki.write_page(
                &path,
                title.as_deref().unwrap_or(""),
                tags.as_deref().unwrap_or(&[]),
                summary.as_deref().unwrap_or(""),
                body.as_deref().unwrap_or(""),
                "edit",
            )
            .map_err(|e| e.to_string())
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn wiki_delete_page(path: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let wiki = WikiStore::open_default().map_err(|e| e.to_string())?;
        wiki.delete_page(&path).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn wiki_save_profile(
    name: String,
    preferences: String,
) -> Result<WikiProfile, String> {
    tokio::task::spawn_blocking(move || {
        let wiki = WikiStore::open_default().map_err(|e| e.to_string())?;
        wiki.write_profile(&name, &preferences)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn wiki_ingest(
    workspace: Option<String>,
    source_path: Option<String>,
) -> Result<String, String> {
    let config = load_config().unwrap_or_default();
    if let Some(src) = source_path.as_deref().filter(|s| !s.trim().is_empty()) {
        mint_core::orchestration::ingest_wiki_source(&config, workspace.as_deref(), Path::new(src))
            .await
            .map_err(|e| e.to_string())
    } else {
        mint_core::orchestration::compile_wiki_inbox(&config, workspace.as_deref())
            .await
            .map_err(|e| e.to_string())
    }
}

#[tauri::command]
pub(crate) async fn wiki_lint(workspace: Option<String>) -> Result<String, String> {
    let config = load_config().unwrap_or_default();
    mint_core::orchestration::run_wiki_lint(&config, workspace.as_deref())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn wiki_promote_inbox(
    inbox_id: String,
    workspace: Option<String>,
) -> Result<String, String> {
    let config = load_config().unwrap_or_default();
    mint_core::orchestration::promote_wiki_inbox_item(&config, workspace.as_deref(), &inbox_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn wiki_open_folder() -> Result<String, String> {
    let wiki = WikiStore::open_default().map_err(|e| e.to_string())?;
    let path = wiki.root().to_path_buf();
    let display = path.display().to_string();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(&path).spawn();
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(&path).spawn();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("explorer").arg(&path).spawn();
    Ok(display)
}
