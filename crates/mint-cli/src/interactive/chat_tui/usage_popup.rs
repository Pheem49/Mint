//! Interactive bottom-drawer popup for `/usage` in the Full-Screen TUI.
//!
//! Styled to match the `/resume` monochrome picker (pill bar, clean progress
//! bars, scrollable content, and footer keybinding hints) with live refresh
//! and Quota / Analytics tab switching.

use std::sync::mpsc;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use mint_core::MintConfig;
use mint_core::memory::UsageAnalyticsReport;
use mint_core::provider_usage::{ProviderUsageReport, fetch_provider_usage, get_usage_analytics};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use super::dialog::DialogAnswer;
use crate::terminal_theme::{ACCENT, BLUE, MUTED, SELECTION_BACKGROUND, SELECTION_TEXT, TEXT};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsagePopupTab {
    Quota,
    Analytics,
}

#[derive(Debug)]
pub(crate) struct UsagePopupState {
    pub tab: UsagePopupTab,
    pub days: u32,
    pub quota: Option<ProviderUsageReport>,
    pub analytics: Option<UsageAnalyticsReport>,
    pub loading: bool,
    pub spinner_tick: usize,
    pub scroll: usize,
    config: MintConfig,
    refresh_rx: Option<mpsc::Receiver<(ProviderUsageReport, UsageAnalyticsReport)>>,
}

impl UsagePopupState {
    pub fn new(config: MintConfig, tab: UsagePopupTab, days: u32, force_refresh: bool) -> Self {
        let mut state = Self {
            tab,
            days,
            quota: None,
            analytics: None,
            loading: true,
            spinner_tick: 0,
            scroll: 0,
            config,
            refresh_rx: None,
        };
        state.spawn_fetch(force_refresh);
        state
    }

    pub fn spawn_fetch(&mut self, force_refresh: bool) {
        let (tx, rx) = mpsc::channel();
        self.refresh_rx = Some(rx);
        self.loading = true;
        let cfg = self.config.clone();
        let days = self.days;

        std::thread::spawn(move || {
            let report = match tokio::runtime::Runtime::new() {
                Ok(rt) => rt.block_on(fetch_provider_usage(&cfg, force_refresh)),
                Err(_) => ProviderUsageReport {
                    providers: Vec::new(),
                    fetched_at: 0,
                },
            };
            let analytics = get_usage_analytics(days, None);
            let _ = tx.send((report, analytics));
        });
    }

    pub fn poll_refresh(&mut self) {
        if self.loading {
            self.spinner_tick = self.spinner_tick.wrapping_add(1);
        }
        if let Some(rx) = &self.refresh_rx {
            if let Ok((quota, analytics)) = rx.try_recv() {
                self.quota = Some(quota);
                self.analytics = Some(analytics);
                self.loading = false;
                self.refresh_rx = None;
            }
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Option<DialogAnswer> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc | KeyCode::Enter => Some(DialogAnswer::Cancel),
            KeyCode::Char('q') | KeyCode::Char('Q') if !ctrl => Some(DialogAnswer::Cancel),
            KeyCode::Char('c') | KeyCode::Char('d') if ctrl => Some(DialogAnswer::Cancel),
            KeyCode::Tab | KeyCode::BackTab | KeyCode::Left | KeyCode::Right => {
                self.tab = match self.tab {
                    UsagePopupTab::Quota => UsagePopupTab::Analytics,
                    UsagePopupTab::Analytics => UsagePopupTab::Quota,
                };
                self.scroll = 0;
                None
            }
            KeyCode::Char('r') | KeyCode::Char('R') => {
                self.spawn_fetch(true);
                None
            }
            KeyCode::Char('1') if self.tab == UsagePopupTab::Analytics => {
                self.set_days(7);
                None
            }
            KeyCode::Char('2') if self.tab == UsagePopupTab::Analytics => {
                self.set_days(30);
                None
            }
            KeyCode::Char('3') if self.tab == UsagePopupTab::Analytics => {
                self.set_days(90);
                None
            }
            KeyCode::Char('4') if self.tab == UsagePopupTab::Analytics => {
                self.set_days(0);
                None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.scroll = self.scroll.saturating_sub(1);
                None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.scroll = self.scroll.saturating_add(1);
                None
            }
            KeyCode::PageUp => {
                self.scroll = self.scroll.saturating_sub(6);
                None
            }
            KeyCode::PageDown => {
                self.scroll = self.scroll.saturating_add(6);
                None
            }
            _ => None,
        }
    }

    fn set_days(&mut self, days: u32) {
        if self.days != days {
            self.days = days;
            self.scroll = 0;
            self.analytics = Some(get_usage_analytics(days, None));
        }
    }

    pub fn desired_height(&self, max_allowed: u16) -> u16 {
        let body_count = self.build_body_lines(100).len();
        // Top border (1) + header (1) + pill bar (1) + spacer (1) + body + spacer (1) + footer (1)
        let total = (6 + body_count).clamp(10, 22) as u16;
        total.min(max_allowed.max(8))
    }

    pub fn render_lines(&self, width: u16, height: u16) -> Vec<Line<'static>> {
        let mut lines = Vec::new();

        // Row 1: Title + loading / status indicator
        let status_span = if self.loading {
            let frames = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
            let ch = frames[self.spinner_tick % frames.len()];
            Span::styled(
                format!("  {ch} Fetching live usage..."),
                Style::default().fg(BLUE),
            )
        } else {
            Span::styled("  Ready", Style::default().fg(MUTED))
        };
        lines.push(Line::from(vec![
            Span::raw(" "),
            Span::styled(
                "Usage & Quota",
                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
            ),
            status_span,
        ]));

        // Row 2: Pill bar matching /resume style
        let mut pill_spans = vec![Span::styled(" View: ", Style::default().fg(MUTED))];
        pill_spans.push(pill("Quota", self.tab == UsagePopupTab::Quota));
        pill_spans.push(Span::raw(" "));
        pill_spans.push(pill("Analytics", self.tab == UsagePopupTab::Analytics));

        if self.tab == UsagePopupTab::Analytics {
            pill_spans.push(Span::styled("  ·  Range: ", Style::default().fg(MUTED)));
            for (i, (d, lbl)) in [(7, "7d"), (30, "30d"), (90, "90d"), (0, "All")]
                .iter()
                .enumerate()
            {
                if i > 0 {
                    pill_spans.push(Span::raw(" "));
                }
                pill_spans.push(pill(lbl, self.days == *d));
            }
        }
        lines.push(Line::from(pill_spans));
        lines.push(Line::raw(""));

        // Body lines (scrollable)
        let body = self.build_body_lines(width);
        let available_body = height.saturating_sub(6) as usize;
        let max_scroll = body.len().saturating_sub(available_body.max(1));
        let start = self.scroll.min(max_scroll);
        for line in body.into_iter().skip(start).take(available_body.max(1)) {
            lines.push(line);
        }

        // Footer hint bar
        lines.push(Line::raw(""));
        let hint = match self.tab {
            UsagePopupTab::Quota => " Tab analytics · r refresh · ↑/↓ scroll · Esc close",
            UsagePopupTab::Analytics => {
                " Tab quota · 1-4 range (7d/30d/90d/All) · r refresh · ↑/↓ scroll · Esc close"
            }
        };
        lines.push(Line::styled(hint, Style::default().fg(MUTED)));

        lines
    }

    fn build_body_lines(&self, width: u16) -> Vec<Line<'static>> {
        match self.tab {
            UsagePopupTab::Quota => self.build_quota_lines(width),
            UsagePopupTab::Analytics => self.build_analytics_lines(width),
        }
    }

    fn build_quota_lines(&self, width: u16) -> Vec<Line<'static>> {
        let Some(report) = &self.quota else {
            return vec![Line::styled(
                "   Loading subscription quota data...",
                Style::default().fg(MUTED),
            )];
        };
        if report.providers.is_empty() {
            return vec![
                Line::styled(
                    "   No CLI subscription quota providers detected.",
                    Style::default().fg(MUTED),
                ),
                Line::styled(
                    "   Install `agy`, `claude`, or `codex` CLI for quota, or press Tab for token & cost analytics.",
                    Style::default().fg(MUTED),
                ),
            ];
        }

        let bar_width: usize = if width >= 76 { 16 } else { 10 };
        let mut out = Vec::new();

        for (p_idx, card) in report.providers.iter().enumerate() {
            if p_idx > 0 {
                out.push(Line::raw(""));
            }
            out.push(Line::from(vec![
                Span::styled(
                    format!(" {}", card.label),
                    Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!("  ({})", card.source), Style::default().fg(MUTED)),
            ]));

            if let Some(err) = &card.error {
                out.push(Line::styled(
                    format!("   ⚠ {err}"),
                    Style::default().fg(Color::Yellow),
                ));
                continue;
            }
            if let Some(stats) = &card.stats {
                for w in [&stats.today, &stats.last_7d] {
                    let cost_str = if w.cost_usd == 0.0 {
                        "Free".to_string()
                    } else {
                        format!("${:.2}", w.cost_usd)
                    };
                    out.push(Line::from(vec![
                        Span::raw("   "),
                        Span::styled(
                            truncate_pad(&w.label, 12),
                            Style::default().fg(BLUE).add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            format!(" {:>8} tok", format_tokens(w.total_tokens)),
                            Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            format!("  · {:>2.0}% cache", w.cache_hit_pct),
                            Style::default().fg(ACCENT),
                        ),
                        Span::styled(format!("  · {cost_str}"), Style::default().fg(TEXT)),
                        Span::styled(
                            format!("  · {} sessions ({} prompts)", w.sessions, w.prompts),
                            Style::default().fg(MUTED),
                        ),
                    ]));
                }
                if !stats.top_models.is_empty() {
                    out.push(Line::from(vec![
                        Span::raw("   "),
                        Span::styled(
                            "Models (7d)",
                            Style::default().fg(BLUE).add_modifier(Modifier::BOLD),
                        ),
                    ]));
                    for m in &stats.top_models {
                        let cost_str = if m.cost_usd == 0.0 {
                            "Free".to_string()
                        } else {
                            format!("${:.2}", m.cost_usd)
                        };
                        out.push(Line::from(vec![
                            Span::raw("     "),
                            Span::styled(truncate_pad(&m.model, 32), Style::default().fg(TEXT)),
                            Span::styled(
                                format!(" {:>8} tok", format_tokens(m.total_tokens)),
                                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                            ),
                            Span::styled(
                                format!(" · {:>2.0}% cache", m.cache_hit_pct),
                                Style::default().fg(ACCENT),
                            ),
                            Span::styled(
                                format!(" · {} steps · {cost_str}", m.steps),
                                Style::default().fg(MUTED),
                            ),
                        ]));
                    }
                }
                if card.groups.is_empty() {
                    continue;
                }
            }
            if card.groups.is_empty() {
                out.push(Line::styled(
                    "   No quota buckets reported.",
                    Style::default().fg(MUTED),
                ));
                continue;
            }

            for group in &card.groups {
                let mut group_spans = vec![
                    Span::raw("   "),
                    Span::styled(
                        group.name.clone(),
                        Style::default().fg(BLUE).add_modifier(Modifier::BOLD),
                    ),
                ];
                if card.source == "claude_cli" {
                    if let Some(desc) = &group.description {
                        group_spans.push(Span::styled(
                            format!("  · {desc}"),
                            Style::default().fg(MUTED),
                        ));
                    }
                }
                out.push(Line::from(group_spans));
                for bucket in &group.buckets {
                    let frac = bucket.remaining_fraction.clamp(0.0, 1.0);
                    let pct = (frac * 100.0).round() as u32;
                    let filled = ((frac * bar_width as f64).round() as usize).min(bar_width);
                    let empty = bar_width.saturating_sub(filled);
                    let bar_color = if pct >= 50 {
                        ACCENT
                    } else if pct >= 20 {
                        Color::Yellow
                    } else {
                        Color::Red
                    };

                    let label = truncate_pad(&bucket.name, 26);
                    let mut spans = vec![
                        Span::raw("     "),
                        Span::styled(label, Style::default().fg(TEXT)),
                        Span::raw(" "),
                        Span::styled("█".repeat(filled), Style::default().fg(bar_color)),
                        Span::styled("░".repeat(empty), Style::default().fg(MUTED)),
                        Span::styled(
                            format!(" {:>3}%", pct),
                            Style::default().fg(bar_color).add_modifier(Modifier::BOLD),
                        ),
                    ];
                    if let Some(reset) = bucket.reset_in_label.as_deref().filter(|s| !s.is_empty())
                    {
                        let label = if reset.to_ascii_lowercase().starts_with("resets") {
                            format!("  · {reset}")
                        } else {
                            format!("  · Resets in {reset}")
                        };
                        spans.push(Span::styled(label, Style::default().fg(MUTED)));
                    }
                    out.push(Line::from(spans));
                }
            }
        }
        out
    }

    fn build_analytics_lines(&self, width: u16) -> Vec<Line<'static>> {
        let Some(report) = &self.analytics else {
            return vec![Line::styled(
                "   Loading usage analytics...",
                Style::default().fg(MUTED),
            )];
        };

        let window_label = if report.days == 0 {
            "All time".to_string()
        } else {
            format!("Last {} days", report.days)
        };

        let mut out = vec![
            Line::from(vec![
                Span::styled(
                    format!(" Summary ({window_label})"),
                    Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(
                        "  ·  {} turns  ·  {} sessions  ·  Est. ${:.2}",
                        report.total_turns, report.total_sessions, report.total_cost_usd
                    ),
                    Style::default().fg(MUTED),
                ),
            ]),
            Line::from(vec![
                Span::styled(" Tokens: ", Style::default().fg(MUTED)),
                Span::styled(
                    format_tokens(report.totals.total_tokens),
                    Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(
                        "  (In {} · Out {} · Cached {} · Think {})",
                        format_tokens(report.totals.input_tokens),
                        format_tokens(report.totals.output_tokens),
                        format_tokens(report.totals.cached_tokens),
                        format_tokens(report.totals.thinking_tokens),
                    ),
                    Style::default().fg(MUTED),
                ),
            ]),
        ];

        if report.by_provider.is_empty() {
            out.push(Line::raw(""));
            out.push(Line::styled(
                "   No token usage recorded for this period yet.",
                Style::default().fg(MUTED),
            ));
            return out;
        }

        let bar_width: usize = if width >= 76 { 14 } else { 8 };
        out.push(Line::raw(""));
        out.push(Line::styled(
            " By Provider",
            Style::default().fg(BLUE).add_modifier(Modifier::BOLD),
        ));

        for p in &report.by_provider {
            let frac = (p.cost_share_pct / 100.0).clamp(0.0, 1.0);
            let filled = ((frac * bar_width as f64).round() as usize).min(bar_width);
            let empty = bar_width.saturating_sub(filled);
            out.push(Line::from(vec![
                Span::raw("   "),
                Span::styled(truncate_pad(&p.label, 18), Style::default().fg(TEXT)),
                Span::raw(" "),
                Span::styled("█".repeat(filled), Style::default().fg(ACCENT)),
                Span::styled("░".repeat(empty), Style::default().fg(MUTED)),
                Span::styled(
                    format!(" {:>5.1}%", p.cost_share_pct),
                    Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(
                        "  {:>8} tok  ${:.2}  ({} turns)",
                        format_tokens(p.total_tokens),
                        p.cost_usd,
                        p.turns
                    ),
                    Style::default().fg(MUTED),
                ),
            ]));
        }

        if !report.by_model.is_empty() {
            out.push(Line::raw(""));
            out.push(Line::styled(
                " By Model",
                Style::default().fg(BLUE).add_modifier(Modifier::BOLD),
            ));
            for m in report.by_model.iter().take(8) {
                out.push(Line::from(vec![
                    Span::raw("   "),
                    Span::styled(truncate_pad(&m.model, 26), Style::default().fg(TEXT)),
                    Span::styled(
                        format!(
                            "  {:>5.1}%  {:>7} tok  ${:.2}",
                            m.cost_share_pct,
                            format_tokens(m.total_tokens),
                            m.cost_usd,
                        ),
                        Style::default().fg(MUTED),
                    ),
                ]));
            }
        }

        out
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

fn truncate_pad(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() > max_chars {
        let mut s: String = chars[..max_chars.saturating_sub(1)].iter().collect();
        s.push('…');
        s
    } else {
        format!("{text:<max_chars$}")
    }
}

fn format_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mint_core::provider_usage::{ProviderQuotaCard, UsageBucket, UsageGroup};

    #[test]
    fn usage_popup_renders_quota_bars_and_switches_tabs() {
        let mut popup = UsagePopupState {
            tab: UsagePopupTab::Quota,
            days: 30,
            quota: Some(ProviderUsageReport {
                providers: vec![ProviderQuotaCard {
                    provider: "gemini".into(),
                    label: "Antigravity (agy)".into(),
                    auth_method: "cli".into(),
                    source: "agy_cli".into(),
                    groups: vec![UsageGroup {
                        name: "Gemini Models".into(),
                        description: None,
                        buckets: vec![UsageBucket {
                            id: "weekly".into(),
                            name: "Weekly Limit Remaining".into(),
                            window: "weekly".into(),
                            remaining_fraction: 0.41,
                            reset_time: None,
                            reset_in_label: Some("3d 3h".into()),
                            detail: None,
                        }],
                    }],
                    stats: None,
                    error: None,
                }],
                fetched_at: 0,
            }),
            analytics: Some(UsageAnalyticsReport {
                days: 30,
                total_cost_usd: 1.25,
                total_sessions: 3,
                total_turns: 12,
                totals: Default::default(),
                by_provider: Vec::new(),
                by_model: Vec::new(),
                daily: Vec::new(),
                first_recorded_at: None,
                generated_at: 0,
            }),
            loading: false,
            spinner_tick: 0,
            scroll: 0,
            config: MintConfig::default(),
            refresh_rx: None,
        };

        let rendered: String = popup
            .render_lines(100, 16)
            .into_iter()
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(rendered.contains("Usage & Quota"));
        assert!(rendered.contains("Antigravity (agy)"));
        assert!(rendered.contains("41%"));
        assert!(rendered.contains("Resets in 3d 3h"));
        assert!(!rendered.contains("###"));
        assert!(!rendered.contains("**"));

        // Tab switches to Analytics
        assert_eq!(
            popup.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)),
            None
        );
        assert_eq!(popup.tab, UsagePopupTab::Analytics);
        let analytics_rendered: String = popup
            .render_lines(100, 16)
            .into_iter()
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(analytics_rendered.contains("Summary (Last 30 days)"));
        assert!(analytics_rendered.contains("12 turns"));

        // Esc closes popup
        assert_eq!(
            popup.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            Some(DialogAnswer::Cancel)
        );
    }
}
