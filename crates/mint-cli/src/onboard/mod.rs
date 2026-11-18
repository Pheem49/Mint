use anyhow::{Result, bail};
use crossterm::ExecutableCommand;
use crossterm::cursor::{Hide, Show};
use crossterm::event::{self, Event, KeyCode, KeyModifiers};
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::{
    Terminal,
    backend::{Backend, CrosstermBackend},
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, List, ListItem, ListState, Paragraph},
};
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;
use unicode_width::UnicodeWidthStr;

use crate::terminal_theme::{
    self, ACCENT, BLUE, MUTED, SELECTION_BACKGROUND, SELECTION_TEXT, SUBTLE, TEXT,
};
use mint_core::slash::models::HUGGINGFACE_MODEL_PRESETS;
use mint_core::{MintConfig, load_config, save_config};

// ─────────────────────────────────────────────────────────────────────────────
// Public Types & Outcomes
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardOutcome {
    SavedAndLaunch,
    SavedAndExit,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardStep {
    CoreAi,
    Services,
    Config,
    Summary,
}

impl OnboardStep {
    pub fn index(&self) -> usize {
        match self {
            Self::CoreAi => 0,
            Self::Services => 1,
            Self::Config => 2,
            Self::Summary => 3,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ConfigServiceGroup {
    pub service_key: &'static str,
    pub service_name: &'static str,
    pub description: &'static str,
    pub field_indices: Vec<usize>,
    pub focused_field: usize,
}

#[derive(Debug, Clone)]
pub struct OnboardService {
    pub category: &'static str,
    pub name: &'static str,
    pub key: &'static str,
    pub description: &'static str,
    pub enabled: bool,
}

#[derive(Debug, Clone)]
pub struct FormField {
    pub id: &'static str,
    pub service_key: &'static str,
    pub service_name: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub value: String,
    pub is_secret: bool,
    pub show_secret: bool,
    pub field_type: FieldType,
    pub custom_value: String,
    pub is_custom: bool,
}

#[derive(Debug, Clone)]
pub enum FieldType {
    Text,
    Choice {
        options: Vec<String>,
        selected: usize,
    },
}


mod prompts;
mod providers;
#[cfg(test)]
mod tests;
mod wizard;

use prompts::{make_choice_field, make_text_field};
pub(crate) use prompts::{prompt_choice, prompt_input};
pub use providers::format_masked_key;
use providers::fetch_models_for_provider_async;
pub(crate) use providers::installed_ollama_models;
pub use wizard::OnboardWizard;

// ─────────────────────────────────────────────────────────────────────────────
// Standalone Entry Points & Backward-Compatible Prompt Helpers
// ─────────────────────────────────────────────────────────────────────────────

pub async fn run() -> Result<OnboardOutcome> {
    let config = load_config()?;
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    let _ = stdout.execute(EnterAlternateScreen);
    let _ = stdout.execute(Hide);

    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut wizard = OnboardWizard::new(config);
    let outcome = wizard.run_with_terminal(&mut terminal);

    let _ = disable_raw_mode();
    let mut stdout = io::stdout();
    let _ = stdout.execute(LeaveAlternateScreen);
    let _ = stdout.execute(Show);

    outcome
}


