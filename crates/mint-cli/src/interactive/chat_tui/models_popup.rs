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
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use super::dialog::DialogAnswer;
use crate::terminal_theme::{ACCENT, BLUE, MUTED, SELECTION_BACKGROUND, SELECTION_TEXT, TEXT};

const EFFORT_LEVELS: &[(&str, &str)] = &[
    ("off", "Off"),
    ("low", "Low"),
    ("medium", "Med"),
    ("high", "High"),
    ("extra_high", "XHigh"),
];

const MAX_RECENT_MODELS: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenRouterFilter {
    All,
    Free,
    Paid,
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
    /// Tab list: index 0 is `"all"`, followed by available provider IDs.
    pub tabs: Vec<String>,
    pub tab_idx: usize,
    pub models_by_provider: HashMap<String, Vec<String>>,
    pub fetched_providers: HashSet<String>,
    pub recent_models: Vec<(String, String)>,
    pub openrouter_filter: OpenRouterFilter,
    pub filter: Vec<char>,
    pub selected: usize,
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

        let (thinking_enabled, resolved_effort) = config.resolved_thinking();
        let thinking_effort = if resolved_effort.trim().is_empty() {
            "medium".to_string()
        } else {
            resolved_effort.to_string()
        };
        let recent_models = load_recent_models(&config);
        let (fetch_tx, fetch_rx) = mpsc::channel();

        let mut state = Self {
            config,
            tabs,
            tab_idx,
            models_by_provider: HashMap::new(),
            fetched_providers: HashSet::new(),
            recent_models,
            openrouter_filter: OpenRouterFilter::All,
            filter: Vec::new(),
            selected: 0,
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
            let active = state.config.ai_provider.clone();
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
        state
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
            if !models.is_empty() {
                self.models_by_provider.insert(provider.clone(), models);
            }
            self.fetched_providers.insert(provider);
        }
    }

    fn select_active_row(&mut self) {
        let rows = self.filtered_rows();
        let active_p = &self.config.ai_provider;
        let active_m = self.configured_model_for(active_p);
        if let Some(pos) = rows
            .iter()
            .position(|r| &r.provider == active_p && r.model == active_m)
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
                "Auth mode switch is available for Gemini, OpenAI, Anthropic, and OpenCode."
                    .into(),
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

    fn cycle_effort(&mut self) {
        let cur = self.current_effort_key();
        let idx = EFFORT_LEVELS
            .iter()
            .position(|(k, _)| *k == cur)
            .unwrap_or(2);
        let (next_key, _) = EFFORT_LEVELS[(idx + 1) % EFFORT_LEVELS.len()];
        if next_key == "off" {
            self.thinking_enabled = false;
        } else {
            self.thinking_enabled = true;
            self.thinking_effort = next_key.to_string();
        }
        self.effort_modified = true;
    }

    fn sync_effort_from_selected_row(&mut self) {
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

    fn cycle_openrouter_filter(&mut self) {
        self.openrouter_filter = match self.openrouter_filter {
            OpenRouterFilter::All => OpenRouterFilter::Free,
            OpenRouterFilter::Free => OpenRouterFilter::Paid,
            OpenRouterFilter::Paid => OpenRouterFilter::All,
        };
        self.selected = 0;
    }

    fn switch_tab(&mut self, delta: isize) {
        if self.tabs.is_empty() {
            return;
        }
        let next = (self.tab_idx as isize + delta).rem_euclid(self.tabs.len() as isize) as usize;
        self.tab_idx = next;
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

    fn apply_thinking_override_for(&mut self, model: &str) {
        if self.effort_modified {
            self.config
                .set_model_thinking(model, self.thinking_enabled, &self.thinking_effort);
            self.config.thinking_enabled = self.thinking_enabled;
            self.config.thinking_effort = self.thinking_effort.clone();
        }
    }

    fn apply_selection(&mut self) -> Option<DialogAnswer> {
        let rows = self.filtered_rows();
        let row = rows.get(self.selected.min(rows.len().saturating_sub(1)))?;
        let provider = row.provider.clone();
        let model = row.model.clone();

        self.apply_thinking_override_for(&model);

        let display = match self.config.set_active_model(&provider, Some(&model)) {
            Ok(name) => name,
            Err(_) => model.clone(),
        };
        record_recent_model(&mut self.config, &provider, &model);
        let _ = mint_core::save_config(&self.config);
        self.applied_summary = Some(display);
        Some(DialogAnswer::Choice(self.selected))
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
                let len = self.filtered_rows().len();
                if len > 0 {
                    self.selected = if self.selected == 0 {
                        len - 1
                    } else {
                        self.selected - 1
                    };
                    self.sync_effort_from_selected_row();
                }
                None
            }
            KeyCode::Down => {
                let len = self.filtered_rows().len();
                if len > 0 {
                    self.selected = (self.selected + 1) % len;
                    self.sync_effort_from_selected_row();
                }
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

    pub fn render_lines(&self, _width: u16, height: u16) -> Vec<Line<'static>> {
        let rows = self.filtered_rows();
        let total = rows.len();
        let selected = self.selected.min(total.saturating_sub(1));

        let mut lines = Vec::new();

        // Row 1: Title + loading / count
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
                "Select Model",
                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
            ),
            right_span,
        ]));

        // Row 2: Provider pill bar (starting with "All")
        let mut prov_spans = vec![Span::styled(" Provider: ", Style::default().fg(MUTED))];
        for (i, tab) in self.tabs.iter().enumerate() {
            if i > 0 {
                prov_spans.push(Span::raw(" "));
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
            prov_spans.push(pill(&label, i == self.tab_idx));
        }
        lines.push(Line::from(prov_spans));

        // Row 3: Thinking Effort pill bar (+ OpenRouter Tier filter when on openrouter)
        let cur_effort = self.current_effort_key();
        let mut eff_spans = vec![Span::styled(" Thinking: ", Style::default().fg(MUTED))];
        for (i, (key, lbl)) in EFFORT_LEVELS.iter().enumerate() {
            if i > 0 {
                eff_spans.push(Span::raw(" "));
            }
            eff_spans.push(pill(lbl, *key == cur_effort));
        }
        if self.current_tab() == "openrouter" {
            eff_spans.push(Span::styled("  ·  Tier: ", Style::default().fg(MUTED)));
            eff_spans.push(pill("All", self.openrouter_filter == OpenRouterFilter::All));
            eff_spans.push(Span::raw(" "));
            eff_spans.push(pill(
                "Free",
                self.openrouter_filter == OpenRouterFilter::Free,
            ));
            eff_spans.push(Span::raw(" "));
            eff_spans.push(pill(
                "Paid",
                self.openrouter_filter == OpenRouterFilter::Paid,
            ));
        }
        lines.push(Line::from(eff_spans));

        // Row 4: Search bar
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
        let active_provider = &self.config.ai_provider;
        let active_model_global = self.configured_model_for(active_provider);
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
            for (idx, row) in rows
                .iter()
                .enumerate()
                .skip(scroll_start)
                .take(list_capacity)
            {
                let is_sel = idx == selected;
                let is_active =
                    &row.provider == active_provider && row.model == active_model_global;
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
            " Enter apply · ↑/↓ navigate · ←/→ or Tab provider · Ctrl+A switch auth mode · Esc cancel",
            Style::default().fg(MUTED),
        ));
        let second_hint = if self.current_tab() == "openrouter" {
            " Ctrl+E thinking · Ctrl+F tier (All/Free/Paid) · Ctrl+R refresh · Type to search"
        } else {
            " Ctrl+E thinking · Ctrl+R refresh · F3 / Alt+M quick open · Type to search"
        };
        lines.push(Line::styled(second_hint, Style::default().fg(MUTED)));

        lines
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

fn pill(label: &str, active: bool) -> Span<'static> {
    if active {
        Span::styled(
            format!(" {label} "),
            Style::default()
                .fg(SELECTION_TEXT)
                .bg(SELECTION_BACKGROUND)
                .add_modifier(Modifier::BOLD),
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
}
