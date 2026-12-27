//! Core system concerns: user identity/auth, app config, shell execution
//! (foreground and background), and small self-contained info tools
//! (calculator, stock quotes, weather).

pub mod auth;
pub mod bg_shell;
pub mod calculation;
pub(crate) mod cli_probe;
pub(crate) mod codex_app_server;
pub mod config;
pub mod discovery;
pub mod docker_sandbox;
pub mod folder_picker;
pub mod html_preview;
pub mod knowledge_engine;
pub mod mint_web;
pub mod project_detector;
pub mod provider_auth;
pub mod provider_usage;
pub mod release_notes;
pub mod shell;
pub mod stock;
pub mod user_terminals;
pub mod weather;
pub mod workspace;
pub mod workspace_history;
