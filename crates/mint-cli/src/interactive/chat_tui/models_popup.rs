//! Interactive bottom-drawer popup for `/models` in the Full-Screen TUI.
//!
//! Features:
//! - `All` tab (default) with cross-provider search and MRU Recent models pinned on top
//! - Provider tabs (`Tab` / `←` / `→`) with live auth-mode badges (`· OAuth`, `· CLI`)
//! - Inline Auth Mode switching (`Ctrl+A`) for Gemini, OpenAI, and Anthropic without leaving `/models`
//! - Thinking Effort pills (`Ctrl+E`) and OpenRouter `All / Free / Paid` filter (`Ctrl+F`)

use std::collections::{HashMap, HashSet};
use std::sync::mpsc;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use mint_core::MintConfig;
use mint_core::provider_auth::{ProviderAuthMethod, auth_method_for_provider};
use mint_core::slash::models::{
    is_free_model, model_options_for_provider, model_options_for_provider_async,
    provider_display_name,
};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use super::dialog::DialogAnswer;
use crate::terminal_theme::{
    ACCENT, BLUE, MUTED, SELECTION_BACKGROUND, SELECTION_TEXT, TEXT, USER_MESSAGE_BACKGROUND,
};

const EFFORT_LEVELS: &[(&str, &str)] = &[
    ("off", "Off"),
    ("low", "Low"),
    ("medium", "Med"),
    ("high", "High"),
    ("extra_high", "XHigh"),
];

const MAX_RECENT_MODELS: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelsPopupSelection {
    pub provider: String,
    pub model: String,
    pub thinking_enabled: bool,
    pub thinking_effort: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelsPopupMode {
    /// Standard `/models`: updates Mint's global active provider/model and global thinking state.
    GlobalActive,
    /// Scoped picker (e.g. Co-op teammate): returns the chosen provider/model/thinking without
    /// overwriting Mint's global single-agent active provider or model.
    PickForTarget {
        title: String,
        current_provider: String,
        current_model: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenRouterFilter {
    All,
    Free,
    Paid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ModelsPopupMouseAction {
    SelectTab(usize),
    SetEffort(&'static str),
    SetOpenRouterFilter(OpenRouterFilter),
    SelectRow(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModelsPopupClickTarget {
    pub area: Rect,
    pub action: ModelsPopupMouseAction,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelRow {
    pub provider: String,
    pub model: String,
    pub is_recent: bool,
}

#[derive(Debug)]
pub(crate) struct ModelsPopupState {
    pub config: MintConfig,
    pub mode: ModelsPopupMode,
    /// Tab list: index 0 is `"all"`, followed by available provider IDs.
    pub tabs: Vec<String>,
    pub tab_idx: usize,
    pub models_by_provider: HashMap<String, Vec<String>>,
    pub fetched_providers: HashSet<String>,
    pub recent_models: Vec<(String, String)>,
    pub openrouter_filter: OpenRouterFilter,
    pub filter: Vec<char>,
    pub selected: usize,
    pub hovered_action: Option<ModelsPopupMouseAction>,
    pub thinking_enabled: bool,
    pub thinking_effort: String,
    effort_modified: bool,
    pub loading_count: usize,
    pub spinner_tick: usize,
    pub feedback: Option<(bool, String)>,
    pub applied_summary: Option<String>,
    fetch_tx: mpsc::Sender<(String, Vec<String>)>,
    fetch_rx: mpsc::Receiver<(String, Vec<String>)>,
}

impl ModelsPopupState {
    pub fn new(config: MintConfig, initial_provider: Option<&str>) -> Self {
        Self::new_with_mode(config, ModelsPopupMode::GlobalActive, initial_provider)
    }

    pub fn new_for_picker(
        config: MintConfig,
        title: impl Into<String>,
        initial_provider: Option<&str>,
        current_model: Option<&str>,
    ) -> Self {
        let resolved_provider = initial_provider
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(config.ai_provider.as_str())
            .to_string();
        let resolved_model = current_model
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                let mut probe = config.clone();
                probe.ai_provider = resolved_provider.clone();
                probe.active_model().to_string()
            });
        let tab_hint = initial_provider
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| resolved_provider.clone());
        Self::new_with_mode(
            config,
            ModelsPopupMode::PickForTarget {
                title: title.into(),
                current_provider: resolved_provider,
                current_model: resolved_model,
            },
            Some(tab_hint.as_str()),
        )
    }

    fn new_with_mode(
        config: MintConfig,
        mode: ModelsPopupMode,
        initial_provider: Option<&str>,
    ) -> Self {
        let mut providers = config.available_providers();
        if providers.is_empty() {
            providers = vec![
                "gemini".into(),
                "openai".into(),
                "anthropic".into(),
                "openrouter".into(),
                "ollama".into(),
            ];
        }
        if !providers.iter().any(|p| p == &config.ai_provider) && !config.ai_provider.is_empty() {
            providers.insert(0, config.ai_provider.clone());
        }
        if let ModelsPopupMode::PickForTarget {
            ref current_provider,
            ..
        } = mode
            && !current_provider.is_empty()
            && !providers
                .iter()
                .any(|p| p.eq_ignore_ascii_case(current_provider))
        {
            providers.insert(0, current_provider.clone());
        }

        let mut tabs = Vec::with_capacity(providers.len() + 1);
        tabs.push("all".to_string());
        tabs.extend(providers);

        let tab_idx = if let Some(target) = initial_provider.filter(|s| !s.trim().is_empty()) {
            tabs.iter()
                .position(|t| t.eq_ignore_ascii_case(target))
                .unwrap_or(0)
        } else {
            0 // Default to "All" tab for instant global search + recent models
        };

        let (thinking_enabled, resolved_effort) = match &mode {
            ModelsPopupMode::GlobalActive => {
                let (en, eff) = config.resolved_thinking();
                (en, eff.to_string())
            }
            ModelsPopupMode::PickForTarget {
                current_provider,
                current_model,
                ..
            } => {
                let en =
                    config.resolved_thinking_enabled_for_model(current_provider, current_model);
                let eff = config.resolved_thinking_effort_for_model(current_model);
                (en, eff.to_string())
            }
        };
        let thinking_effort = if resolved_effort.trim().is_empty() {
            "medium".to_string()
        } else {
            resolved_effort
        };
        let recent_models = load_recent_models(&config);
        let (fetch_tx, fetch_rx) = mpsc::channel();

        let mut state = Self {
            config,
            mode,
            tabs,
            tab_idx,
            models_by_provider: HashMap::new(),
            fetched_providers: HashSet::new(),
            recent_models,
            openrouter_filter: OpenRouterFilter::All,
            filter: Vec::new(),
            selected: 0,
            hovered_action: None,
            thinking_enabled,
            thinking_effort,
            effort_modified: false,
            loading_count: 0,
            spinner_tick: 0,
            feedback: None,
            applied_summary: None,
            fetch_tx,
            fetch_rx,
        };

        // Seed synchronous presets for all providers so global search works immediately.
        let all_providers: Vec<String> = state.tabs.iter().skip(1).cloned().collect();
        for p in &all_providers {
            state.seed_provider_presets(p);
        }

        if state.current_tab() == "all" {
            // Fetch live models for the active provider + primary providers in background.
            let active = state.highlighted_provider().to_string();
            state.spawn_provider_fetch(&active, false);
            for p in &all_providers {
                if p != &active {
                    state.spawn_provider_fetch(p, false);
                }
            }
        } else {
            let cur = state.current_tab().to_string();
            state.spawn_provider_fetch(&cur, false);
        }

        state.select_active_row();
        state.sync_effort_from_selected_row();
        state
    }

    fn highlighted_provider(&self) -> &str {
        match &self.mode {
            ModelsPopupMode::GlobalActive => self.config.ai_provider.as_str(),
            ModelsPopupMode::PickForTarget {
                current_provider, ..
            } => current_provider.as_str(),
        }
    }

    fn highlighted_model(&self) -> String {
        match &self.mode {
            ModelsPopupMode::GlobalActive => self.configured_model_for(&self.config.ai_provider),
            ModelsPopupMode::PickForTarget { current_model, .. } => current_model.clone(),
        }
    }

    pub fn current_tab(&self) -> &str {
        self.tabs
            .get(self.tab_idx)
            .map(String::as_str)
            .unwrap_or("all")
    }

    fn configured_model_for(&self, provider: &str) -> String {
        match provider {
            "gemini" => self.config.gemini_model.clone(),
            "openai" => self.config.openai_model.clone(),
            "opencode" => self.config.opencode_model.clone(),
            "anthropic" => self.config.anthropic_model.clone(),
            "openrouter" => self.config.openrouter_model.clone(),
            "deepseek" => self.config.deepseek_model.clone(),
            "ollama" => self.config.ollama_model.clone(),
            "huggingface" => self.config.hf_model.clone(),
            "local_openai" => self.config.local_model_name.clone(),
            _ => String::new(),
        }
    }

    fn seed_provider_presets(&mut self, provider: &str) {
        let mut presets = model_options_for_provider(&self.config, provider);
        let current = self.configured_model_for(provider);
        if !current.is_empty() && !presets.iter().any(|m| m == &current) {
            presets.insert(0, current);
        }
        if self.highlighted_provider().eq_ignore_ascii_case(provider) {
            let target_model = self.highlighted_model();
            if !target_model.is_empty() && !presets.iter().any(|m| m == &target_model) {
                presets.insert(0, target_model);
            }
        }
        self.models_by_provider
            .insert(provider.to_string(), presets);
    }

    fn spawn_provider_fetch(&mut self, provider: &str, force_refresh: bool) {
        if provider == "all" {
            return;
        }
        if !force_refresh && self.fetched_providers.contains(provider) {
            return;
        }
        self.loading_count += 1;
        let tx = self.fetch_tx.clone();
        let cfg = self.config.clone();
        let prov = provider.to_string();

        std::thread::spawn(move || {
            if force_refresh {
                mint_core::slash::models::invalidate_provider_models_cache(&prov);
            }
            let models = match tokio::runtime::Runtime::new() {
                Ok(rt) => rt.block_on(model_options_for_provider_async(&cfg, &prov)),
                Err(_) => Vec::new(),
            };
            let _ = tx.send((prov, models));
        });
    }

    pub fn poll_fetch(&mut self) {
        if self.loading_count > 0 {
            self.spinner_tick = self.spinner_tick.wrapping_add(1);
        }
        while let Ok((provider, mut models)) = self.fetch_rx.try_recv() {
            self.loading_count = self.loading_count.saturating_sub(1);
            let current = self.configured_model_for(&provider);
            if !current.is_empty() && !models.iter().any(|m| m == &current) {
                models.insert(0, current);
            }
            if self.highlighted_provider().eq_ignore_ascii_case(&provider) {
                let target_model = self.highlighted_model();
                if !target_model.is_empty() && !models.iter().any(|m| m == &target_model) {
                    models.insert(0, target_model);
                }
            }
            if !models.is_empty() {
                self.models_by_provider.insert(provider.clone(), models);
            }
            self.fetched_providers.insert(provider);
        }
    }

    fn select_active_row(&mut self) {
        let rows = self.filtered_rows();
        let active_p = self.highlighted_provider().to_string();
        let active_m = self.highlighted_model();
        if let Some(pos) = rows
            .iter()
            .position(|r| r.provider.eq_ignore_ascii_case(&active_p) && r.model == active_m)
        {
            self.selected = pos;
        } else {
            self.selected = 0;
        }
    }

    pub fn filtered_rows(&self) -> Vec<ModelRow> {
        let needle: String = self.filter.iter().collect::<String>().to_ascii_lowercase();
        let has_needle = !needle.is_empty();

        if self.current_tab() == "all" {
            let mut rows = Vec::new();
            let mut seen = HashSet::new();

            // 1. Recent models pinned at the top
            for (prov, model) in &self.recent_models {
                if !self.tabs.iter().any(|t| t == prov) {
                    continue;
                }
                if seen.insert((prov.clone(), model.clone())) {
                    rows.push(ModelRow {
                        provider: prov.clone(),
                        model: model.clone(),
                        is_recent: true,
                    });
                }
            }

            // 2. Active provider's models next, then all other providers
            let mut ordered_providers: Vec<&String> = self.tabs.iter().skip(1).collect();
            ordered_providers.sort_by_key(|p| if *p == &self.config.ai_provider { 0 } else { 1 });

            for prov in ordered_providers {
                if let Some(models) = self.models_by_provider.get(prov) {
                    for model in models {
                        if seen.insert((prov.clone(), model.clone())) {
                            rows.push(ModelRow {
                                provider: prov.clone(),
                                model: model.clone(),
                                is_recent: false,
                            });
                        }
                    }
                }
            }

            if !has_needle {
                return rows;
            }
            return rows
                .into_iter()
                .filter(|r| {
                    let p_name =
                        provider_display_name(&self.config, &r.provider).to_ascii_lowercase();
                    r.model.to_ascii_lowercase().contains(&needle)
                        || r.provider.to_ascii_lowercase().contains(&needle)
                        || p_name.contains(&needle)
                })
                .collect();
        }

        // Single provider tab
        let prov = self.current_tab().to_string();
        let mut models = self
            .models_by_provider
            .get(&prov)
            .cloned()
            .unwrap_or_default();

        if prov == "openrouter" {
            match self.openrouter_filter {
                OpenRouterFilter::All => {}
                OpenRouterFilter::Free => models.retain(|m| is_free_model(m)),
                OpenRouterFilter::Paid => models.retain(|m| !is_free_model(m)),
            }
        }

        let recent_set: HashSet<&str> = self
            .recent_models
            .iter()
            .filter(|(p, _)| p == &prov)
            .map(|(_, m)| m.as_str())
            .collect();

        models
            .into_iter()
            .filter(|m| !has_needle || m.to_ascii_lowercase().contains(&needle))
            .map(|model| {
                let is_recent = recent_set.contains(model.as_str());
                ModelRow {
                    provider: prov.clone(),
                    model,
                    is_recent,
                }
            })
            .collect()
    }

    fn target_provider_for_auth_switch(&self) -> Option<String> {
        let tab = self.current_tab();
        if matches!(tab, "gemini" | "openai" | "anthropic" | "opencode") {
            return Some(tab.to_string());
        }
        let rows = self.filtered_rows();
        let row = rows.get(self.selected.min(rows.len().saturating_sub(1)))?;
        if matches!(
            row.provider.as_str(),
            "gemini" | "openai" | "anthropic" | "opencode"
        ) {
            Some(row.provider.clone())
        } else {
            None
        }
    }

    fn cycle_auth_mode_for_target(&mut self) {
        let Some(provider) = self.target_provider_for_auth_switch() else {
            self.feedback = Some((
                false,
                "Auth mode switch is available for Gemini, OpenAI, Anthropic, and OpenCode.".into(),
            ));
            return;
        };
        let methods: &[&str] = match provider.as_str() {
            "gemini" => &["api_key", "oauth", "cli"],
            "openai" | "anthropic" | "opencode" => &["api_key", "cli"],
            _ => return,
        };
        let current = auth_method_for_provider(&self.config, &provider).as_str();
        let idx = methods.iter().position(|m| *m == current).unwrap_or(0);
        let next = methods[(idx + 1) % methods.len()];

        match provider.as_str() {
            "gemini" => self.config.gemini_auth_method = next.to_string(),
            "openai" => self.config.openai_auth_method = next.to_string(),
            "anthropic" => self.config.anthropic_auth_method = next.to_string(),
            "opencode" => self.config.opencode_auth_method = next.to_string(),
            _ => return,
        }

        if let Err(e) = mint_core::save_config(&self.config) {
            self.feedback = Some((false, format!("Failed to save config: {e}")));
            return;
        }

        // Refresh models for the newly selected auth mode immediately!
        self.fetched_providers.remove(&provider);
        self.seed_provider_presets(&provider);
        self.spawn_provider_fetch(&provider, true);
        let title = provider_display_name(&self.config, &provider);
        self.feedback = Some((
            true,
            format!("Switched {title} to `{next}` — refreshing models..."),
        ));
    }

    fn current_effort_key(&self) -> &str {
        if !self.thinking_enabled {
            "off"
        } else {
            match self.thinking_effort.as_str() {
                "low" | "medium" | "high" | "extra_high" => self.thinking_effort.as_str(),
                _ => "medium",
            }
        }
    }

    pub(crate) fn set_effort(&mut self, key: &str) {
        if key == "off" {
            self.thinking_enabled = false;
        } else {
            self.thinking_enabled = true;
            self.thinking_effort = key.to_string();
        }
        self.effort_modified = true;
    }

    fn cycle_effort(&mut self) {
        let cur = self.current_effort_key();
        let idx = EFFORT_LEVELS
            .iter()
            .position(|(k, _)| *k == cur)
            .unwrap_or(2);
        let (next_key, _) = EFFORT_LEVELS[(idx + 1) % EFFORT_LEVELS.len()];
        self.set_effort(next_key);
    }

    pub(crate) fn sync_effort_from_selected_row(&mut self) {
        if self.effort_modified {
            return;
        }
        let rows = self.filtered_rows();
        let Some(row) = rows.get(self.selected.min(rows.len().saturating_sub(1))) else {
            return;
        };
        self.thinking_enabled = self
            .config
            .resolved_thinking_enabled_for_model(&row.provider, &row.model);
        let effort = self.config.resolved_thinking_effort_for_model(&row.model);
        self.thinking_effort = if effort.trim().is_empty() {
            "medium".to_string()
        } else {
            effort.to_string()
        };
    }

    pub(crate) fn set_openrouter_filter(&mut self, filter: OpenRouterFilter) {
        self.openrouter_filter = filter;
        self.selected = 0;
        self.sync_effort_from_selected_row();
    }

    fn cycle_openrouter_filter(&mut self) {
        let next = match self.openrouter_filter {
            OpenRouterFilter::All => OpenRouterFilter::Free,
            OpenRouterFilter::Free => OpenRouterFilter::Paid,
            OpenRouterFilter::Paid => OpenRouterFilter::All,
        };
        self.set_openrouter_filter(next);
    }

    pub(crate) fn select_tab(&mut self, idx: usize) {
        if self.tabs.is_empty() || idx >= self.tabs.len() {
            return;
        }
        self.tab_idx = idx;
        self.filter.clear();
        self.selected = 0;
        self.feedback = None;
        let cur = self.current_tab().to_string();
        if cur != "all" {
            self.spawn_provider_fetch(&cur, false);
        }
        self.select_active_row();
        self.sync_effort_from_selected_row();
    }

    fn switch_tab(&mut self, delta: isize) {
        if self.tabs.is_empty() {
            return;
        }
        let next = (self.tab_idx as isize + delta).rem_euclid(self.tabs.len() as isize) as usize;
        self.select_tab(next);
    }

    pub(crate) fn move_selection_up(&mut self) {
        let len = self.filtered_rows().len();
        if len > 0 {
            self.selected = if self.selected == 0 {
                len - 1
            } else {
                self.selected - 1
            };
            self.sync_effort_from_selected_row();
        }
    }

    pub(crate) fn move_selection_down(&mut self) {
        let len = self.filtered_rows().len();
        if len > 0 {
            self.selected = (self.selected + 1) % len;
            self.sync_effort_from_selected_row();
        }
    }

    fn apply_thinking_override_for(&mut self, model: &str) {
        if self.effort_modified {
            self.config
                .set_model_thinking(model, self.thinking_enabled, &self.thinking_effort);
            if matches!(self.mode, ModelsPopupMode::GlobalActive) {
                self.config.thinking_enabled = self.thinking_enabled;
                self.config.thinking_effort = self.thinking_effort.clone();
            }
        }
    }

    pub(crate) fn apply_selection(&mut self) -> Option<DialogAnswer> {
        let rows = self.filtered_rows();
        let row = rows.get(self.selected.min(rows.len().saturating_sub(1)))?;
        let provider = row.provider.clone();
        let model = row.model.clone();

        self.apply_thinking_override_for(&model);
        record_recent_model(&mut self.config, &provider, &model);

        match &self.mode {
            ModelsPopupMode::GlobalActive => {
                let display = match self.config.set_active_model(&provider, Some(&model)) {
                    Ok(name) => name,
                    Err(_) => model.clone(),
                };
                let _ = mint_core::save_config(&self.config);
                self.applied_summary = Some(display);
                Some(DialogAnswer::Choice(self.selected))
            }
            ModelsPopupMode::PickForTarget { .. } => {
                let _ = mint_core::save_config(&self.config);
                let resolved_enabled = self
                    .config
                    .resolved_thinking_enabled_for_model(&provider, &model);
                let resolved_effort = self
                    .config
                    .resolved_thinking_effort_for_model(&model)
                    .to_string();
                self.applied_summary = Some(model.clone());
                Some(DialogAnswer::ModelSelection(ModelsPopupSelection {
                    provider,
                    model,
                    thinking_enabled: resolved_enabled,
                    thinking_effort: resolved_effort,
                }))
            }
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Option<DialogAnswer> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);

        match key.code {
            KeyCode::Esc => {
                if !self.filter.is_empty() {
                    self.filter.clear();
                    self.select_active_row();
                    self.sync_effort_from_selected_row();
                    None
                } else {
                    Some(DialogAnswer::Cancel)
                }
            }
            KeyCode::Char('c') | KeyCode::Char('d') if ctrl => Some(DialogAnswer::Cancel),
            KeyCode::Char('a') if ctrl => {
                self.cycle_auth_mode_for_target();
                None
            }
            KeyCode::Char('e') if ctrl => {
                self.cycle_effort();
                None
            }
            KeyCode::Char('f') if ctrl && self.current_tab() == "openrouter" => {
                self.cycle_openrouter_filter();
                None
            }
            KeyCode::Char('r') if ctrl => {
                let cur = self.current_tab().to_string();
                if cur == "all" {
                    let provs: Vec<String> = self.tabs.iter().skip(1).cloned().collect();
                    for p in provs {
                        self.spawn_provider_fetch(&p, true);
                    }
                } else {
                    self.spawn_provider_fetch(&cur, true);
                }
                None
            }
            KeyCode::Tab | KeyCode::Right => {
                self.switch_tab(1);
                None
            }
            KeyCode::BackTab | KeyCode::Left => {
                self.switch_tab(-1);
                None
            }
            KeyCode::Up => {
                self.move_selection_up();
                None
            }
            KeyCode::Down => {
                self.move_selection_down();
                None
            }
            KeyCode::PageUp => {
                self.selected = self.selected.saturating_sub(6);
                self.sync_effort_from_selected_row();
                None
            }
            KeyCode::PageDown => {
                let len = self.filtered_rows().len();
                if len > 0 {
                    self.selected = (self.selected + 6).min(len - 1);
                    self.sync_effort_from_selected_row();
                }
                None
            }
            KeyCode::Enter => self.apply_selection(),
            KeyCode::Backspace => {
                if self.filter.pop().is_some() {
                    self.selected = 0;
                    self.sync_effort_from_selected_row();
                }
                None
            }
            KeyCode::Char(c) if !ctrl && !alt => {
                self.filter.push(c);
                self.selected = 0;
                self.sync_effort_from_selected_row();
                None
            }
            _ => None,
        }
    }

    pub fn desired_height(&self, max_allowed: u16) -> u16 {
        let visible_rows = self.filtered_rows().len().clamp(1, 10);
        let feedback_rows = usize::from(self.feedback.is_some());
        let total = (9 + visible_rows + feedback_rows) as u16;
        total.min(max_allowed.max(10))
    }

    pub(crate) fn render_lines_with_targets(
        &self,
        origin: Position,
        width: u16,
        height: u16,
    ) -> (Vec<Line<'static>>, Vec<ModelsPopupClickTarget>) {
        let rows = self.filtered_rows();
        let total = rows.len();
        let selected = self.selected.min(total.saturating_sub(1));

        let mut lines = Vec::new();
        let mut targets = Vec::new();
        let max_x = origin.x.saturating_add(width);

        // Row 0: Title + loading / count
        let title_text = match &self.mode {
            ModelsPopupMode::GlobalActive => "Select Model",
            ModelsPopupMode::PickForTarget { title, .. } => title.as_str(),
        };
        let right_span = if self.loading_count > 0 {
            let frames = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
            let ch = frames[self.spinner_tick % frames.len()];
            Span::styled(
                format!("  {ch} Fetching models..."),
                Style::default().fg(BLUE),
            )
        } else {
            Span::styled(
                format!(
                    "  ({}/{})",
                    if total == 0 { 0 } else { selected + 1 },
                    total
                ),
                Style::default().fg(MUTED),
            )
        };
        lines.push(Line::from(vec![
            Span::raw(" "),
            Span::styled(
                title_text.to_string(),
                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
            ),
            right_span,
        ]));

        // Row 1: Provider pill bar (starting with "All")
        let prov_y = origin.y.saturating_add(1);
        let prov_prefix = " Provider: ";
        let mut cur_x = origin
            .x
            .saturating_add(UnicodeWidthStr::width(prov_prefix) as u16);
        let mut prov_spans = vec![Span::styled(prov_prefix, Style::default().fg(MUTED))];
        for (i, tab) in self.tabs.iter().enumerate() {
            if i > 0 {
                prov_spans.push(Span::raw(" "));
                cur_x = cur_x.saturating_add(1);
            }
            let label = if tab == "all" {
                "All".to_string()
            } else {
                let base_name = provider_display_name(&self.config, tab);
                let auth_tag = match auth_method_for_provider(&self.config, tab) {
                    ProviderAuthMethod::OAuth => " · OAuth",
                    ProviderAuthMethod::Cli => " · CLI",
                    ProviderAuthMethod::ApiKey => "",
                };
                format!("{base_name}{auth_tag}")
            };
            let action = ModelsPopupMouseAction::SelectTab(i);
            let hovered = self.hovered_action.as_ref() == Some(&action);
            let pill_text = format!(" {label} ");
            let pill_w = UnicodeWidthStr::width(pill_text.as_str()) as u16;
            if cur_x < max_x {
                let vis_w = pill_w.min(max_x.saturating_sub(cur_x));
                if vis_w > 0 {
                    targets.push(ModelsPopupClickTarget {
                        area: Rect::new(cur_x, prov_y, vis_w, 1),
                        action,
                    });
                }
            }
            cur_x = cur_x.saturating_add(pill_w);
            prov_spans.push(pill_with_hover(&label, i == self.tab_idx, hovered));
        }
        lines.push(Line::from(prov_spans));

        // Row 2: Thinking Effort pill bar (+ OpenRouter Tier filter when on openrouter)
        let eff_y = origin.y.saturating_add(2);
        let eff_prefix = " Thinking: ";
        let mut eff_x = origin
            .x
            .saturating_add(UnicodeWidthStr::width(eff_prefix) as u16);
        let cur_effort = self.current_effort_key();
        let mut eff_spans = vec![Span::styled(eff_prefix, Style::default().fg(MUTED))];
        for (i, (key, lbl)) in EFFORT_LEVELS.iter().enumerate() {
            if i > 0 {
                eff_spans.push(Span::raw(" "));
                eff_x = eff_x.saturating_add(1);
            }
            let action = ModelsPopupMouseAction::SetEffort(key);
            let hovered = self.hovered_action.as_ref() == Some(&action);
            let pill_text = format!(" {lbl} ");
            let pill_w = UnicodeWidthStr::width(pill_text.as_str()) as u16;
            if eff_x < max_x {
                let vis_w = pill_w.min(max_x.saturating_sub(eff_x));
                if vis_w > 0 {
                    targets.push(ModelsPopupClickTarget {
                        area: Rect::new(eff_x, eff_y, vis_w, 1),
                        action,
                    });
                }
            }
            eff_x = eff_x.saturating_add(pill_w);
            eff_spans.push(pill_with_hover(lbl, *key == cur_effort, hovered));
        }
        if self.current_tab() == "openrouter" {
            let tier_sep = "  ·  Tier: ";
            eff_spans.push(Span::styled(tier_sep, Style::default().fg(MUTED)));
            eff_x = eff_x.saturating_add(UnicodeWidthStr::width(tier_sep) as u16);
            for (idx, (lbl, tier)) in [
                ("All", OpenRouterFilter::All),
                ("Free", OpenRouterFilter::Free),
                ("Paid", OpenRouterFilter::Paid),
            ]
            .into_iter()
            .enumerate()
            {
                if idx > 0 {
                    eff_spans.push(Span::raw(" "));
                    eff_x = eff_x.saturating_add(1);
                }
                let action = ModelsPopupMouseAction::SetOpenRouterFilter(tier);
                let hovered = self.hovered_action.as_ref() == Some(&action);
                let pill_text = format!(" {lbl} ");
                let pill_w = UnicodeWidthStr::width(pill_text.as_str()) as u16;
                if eff_x < max_x {
                    let vis_w = pill_w.min(max_x.saturating_sub(eff_x));
                    if vis_w > 0 {
                        targets.push(ModelsPopupClickTarget {
                            area: Rect::new(eff_x, eff_y, vis_w, 1),
                            action,
                        });
                    }
                }
                eff_x = eff_x.saturating_add(pill_w);
                eff_spans.push(pill_with_hover(
                    lbl,
                    self.openrouter_filter == tier,
                    hovered,
                ));
            }
        }
        lines.push(Line::from(eff_spans));

        // Row 3: Search bar
        let filter_text: String = self.filter.iter().collect();
        if filter_text.is_empty() {
            let placeholder = if self.current_tab() == "all" {
                " ⌕  Type to search across all providers (e.g. hydrogen, gemma, codex, sonnet)"
            } else {
                " ⌕  Type to search"
            };
            lines.push(Line::styled(placeholder, Style::default().fg(MUTED)));
        } else {
            lines.push(Line::from(vec![
                Span::styled(" ⌕  ", Style::default().fg(BLUE)),
                Span::styled(filter_text, Style::default().fg(TEXT)),
                Span::styled("█", Style::default().fg(TEXT)),
            ]));
        }
        lines.push(Line::raw(""));

        // Model list (scrollable)
        let active_provider = self.highlighted_provider().to_string();
        let active_model_target = self.highlighted_model();
        let feedback_extra = usize::from(self.feedback.is_some());
        let list_capacity = height.saturating_sub(9 + feedback_extra as u16).max(1) as usize;
        let scroll_start = if selected >= list_capacity {
            selected + 1 - list_capacity
        } else {
            0
        };
        let show_provider_badge = self.current_tab() == "all";

        if rows.is_empty() {
            lines.push(Line::styled(
                "   No models match your search.",
                Style::default().fg(MUTED),
            ));
        } else {
            let list_start_y = origin.y.saturating_add(lines.len() as u16);
            for (rel_idx, (idx, row)) in rows
                .iter()
                .enumerate()
                .skip(scroll_start)
                .take(list_capacity)
                .enumerate()
            {
                let row_y = list_start_y.saturating_add(rel_idx as u16);
                if width > 0 {
                    targets.push(ModelsPopupClickTarget {
                        area: Rect::new(origin.x, row_y, width, 1),
                        action: ModelsPopupMouseAction::SelectRow(idx),
                    });
                }

                let is_sel = idx == selected;
                let is_active = row.provider.eq_ignore_ascii_case(&active_provider)
                    && row.model == active_model_target;
                let prov_badge = if show_provider_badge {
                    let pname = provider_display_name(&self.config, &row.provider);
                    let mode = match auth_method_for_provider(&self.config, &row.provider) {
                        ProviderAuthMethod::OAuth => " · OAuth",
                        ProviderAuthMethod::Cli => " · CLI",
                        ProviderAuthMethod::ApiKey => "",
                    };
                    format!("  [{pname}{mode}]")
                } else {
                    String::new()
                };
                let free_badge = if row.provider == "openrouter" && is_free_model(&row.model) {
                    "  [FREE]"
                } else {
                    ""
                };
                let recent_badge = if row.is_recent && !is_active {
                    "  ★ recent"
                } else {
                    ""
                };
                let active_badge = if is_active { "  (active)" } else { "" };

                if is_sel {
                    let style = Style::default()
                        .fg(SELECTION_TEXT)
                        .bg(SELECTION_BACKGROUND)
                        .add_modifier(Modifier::BOLD);
                    lines.push(Line::from(vec![
                        Span::styled(" › ", style),
                        Span::styled(row.model.clone(), style),
                        Span::styled(prov_badge, style),
                        Span::styled(free_badge, style),
                        Span::styled(recent_badge, style),
                        Span::styled(active_badge, style),
                    ]));
                } else {
                    lines.push(Line::from(vec![
                        Span::raw("   "),
                        Span::styled(row.model.clone(), Style::default().fg(TEXT)),
                        Span::styled(prov_badge, Style::default().fg(MUTED)),
                        Span::styled(free_badge, Style::default().fg(ACCENT)),
                        Span::styled(recent_badge, Style::default().fg(Color::Yellow)),
                        Span::styled(active_badge, Style::default().fg(BLUE)),
                    ]));
                }
            }
        }

        // Optional feedback banner (e.g. after Ctrl+A auth mode switch)
        if let Some((ok, ref msg)) = self.feedback {
            let icon = if ok { "✔" } else { "✖" };
            let color = if ok { ACCENT } else { Color::Red };
            lines.push(Line::from(vec![
                Span::raw(" "),
                Span::styled(format!("{icon} {msg}"), Style::default().fg(color)),
            ]));
        }

        // Footer hints
        lines.push(Line::raw(""));
        lines.push(Line::styled(
            " Click or Enter apply · ↑/↓ navigate · ←/→ or Tab provider · Ctrl+A auth · Esc cancel",
            Style::default().fg(MUTED),
        ));
        let second_hint = if self.current_tab() == "openrouter" {
            " Click or Ctrl+E thinking · Ctrl+F tier (All/Free/Paid) · Ctrl+R refresh · Type to search"
        } else {
            " Click or Ctrl+E thinking · Ctrl+R refresh · Type to search"
        };
        lines.push(Line::styled(second_hint, Style::default().fg(MUTED)));

        (lines, targets)
    }
}

fn load_recent_models(config: &MintConfig) -> Vec<(String, String)> {
    config
        .extra
        .get("recentModels")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.as_str())
                .filter_map(|raw| raw.split_once("::"))
                .map(|(p, m)| (p.to_string(), m.to_string()))
                .take(MAX_RECENT_MODELS)
                .collect()
        })
        .unwrap_or_default()
}

fn record_recent_model(config: &mut MintConfig, provider: &str, model: &str) {
    let key = format!("{provider}::{model}");
    let mut entries: Vec<String> = config
        .extra
        .get("recentModels")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    entries.retain(|e| e != &key);
    entries.insert(0, key);
    entries.truncate(MAX_RECENT_MODELS);
    config.extra.insert(
        "recentModels".to_string(),
        serde_json::Value::Array(entries.into_iter().map(serde_json::Value::String).collect()),
    );
}

fn pill_with_hover(label: &str, active: bool, hovered: bool) -> Span<'static> {
    if active {
        Span::styled(
            format!(" {label} "),
            Style::default()
                .fg(SELECTION_TEXT)
                .bg(SELECTION_BACKGROUND)
                .add_modifier(Modifier::BOLD),
        )
    } else if hovered {
        Span::styled(
            format!(" {label} "),
            Style::default().fg(TEXT).bg(USER_MESSAGE_BACKGROUND),
        )
    } else {
        Span::styled(format!(" {label} "), Style::default().fg(MUTED))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_popup_global_search_and_recent_pinning() {
        let mut cfg = MintConfig::default();
        cfg.openrouter_api_key = "sk-or-test".into();
        record_recent_model(&mut cfg, "openrouter", "google/gemma-4-26b-a4b-it:free");

        let mut popup = ModelsPopupState::new(cfg, None);
        assert_eq!(popup.current_tab(), "all");

        // Recent model should appear pinned when on All tab
        let rows = popup.filtered_rows();
        assert!(
            rows.iter()
                .any(|r| r.is_recent && r.model.contains("gemma-4"))
        );

        // Typing filters across all providers
        for ch in "gemma-4".chars() {
            popup.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        let filtered = popup.filtered_rows();
        assert!(!filtered.is_empty());
        assert!(
            filtered
                .iter()
                .all(|r| r.model.to_ascii_lowercase().contains("gemma-4"))
        );

        // Esc clears filter first, second Esc closes
        assert_eq!(
            popup.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            None
        );
        assert!(popup.filter.is_empty());
        assert_eq!(
            popup.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            Some(DialogAnswer::Cancel)
        );
    }

    #[test]
    fn openrouter_tier_filter_splits_free_and_paid_models() {
        let mut popup = ModelsPopupState::new(MintConfig::default(), Some("openrouter"));
        popup.tabs = vec!["all".into(), "openrouter".into()];
        popup.tab_idx = 1;
        popup.models_by_provider.insert(
            "openrouter".into(),
            vec![
                "google/gemma-4-26b-a4b-it:free".into(),
                "openai/gpt-4o".into(),
                "meta-llama/llama-3.3-70b-instruct:free".into(),
            ],
        );

        assert_eq!(popup.filtered_rows().len(), 3);

        // Ctrl+F -> Free
        popup.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
        assert_eq!(popup.openrouter_filter, OpenRouterFilter::Free);
        assert_eq!(popup.filtered_rows().len(), 2);
        assert!(
            popup
                .filtered_rows()
                .iter()
                .all(|r| is_free_model(&r.model))
        );

        // Ctrl+F -> Paid
        popup.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
        assert_eq!(popup.openrouter_filter, OpenRouterFilter::Paid);
        assert_eq!(popup.filtered_rows().len(), 1);
        assert_eq!(popup.filtered_rows()[0].model, "openai/gpt-4o");

        // Ctrl+F -> All
        popup.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
        assert_eq!(popup.openrouter_filter, OpenRouterFilter::All);
        assert_eq!(popup.filtered_rows().len(), 3);
    }

    #[test]
    fn models_popup_reads_and_updates_per_model_thinking_override() {
        let mut cfg = MintConfig::default();
        cfg.ai_provider = "gemini".into();
        cfg.gemini_auth_method = "cli".into();
        cfg.gemini_model = "gemini-4-hydrogen".into();
        cfg.thinking_enabled = true;
        cfg.thinking_effort = "medium".into();
        // Per-model override differs from global effort
        cfg.set_model_thinking("gemini-4-hydrogen", true, "low");

        let mut popup = ModelsPopupState::new(cfg, None);
        // Should initialize from the active model's resolved override ("low"), not stale global ("medium")
        assert_eq!(popup.current_effort_key(), "low");

        // Pressing Ctrl+E advances Low -> Med and persists to per-model config on apply
        popup.handle_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL));
        assert_eq!(popup.current_effort_key(), "medium");
        popup.apply_thinking_override_for("gemini-4-hydrogen");

        assert_eq!(
            popup
                .config
                .resolved_thinking_effort_for_model("gemini-4-hydrogen"),
            "medium"
        );
        assert!(
            popup
                .config
                .resolved_thinking_enabled_for_model("gemini", "gemini-4-hydrogen")
        );

        // Cycling to Off disables per-model thinking too
        for _ in 0..3 {
            popup.handle_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL));
        }
        assert_eq!(popup.current_effort_key(), "off");
        popup.apply_thinking_override_for("gemini-4-hydrogen");
        assert!(
            !popup
                .config
                .resolved_thinking_enabled_for_model("gemini", "gemini-4-hydrogen")
        );
    }

    #[test]
    fn models_popup_picker_mode_returns_selection_and_updates_model_thinking_without_clobbering_global()
     {
        let mut cfg = MintConfig::default();
        cfg.ai_provider = "gemini".into();
        cfg.gemini_model = "gemini-4-hydrogen".into();
        cfg.anthropic_model = "claude-sonnet-5".into();
        cfg.thinking_enabled = true;
        cfg.thinking_effort = "medium".into();

        let mut popup = ModelsPopupState::new_for_picker(
            cfg,
            "Select Model · @claude",
            Some("anthropic"),
            Some("claude-sonnet-5"),
        );
        assert_eq!(popup.current_tab(), "anthropic");

        // Render with mouse targets and verify Provider, Thinking, and Model row hitboxes exist.
        let (lines, targets) = popup.render_lines_with_targets(Position::new(0, 10), 100, 16);
        assert!(lines[0].to_string().contains("Select Model · @claude"));
        assert!(
            targets
                .iter()
                .any(|t| t.action == ModelsPopupMouseAction::SelectTab(0))
        );
        assert!(
            targets
                .iter()
                .any(|t| t.action == ModelsPopupMouseAction::SetEffort("high"))
        );
        assert!(
            targets
                .iter()
                .any(|t| t.action == ModelsPopupMouseAction::SetEffort("off"))
        );
        assert!(
            targets
                .iter()
                .any(|t| matches!(t.action, ModelsPopupMouseAction::SelectRow(_)))
        );

        // Click Thinking pill `High` and apply current selection.
        popup.set_effort("high");
        let answer = popup.apply_selection();
        assert_eq!(
            answer,
            Some(DialogAnswer::ModelSelection(ModelsPopupSelection {
                provider: "anthropic".into(),
                model: "claude-sonnet-5".into(),
                thinking_enabled: true,
                thinking_effort: "high".into(),
            }))
        );

        // Global single-agent provider/model and global thinking_effort must remain untouched!
        assert_eq!(popup.config.ai_provider, "gemini");
        assert_eq!(popup.config.gemini_model, "gemini-4-hydrogen");
        assert_eq!(popup.config.thinking_effort, "medium");
        // Per-model thinking override for claude-sonnet-5 is updated to High.
        assert_eq!(
            popup
                .config
                .resolved_thinking_effort_for_model("claude-sonnet-5"),
            "high"
        );
    }
}
