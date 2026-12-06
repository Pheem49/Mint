//! Interactive bottom-drawer popup for `/auth` in the Full-Screen TUI.
//!
//! Styled to match `/resume` and `/usage` (monochrome selection, pill bar,
//! live status badges, async action spinner, and footer keybinding hints).

use std::sync::mpsc;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use mint_core::MintConfig;
use mint_core::provider_auth::{
    ProviderAuthMethod, ProviderAuthStatus, disconnect_and_revoke_provider_oauth,
    import_cli_credentials, list_provider_auth_statuses, refresh_provider_oauth_now,
    start_provider_oauth, test_provider_connection,
};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use super::dialog::DialogAnswer;
use crate::terminal_theme::{ACCENT, BLUE, MUTED, SELECTION_BACKGROUND, SELECTION_TEXT, TEXT};

#[derive(Debug)]
struct AuthActionOutcome {
    ok: bool,
    message: String,
    updated_config: Option<MintConfig>,
}

#[derive(Debug)]
pub(crate) struct AuthPopupState {
    pub config: MintConfig,
    pub statuses: Vec<ProviderAuthStatus>,
    pub selected: usize,
    pub busy_label: Option<String>,
    pub spinner_tick: usize,
    pub feedback: Option<(bool, String)>,
    action_rx: Option<mpsc::Receiver<AuthActionOutcome>>,
}

impl AuthPopupState {
    pub fn new(config: MintConfig) -> Self {
        let statuses = list_provider_auth_statuses(&config);
        let initial_selected = statuses
            .iter()
            .position(|s| s.provider == config.ai_provider)
            .unwrap_or(0);
        Self {
            config,
            statuses,
            selected: initial_selected,
            busy_label: None,
            spinner_tick: 0,
            feedback: None,
            action_rx: None,
        }
    }

    pub fn reload_statuses(&mut self) {
        self.statuses = list_provider_auth_statuses(&self.config);
        if self.selected >= self.statuses.len() {
            self.selected = self.statuses.len().saturating_sub(1);
        }
    }

    pub fn poll_action(&mut self) {
        if self.busy_label.is_some() {
            self.spinner_tick = self.spinner_tick.wrapping_add(1);
        }
        if let Some(rx) = &self.action_rx {
            if let Ok(outcome) = rx.try_recv() {
                if let Some(cfg) = outcome.updated_config {
                    self.config = cfg;
                }
                self.reload_statuses();
                self.busy_label = None;
                self.feedback = Some((outcome.ok, outcome.message));
                self.action_rx = None;
            }
        }
    }

    fn selected_status(&self) -> Option<&ProviderAuthStatus> {
        self.statuses.get(self.selected)
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Option<DialogAnswer> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => return Some(DialogAnswer::Cancel),
            KeyCode::Char('q') | KeyCode::Char('Q') if !ctrl => return Some(DialogAnswer::Cancel),
            KeyCode::Char('c') | KeyCode::Char('d') if ctrl => return Some(DialogAnswer::Cancel),
            _ => {}
        }

        if self.busy_label.is_some() {
            return None;
        }

        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                if !self.statuses.is_empty() {
                    self.selected = if self.selected == 0 {
                        self.statuses.len() - 1
                    } else {
                        self.selected - 1
                    };
                    self.feedback = None;
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if !self.statuses.is_empty() {
                    self.selected = (self.selected + 1) % self.statuses.len();
                    self.feedback = None;
                }
            }
            KeyCode::Left => self.cycle_selected_mode(-1),
            KeyCode::Right | KeyCode::Char('m') | KeyCode::Char('M') => self.cycle_selected_mode(1),
            KeyCode::Char('t') | KeyCode::Char('T') => self.spawn_test(),
            KeyCode::Char('l') | KeyCode::Char('L') => self.spawn_login(),
            KeyCode::Char('i') | KeyCode::Char('I') => self.run_import(),
            KeyCode::Char('r') | KeyCode::Char('R') => self.spawn_refresh(),
            KeyCode::Char('x') | KeyCode::Char('X') => self.spawn_logout(),
            _ => {}
        }
        None
    }

    fn cycle_selected_mode(&mut self, delta: isize) {
        let Some(status) = self.selected_status().cloned() else {
            return;
        };
        if status.supported_methods.len() <= 1 {
            self.feedback = Some((
                false,
                format!(
                    "{} only supports `{}` mode.",
                    provider_title(&status.provider),
                    status.auth_method
                ),
            ));
            return;
        }
        let idx = status
            .supported_methods
            .iter()
            .position(|m| m == &status.auth_method)
            .unwrap_or(0) as isize;
        let next_idx = (idx + delta).rem_euclid(status.supported_methods.len() as isize) as usize;
        let next = status.supported_methods[next_idx].clone();
        let method = ProviderAuthMethod::parse(&next);
        match status.provider.as_str() {
            "openai" => self.config.openai_auth_method = method.as_str().to_string(),
            "gemini" => self.config.gemini_auth_method = method.as_str().to_string(),
            "anthropic" => self.config.anthropic_auth_method = method.as_str().to_string(),
            _ => return,
        }
        match mint_core::save_config(&self.config) {
            Ok(()) => {
                self.reload_statuses();
                self.feedback = Some((
                    true,
                    format!(
                        "Switched {} to `{}`.",
                        provider_title(&status.provider),
                        method.as_str()
                    ),
                ));
            }
            Err(e) => {
                self.feedback = Some((false, format!("Failed to save config: {e}")));
            }
        }
    }

    fn spawn_test(&mut self) {
        let Some(status) = self.selected_status().cloned() else {
            return;
        };
        let cfg = self.config.clone();
        let provider = status.provider.clone();
        let (tx, rx) = mpsc::channel();
        self.action_rx = Some(rx);
        self.busy_label = Some(format!(
            "Testing {} ({})...",
            provider_title(&provider),
            status.auth_method
        ));
        self.feedback = None;

        std::thread::spawn(move || {
            let outcome = match tokio::runtime::Runtime::new() {
                Ok(rt) => {
                    let res = rt.block_on(test_provider_connection(&cfg, &provider, None));
                    AuthActionOutcome {
                        ok: res.ok,
                        message: res.detail,
                        updated_config: None,
                    }
                }
                Err(e) => AuthActionOutcome {
                    ok: false,
                    message: format!("Runtime error: {e}"),
                    updated_config: None,
                },
            };
            let _ = tx.send(outcome);
        });
    }

    fn spawn_login(&mut self) {
        let Some(status) = self.selected_status().cloned() else {
            return;
        };
        if !status.supported_methods.iter().any(|m| m == "oauth") {
            self.feedback = Some((
                false,
                format!(
                    "OAuth sign-in is not supported for {}.",
                    provider_title(&status.provider)
                ),
            ));
            return;
        }
        let mut cfg = self.config.clone();
        let provider = status.provider.clone();
        let (tx, rx) = mpsc::channel();
        self.action_rx = Some(rx);
        self.busy_label = Some(format!(
            "Waiting for browser sign-in ({})...",
            provider_title(&provider)
        ));
        self.feedback = None;

        std::thread::spawn(move || {
            let outcome = match tokio::runtime::Runtime::new() {
                Ok(rt) => match rt.block_on(start_provider_oauth(&cfg, &provider)) {
                    Ok(rec) => {
                        if provider == "openai" {
                            cfg.openai_auth_method = "oauth".into();
                        } else if provider == "gemini" {
                            cfg.gemini_auth_method = "oauth".into();
                        }
                        let _ = mint_core::save_config(&cfg);
                        let who = rec
                            .email
                            .as_deref()
                            .or(rec.account_id.as_deref())
                            .unwrap_or("active session");
                        AuthActionOutcome {
                            ok: true,
                            message: format!(
                                "Signed in to {} ({who}, via {}).",
                                provider_title(&provider),
                                rec.source
                            ),
                            updated_config: Some(cfg),
                        }
                    }
                    Err(e) => AuthActionOutcome {
                        ok: false,
                        message: e.to_string(),
                        updated_config: None,
                    },
                },
                Err(e) => AuthActionOutcome {
                    ok: false,
                    message: format!("Runtime error: {e}"),
                    updated_config: None,
                },
            };
            let _ = tx.send(outcome);
        });
    }

    fn run_import(&mut self) {
        let Some(status) = self.selected_status().cloned() else {
            return;
        };
        if status.provider != "openai" {
            self.feedback = Some((
                false,
                if status.provider == "gemini" {
                    "Gemini CLI token import is disabled to comply with Google ToS. Use CLI Bridge (`agy`/`gemini`), API Key, or your own GEMINI_OAUTH_CLIENT_ID.".into()
                } else {
                    format!(
                        "CLI OAuth import is not supported for {}.",
                        provider_title(&status.provider)
                    )
                },
            ));
            return;
        }
        match import_cli_credentials(&status.provider) {
            Ok(rec) => {
                if status.provider == "openai" {
                    self.config.openai_auth_method = "oauth".into();
                }
                let _ = mint_core::save_config(&self.config);
                self.reload_statuses();
                let who = rec
                    .email
                    .as_deref()
                    .or(rec.account_id.as_deref())
                    .unwrap_or("imported session");
                self.feedback = Some((
                    true,
                    format!(
                        "Imported {} session ({who}, via {}).",
                        provider_title(&status.provider),
                        rec.source
                    ),
                ));
            }
            Err(e) => {
                self.feedback = Some((false, e.to_string()));
            }
        }
    }

    fn spawn_refresh(&mut self) {
        let Some(status) = self.selected_status().cloned() else {
            return;
        };
        if !status.supported_methods.iter().any(|m| m == "oauth") {
            self.feedback = Some((
                false,
                format!("Token refresh is only available for OAuth providers."),
            ));
            return;
        }
        let provider = status.provider.clone();
        let (tx, rx) = mpsc::channel();
        self.action_rx = Some(rx);
        self.busy_label = Some(format!("Refreshing {} token...", provider_title(&provider)));
        self.feedback = None;

        std::thread::spawn(move || {
            let outcome = match tokio::runtime::Runtime::new() {
                Ok(rt) => {
                    let client = mint_core::HTTP_CLIENT.clone();
                    match rt.block_on(refresh_provider_oauth_now(&client, &provider)) {
                        Ok(rec) => {
                            let exp = rec
                                .expires_at
                                .map(|e| format!(" · {}", format_expiry(e)))
                                .unwrap_or_default();
                            AuthActionOutcome {
                                ok: true,
                                message: format!(
                                    "Refreshed {} OAuth token{exp}.",
                                    provider_title(&provider)
                                ),
                                updated_config: None,
                            }
                        }
                        Err(e) => AuthActionOutcome {
                            ok: false,
                            message: e.to_string(),
                            updated_config: None,
                        },
                    }
                }
                Err(e) => AuthActionOutcome {
                    ok: false,
                    message: format!("Runtime error: {e}"),
                    updated_config: None,
                },
            };
            let _ = tx.send(outcome);
        });
    }

    fn spawn_logout(&mut self) {
        let Some(status) = self.selected_status().cloned() else {
            return;
        };
        if !status.supported_methods.iter().any(|m| m == "oauth") {
            self.feedback = Some((
                false,
                format!(
                    "No OAuth session to disconnect for {}.",
                    provider_title(&status.provider)
                ),
            ));
            return;
        }
        let mut cfg = self.config.clone();
        let provider = status.provider.clone();
        let (tx, rx) = mpsc::channel();
        self.action_rx = Some(rx);
        self.busy_label = Some(format!("Disconnecting {}...", provider_title(&provider)));
        self.feedback = None;

        std::thread::spawn(move || {
            let outcome = match tokio::runtime::Runtime::new() {
                Ok(rt) => {
                    let client = mint_core::HTTP_CLIENT.clone();
                    match rt.block_on(disconnect_and_revoke_provider_oauth(&client, &provider)) {
                        Ok(res) => {
                            let mut changed = false;
                            if provider == "openai" && cfg.openai_auth_method == "oauth" {
                                cfg.openai_auth_method = "api_key".into();
                                changed = true;
                            } else if provider == "gemini" && cfg.gemini_auth_method == "oauth" {
                                cfg.gemini_auth_method = "api_key".into();
                                changed = true;
                            }
                            if changed {
                                let _ = mint_core::save_config(&cfg);
                            }
                            AuthActionOutcome {
                                ok: true,
                                message: res.detail.replace("**", ""),
                                updated_config: if changed { Some(cfg) } else { None },
                            }
                        }
                        Err(e) => AuthActionOutcome {
                            ok: false,
                            message: e.to_string(),
                            updated_config: None,
                        },
                    }
                }
                Err(e) => AuthActionOutcome {
                    ok: false,
                    message: format!("Runtime error: {e}"),
                    updated_config: None,
                },
            };
            let _ = tx.send(outcome);
        });
    }

    pub fn desired_height(&self, max_allowed: u16) -> u16 {
        // border (1) + header (1) + mode bar (1) + spacer (1) + providers (4) + spacer (1) + detail/feedback (2) + footer (2)
        let rows = (10 + self.statuses.len().max(1)).clamp(12, 18) as u16;
        rows.min(max_allowed.max(10))
    }

    pub fn render_lines(&self, _width: u16, _height: u16) -> Vec<Line<'static>> {
        let mut lines = Vec::new();

        // Header
        let status_span = if let Some(label) = &self.busy_label {
            let frames = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
            let ch = frames[self.spinner_tick % frames.len()];
            Span::styled(format!("  {ch} {label}"), Style::default().fg(BLUE))
        } else {
            Span::styled(
                format!(
                    "  ({}/{})",
                    (self.selected + 1).min(self.statuses.len().max(1)),
                    self.statuses.len()
                ),
                Style::default().fg(MUTED),
            )
        };
        lines.push(Line::from(vec![
            Span::raw(" "),
            Span::styled(
                "Provider Authentication",
                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
            ),
            status_span,
        ]));

        // Mode pill bar for the currently selected provider
        if let Some(sel) = self.selected_status() {
            let mut mode_spans = vec![Span::styled(" Mode: ", Style::default().fg(MUTED))];
            for (i, m) in sel.supported_methods.iter().enumerate() {
                if i > 0 {
                    mode_spans.push(Span::raw(" "));
                }
                mode_spans.push(pill(mode_label(m), m == &sel.auth_method));
            }
            let cli_badge = if sel.cli.installed {
                format!(
                    "  ·  CLI: {}{}",
                    sel.cli.binary,
                    sel.cli
                        .version
                        .as_deref()
                        .map(|v| format!(" ({v})"))
                        .unwrap_or_default()
                )
            } else {
                format!("  ·  CLI: {} not found", sel.cli.binary)
            };
            mode_spans.push(Span::styled(cli_badge, Style::default().fg(MUTED)));
            lines.push(Line::from(mode_spans));
        }
        lines.push(Line::raw(""));

        // Provider list
        for (i, s) in self.statuses.iter().enumerate() {
            let is_sel = i == self.selected;
            let row_style = if is_sel {
                Style::default()
                    .fg(SELECTION_TEXT)
                    .bg(SELECTION_BACKGROUND)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(TEXT)
            };
            let prefix = if is_sel { " › " } else { "   " };
            let badge_char = if s.ready { "●" } else { "○" };
            let badge_color = if is_sel {
                SELECTION_TEXT
            } else if s.ready {
                ACCENT
            } else {
                Color::Yellow
            };
            let expiry = s
                .expires_at
                .map(|e| format!(" · {}", format_expiry(e)))
                .unwrap_or_default();
            let detail = format!("{}{}", s.summary, expiry);

            if is_sel {
                lines.push(Line::from(vec![
                    Span::styled(prefix, row_style),
                    Span::styled(format!("{badge_char} "), row_style),
                    Span::styled(format!("{:<18}", provider_title(&s.provider)), row_style),
                    Span::styled(format!("[{:<7}]  ", mode_label(&s.auth_method)), row_style),
                    Span::styled(detail, row_style),
                ]));
            } else {
                lines.push(Line::from(vec![
                    Span::raw(prefix),
                    Span::styled(format!("{badge_char} "), Style::default().fg(badge_color)),
                    Span::styled(
                        format!("{:<18}", provider_title(&s.provider)),
                        Style::default().fg(TEXT),
                    ),
                    Span::styled(
                        format!("[{:<7}]  ", mode_label(&s.auth_method)),
                        Style::default().fg(BLUE),
                    ),
                    Span::styled(detail, Style::default().fg(MUTED)),
                ]));
            }
        }

        // Feedback line
        lines.push(Line::raw(""));
        if let Some((ok, ref msg)) = self.feedback {
            let icon = if ok { "✔" } else { "✖" };
            let color = if ok { ACCENT } else { Color::Red };
            lines.push(Line::from(vec![
                Span::raw(" "),
                Span::styled(format!("{icon} {msg}"), Style::default().fg(color)),
            ]));
        } else {
            lines.push(Line::styled(
                " Tip: select a provider and press a shortcut below (changes save automatically).",
                Style::default().fg(MUTED),
            ));
        }

        // Footer keybinding hints
        lines.push(Line::raw(""));
        let has_oauth = self
            .selected_status()
            .is_some_and(|s| s.supported_methods.iter().any(|m| m == "oauth"));
        lines.push(Line::styled(
            " ↑/↓ select · ←/→ or m switch mode · t test connection · Esc close",
            Style::default().fg(MUTED),
        ));
        let selected_provider = self.selected_status().map(|s| s.provider.as_str());
        if has_oauth {
            let oauth_hint = if selected_provider == Some("openai") {
                " l sign in (OAuth) · i import CLI session · r refresh token · x logout"
            } else {
                " l sign in (OAuth) · r refresh token · x logout"
            };
            lines.push(Line::styled(oauth_hint, Style::default().fg(MUTED)));
        } else {
            lines.push(Line::styled(
                " OAuth sign-in not available for this provider (use API Key or CLI Bridge)",
                Style::default().fg(MUTED),
            ));
        }

        lines
    }
}

fn provider_title(provider: &str) -> &'static str {
    match provider {
        "openai" => "OpenAI",
        "gemini" => "Google Gemini",
        "anthropic" => "Anthropic Claude",
        "opencode" => "OpenCode",
        _ => "Provider",
    }
}

fn mode_label(mode: &str) -> &'static str {
    match mode {
        "api_key" => "API Key",
        "oauth" => "OAuth",
        "cli" => "CLI",
        _ => "API Key",
    }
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

fn format_expiry(expires_at: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let diff = expires_at - now;
    if diff <= 0 {
        "Expired".to_string()
    } else if diff < 3600 {
        format!("Expires in {}m", (diff / 60).max(1))
    } else if diff < 86400 {
        format!("Expires in {}h", diff / 3600)
    } else {
        format!("Expires in {}d", diff / 86400)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_popup_renders_providers_and_navigates() {
        let mut popup = AuthPopupState::new(MintConfig::default());
        assert!(!popup.statuses.is_empty());

        let rendered: String = popup
            .render_lines(100, 16)
            .into_iter()
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(rendered.contains("Provider Authentication"));
        assert!(rendered.contains("OpenAI"));
        assert!(rendered.contains("Google Gemini"));
        assert!(rendered.contains("Anthropic Claude"));
        assert!(!rendered.contains("| Provider |"));

        let first = popup.selected;
        assert_eq!(
            popup.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)),
            None
        );
        assert_eq!(popup.selected, (first + 1) % popup.statuses.len());

        assert_eq!(
            popup.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            Some(DialogAnswer::Cancel)
        );
    }
}
