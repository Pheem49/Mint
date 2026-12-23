//! Ratatui layout and rendering for the Full-Screen TUI Co-op mode
//! (top Co-op bar, right-hand interactive Co-op Team card, and Co-op footer).

use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Paragraph},
};
use unicode_width::UnicodeWidthStr;

use super::state::{CoopClickTarget, CoopUiAction, CoopViewContext};
use crate::interactive::chat_tui::state::{ChatViewState, SwarmUiStatus, clip_text};
use crate::interactive::chat_tui::transcript::parse_hex_color;

/// Computes `(main_area, coop_side_panel_area)` for Co-op mode, keeping full
/// chat width on narrow terminals (`< 84` inner cols) or when hidden via `F4`.
pub(crate) fn coop_panel_layout(area: Rect, dock_coop: bool) -> (Rect, Option<Rect>) {
    let pad = if area.width >= 80 {
        2
    } else if area.width >= 60 {
        1
    } else {
        0
    };
    let mut main = Rect::new(
        area.x + pad,
        area.y,
        area.width.saturating_sub(pad * 2),
        area.height,
    );
    if dock_coop && main.width >= 84 {
        let panel_width = (main.width / 3).clamp(26, 34);
        let gap = 1u16;
        if main.width > panel_width + gap + 46 {
            let panel = Rect::new(main.right() - panel_width, main.y, panel_width, main.height);
            main.width = main.width.saturating_sub(panel_width + gap);
            return (main, Some(panel));
        }
    }
    (main, None)
}

pub(crate) fn coop_provider_glyph(provider: &str) -> &'static str {
    match provider.trim().to_ascii_lowercase().as_str() {
        "gemini" | "google" => "✦",
        "anthropic" | "claude" => "✳",
        "openai" => "◎",
        "opencode" => "▣",
        "deepseek" => "◈",
        "openrouter" => "⬡",
        "ollama" => "○",
        "local_openai" | "lmstudio" => "◇",
        "huggingface" | "hf" => "●",
        _ => "◆",
    }
}

fn hover_bg() -> Color {
    crate::terminal_theme::USER_MESSAGE_BACKGROUND
}

/// Renders the compact top Co-op mode bar (and inline compact roster row when
/// the right-hand team card is hidden or the terminal is narrow).
pub(crate) fn render_coop_header(
    frame: &mut ratatui::Frame<'_>,
    area: Rect,
    ctx: &CoopViewContext,
    hover: Option<&CoopUiAction>,
    targets: &mut Vec<CoopClickTarget>,
) {
    if area.height == 0 || area.width == 0 {
        return;
    }

    let avail_w = area.width as usize;
    let badge_text = if ctx.is_dm { " Co-op DM " } else { " Co-op " };
    let badge_w = UnicodeWidthStr::width(badge_text);

    let room_hover = hover == Some(&CoopUiAction::SwitchRoom);
    let session_hover = hover == Some(&CoopUiAction::SwitchSession);
    let new_sess_hover = hover == Some(&CoopUiAction::NewSession);
    let mode_hover = hover == Some(&CoopUiAction::ToggleMode);

    let room_label = if ctx.is_dm {
        format!(" {} ", ctx.room_name)
    } else {
        format!(" #{} ", ctx.room_name)
    };
    let raw_session = if ctx.session_title.trim().is_empty() {
        "New session"
    } else {
        ctx.session_title.trim()
    };
    let session_clip_max = if avail_w >= 86 { 24 } else { 16 };
    let session_pill = format!(" {} ", clip_text(raw_session, session_clip_max));
    let new_sess_pill = " + ";
    let mode_pill = if ctx.is_dm {
        String::new()
    } else {
        format!(" {} ", ctx.routing_mode)
    };
    let count_suffix = if ctx.is_dm {
        String::new()
    } else {
        format!(" · {} agents", ctx.members.len())
    };

    let session_w = UnicodeWidthStr::width(session_pill.as_str());
    let new_sess_w = UnicodeWidthStr::width(new_sess_pill);
    let mode_w = UnicodeWidthStr::width(mode_pill.as_str());
    let count_w = UnicodeWidthStr::width(count_suffix.as_str());

    let mut row0_spans = vec![Span::styled(
        badge_text,
        Style::default()
            .fg(Color::Black)
            .bg(crate::terminal_theme::ACCENT)
            .add_modifier(Modifier::BOLD),
    )];

    let mut cur_x = area.x + badge_w as u16;
    if badge_w < avail_w {
        let clipped_room = clip_text(&room_label, avail_w.saturating_sub(badge_w));
        let rw = UnicodeWidthStr::width(clipped_room.as_str()) as u16;
        let room_style = if room_hover {
            Style::default()
                .fg(crate::terminal_theme::ACCENT)
                .bg(crate::terminal_theme::SELECTION_BACKGROUND)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
                .fg(crate::terminal_theme::TEXT)
                .add_modifier(Modifier::BOLD)
        };
        row0_spans.push(Span::styled(clipped_room, room_style));
        if rw > 0 {
            targets.push(CoopClickTarget {
                area: Rect::new(cur_x, area.y, rw, 1),
                action: CoopUiAction::SwitchRoom,
                context_agent_handle: None,
            });
            cur_x = cur_x.saturating_add(rw);
        }
    }

    let used_so_far = cur_x.saturating_sub(area.x) as usize;
    if used_so_far + 1 + session_w <= avail_w {
        row0_spans.push(Span::styled(
            "·",
            Style::default().fg(crate::terminal_theme::MUTED),
        ));
        cur_x = cur_x.saturating_add(1);
        let sess_style = if session_hover {
            Style::default()
                .fg(Color::Black)
                .bg(crate::terminal_theme::ACCENT)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(crate::terminal_theme::TEXT)
        };
        row0_spans.push(Span::styled(session_pill, sess_style));
        targets.push(CoopClickTarget {
            area: Rect::new(cur_x, area.y, session_w as u16, 1),
            action: CoopUiAction::SwitchSession,
            context_agent_handle: None,
        });
        cur_x = cur_x.saturating_add(session_w as u16);

        if (cur_x.saturating_sub(area.x) as usize) + new_sess_w <= avail_w {
            let plus_style = if new_sess_hover {
                Style::default()
                    .fg(Color::Black)
                    .bg(crate::terminal_theme::ACCENT)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
                    .fg(crate::terminal_theme::ACCENT)
                    .add_modifier(Modifier::BOLD)
            };
            row0_spans.push(Span::styled(new_sess_pill, plus_style));
            targets.push(CoopClickTarget {
                area: Rect::new(cur_x, area.y, new_sess_w as u16, 1),
                action: CoopUiAction::NewSession,
                context_agent_handle: None,
            });
            cur_x = cur_x.saturating_add(new_sess_w as u16);
        }
    }

    let used_before_mode = cur_x.saturating_sub(area.x) as usize;
    if !mode_pill.is_empty() && used_before_mode + mode_w + 1 <= avail_w {
        row0_spans.push(Span::styled(
            "·",
            Style::default().fg(crate::terminal_theme::MUTED),
        ));
        cur_x = cur_x.saturating_add(1);
        let mode_style = if mode_hover {
            Style::default()
                .fg(Color::Black)
                .bg(crate::terminal_theme::ACCENT)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
                .fg(crate::terminal_theme::BLUE)
                .add_modifier(Modifier::BOLD)
        };
        row0_spans.push(Span::styled(mode_pill, mode_style));
        targets.push(CoopClickTarget {
            area: Rect::new(cur_x, area.y, mode_w as u16, 1),
            action: CoopUiAction::ToggleMode,
            context_agent_handle: None,
        });
        cur_x = cur_x.saturating_add(mode_w as u16);
    }

    if !count_suffix.is_empty() && (cur_x.saturating_sub(area.x) as usize) + count_w <= avail_w {
        row0_spans.push(Span::styled(
            count_suffix,
            Style::default().fg(crate::terminal_theme::MUTED),
        ));
    }

    let mut header_lines = vec![Line::from(row0_spans)];

    if area.height >= 2 {
        // Compact inline agent + model strip when the right-side card is hidden or terminal is narrow.
        let mut roster_spans: Vec<Span<'static>> = vec![Span::raw(" ")];
        let mut used = 1usize;
        for (idx, m) in ctx.members.iter().enumerate() {
            let glyph = coop_provider_glyph(&m.provider);
            let sep = if idx == 0 { "" } else { "  " };
            let model_short = clip_text(&m.model, 18);
            let piece = format!("{sep}{glyph} @{} ({})", m.handle, model_short);
            let pw = UnicodeWidthStr::width(piece.as_str());
            if used + pw + 3 > avail_w {
                let remaining = ctx.members.len() - idx;
                roster_spans.push(Span::styled(
                    format!(" +{remaining}"),
                    Style::default().fg(crate::terminal_theme::MUTED),
                ));
                break;
            }
            if !sep.is_empty() {
                roster_spans.push(Span::raw(sep));
                used += UnicodeWidthStr::width(sep);
            }
            let color = parse_hex_color(&m.color_hex);
            let mention_text = format!("{glyph} @{}", m.handle);
            let mw = UnicodeWidthStr::width(mention_text.as_str()) as u16;
            let is_hovered = hover == Some(&CoopUiAction::Mention(m.handle.clone()));
            roster_spans.push(Span::styled(
                mention_text,
                Style::default()
                    .fg(color)
                    .bg(if is_hovered {
                        crate::terminal_theme::SELECTION_BACKGROUND
                    } else {
                        hover_bg()
                    })
                    .add_modifier(Modifier::BOLD),
            ));
            targets.push(CoopClickTarget {
                area: Rect::new(area.x + used as u16, area.y + 1, mw, 1),
                action: CoopUiAction::Mention(m.handle.clone()),
                context_agent_handle: Some(m.handle.clone()),
            });
            used += mw as usize;

            let model_text = format!(" ({model_short})");
            let mod_w = UnicodeWidthStr::width(model_text.as_str()) as u16;
            let model_hovered = hover == Some(&CoopUiAction::ChangeModel(m.handle.clone()));
            roster_spans.push(Span::styled(
                model_text,
                Style::default()
                    .fg(if model_hovered {
                        crate::terminal_theme::ACCENT
                    } else {
                        crate::terminal_theme::MUTED
                    })
                    .bg(if model_hovered {
                        crate::terminal_theme::SELECTION_BACKGROUND
                    } else {
                        hover_bg()
                    }),
            ));
            targets.push(CoopClickTarget {
                area: Rect::new(area.x + used as u16, area.y + 1, mod_w, 1),
                action: CoopUiAction::ChangeModel(m.handle.clone()),
                context_agent_handle: Some(m.handle.clone()),
            });
            used += mod_w as usize;
        }
        header_lines.push(Line::from(roster_spans));
    }

    frame.render_widget(
        Paragraph::new(header_lines).style(Style::default().bg(hover_bg())),
        area,
    );
}

/// Renders the right-hand `Co-op Team` card with OpenCode-style hover highlights
/// and clickable controls (agent name → `@mention`, model row → 1-click model
/// picker, `[⋯]` / right-click → agent menu, bottom `[Switch]` / `[+ New]` / `[Leave]`).
pub(crate) fn render_coop_team_panel(
    frame: &mut ratatui::Frame<'_>,
    panel_area: Rect,
    state: &ChatViewState,
    ctx: &CoopViewContext,
    tick: usize,
    targets: &mut Vec<CoopClickTarget>,
) {
    if panel_area.width < 20 || panel_area.height < 6 {
        return;
    }

    let hover = state.coop_hover_action.as_ref();
    frame.render_widget(Clear, panel_area);
    let panel_title = if ctx.is_dm {
        " Co-op DM ".to_string()
    } else {
        format!(" Co-op Team ({}) ", ctx.members.len())
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(crate::terminal_theme::MUTED))
        .title(Span::styled(
            panel_title,
            Style::default()
                .fg(crate::terminal_theme::ACCENT)
                .add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(panel_area);
    frame.render_widget(block, panel_area);

    let inner_w = inner.width as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();

    // Header row inside card: room name + mode
    let room_line = if ctx.is_dm {
        ctx.room_name.clone()
    } else {
        format!("#{} · {}", ctx.room_name, ctx.routing_mode)
    };
    let room_hovered = hover == Some(&CoopUiAction::SwitchRoom);
    lines.push(Line::from(vec![
        Span::raw(" "),
        Span::styled(
            clip_text(&room_line, inner_w.saturating_sub(2)),
            Style::default()
                .fg(if room_hovered {
                    crate::terminal_theme::ACCENT
                } else {
                    crate::terminal_theme::TEXT
                })
                .bg(if room_hovered {
                    hover_bg()
                } else {
                    Color::Reset
                })
                .add_modifier(Modifier::BOLD),
        ),
    ]));
    targets.push(CoopClickTarget {
        area: Rect::new(inner.x, inner.y, inner.width, 1),
        action: CoopUiAction::SwitchRoom,
        context_agent_handle: None,
    });

    // Session row inside card: ` ▸ <session_title>  [+]`
    let sess_y = inner.y + lines.len() as u16;
    let sess_hovered = hover == Some(&CoopUiAction::SwitchSession);
    let new_sess_hovered = hover == Some(&CoopUiAction::NewSession);
    let plus_label = " + ";
    let plus_w = UnicodeWidthStr::width(plus_label);
    let raw_sess = if ctx.session_title.trim().is_empty() {
        "New session"
    } else {
        ctx.session_title.trim()
    };
    let sess_prefix = " ▸ ";
    let sess_prefix_w = UnicodeWidthStr::width(sess_prefix);
    let max_sess_w = inner_w.saturating_sub(sess_prefix_w + plus_w + 1);
    let clipped_sess = clip_text(raw_sess, max_sess_w);
    let clipped_sess_w = UnicodeWidthStr::width(clipped_sess.as_str());
    let sess_pad = inner_w.saturating_sub(sess_prefix_w + clipped_sess_w + plus_w);
    let sess_bg = if sess_hovered {
        hover_bg()
    } else {
        Color::Reset
    };
    lines.push(Line::from(vec![
        Span::styled(
            sess_prefix,
            Style::default()
                .fg(crate::terminal_theme::ACCENT)
                .bg(sess_bg),
        ),
        Span::styled(
            clipped_sess,
            Style::default()
                .fg(if sess_hovered {
                    crate::terminal_theme::ACCENT
                } else {
                    crate::terminal_theme::MUTED
                })
                .bg(sess_bg),
        ),
        Span::styled(" ".repeat(sess_pad), Style::default().bg(sess_bg)),
        Span::styled(
            plus_label,
            Style::default()
                .fg(if new_sess_hovered {
                    Color::Black
                } else {
                    crate::terminal_theme::ACCENT
                })
                .bg(if new_sess_hovered {
                    crate::terminal_theme::ACCENT
                } else {
                    Color::Reset
                })
                .add_modifier(Modifier::BOLD),
        ),
    ]));
    let sess_hit_w = inner.width.saturating_sub(plus_w as u16);
    if sess_hit_w > 0 {
        targets.push(CoopClickTarget {
            area: Rect::new(inner.x, sess_y, sess_hit_w, 1),
            action: CoopUiAction::SwitchSession,
            context_agent_handle: None,
        });
    }
    if inner.width >= plus_w as u16 {
        targets.push(CoopClickTarget {
            area: Rect::new(inner.x + sess_hit_w, sess_y, plus_w as u16, 1),
            action: CoopUiAction::NewSession,
            context_agent_handle: None,
        });
    }

    lines.push(Line::styled(
        format!(" {}", "─".repeat(inner_w.saturating_sub(2).max(1))),
        Style::default().fg(crate::terminal_theme::MUTED),
    ));

    const SPINNER_CHARS: &[char] = &['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
    let spinner = SPINNER_CHARS[tick % SPINNER_CHARS.len()];
    let footer_reserve: usize = if inner.height >= 12 { 3 } else { 0 };
    let max_member_lines = (inner.height as usize).saturating_sub(footer_reserve);

    for m in &ctx.members {
        if lines.len() + 2 > max_member_lines {
            break;
        }
        let is_running = state.swarm_agents.iter().any(|s| {
            s.status == SwarmUiStatus::Running
                && (s.label.eq_ignore_ascii_case(&m.name)
                    || s.label.eq_ignore_ascii_case(&m.handle))
        });
        let brand_color = parse_hex_color(&m.color_hex);

        let mention_action = CoopUiAction::Mention(m.handle.clone());
        let model_action = CoopUiAction::ChangeModel(m.handle.clone());
        let menu_action = CoopUiAction::AgentMenu(m.handle.clone());

        let mention_hovered = hover == Some(&mention_action);
        let model_hovered = hover == Some(&model_action);
        let menu_hovered = hover == Some(&menu_action);

        // Row 1: `<icon> @handle [★Lead] ... [⋯]`
        let name_row_y = inner.y + lines.len() as u16;
        let dots_text = " ⋯ ";
        let dots_w = UnicodeWidthStr::width(dots_text);
        let lead_text = if m.is_lead { " ★Lead" } else { "" };
        let lead_w = UnicodeWidthStr::width(lead_text);
        let max_handle = inner_w.saturating_sub(4 + lead_w + dots_w + 1);
        let handle_str = clip_text(&format!("@{}", m.handle), max_handle);
        let handle_w = UnicodeWidthStr::width(handle_str.as_str());

        let name_bg = if mention_hovered {
            hover_bg()
        } else {
            Color::Reset
        };
        let icon_span = if is_running {
            Span::styled(
                format!(" {spinner} "),
                Style::default()
                    .fg(crate::terminal_theme::BLUE)
                    .bg(name_bg)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(
                format!(" {} ", coop_provider_glyph(&m.provider)),
                Style::default()
                    .fg(brand_color)
                    .bg(name_bg)
                    .add_modifier(Modifier::BOLD),
            )
        };
        let mut name_spans = vec![
            icon_span,
            Span::styled(
                handle_str,
                Style::default()
                    .fg(brand_color)
                    .bg(name_bg)
                    .add_modifier(Modifier::BOLD),
            ),
        ];
        if m.is_lead {
            name_spans.push(Span::styled(
                " ★Lead",
                Style::default()
                    .fg(crate::terminal_theme::WARNING)
                    .bg(name_bg)
                    .add_modifier(Modifier::BOLD),
            ));
        }
        let left_used = 3 + handle_w + lead_w;
        let pad_gap = inner_w.saturating_sub(left_used + dots_w);
        if pad_gap > 0 {
            name_spans.push(Span::styled(
                " ".repeat(pad_gap),
                Style::default().bg(name_bg),
            ));
        }
        let dots_style = if menu_hovered {
            Style::default()
                .fg(Color::Black)
                .bg(crate::terminal_theme::ACCENT)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(crate::terminal_theme::MUTED)
        };
        name_spans.push(Span::styled(dots_text, dots_style));
        lines.push(Line::from(name_spans));

        if name_row_y < inner.bottom() {
            let dots_x = inner.right().saturating_sub(dots_w as u16);
            let name_w = dots_x.saturating_sub(inner.x);
            if name_w > 0 {
                targets.push(CoopClickTarget {
                    area: Rect::new(inner.x, name_row_y, name_w, 1),
                    action: mention_action,
                    context_agent_handle: Some(m.handle.clone()),
                });
            }
            targets.push(CoopClickTarget {
                area: Rect::new(dots_x, name_row_y, dots_w as u16, 1),
                action: menu_action.clone(),
                context_agent_handle: Some(m.handle.clone()),
            });
        }

        // Row 2: Role (passive left-click mentions too, right-click opens agent menu)
        if lines.len() < max_member_lines {
            let role_row_y = inner.y + lines.len() as u16;
            let role_str = clip_text(&m.role, inner_w.saturating_sub(4));
            lines.push(Line::from(vec![
                Span::raw("   "),
                Span::styled(role_str, Style::default().fg(crate::terminal_theme::MUTED)),
            ]));
            if role_row_y < inner.bottom() {
                targets.push(CoopClickTarget {
                    area: Rect::new(inner.x, role_row_y, inner.width, 1),
                    action: CoopUiAction::Mention(m.handle.clone()),
                    context_agent_handle: Some(m.handle.clone()),
                });
            }
        }

        // Row 3: Model + Effort (1-click Change Model!)
        if lines.len() < max_member_lines {
            let model_row_y = inner.y + lines.len() as u16;
            let effort_suffix = m
                .effort
                .as_deref()
                .map(|e| format!(" · {e}"))
                .unwrap_or_default();
            let max_model =
                inner_w.saturating_sub(4 + UnicodeWidthStr::width(effort_suffix.as_str()));
            let model_str = clip_text(&m.model, max_model.max(6));
            let row_bg = if model_hovered {
                hover_bg()
            } else {
                Color::Reset
            };
            let used_w = 3
                + UnicodeWidthStr::width(model_str.as_str())
                + UnicodeWidthStr::width(effort_suffix.as_str());
            let fill_w = inner_w.saturating_sub(used_w);
            let mut model_spans = vec![
                Span::styled("   ", Style::default().bg(row_bg)),
                Span::styled(
                    model_str,
                    Style::default()
                        .fg(if model_hovered {
                            crate::terminal_theme::ACCENT
                        } else {
                            crate::terminal_theme::TEXT
                        })
                        .bg(row_bg)
                        .add_modifier(if model_hovered {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
            ];
            if !effort_suffix.is_empty() {
                model_spans.push(Span::styled(
                    effort_suffix,
                    Style::default()
                        .fg(if model_hovered {
                            crate::terminal_theme::TEXT
                        } else {
                            crate::terminal_theme::MUTED
                        })
                        .bg(row_bg),
                ));
            }
            if fill_w > 0 && model_hovered {
                model_spans.push(Span::styled(
                    " ".repeat(fill_w),
                    Style::default().bg(row_bg),
                ));
            }
            lines.push(Line::from(model_spans));

            if model_row_y < inner.bottom() {
                targets.push(CoopClickTarget {
                    area: Rect::new(inner.x, model_row_y, inner.width, 1),
                    action: model_action,
                    context_agent_handle: Some(m.handle.clone()),
                });
            }
        }

        if lines.len() < max_member_lines {
            lines.push(Line::raw(""));
        }
    }

    // Clickable action buttons pinned to the bottom of the right-hand card.
    if footer_reserve > 0 {
        let target_footer_y = (inner.height as usize).saturating_sub(footer_reserve);
        while lines.len() < target_footer_y {
            lines.push(Line::raw(""));
        }
        lines.truncate(target_footer_y);
        lines.push(Line::styled(
            format!(" {}", "─".repeat(inner_w.saturating_sub(2).max(1))),
            Style::default().fg(crate::terminal_theme::MUTED),
        ));

        let btn_row1_y = inner.y + lines.len() as u16;
        let btn_style = |action: &CoopUiAction, danger: bool| {
            let hovered = hover == Some(action);
            if hovered {
                Style::default()
                    .fg(if danger { Color::White } else { Color::Black })
                    .bg(if danger {
                        Color::Red
                    } else {
                        crate::terminal_theme::ACCENT
                    })
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
                    .fg(if danger {
                        Color::Red
                    } else {
                        crate::terminal_theme::ACCENT
                    })
                    .bg(hover_bg())
                    .add_modifier(Modifier::BOLD)
            }
        };

        let switch_lbl = " Switch ";
        let new_lbl = " + New ";
        let leave_lbl = " Leave ";
        let sw_w = UnicodeWidthStr::width(switch_lbl) as u16;
        let nw_w = UnicodeWidthStr::width(new_lbl) as u16;
        let lv_w = UnicodeWidthStr::width(leave_lbl) as u16;

        let mut row1_spans = vec![Span::raw(" ")];
        let mut x = inner.x + 1;
        row1_spans.push(Span::styled(
            switch_lbl,
            btn_style(&CoopUiAction::SwitchRoom, false),
        ));
        if btn_row1_y < inner.bottom() {
            targets.push(CoopClickTarget {
                area: Rect::new(x, btn_row1_y, sw_w, 1),
                action: CoopUiAction::SwitchRoom,
                context_agent_handle: None,
            });
        }
        x += sw_w;

        row1_spans.push(Span::raw(" "));
        x += 1;
        row1_spans.push(Span::styled(
            new_lbl,
            btn_style(&CoopUiAction::NewMenu, false),
        ));
        if btn_row1_y < inner.bottom() {
            targets.push(CoopClickTarget {
                area: Rect::new(x, btn_row1_y, nw_w, 1),
                action: CoopUiAction::NewMenu,
                context_agent_handle: None,
            });
        }
        x += nw_w;

        let fits_leave_inline = (x.saturating_sub(inner.x) + 1 + lv_w) <= inner.width;
        if fits_leave_inline {
            row1_spans.push(Span::raw(" "));
            x += 1;
            row1_spans.push(Span::styled(
                leave_lbl,
                btn_style(&CoopUiAction::LeaveCoop, true),
            ));
            if btn_row1_y < inner.bottom() {
                targets.push(CoopClickTarget {
                    area: Rect::new(x, btn_row1_y, lv_w, 1),
                    action: CoopUiAction::LeaveCoop,
                    context_agent_handle: None,
                });
            }
            lines.push(Line::from(row1_spans));
            lines.push(Line::styled(
                clip_text(" Click @name · model · ⋯", inner_w),
                Style::default().fg(crate::terminal_theme::MUTED),
            ));
        } else {
            lines.push(Line::from(row1_spans));
            let btn_row2_y = inner.y + lines.len() as u16;
            lines.push(Line::from(vec![
                Span::raw(" "),
                Span::styled(leave_lbl, btn_style(&CoopUiAction::LeaveCoop, true)),
                Span::styled(
                    clip_text("  F4 hide", inner_w.saturating_sub(lv_w as usize + 2)),
                    Style::default().fg(crate::terminal_theme::MUTED),
                ),
            ]));
            if btn_row2_y < inner.bottom() {
                targets.push(CoopClickTarget {
                    area: Rect::new(inner.x + 1, btn_row2_y, lv_w, 1),
                    action: CoopUiAction::LeaveCoop,
                    context_agent_handle: None,
                });
            }
        }
    }

    frame.render_widget(Paragraph::new(lines), inner);
}

/// Builds the Co-op footer lines (`[Co-op]` mode + normal Mint TUI `path: ... • branch: ...`
/// on row 0, plus concise clickable hint row on row 1) and registers the `F4 team` hitbox.
pub(crate) fn render_coop_footer(
    area: Rect,
    state: &ChatViewState,
    ctx: &CoopViewContext,
    targets: &mut Vec<CoopClickTarget>,
) -> Vec<Line<'static>> {
    let available = area.width as usize;
    let path_text = format!("path: {}", ctx.workspace_label);
    let right_len = UnicodeWidthStr::width(path_text.as_str());

    let row0 = if let Some(notice) = state.active_notice() {
        Line::styled(
            format!(" {notice}"),
            Style::default()
                .fg(crate::terminal_theme::WARNING)
                .add_modifier(Modifier::BOLD),
        )
    } else if state.selection_mode {
        Line::styled(
            " Selection mode · ↑/↓ scroll · Enter/y copy · Esc cancel",
            Style::default().fg(crate::terminal_theme::WARNING),
        )
    } else {
        let (coop_tag, coop_summary) = if ctx.is_dm {
            let dm_info = ctx
                .members
                .first()
                .map(|m| {
                    let eff = m
                        .effort
                        .as_deref()
                        .map(|e| format!(" · {e}"))
                        .unwrap_or_default();
                    format!("@{} · {}{eff}", m.handle, m.model)
                })
                .unwrap_or_else(|| ctx.room_name.clone());
            (" [Co-op DM] ", dm_info)
        } else {
            (
                " [Co-op] ",
                format!(
                    "#{} · {} · {} agents",
                    ctx.room_name,
                    ctx.routing_mode,
                    ctx.members.len()
                ),
            )
        };
        let tag_len = UnicodeWidthStr::width(coop_tag);
        // Keep path readable; clip summary first, then path if terminal is super narrow.
        let path_budget = available.saturating_sub(tag_len + 12);
        let clipped_path = if right_len > path_budget {
            clip_text(&path_text, path_budget)
        } else {
            path_text
        };
        let eff_right_len = UnicodeWidthStr::width(clipped_path.as_str());
        let max_summary = available.saturating_sub(tag_len + eff_right_len + 2);
        let clipped_summary = clip_text(&coop_summary, max_summary);
        let used = tag_len + UnicodeWidthStr::width(clipped_summary.as_str());
        let gap = available.saturating_sub(used + eff_right_len);
        Line::from(vec![
            Span::styled(
                coop_tag,
                Style::default()
                    .fg(crate::terminal_theme::ACCENT)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                clipped_summary,
                Style::default().fg(crate::terminal_theme::TEXT),
            ),
            Span::raw(" ".repeat(gap)),
            Span::styled(
                clipped_path,
                Style::default().fg(crate::terminal_theme::MUTED),
            ),
        ])
    };

    if area.height < 2 {
        return vec![row0];
    }

    let hover = state.coop_hover_action.as_ref();
    let f4_hovered = hover == Some(&CoopUiAction::ToggleTeamPanel);
    let prefix = " ? /help · /co-op · ";
    let f4_label = "F4 team";
    let suffix = " · Ctrl+T thought · Ctrl+D exit";

    let prefix_w = UnicodeWidthStr::width(prefix) as u16;
    let f4_w = UnicodeWidthStr::width(f4_label) as u16;
    if (prefix_w + f4_w) <= area.width {
        targets.push(CoopClickTarget {
            area: Rect::new(area.x + prefix_w, area.y + 1, f4_w, 1),
            action: CoopUiAction::ToggleTeamPanel,
            context_agent_handle: None,
        });
    }

    let f4_style = if f4_hovered {
        Style::default()
            .fg(Color::Black)
            .bg(crate::terminal_theme::ACCENT)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(crate::terminal_theme::MUTED)
    };
    let rem_suffix = clip_text(suffix, available.saturating_sub((prefix_w + f4_w) as usize));
    let row1 = Line::from(vec![
        Span::styled(prefix, Style::default().fg(crate::terminal_theme::MUTED)),
        Span::styled(f4_label, f4_style),
        Span::styled(
            rem_suffix,
            Style::default().fg(crate::terminal_theme::MUTED),
        ),
    ]);

    vec![row0, row1]
}
