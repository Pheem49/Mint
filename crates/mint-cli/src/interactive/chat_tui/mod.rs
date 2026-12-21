//! Full-screen adapter for interactive chat.
use super::{
    InteractiveInput, InteractiveSession, active_model, format, format_provider_display_name,
    format_thought_elapsed, format_workspace_with_branch, tool_activity,
};
use anyhow::{Result, bail};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use crossterm::{ExecutableCommand, event, terminal};
use ratatui::{
    Terminal,
    backend::CrosstermBackend,
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Position, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::{
        Block, Borders, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState,
        Wrap,
    },
};
use std::io::{self, Write};
use std::path::Path;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use unicode_width::UnicodeWidthStr;

use super::composer::normalize_prompt_newlines;

mod ask_user_popup;
mod auth_popup;
mod coop;
mod dialog;
mod memory_popup;
mod models_popup;
mod plan_popup;
mod render;
mod selection;
mod skill_popup;
mod state;
mod thought;
mod transcript;
mod usage_popup;
mod watermark;

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use self::state::SwarmAgentUiState;
pub(crate) use self::{
    ask_user_popup::{AskUserClickTarget, AskUserPopupState},
    auth_popup::AuthPopupState,
    coop::{CoopMemberBadge, CoopViewContext},
    dialog::{DialogAnswer, DialogState},
    memory_popup::{MemoryPopupState, MemoryPopupTab},
    models_popup::{ModelsPopupSelection, ModelsPopupState},
    plan_popup::{PlanPopupState, extract_plan_title_and_summary},
    skill_popup::{SkillPopupState, format_skill_display_path, resolve_skill_summary},
    state::{ChatViewState, SwarmUiStatus, TuiHandle, format_coop_speaker_header},
    thought::ThoughtModalState,
    transcript::{TranscriptEntry, TranscriptRole},
    usage_popup::{UsagePopupState, UsagePopupTab},
};
use self::{
    coop::{
        CoopClickTarget, CoopUiAction, action_to_slash_command, coop_panel_layout,
        resolve_coop_hover, resolve_coop_left_click, resolve_coop_right_click,
    },
    dialog::{resume_picker_lines, theme_picker_lines},
    models_popup::{ModelsPopupClickTarget, ModelsPopupMouseAction},
    render::{ActivityToggleTarget, PromptJumpTarget, RenderAreas, mod_layout},
    state::QueueTrayAction,
    selection::{
        CopyMethod, MouseSelection, ScreenPoint, TextClipboard, TranscriptSelection,
        apply_mouse_selection, input_index_at, selected_cells_match, selected_screen_text,
    },
    state::clip_text,
    thought::{ThinkingSegment, shimmer_thinking_line, thought_tail},
    transcript::{TranscriptLayout, highlighted_user_content},
    watermark::{WATERMARK_HEIGHT, WATERMARK_WIDTH, mint_m_watermark, watermark_animation_at},
};
#[cfg(test)]
use self::{selection::NativeClipboard, watermark::WATERMARK_FRAME_COUNT};
use super::composer::{
    CollapsedPaste, input_row_start, match_composer_suggestions, wrap_input_visual_into_rows,
};
use super::resume_picker::ResumePickerCore;

fn format_thinking_status(config: &mint_core::MintConfig) -> String {
    let model = active_model(&config.ai_provider, config);
    if !config.resolved_thinking_enabled_for_model(&config.ai_provider, model) {
        return "off".to_string();
    }
    match config.resolved_thinking_effort_for_model(model) {
        "extra_high" => "extra high".to_string(),
        effort => effort.to_string(),
    }
}

const MIN_WIDTH: u16 = 60;
const MIN_HEIGHT: u16 = 12;
const COPY_LIMIT: usize = 100 * 1024;
const BACK_TO_BOTTOM_LABEL: &str = " ↓ Back to bottom · End ";

pub(crate) struct ChatTui {
    terminal: Terminal<CrosstermBackend<io::Stdout>>,
    active: bool,
    stderr_guard: Option<mint_core::StderrDiagnosticsGuard>,
    mouse_selection: MouseSelection,
    transcript_selection: Option<TranscriptSelection>,
    transcript_area: Option<Rect>,
    selection_scroll_at: std::time::Instant,
    last_frame: Option<Buffer>,
    back_to_bottom_area: Option<Rect>,
    sticky_prompt_jump: Option<PromptJumpTarget>,
    visible_prompt_jumps: Vec<PromptJumpTarget>,
    visible_activity_toggles: Vec<ActivityToggleTarget>,
    visible_coop_targets: Vec<CoopClickTarget>,
    dialog_area: Option<Rect>,
    dialog_option_targets: Vec<(Rect, usize)>,
    models_popup_targets: Vec<ModelsPopupClickTarget>,
    ask_user_popup_targets: Vec<AskUserClickTarget>,
    queue_tray_targets: Vec<(Rect, QueueTrayAction)>,
    pending_mouse_prompt: Option<String>,
    suppress_next_mouse_up: bool,
    composer_area: Option<Rect>,
    watermark_area: Option<Rect>,
    clipboard: TextClipboard,
}

fn route_mouse_wheel(
    state: &mut ChatViewState,
    kind: event::MouseEventKind,
    point: Option<Position>,
    transcript_area: Option<Rect>,
) {
    let in_transcript = match (point, transcript_area) {
        (Some(pt), Some(area)) => area.contains(pt),
        _ => false,
    };

    if !in_transcript {
        if let Some(dialog) = state.dialog.as_mut() {
            if let Some(skill) = dialog.skill_popup.as_mut() {
                let delta = match kind {
                    event::MouseEventKind::ScrollUp => -3,
                    event::MouseEventKind::ScrollDown => 3,
                    _ => 0,
                };
                if delta != 0 && skill.handle_scroll(delta) {
                    return;
                }
            }
            if let Some(plan) = dialog.plan_popup.as_mut() {
                let delta = match kind {
                    event::MouseEventKind::ScrollUp => -3,
                    event::MouseEventKind::ScrollDown => 3,
                    _ => 0,
                };
                if delta != 0 && plan.scroll_by(delta) {
                    return;
                }
            }
            if dialog.body_max_scroll.get() > 0 {
                match kind {
                    event::MouseEventKind::ScrollUp => {
                        dialog.body_scroll = dialog
                            .body_scroll
                            .min(dialog.body_max_scroll.get())
                            .saturating_sub(3);
                    }
                    event::MouseEventKind::ScrollDown => {
                        dialog.body_scroll = dialog
                            .body_scroll
                            .saturating_add(3)
                            .min(dialog.body_max_scroll.get());
                    }
                    _ => {}
                }
                return;
            }
        }
    }
    match kind {
        event::MouseEventKind::ScrollUp => {
            if let Some(modal) = state.thought_modal.as_mut() {
                modal.scroll = modal.scroll.saturating_sub(3);
            } else {
                state.scroll_from_bottom = state.scroll_from_bottom.saturating_add(3);
            }
        }
        event::MouseEventKind::ScrollDown => {
            if let Some(modal) = state.thought_modal.as_mut() {
                modal.scroll = modal.scroll.saturating_add(3);
            } else {
                state.scroll_from_bottom = state.scroll_from_bottom.saturating_sub(3);
            }
        }
        _ => {}
    }
}

fn activate_back_to_bottom(
    state: &mut ChatViewState,
    area: Option<Rect>,
    kind: event::MouseEventKind,
    point: ScreenPoint,
) -> bool {
    if kind == event::MouseEventKind::Down(event::MouseButton::Left)
        && area.is_some_and(|area| area.contains(Position::new(point.column, point.row)))
    {
        state.scroll_from_bottom = 0;
        true
    } else {
        false
    }
}

fn activate_prompt_jump(
    state: &mut ChatViewState,
    target: Option<PromptJumpTarget>,
    kind: event::MouseEventKind,
    point: ScreenPoint,
) -> bool {
    if kind == event::MouseEventKind::Down(event::MouseButton::Left)
        && let Some(target) = target
        && target.area.contains(Position::new(point.column, point.row))
    {
        state.scroll_from_bottom = target.max_scroll.saturating_sub(target.target_scroll);
        true
    } else {
        false
    }
}

fn activate_visible_prompt_jump(
    state: &mut ChatViewState,
    targets: &[PromptJumpTarget],
    point: ScreenPoint,
) -> bool {
    if let Some(target) = targets
        .iter()
        .copied()
        .find(|t| t.area.contains(Position::new(point.column, point.row)))
    {
        state.scroll_from_bottom = target.max_scroll.saturating_sub(target.target_scroll);
        true
    } else {
        false
    }
}

fn activate_activity_toggle(
    state: &mut ChatViewState,
    targets: &[ActivityToggleTarget],
    point: ScreenPoint,
) -> bool {
    if let Some(target) = targets
        .iter()
        .copied()
        .find(|t| t.area.contains(Position::new(point.column, point.row)))
    {
        state.toggle_activity_group(target.group_key);
        true
    } else {
        false
    }
}

fn setup_terminal_output<W: Write>(stdout: &mut W) -> io::Result<()> {
    crossterm::execute!(
        stdout,
        terminal::EnterAlternateScreen,
        // Mouse capture lets Mint distinguish wheel scrolling from physical
        // Up/Down keys and powers Mint's own drag-to-copy selection layer.
        event::EnableMouseCapture,
        event::EnableBracketedPaste
    )
}

pub(crate) fn restore_terminal() {
    let mut stdout = io::stdout();
    let _ = stdout.execute(event::DisableBracketedPaste);
    let _ = stdout.execute(event::DisableMouseCapture);
    let _ = stdout.execute(terminal::LeaveAlternateScreen);
    let _ = terminal::disable_raw_mode();
}
impl ChatTui {
    pub fn enter(workspace: &Path) -> Result<Self> {
        use crossterm::tty::IsTty;
        if !io::stdin().is_tty() || !io::stdout().is_tty() {
            bail!("stdin/stdout is not a TTY");
        }
        let (w, h) = terminal::size()?;
        if w < MIN_WIDTH || h < MIN_HEIGHT {
            bail!("terminal is too small ({w}x{h}; need {MIN_WIDTH}x{MIN_HEIGHT})");
        }
        terminal::enable_raw_mode()?;
        let mut stdout = io::stdout();
        let workspace_name = workspace
            .file_name()
            .unwrap_or_else(|| workspace.as_os_str())
            .to_string_lossy();
        let workspace_name: String = workspace_name
            .chars()
            .map(|character| {
                if character.is_control() {
                    ' '
                } else {
                    character
                }
            })
            .collect();
        let title = if workspace_name.trim().is_empty() {
            "Mint Agent | workspace".to_owned()
        } else {
            format!("Mint Agent | {}", workspace_name.trim())
        };
        let setup = setup_terminal_output(&mut stdout);
        if let Err(error) = setup {
            restore_terminal();
            return Err(error.into());
        }
        match Terminal::new(CrosstermBackend::new(stdout)) {
            Ok(terminal) => {
                let _ = io::stdout().execute(terminal::SetTitle(title));
                Ok(Self {
                    terminal,
                    active: true,
                    stderr_guard: Some(mint_core::suppress_stderr_diagnostics()),
                    mouse_selection: MouseSelection::default(),
                    transcript_selection: None,
                    transcript_area: None,
                    selection_scroll_at: std::time::Instant::now(),
                    last_frame: None,
                    back_to_bottom_area: None,
                    sticky_prompt_jump: None,
                    visible_prompt_jumps: Vec::new(),
                    visible_activity_toggles: Vec::new(),
                    visible_coop_targets: Vec::new(),
                    dialog_area: None,
                    dialog_option_targets: Vec::new(),
                    models_popup_targets: Vec::new(),
                    ask_user_popup_targets: Vec::new(),
                    queue_tray_targets: Vec::new(),
                    pending_mouse_prompt: None,
                    suppress_next_mouse_up: false,
                    composer_area: None,
                    watermark_area: None,
                    clipboard: TextClipboard::default(),
                })
            }
            Err(error) => {
                restore_terminal();
                Err(error.into())
            }
        }
    }
    pub(super) fn draw_state(&mut self, state: &ChatViewState) -> Result<()> {
        let selection = self.mouse_selection;
        let previous = self.last_frame.as_ref();
        let mut transcript_selection = self.transcript_selection.as_mut();
        let mut invalidated = false;
        let mut areas = RenderAreas::default();
        let completed = self.terminal.draw(|frame| {
            areas = state.render(frame);
            if selection.range().is_some() && state.active_notice().is_none() {
                let area = frame.area();
                let hint_area = Rect::new(area.x, area.bottom().saturating_sub(1), area.width, 1);
                frame.render_widget(
                    Paragraph::new(Line::styled(
                        " Ctrl+C / right-click copy · Delete input · Esc clear",
                        Style::default().fg(crate::terminal_theme::MUTED),
                    )),
                    hint_area,
                );
            }
            invalidated = transcript_selection.is_none()
                && !selection.dragging
                && selection.range().is_some()
                && previous
                    .map(|buffer| !selected_cells_match(buffer, frame.buffer_mut(), selection))
                    .unwrap_or(false);
            if !invalidated {
                if let Some(selected) = transcript_selection.as_deref_mut() {
                    if let Some(area) = areas
                        .transcript
                        .filter(|area| area.width > 0 && area.height > 0)
                    {
                        selected.area = area;
                    }
                    selected.paint(frame.buffer_mut(), areas.back_to_bottom);
                } else {
                    apply_mouse_selection(frame.buffer_mut(), selection);
                }
            }
            crate::terminal_theme::apply_tui_theme(frame.buffer_mut(), state.theme);
        })?;
        self.last_frame = Some(completed.buffer.clone());
        self.transcript_area = areas.transcript;
        self.back_to_bottom_area = areas.back_to_bottom;
        self.sticky_prompt_jump = areas.sticky_prompt;
        self.visible_prompt_jumps = areas.visible_prompt_jumps;
        self.visible_activity_toggles = areas.visible_activity_toggles;
        self.visible_coop_targets = areas.visible_coop_targets;
        self.dialog_area = areas.dialog_area;
        self.dialog_option_targets = areas.dialog_option_targets;
        self.models_popup_targets = areas.models_popup_targets;
        self.ask_user_popup_targets = areas.ask_user_popup_targets;
        self.queue_tray_targets = areas.queue_tray_targets;
        self.composer_area = areas.composer;
        self.watermark_area = areas.watermark;
        if invalidated {
            self.clear_mouse_selection();
        }
        Ok(())
    }

    fn handle_selection_mouse(
        &mut self,
        mouse: event::MouseEvent,
        state: &mut ChatViewState,
        allow_coop_actions: bool,
    ) -> Result<bool> {
        use event::{MouseButton, MouseEventKind};

        let point = ScreenPoint::from_mouse(mouse);
        if activate_back_to_bottom(state, self.back_to_bottom_area, mouse.kind, point)
            || activate_prompt_jump(state, self.sticky_prompt_jump, mouse.kind, point)
        {
            self.clear_mouse_selection();
            return Ok(true);
        }
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.suppress_next_mouse_up = false;
                let inside_frame = self
                    .last_frame
                    .as_ref()
                    .map(|buffer| buffer.area.contains(Position::new(point.column, point.row)))
                    .unwrap_or(false);
                if inside_frame {
                    self.clear_mouse_selection();
                    self.mouse_selection.start(point);
                    if let Some(area) = self.transcript_area.filter(|area| {
                        area.width > 0
                            && area.height > 0
                            && area.contains(Position::new(point.column, point.row))
                    }) && state.dialog.is_none()
                        && state.thought_modal.is_none()
                        && !state.transcript.is_empty()
                    {
                        let text = state.render_transcript_text_with_anchors(area.width).0;
                        let layout = TranscriptLayout::new(text, area.width);
                        let max = layout.height.saturating_sub(area.height as usize);
                        let offset = max.saturating_sub(state.scroll_from_bottom.min(max));
                        self.transcript_selection = Some(TranscriptSelection::from_text(
                            layout.text,
                            area,
                            offset,
                            point,
                        ));
                    }
                    state.selection_mode = false;
                    state.clear_notice();
                } else {
                    self.clear_mouse_selection();
                }
                Ok(true)
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                self.mouse_selection.update(point);
                if let Some(selected) = self.transcript_selection.as_mut() {
                    selected.update(point);
                }
                Ok(self.mouse_selection.dragging)
            }
            MouseEventKind::Up(MouseButton::Left) => {
                if self.suppress_next_mouse_up {
                    self.suppress_next_mouse_up = false;
                    self.clear_mouse_selection();
                    return Ok(true);
                }
                if let Some(selected) = self.transcript_selection.as_mut() {
                    selected.update(point);
                    selected.dragging = false;
                }
                if !self.mouse_selection.finish(point) {
                    self.transcript_selection = None;
                    let pos = Position::new(point.column, point.row);
                    if allow_coop_actions
                        && let Some(action) = resolve_coop_left_click(&self.visible_coop_targets, pos)
                    {
                        match action {
                            CoopUiAction::Mention(handle) => state.insert_coop_mention(&handle),
                            CoopUiAction::ToggleTeamPanel => {
                                state.coop_panel_hidden = !state.coop_panel_hidden;
                            }
                            other => {
                                if let Some(cmd) = action_to_slash_command(&other) {
                                    self.pending_mouse_prompt = Some(cmd);
                                }
                            }
                        }
                        self.clear_mouse_selection();
                    } else if activate_activity_toggle(state, &self.visible_activity_toggles, point)
                        || activate_visible_prompt_jump(state, &self.visible_prompt_jumps, point)
                    {
                        self.clear_mouse_selection();
                    }
                    return Ok(true);
                }
                if self
                    .last_frame
                    .as_ref()
                    .map(|buffer| {
                        self.transcript_selection
                            .as_ref()
                            .map_or_else(
                                || selected_screen_text(buffer, self.mouse_selection),
                                TranscriptSelection::text,
                            )
                            .trim()
                            .is_empty()
                    })
                    .unwrap_or(true)
                {
                    self.clear_mouse_selection();
                }
                Ok(true)
            }
            MouseEventKind::Down(MouseButton::Right) => {
                let text = self
                    .last_frame
                    .as_ref()
                    .map(|buffer| {
                        self.transcript_selection.as_ref().map_or_else(
                            || selected_screen_text(buffer, self.mouse_selection),
                            TranscriptSelection::text,
                        )
                    })
                    .unwrap_or_default();
                if text.trim().is_empty() {
                    if allow_coop_actions {
                        let pos = Position::new(point.column, point.row);
                        if let Some(handle) =
                            resolve_coop_right_click(&self.visible_coop_targets, pos)
                        {
                            self.pending_mouse_prompt = Some(format!("/co-op agent @{handle}"));
                            self.clear_mouse_selection();
                            return Ok(true);
                        }
                    }
                    return Ok(false);
                }
                if text.len() > COPY_LIMIT {
                    state.set_notice("Selection exceeds the 100 KiB copy limit");
                    return Ok(true);
                }
                let character_count = text.chars().count();
                match self.clipboard.copy(&text, &mut io::stdout()) {
                    Ok(CopyMethod::Native) => state
                        .set_notice(format!("Copied {character_count} chars to host clipboard")),
                    Ok(CopyMethod::Osc52) => {
                        state.set_notice(format!("Copied {character_count} chars with OSC52"))
                    }
                    Err(error) => state.set_notice(format!("Could not copy selection: {error}")),
                }
                self.clear_mouse_selection();
                Ok(true)
            }
            MouseEventKind::Moved => {
                let pos = Position::new(point.column, point.row);
                let hovered = self
                    .visible_activity_toggles
                    .iter()
                    .find(|t| t.area.contains(pos))
                    .map(|t| t.group_key);
                let coop_hovered = resolve_coop_hover(&self.visible_coop_targets, pos);
                let mut changed = false;
                if state.hovered_activity_group != hovered {
                    state.hovered_activity_group = hovered;
                    changed = true;
                }
                if state.coop_hover_action != coop_hovered {
                    state.coop_hover_action = coop_hovered;
                    changed = true;
                }
                Ok(changed)
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                self.clear_mouse_selection();
                state.hovered_activity_group = None;
                state.coop_hover_action = None;
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    fn clear_mouse_selection(&mut self) {
        self.mouse_selection.clear();
        self.transcript_selection = None;
    }

    fn scroll_mouse_selection(&mut self, state: &mut ChatViewState) -> bool {
        if self.selection_scroll_at.elapsed() < std::time::Duration::from_millis(50) {
            return false;
        }
        self.selection_scroll_at = std::time::Instant::now();
        self.transcript_selection
            .as_mut()
            .is_some_and(|selection| selection.scroll(&mut state.scroll_from_bottom))
    }

    fn composer_selection_range(&self, state: &ChatViewState) -> Option<(usize, usize)> {
        if self.transcript_selection.is_some() {
            return None;
        }
        let area = self.composer_area?;
        let (anchor, head) = self.mouse_selection.endpoints()?;
        let (start, end) = if anchor <= head {
            (anchor, head)
        } else {
            (head, anchor)
        };
        let chars = &state.composer;
        let row_width = (area.width as usize).saturating_sub(4).max(1);
        let start = input_index_at(start, area, chars, row_width, state.cursor, false)?;
        let end = input_index_at(end, area, chars, row_width, state.cursor, true)?;
        (start < end).then_some((start.min(chars.len()), end.min(chars.len())))
    }

    fn copy_mouse_selection(&mut self, state: &mut ChatViewState) -> bool {
        if self.mouse_selection.range().is_none() {
            return false;
        }
        let text = if let Some((start, end)) = self.composer_selection_range(state) {
            state.composer[start..end].iter().collect::<String>()
        } else {
            self.last_frame
                .as_ref()
                .map(|buffer| {
                    self.transcript_selection.as_ref().map_or_else(
                        || selected_screen_text(buffer, self.mouse_selection),
                        TranscriptSelection::text,
                    )
                })
                .unwrap_or_default()
        };
        if text.trim().is_empty() {
            self.clear_mouse_selection();
            state.set_notice("Nothing to copy from this selection");
            return true;
        }
        if text.len() > COPY_LIMIT {
            state.set_notice("Selection exceeds the 100 KiB copy limit");
        } else {
            let character_count = text.chars().count();
            match self.clipboard.copy(&text, &mut io::stdout()) {
                Ok(CopyMethod::Native | CopyMethod::Osc52) => {
                    state.set_notice(format!("Copied {character_count} chars to clipboard"))
                }
                Err(error) => state.set_notice(format!("Could not copy selection: {error}")),
            }
        }
        true
    }

    fn handle_tool_viewer_key(&mut self, state: &mut ChatViewState, key: event::KeyEvent) -> bool {
        if key.code == event::KeyCode::Char('y')
            && key.modifiers.contains(event::KeyModifiers::CONTROL)
            && let Some(tool) = state.tool_viewer.and_then(|index| state.tools.get(index))
        {
            match self.clipboard.copy(&tool.details(), &mut io::stdout()) {
                Ok(_) => state.set_notice("Tool details copied to clipboard"),
                Err(error) => state.set_notice(format!("Could not copy tool details: {error}")),
            }
            return true;
        }
        if state.handle_tool_key(key) {
            return true;
        }
        if state.tool_viewer.is_some() {
            if let Some(dialog) = state.dialog.as_mut()
                && dialog.handle_key(key).is_some()
            {
                state.dialog = None;
                state.tool_viewer = None;
            }
            return true;
        }
        false
    }

    pub fn read_input(
        &mut self,
        shared_state: &Arc<Mutex<ChatViewState>>,
    ) -> Result<Option<InteractiveInput>> {
        let mut state = shared_state
            .lock()
            .map_err(|_| anyhow::anyhow!("TUI state lock poisoned"))?;
        let mut pasted_images = super::PastedImages::default();
        let mut last_ctrl_d: Option<std::time::Instant> = None;
        let mut last_sync = std::time::Instant::now();
        let mut last_key_at: Option<std::time::Instant> = None;
        let mut batched_events: usize = 0;
        state.mods = mint_core::mods::list(
            &state.current_dir,
            &mint_core::scoped_chat_id(&state.chat_id, Some(&state.current_dir.to_string_lossy())),
        )
        .unwrap_or_default();
        let mut previous_bg_count = mint_core::bg_shell::running_count_for(&state.current_dir);
        let mut previous_wt_count =
            mint_core::orchestration::worktree_tasks::active_count_for(&state.current_dir);
        state.worktree_tasks =
            mint_core::list_worktree_tasks(Some(&state.current_dir)).unwrap_or_default();
        let mut redraw = true;
        let mut painted_notice_visible = false;
        let mut reported_mod_viewport = None;
        let mut watermark_started: Option<std::time::Instant> = None;
        const DOUBLE_PRESS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

        loop {
            let size = self.terminal.size()?;
            let viewport = state.mod_viewport(Rect::new(0, 0, size.width, size.height));
            if reported_mod_viewport.as_ref() != Some(&viewport) {
                let chat = mint_core::scoped_chat_id(
                    &state.chat_id,
                    Some(&state.current_dir.to_string_lossy()),
                );
                let _ =
                    mint_core::mods::update_viewport(&state.current_dir, &chat, viewport.clone());
                state.mods = mint_core::mods::list(&state.current_dir, &chat).unwrap_or_default();
                reported_mod_viewport = Some(viewport);
                redraw = true;
            }
            let watermark_visible = state.transcript.is_empty()
                && state.dialog.is_none()
                && state.thought_modal.is_none();
            if state.watermark_animating && watermark_visible {
                let started = *watermark_started.get_or_insert_with(std::time::Instant::now);
                match watermark_animation_at(started.elapsed()).0 {
                    Some(frame) if frame != state.watermark_frame => {
                        state.watermark_frame = frame;
                        redraw = true;
                    }
                    None => {
                        state.watermark_frame = 0;
                        state.watermark_animating = false;
                        watermark_started = None;
                        redraw = true;
                    }
                    _ => {}
                }
            } else {
                watermark_started = None;
            }

            if let Some(time) = last_ctrl_d {
                if time.elapsed() >= DOUBLE_PRESS_TIMEOUT {
                    last_ctrl_d = None;
                    if state.active_notice() == Some("Press Ctrl+D again to exit") {
                        state.clear_notice();
                    }
                }
            }

            let bg_count = mint_core::bg_shell::running_count_for(&state.current_dir);
            if bg_count != previous_bg_count {
                previous_bg_count = bg_count;
                redraw = true;
            }
            for notice in mint_core::bg_shell::take_finished_notices() {
                state.push_notice(notice);
                redraw = true;
            }
            for notice in mint_core::take_linked_folder_notices() {
                state.push_notice(notice);
                redraw = true;
            }
            let wt_count =
                mint_core::orchestration::worktree_tasks::active_count_for(&state.current_dir);
            let mut wt_changed = false;
            if wt_count != previous_wt_count {
                previous_wt_count = wt_count;
                wt_changed = true;
                redraw = true;
            }
            for notice in mint_core::orchestration::worktree_tasks::take_finished_notices() {
                state.push_notice(notice);
                wt_changed = true;
                redraw = true;
            }
            if wt_changed {
                state.worktree_tasks =
                    mint_core::list_worktree_tasks(Some(&state.current_dir)).unwrap_or_default();
            }
            // Sync live background subagents into the TUI Swarm panel and auto-wake
            // the parent conversation when background subagents finish while idle.
            let live_subs = mint_core::swarm::SUBAGENT_MANAGER.list_for_chat(&state.chat_id);
            let active_bg: Vec<_> = live_subs
                .iter()
                .filter(|s| s.background && s.status == "running")
                .collect();
            if !active_bg.is_empty() {
                for s in &active_bg {
                    let secs = (s.elapsed_ms / 1000).max(1);
                    let action_text = if s.queued_count > 0 {
                        format!("background · {secs}s · {} queued", s.queued_count)
                    } else {
                        format!("background · {secs}s (/subagent live)")
                    };
                    if let Some(existing) =
                        state.swarm_agents.iter_mut().find(|a| a.label == s.label)
                    {
                        existing.status = SwarmUiStatus::Running;
                        existing.current_action = Some(action_text);
                    } else {
                        state.swarm_agents.push(state::SwarmAgentUiState {
                            label: s.label.clone(),
                            profile: s.profile.clone(),
                            task: s.task.clone(),
                            current_action: Some(action_text),
                            status: SwarmUiStatus::Running,
                            started_at: std::time::Instant::now(),
                            finished_elapsed_ms: None,
                            summary_preview: None,
                        });
                    }
                }
                redraw = true;
            }
            let bg_completions =
                mint_core::swarm::SUBAGENT_MANAGER.take_pending_completions(&state.chat_id);
            if !bg_completions.is_empty() {
                let mut blocks = Vec::new();
                for n in &bg_completions {
                    let secs = (n.elapsed_ms / 1000).max(1);
                    if let Some(existing) =
                        state.swarm_agents.iter_mut().find(|a| a.label == n.label)
                    {
                        existing.status = if n.status == "failed" {
                            SwarmUiStatus::Failed
                        } else {
                            SwarmUiStatus::Success
                        };
                        existing.finished_elapsed_ms = Some(n.elapsed_ms);
                        existing.current_action = None;
                        existing.summary_preview = Some(n.summary.clone());
                    }
                    blocks.push(format!(
                        "[Background Subagent \"{}\" ({}) {} in {secs}s]\n{}",
                        n.label, n.profile, n.status, n.summary
                    ));
                }
                let wakeup_prompt = format!(
                    "The following background subagent(s) have finished and reported back:\n\n{}\n\nSynthesize their findings concisely for the user and address any issues they discovered.",
                    blocks.join("\n\n---\n\n")
                );
                if state.composer.is_empty() {
                    return Ok(Some(InteractiveInput {
                        text: wakeup_prompt,
                        pasted_image: None,
                        switch_mode: false,
                    }));
                }
                state.push_notice(format!(
                    "Background subagent(s) finished ({}). Run `/subagent live` to inspect or submit to synthesize.",
                    bg_completions
                        .iter()
                        .map(|n| n.label.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
                redraw = true;
            }
            redraw |= state.notice_visibility_changed_since_draw(painted_notice_visible);

            redraw |= self.scroll_mouse_selection(&mut state);
            // Coalesce bursty keystrokes, Backspace repeats, and mouse-move streams
            // (especially in VS Code's xterm.js terminal) by draining already-queued
            // terminal events before performing a full-screen redraw.
            const MAX_EVENT_BATCH: usize = 64;
            let has_queued_event =
                batched_events < MAX_EVENT_BATCH && event::poll(std::time::Duration::ZERO)?;
            if redraw && !has_queued_event {
                let notice_visible = state.active_notice().is_some();
                self.draw_state(&state)?;
                painted_notice_visible = notice_visible;
                redraw = false;
                batched_events = 0;
            }

            let watermark_animating = state.watermark_animating && watermark_visible;
            if !has_queued_event {
                let poll_interval = if watermark_animating {
                    let elapsed = watermark_started
                        .expect("active watermark has a start time")
                        .elapsed();
                    watermark_animation_at(elapsed)
                        .1
                        .unwrap_or(elapsed)
                        .saturating_sub(elapsed)
                        .min(std::time::Duration::from_millis(250))
                } else if self.mouse_selection.dragging
                    || last_ctrl_d.is_some()
                    || state.active_notice().is_some()
                {
                    std::time::Duration::from_millis(50)
                } else {
                    std::time::Duration::from_millis(250)
                };
                if !event::poll(poll_interval)? {
                    let recently_typing = last_key_at
                        .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(2));
                    if !recently_typing
                        && last_sync.elapsed() >= std::time::Duration::from_millis(1500)
                        && self.mouse_selection.range().is_none()
                        && !state.selection_mode
                    {
                        redraw |= state.refresh_shared_transcript();
                        let mods = mint_core::mods::list(
                            &state.current_dir,
                            &mint_core::scoped_chat_id(
                                &state.chat_id,
                                Some(&state.current_dir.to_string_lossy()),
                            ),
                        )
                        .unwrap_or_default();
                        if mods != state.mods {
                            state.mods = mods;
                            redraw = true;
                        }
                        last_sync = std::time::Instant::now();
                    }
                    continue;
                }
            }

            let input_event = event::read()?;
            batched_events = batched_events.saturating_add(1);
            if matches!(input_event, event::Event::Key(_) | event::Event::Paste(_)) {
                last_key_at = Some(std::time::Instant::now());
            }
            if let event::Event::Mouse(m) = input_event
                && m.kind == event::MouseEventKind::Moved
            {
                if self.handle_selection_mouse(m, &mut state, true)? {
                    redraw = true;
                }
                continue;
            }
            redraw = true;
            match input_event {
                event::Event::Resize(w, h) => {
                    self.clear_mouse_selection();
                    if w < MIN_WIDTH || h < MIN_HEIGHT {
                        state.set_notice(format!("Terminal too small: {w}x{h}"));
                    } else if state
                        .active_notice()
                        .map(|n| n.starts_with("Terminal too small"))
                        .unwrap_or(false)
                    {
                        state.clear_notice();
                    }
                }
                event::Event::Mouse(m) => {
                    if m.kind == event::MouseEventKind::Down(event::MouseButton::Left)
                        && self
                            .watermark_area
                            .is_some_and(|area| area.contains(Position::new(m.column, m.row)))
                    {
                        self.clear_mouse_selection();
                        state.watermark_frame = 0;
                        state.watermark_animating = true;
                        watermark_started = Some(std::time::Instant::now());
                        continue;
                    }
                    if self.handle_selection_mouse(m, &mut state, true)? {
                        if let Some(cmd) = self.pending_mouse_prompt.take() {
                            return Ok(Some(InteractiveInput {
                                text: cmd,
                                pasted_image: None,
                                switch_mode: false,
                            }));
                        }
                        continue;
                    }
                    route_mouse_wheel(
                        &mut state,
                        m.kind,
                        Some(Position::new(m.column, m.row)),
                        self.transcript_area,
                    );
                }
                event::Event::Paste(text) => {
                    self.clear_mouse_selection();
                    state.insert_paste(&text);
                }
                event::Event::Key(key) if key.kind == event::KeyEventKind::Press => {
                    use event::{KeyCode, KeyModifiers};

                    if self.handle_tool_viewer_key(&mut state, key) {
                        continue;
                    }

                    let is_ctrl_c = key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL);
                    if is_ctrl_c && self.copy_mouse_selection(&mut state) {
                        continue;
                    }

                    if self.mouse_selection.range().is_some() {
                        if matches!(key.code, KeyCode::Delete | KeyCode::Backspace) {
                            if let Some((start, end)) = self.composer_selection_range(&state) {
                                state.replace_composer(start..end, "");
                                state.clear_notice();
                            }
                            self.clear_mouse_selection();
                            continue;
                        }
                    }

                    self.clear_mouse_selection();

                    if key.code == KeyCode::F(4)
                        && state.dialog.is_none()
                        && state.active_coop_context.is_some()
                    {
                        state.coop_panel_hidden = !state.coop_panel_hidden;
                        continue;
                    }
                    if key.code == KeyCode::F(7) && state.dialog.is_none() {
                        state.mods_open = !state.mods_open;
                        state.mod_input = None;
                        continue;
                    }
                    if key.code == KeyCode::F(8) && state.dialog.is_none() {
                        if !super::is_cli_voice_recording() {
                            match super::start_cli_voice_recording() {
                                Ok(()) => {
                                    state.set_notice(
                                        "🎙 Recording voice… Press F8 to transcribe into composer, or Esc to cancel",
                                    );
                                }
                                Err(err) => {
                                    state.set_notice(format!("Microphone error: {err}"));
                                }
                            }
                        } else {
                            match super::stop_cli_voice_recording() {
                                Ok(Some(wav_bytes)) => {
                                    state.set_notice("Transcribing voice…");
                                    let _ = self.draw_state(&state);
                                    let cfg = mint_core::load_config().unwrap_or_default();
                                    let transcribed = tokio::task::block_in_place(|| {
                                        tokio::runtime::Handle::current().block_on(
                                            mint_core::mic_transcribe::transcribe_recording(
                                                &cfg, wav_bytes,
                                            ),
                                        )
                                    });
                                    match transcribed {
                                        Ok(text) if !text.trim().is_empty() => {
                                            state.insert_paste(text.trim());
                                            state.set_notice("✓ Voice transcribed into composer");
                                        }
                                        Ok(_) => state.set_notice("No speech detected"),
                                        Err(err) => state.set_notice(format!(
                                            "Voice transcription error: {err}"
                                        )),
                                    }
                                }
                                Ok(None) => state.set_notice("No active voice recording"),
                                Err(err) => {
                                    state.set_notice(format!("Voice recording error: {err}"))
                                }
                            }
                        }
                        continue;
                    }
                    if key.code == KeyCode::Esc
                        && super::is_cli_voice_recording()
                        && state.dialog.is_none()
                    {
                        let _ = super::stop_cli_voice_recording();
                        state.set_notice("Voice recording cancelled");
                        continue;
                    }
                    if state.mods_open && state.dialog.is_none() && state.thought_modal.is_none() {
                        let controls = crate::mods_ui::controls(&state.mods);
                        match key.code {
                            KeyCode::Esc => state.mods_open = false,
                            KeyCode::Tab => {
                                state.mod_focus = (state.mod_focus + 1) % controls.len().max(1);
                                state.mod_input = None;
                            }
                            KeyCode::BackTab => {
                                state.mod_focus = (state.mod_focus + controls.len().max(1) - 1)
                                    % controls.len().max(1);
                                state.mod_input = None;
                            }
                            KeyCode::Enter => {
                                if let Some(control) =
                                    controls.get(state.mod_focus % controls.len().max(1))
                                {
                                    let chat = mint_core::scoped_chat_id(
                                        &state.chat_id,
                                        Some(&state.current_dir.to_string_lossy()),
                                    );
                                    let value = if control.input {
                                        serde_json::json!(state.mod_input_value(control))
                                    } else {
                                        serde_json::Value::Null
                                    };
                                    let result = mint_core::mods::action(
                                        &state.current_dir,
                                        &chat,
                                        &control.id,
                                        &control.instance,
                                        &control.action,
                                        value,
                                    );
                                    if let Err(error) = result {
                                        state.set_notice(error);
                                    }
                                    state.mod_input = None;
                                    state.mods = mint_core::mods::list(&state.current_dir, &chat)
                                        .unwrap_or_default();
                                }
                            }
                            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                                if let Some(control) = controls
                                    .get(state.mod_focus % controls.len().max(1))
                                    .filter(|c| c.input)
                                {
                                    state.mod_input_draft(control).push(c);
                                }
                            }
                            KeyCode::Backspace => {
                                if let Some(control) = controls
                                    .get(state.mod_focus % controls.len().max(1))
                                    .filter(|c| c.input)
                                {
                                    state.mod_input_draft(control).pop();
                                }
                            }
                            _ => {}
                        }
                        continue;
                    }
                    if key.code == KeyCode::F(3)
                        || (key.code == KeyCode::Char('m')
                            && key.modifiers.contains(KeyModifiers::ALT))
                    {
                        return Ok(Some(InteractiveInput {
                            text: "/models".to_string(),
                            pasted_image: None,
                            switch_mode: false,
                        }));
                    }
                    if key.code == KeyCode::F(6) {
                        let _ = super::stop_cli_voice_recording();
                        let text = state.composer_text();
                        let pasted_image = pasted_images.collect_for_text(&text);
                        return Ok(Some(InteractiveInput {
                            text,
                            pasted_image,
                            switch_mode: true,
                        }));
                    }

                    if state.handle_thought_key(key) {
                        continue;
                    }

                    let is_ctrl_d = key.code == KeyCode::Char('d')
                        && key.modifiers.contains(KeyModifiers::CONTROL);
                    if !is_ctrl_d && last_ctrl_d.is_some() {
                        last_ctrl_d = None;
                        if state.active_notice() == Some("Press Ctrl+D again to exit") {
                            state.clear_notice();
                        }
                    }

                    if state.selection_mode {
                        match key.code {
                            KeyCode::Esc => state.selection_mode = false,
                            KeyCode::Char('c') | KeyCode::Char('d')
                                if key.modifiers.contains(KeyModifiers::CONTROL) =>
                            {
                                state.selection_mode = false;
                            }
                            KeyCode::Enter | KeyCode::Char('y') => {
                                let text = state.selected_text();
                                if text.len() > COPY_LIMIT {
                                    state.set_notice("Transcript exceeds the 100 KiB copy limit");
                                } else {
                                    match self.clipboard.copy(&text, &mut io::stdout()) {
                                        Ok(CopyMethod::Native) => {
                                            state.set_notice("Transcript copied to clipboard")
                                        }
                                        Ok(CopyMethod::Osc52) => {
                                            state.set_notice("Transcript copied with OSC52")
                                        }
                                        Err(error) => state.set_notice(format!(
                                            "Could not copy transcript: {error}"
                                        )),
                                    }
                                    state.selection_mode = false;
                                }
                            }
                            KeyCode::PageUp | KeyCode::Up => {
                                state.selection_head = state.selection_head.saturating_sub(1);
                                state.scroll_from_bottom =
                                    state.scroll_from_bottom.saturating_add(1)
                            }
                            KeyCode::PageDown | KeyCode::Down => {
                                let last = state.plain_transcript_lines().len().saturating_sub(1);
                                state.selection_head = (state.selection_head + 1).min(last);
                                state.scroll_from_bottom =
                                    state.scroll_from_bottom.saturating_sub(1)
                            }
                            _ => {}
                        }
                        continue;
                    }
                    let composer_width =
                        state.composer_width(Rect::new(0, 0, size.width, size.height));
                    if state.edit_composer_key(key) {
                        continue;
                    }
                    match key.code {
                        KeyCode::Esc if state.editing_turn.is_some() => {
                            state.cancel_edit_turn();
                            continue;
                        }
                        KeyCode::Char('v') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                            if let Ok(Some(uri)) = crate::image::read_clipboard_image() {
                                let mut image_draft = state.composer.clone();
                                let cursor = state.cursor;
                                let mut end = cursor;
                                pasted_images.insert(&mut image_draft, &mut end, uri);
                                state.replace_composer(
                                    cursor..cursor,
                                    &image_draft[cursor..end].iter().collect::<String>(),
                                );
                                state.set_notice("Image attached");
                            } else {
                                state.set_notice("No image found in clipboard");
                            }
                        }
                        KeyCode::PageUp => {
                            state.scroll_from_bottom = state.scroll_from_bottom.saturating_add(10)
                        }
                        KeyCode::PageDown => {
                            state.scroll_from_bottom = state.scroll_from_bottom.saturating_sub(10)
                        }
                        KeyCode::Home if key.modifiers.contains(KeyModifiers::CONTROL) => {
                            state.scroll_from_bottom = usize::MAX
                        }
                        KeyCode::Up if !state.suggestions().is_empty() => {
                            state.slash_selected = state.slash_selected.saturating_sub(1)
                        }
                        KeyCode::Down if !state.suggestions().is_empty() => {
                            let last = state.suggestions().len().saturating_sub(1);
                            state.slash_selected = (state.slash_selected + 1).min(last);
                        }
                        KeyCode::Tab if !state.suggestions().is_empty() => {
                            state.apply_selected_suggestion();
                        }
                        KeyCode::Up | KeyCode::Down | KeyCode::Home | KeyCode::End
                            if state.navigate_composer(key, composer_width) => {}
                        KeyCode::End => state.scroll_from_bottom = 0,
                        KeyCode::Up if !state.composer.contains(&'\n') => state.history_previous(),
                        KeyCode::Down if !state.composer.contains(&'\n') => state.history_next(),
                        KeyCode::Enter => {
                            let suggestions = state.suggestions();
                            let input: String = state.composer.iter().collect();
                            if input.starts_with('/')
                                && !suggestions.is_empty()
                                && !suggestions.iter().any(|(token, _)| token == input.trim())
                            {
                                state.apply_selected_suggestion();
                            }
                            let text = state.take_prompt();
                            state.history_index = None;
                            state.draft_before_history.clear();

                            if state.editing_turn.is_none() {
                                let trimmed = text.trim();
                                if trimmed == "/edit" || trimmed == "/retry" {
                                    state.enter_edit_turn();
                                    continue;
                                } else if trimmed.starts_with("/edit ")
                                    || trimmed.starts_with("/retry ")
                                {
                                    let prefix = if trimmed.starts_with("/edit ") {
                                        "/edit "
                                    } else {
                                        "/retry "
                                    };
                                    let new_prompt = trimmed[prefix.len()..].trim().to_string();
                                    if state.enter_edit_turn() {
                                        if !new_prompt.is_empty() {
                                            state.set_draft(new_prompt);
                                            state.cursor = state.composer.len();
                                        }
                                        continue;
                                    }
                                }
                            } else if let Some((from_id, _turn_num)) = state.editing_turn.take() {
                                state.clear_notice();
                                if text.trim().is_empty() {
                                    continue;
                                }
                                let scoped = mint_core::scoped_chat_id(
                                    &state.chat_id,
                                    Some(&state.current_dir.to_string_lossy()),
                                );
                                if let Ok(memory) = mint_core::MemoryStore::open_default() {
                                    let _ = memory.truncate_interactions_from(&scoped, from_id);
                                    let chat_id = state.chat_id.clone();
                                    let workspace = state.current_dir.clone();
                                    state.reload_transcript_with(&memory, &chat_id, &workspace);
                                }
                                let pasted_image = pasted_images.collect_for_text(&text);
                                return Ok(Some(InteractiveInput {
                                    text,
                                    pasted_image,
                                    switch_mode: false,
                                }));
                            }

                            state.clear_notice();
                            if !text.trim().is_empty() {
                                let pasted_image = pasted_images.collect_for_text(&text);
                                return Ok(Some(InteractiveInput {
                                    text,
                                    pasted_image,
                                    switch_mode: false,
                                }));
                            }
                        }
                        KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                            if let Some(time) = last_ctrl_d {
                                if time.elapsed() < DOUBLE_PRESS_TIMEOUT {
                                    let _ = super::stop_cli_voice_recording();
                                    state.stop_mods();
                                    return Ok(None);
                                }
                            }
                            last_ctrl_d = Some(std::time::Instant::now());
                            state.set_notice("Press Ctrl+D again to exit");
                        }
                        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                            if state.editing_turn.is_some() {
                                state.cancel_edit_turn();
                                continue;
                            }
                            if !state.composer.is_empty() {
                                state.take_prompt();
                                pasted_images.clear();
                                state.slash_selected = 0;
                                state.clear_notice();
                            } else {
                                pasted_images.clear();
                                state.set_notice("Press Ctrl+D twice to exit");
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
    pub fn handle(state: Arc<Mutex<ChatViewState>>) -> TuiHandle {
        TuiHandle {
            state,
            interrupted: Arc::new(AtomicBool::new(false)),
            force_send: Arc::new(AtomicBool::new(false)),
            queued: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn handle_dialog_mouse(
        &mut self,
        mouse: event::MouseEvent,
        state: &mut ChatViewState,
        allow_outside_dismiss: bool,
    ) -> bool {
        use event::{MouseButton, MouseEventKind};
        let Some(dialog) = state.dialog.as_mut() else {
            return false;
        };
        let pos = Position::new(mouse.column, mouse.row);

        if let Some(models) = dialog.models_popup.as_mut() {
            match mouse.kind {
                MouseEventKind::Moved => {
                    let hit = self
                        .models_popup_targets
                        .iter()
                        .find(|t| t.area.contains(pos))
                        .map(|t| t.action.clone());
                    if models.hovered_action != hit {
                        models.hovered_action = hit.clone();
                    }
                    if let Some(ModelsPopupMouseAction::SelectRow(idx)) = hit {
                        if models.selected != idx {
                            models.selected = idx;
                            models.sync_effort_from_selected_row();
                        }
                    }
                    // Consume hover inside the modal so underlying Co-op targets don't highlight.
                    return true;
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    if let Some(action) = self
                        .models_popup_targets
                        .iter()
                        .find(|t| t.area.contains(pos))
                        .map(|t| t.action.clone())
                    {
                        match action {
                            ModelsPopupMouseAction::SelectTab(idx) => {
                                models.select_tab(idx);
                            }
                            ModelsPopupMouseAction::SetEffort(key) => {
                                models.set_effort(key);
                            }
                            ModelsPopupMouseAction::SetOpenRouterFilter(filter) => {
                                models.set_openrouter_filter(filter);
                            }
                            ModelsPopupMouseAction::SelectRow(idx) => {
                                models.selected = idx;
                                if let Some(answer) = models.apply_selection() {
                                    if let Some(dialog) = state.dialog.take() {
                                        let _ = dialog.reply.send(answer);
                                    }
                                    self.suppress_next_mouse_up = true;
                                }
                            }
                        }
                        self.clear_mouse_selection();
                        return true;
                    }
                    if allow_outside_dismiss
                        && let Some(area) = self.dialog_area
                        && !area.contains(pos)
                    {
                        if let Some(dialog) = state.dialog.take() {
                            let _ = dialog.reply.send(DialogAnswer::Cancel);
                        }
                        self.suppress_next_mouse_up = true;
                        self.clear_mouse_selection();
                        return true;
                    }
                    return false;
                }
                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                    if self.dialog_area.is_some_and(|area| area.contains(pos)) {
                        match mouse.kind {
                            MouseEventKind::ScrollUp => models.move_selection_up(),
                            MouseEventKind::ScrollDown => models.move_selection_down(),
                            _ => {}
                        }
                        return true;
                    }
                    return false;
                }
                _ => return false,
            }
        }

        if let Some(ask_user) = dialog.ask_user_popup.as_mut() {
            match mouse.kind {
                MouseEventKind::Down(MouseButton::Left) => {
                    if let Some(action) = self
                        .ask_user_popup_targets
                        .iter()
                        .find(|t| t.rect.contains(pos))
                        .map(|t| t.action)
                    {
                        if let Some(answer) = ask_user.handle_mouse_click(action) {
                            if let Some(dialog) = state.dialog.take() {
                                let _ = dialog.reply.send(answer);
                            }
                            self.suppress_next_mouse_up = true;
                        }
                        self.clear_mouse_selection();
                        return true;
                    }
                    return false;
                }
                _ => return false,
            }
        }

        if dialog.input.is_some()
            || dialog.usage_popup.is_some()
            || dialog.auth_popup.is_some()
            || dialog.memory_popup.is_some()
            || dialog.skill_popup.is_some()
            || dialog.plan_popup.is_some()
            || dialog.ask_user_popup.is_some()
            || dialog.resume_picker.is_some()
            || dialog.theme_picker.is_some()
        {
            return false;
        }
        match mouse.kind {
            MouseEventKind::Moved => {
                if let Some(&(_, filtered_idx)) = self
                    .dialog_option_targets
                    .iter()
                    .find(|(rect, _)| rect.contains(pos))
                {
                    if dialog.selected != filtered_idx {
                        dialog.selected = filtered_idx;
                    }
                    return true;
                }
                false
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(&(_, filtered_idx)) = self
                    .dialog_option_targets
                    .iter()
                    .find(|(rect, _)| rect.contains(pos))
                {
                    if let Some(answer) = dialog.confirm_filtered_index(filtered_idx) {
                        if let Some(dialog) = state.dialog.take() {
                            let _ = dialog.reply.send(answer);
                        }
                        self.suppress_next_mouse_up = true;
                    }
                    self.clear_mouse_selection();
                    return true;
                }
                // Clicking outside the dialog dismisses regular pickers (same as Esc).
                if allow_outside_dismiss
                    && let Some(area) = self.dialog_area
                    && !area.contains(pos)
                    && dialog.checked.is_none()
                    && !dialog.is_tool_details
                {
                    if let Some(dialog) = state.dialog.take() {
                        let _ = dialog.reply.send(DialogAnswer::Cancel);
                    }
                    self.suppress_next_mouse_up = true;
                    self.clear_mouse_selection();
                    return true;
                }
                false
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                if self.dialog_area.is_some_and(|area| area.contains(pos))
                    && dialog.body_max_scroll.get() == 0
                    && !dialog.options.is_empty()
                {
                    match mouse.kind {
                        MouseEventKind::ScrollUp => dialog.select_up(),
                        MouseEventKind::ScrollDown => dialog.select_down(),
                        _ => {}
                    }
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    fn handle_dialog_event(
        &mut self,
        input_event: event::Event,
        state: &mut ChatViewState,
    ) -> Result<()> {
        match input_event {
            event::Event::Mouse(mouse) => {
                if self.handle_dialog_mouse(mouse, state, true) {
                    return Ok(());
                }
                if !self.handle_selection_mouse(mouse, state, false)? {
                    route_mouse_wheel(
                        state,
                        mouse.kind,
                        Some(Position::new(mouse.column, mouse.row)),
                        self.transcript_area,
                    );
                }
            }
            event::Event::Resize(_, _) => self.clear_mouse_selection(),
            event::Event::Key(key) if key.kind == event::KeyEventKind::Press => {
                self.clear_mouse_selection();
                let is_unscrollable_dialog = state
                    .dialog
                    .as_ref()
                    .map_or(false, |d| d.body_max_scroll.get() == 0);
                if let Some(dialog) = state.dialog.as_mut() {
                    if let Some(answer) = dialog.handle_key(key) {
                        if let Some(dialog) = state.dialog.take() {
                            let _ = dialog.reply.send(answer);
                        }
                        return Ok(());
                    }
                }
                if is_unscrollable_dialog {
                    match key.code {
                        event::KeyCode::PageUp => {
                            state.scroll_from_bottom = state.scroll_from_bottom.saturating_add(10);
                        }
                        event::KeyCode::PageDown => {
                            state.scroll_from_bottom = state.scroll_from_bottom.saturating_sub(10);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn prompt_choice(
        &mut self,
        handle: &TuiHandle,
        title: impl Into<String>,
        body: impl Into<String>,
        options: Vec<String>,
    ) -> Result<Option<usize>> {
        let (reply, response) = mpsc::channel();
        if let Ok(mut state) = handle.state.lock() {
            state.dialog = Some(DialogState::new_choice(title, body, options, None, reply));
        }
        self.wait_for_choice(handle, response)
    }

    pub fn prompt_update(
        &mut self,
        handle: &TuiHandle,
        current: &str,
        latest: &str,
    ) -> Result<Option<usize>> {
        let (reply, response) = mpsc::channel();
        if let Ok(mut state) = handle.state.lock() {
            state.dialog = Some(DialogState::new_update(current, latest, reply));
        }
        self.wait_for_choice(handle, response)
    }

    fn wait_for_dialog_answer(
        &mut self,
        handle: &TuiHandle,
        response: mpsc::Receiver<DialogAnswer>,
    ) -> Result<DialogAnswer> {
        loop {
            if let Ok(mut state) = handle.state.lock() {
                if let Some(dialog) = state.dialog.as_mut() {
                    if let Some(usage) = dialog.usage_popup.as_mut() {
                        usage.poll_refresh();
                    }
                    if let Some(auth) = dialog.auth_popup.as_mut() {
                        auth.poll_action();
                    }
                    if let Some(models) = dialog.models_popup.as_mut() {
                        models.poll_fetch();
                    }
                }
                self.scroll_mouse_selection(&mut state);
                self.draw_state(&state)?;
            }
            if let Ok(answer) = response.try_recv() {
                return Ok(answer);
            }
            if event::poll(std::time::Duration::from_millis(50))?
                && let Ok(mut state) = handle.state.lock()
            {
                self.handle_dialog_event(event::read()?, &mut state)?;
            }
        }
    }

    fn wait_for_choice(
        &mut self,
        handle: &TuiHandle,
        response: mpsc::Receiver<DialogAnswer>,
    ) -> Result<Option<usize>> {
        Ok(match self.wait_for_dialog_answer(handle, response)? {
            DialogAnswer::Choice(index) => Some(index),
            _ => None,
        })
    }

    pub fn prompt_theme(&mut self, handle: &TuiHandle, current: usize) -> Result<Option<usize>> {
        let (reply, response) = mpsc::channel();
        if let Ok(mut state) = handle.state.lock() {
            state.dialog = Some(DialogState::new_theme_picker(current, reply));
        }
        self.wait_for_choice(handle, response)
    }

    pub fn show_usage_popup(
        &mut self,
        handle: &TuiHandle,
        config: mint_core::MintConfig,
        tab: UsagePopupTab,
        days: u32,
        force_refresh: bool,
    ) -> Result<()> {
        let (reply, response) = mpsc::channel();
        if let Ok(mut state) = handle.state.lock() {
            state.dialog = Some(DialogState::new_usage_popup(
                config,
                tab,
                days,
                force_refresh,
                reply,
            ));
        }
        let _ = self.wait_for_dialog_answer(handle, response)?;
        Ok(())
    }

    pub fn show_auth_popup(
        &mut self,
        handle: &TuiHandle,
        config: &mut mint_core::MintConfig,
    ) -> Result<()> {
        let (reply, response) = mpsc::channel();
        if let Ok(mut state) = handle.state.lock() {
            state.dialog = Some(DialogState::new_auth_popup(config.clone(), reply));
        }
        let _ = self.wait_for_dialog_answer(handle, response)?;
        if let Ok(reloaded) = mint_core::load_config() {
            *config = reloaded;
        }
        Ok(())
    }

    pub fn show_models_popup(
        &mut self,
        handle: &TuiHandle,
        config: &mut mint_core::MintConfig,
        initial_provider: Option<&str>,
    ) -> Result<Option<String>> {
        let (reply, response) = mpsc::channel();
        if let Ok(mut state) = handle.state.lock() {
            state.dialog = Some(DialogState::new_models_popup(
                config.clone(),
                initial_provider,
                reply,
            ));
        }
        let answer = self.wait_for_dialog_answer(handle, response)?;
        if matches!(answer, DialogAnswer::Choice(_)) {
            if let Ok(reloaded) = mint_core::load_config() {
                *config = reloaded;
            }
            let display = format!(
                "{} · {}",
                mint_core::slash::models::provider_display_name(config, &config.ai_provider),
                config.active_model()
            );
            Ok(Some(display))
        } else {
            Ok(None)
        }
    }

    pub fn pick_model_popup(
        &mut self,
        handle: &TuiHandle,
        config: &mut mint_core::MintConfig,
        title: &str,
        initial_provider: Option<&str>,
        current_model: Option<&str>,
    ) -> Result<Option<ModelsPopupSelection>> {
        let (reply, response) = mpsc::channel();
        if let Ok(mut state) = handle.state.lock() {
            state.dialog = Some(DialogState::new_models_picker(
                config.clone(),
                title,
                initial_provider,
                current_model,
                reply,
            ));
        }
        let answer = self.wait_for_dialog_answer(handle, response)?;
        if let Ok(reloaded) = mint_core::load_config() {
            *config = reloaded;
        }
        match answer {
            DialogAnswer::ModelSelection(selection) => Ok(Some(selection)),
            _ => Ok(None),
        }
    }

    pub fn show_memory_popup(
        &mut self,
        handle: &TuiHandle,
        config: &mut mint_core::MintConfig,
        workspace_dir: &Path,
        tab: MemoryPopupTab,
    ) -> Result<()> {
        let (reply, response) = mpsc::channel();
        if let Ok(mut state) = handle.state.lock() {
            state.dialog = Some(DialogState::new_memory_popup(
                config.clone(),
                workspace_dir.to_path_buf(),
                tab,
                reply,
            ));
        }
        let _ = self.wait_for_dialog_answer(handle, response)?;
        if let Ok(reloaded) = mint_core::load_config() {
            *config = reloaded;
        }
        Ok(())
    }

    pub fn show_skill_popup(
        &mut self,
        handle: &TuiHandle,
        skill: mint_core::LearnedSkill,
        location_label: String,
        task: Option<String>,
        workspace_dir: Option<&Path>,
    ) -> Result<bool> {
        let (reply, response) = mpsc::channel();
        if let Ok(mut state) = handle.state.lock() {
            state.dialog = Some(DialogState::new_skill_popup(
                skill,
                location_label,
                task,
                workspace_dir,
                reply,
            ));
        }
        let answer = self.wait_for_dialog_answer(handle, response)?;
        Ok(matches!(answer, DialogAnswer::Choice(0)))
    }

    pub fn prompt_resume_picker(
        &mut self,
        handle: &TuiHandle,
        sessions: Vec<mint_core::ChatSession>,
        current_dir: &std::path::Path,
        current_branch: Option<String>,
        active_chat_id: &str,
    ) -> Result<Option<usize>> {
        let (reply, response) = mpsc::channel();
        if let Ok(mut state) = handle.state.lock() {
            state.dialog = Some(DialogState::new_resume_picker(
                sessions,
                current_dir.to_string_lossy().to_string(),
                current_branch,
                active_chat_id.to_string(),
                reply,
            ));
        }
        self.wait_for_choice(handle, response)
    }

    #[allow(dead_code)]
    pub fn prompt_multi_choice(
        &mut self,
        handle: &TuiHandle,
        title: impl Into<String>,
        body: impl Into<String>,
        options: Vec<String>,
    ) -> Result<Option<Vec<usize>>> {
        let (reply, response) = mpsc::channel();
        let checked = vec![false; options.len()];
        if let Ok(mut state) = handle.state.lock() {
            state.dialog = Some(DialogState::new_choice(
                title,
                body,
                options,
                Some(checked),
                reply,
            ));
        }
        Ok(match self.wait_for_dialog_answer(handle, response)? {
            DialogAnswer::Choices(indices) => Some(indices),
            _ => None,
        })
    }
    pub fn prompt_text(
        &mut self,
        handle: &TuiHandle,
        title: impl Into<String>,
        body: impl Into<String>,
        initial: Option<&str>,
    ) -> Result<Option<String>> {
        let (reply, response) = mpsc::channel();
        if let Ok(mut state) = handle.state.lock() {
            let mut dialog = DialogState::new_text(title, body, reply);
            if let Some(init) = initial {
                dialog.input = Some(init.chars().collect());
            }
            state.dialog = Some(dialog);
        }
        Ok(match self.wait_for_dialog_answer(handle, response)? {
            DialogAnswer::Text(text) if !text.trim().is_empty() => Some(text),
            _ => None,
        })
    }
    pub fn run_onboard_wizard(&mut self, config: &mut mint_core::MintConfig) -> Result<bool> {
        let mut wizard = crate::onboard::OnboardWizard::new(config.clone());
        let outcome = wizard.run_with_terminal(&mut self.terminal)?;
        match outcome {
            crate::onboard::OnboardOutcome::SavedAndLaunch
            | crate::onboard::OnboardOutcome::SavedAndExit => {
                *config = wizard.take_config();
                Ok(true)
            }
            crate::onboard::OnboardOutcome::Cancelled => Ok(false),
        }
    }
    pub async fn drive_agent<T: Send + 'static>(
        &mut self,
        handle: &TuiHandle,
        task: tokio::task::JoinHandle<T>,
    ) -> Result<T> {
        use event::{KeyCode, KeyModifiers};
        loop {
            let mut revealing = false;
            if let Ok(mut state) = handle.state.lock() {
                if let Ok(queued) = handle.queued.lock() {
                    if state.queued_items != *queued {
                        state.queued_items = queued.clone();
                        if state.queued_items.is_empty() {
                            state.hovered_queue_action = None;
                        }
                    }
                }
                state.tick_assistant_reveal_if_due(std::time::Duration::from_millis(18));
                revealing = state.has_pending_assistant_reveal();
                self.scroll_mouse_selection(&mut state);
                self.draw_state(&state)?;
            }
            if task.is_finished() {
                let mut still_revealing = false;
                if let Ok(mut state) = handle.state.lock() {
                    state.finish_live_thought();
                    state.finish_running_tools();
                    if state.has_unfinished_assistant_stream() {
                        state.flush_assistant_reveal();
                    }
                    still_revealing = state.has_pending_assistant_reveal();
                    if !still_revealing {
                        state.queued_items.clear();
                        state.hovered_queue_action = None;
                        self.draw_state(&state)?;
                    }
                }
                if !still_revealing {
                    return Ok(task.await?);
                }
            }
            let poll_ms = if revealing { 18 } else { 30 };
            if event::poll(std::time::Duration::from_millis(poll_ms))? {
                match event::read()? {
                    event::Event::Resize(_, _) => self.clear_mouse_selection(),
                    event::Event::Mouse(mouse) => {
                        if let Ok(mut state) = handle.state.lock() {
                            if self.handle_dialog_mouse(mouse, &mut state, false) {
                                continue;
                            }
                            if handle_queue_tray_mouse(
                                &self.queue_tray_targets,
                                mouse,
                                handle,
                                &mut state,
                                task.is_finished(),
                            ) {
                                continue;
                            }
                            if self.handle_selection_mouse(mouse, &mut state, false)? {
                                continue;
                            }
                            route_mouse_wheel(
                                &mut state,
                                mouse.kind,
                                Some(Position::new(mouse.column, mouse.row)),
                                self.transcript_area,
                            );
                        }
                    }
                    event::Event::Paste(text) => {
                        self.clear_mouse_selection();
                        if let Ok(mut state) = handle.state.lock() {
                            state.insert_paste(&text);
                        }
                    }
                    event::Event::Key(key) if key.kind == event::KeyEventKind::Press => {
                        let mut selection_handled = false;
                        if let Ok(mut state) = handle.state.lock() {
                            if self.handle_tool_viewer_key(&mut state, key) {
                                selection_handled = true;
                            } else if let Some(dialog) = state.dialog.as_mut() {
                                if let Some(answer) = dialog.handle_key(key) {
                                    if let Some(dialog) = state.dialog.take() {
                                        let _ = dialog.reply.send(answer);
                                    }
                                }
                                selection_handled = true;
                            } else if state.handle_thought_key(key) {
                                selection_handled = true;
                            } else if key.code == KeyCode::Char('c')
                                && key.modifiers.contains(KeyModifiers::CONTROL)
                                && self.copy_mouse_selection(&mut state)
                            {
                                selection_handled = true;
                            } else if self.mouse_selection.range().is_some()
                                && matches!(key.code, KeyCode::Delete | KeyCode::Backspace)
                            {
                                if let Some((start, end)) = self.composer_selection_range(&state) {
                                    state.replace_composer(start..end, "");
                                }
                                self.clear_mouse_selection();
                                selection_handled = true;
                            }
                        }
                        if selection_handled {
                            continue;
                        }
                        self.clear_mouse_selection();
                        if key.code == KeyCode::Esc
                            || (key.code == KeyCode::Char('c')
                                && key.modifiers.contains(KeyModifiers::CONTROL))
                        {
                            if task.is_finished() {
                                if let Ok(mut state) = handle.state.lock() {
                                    state.flush_assistant_reveal();
                                }
                            } else {
                                handle.interrupted.store(true, Ordering::Relaxed);
                            }
                            continue;
                        }
                        if let Ok(mut state) = handle.state.lock() {
                            let size = self.terminal.size()?;
                            let composer_width =
                                state.composer_width(Rect::new(0, 0, size.width, size.height));
                            handle_busy_composer_key(
                                handle,
                                &mut state,
                                key,
                                composer_width,
                                task.is_finished(),
                            );
                        }
                    }
                    _ => {}
                }
            }
            tokio::task::yield_now().await;
        }
    }
    pub fn suspend(&mut self) {
        if !self.active {
            return;
        }
        let _ = self.terminal.show_cursor();
        restore_terminal();
        self.stderr_guard = None;
        self.active = false;
    }
    pub fn resume(&mut self) -> Result<()> {
        if self.active {
            return Ok(());
        }
        terminal::enable_raw_mode()?;
        let mut stdout = io::stdout();
        let setup = setup_terminal_output(&mut stdout);
        if let Err(error) = setup {
            restore_terminal();
            return Err(error.into());
        }
        if let Err(error) = self.terminal.clear() {
            restore_terminal();
            return Err(error.into());
        }
        self.stderr_guard = Some(mint_core::suppress_stderr_diagnostics());
        self.active = true;
        Ok(())
    }
}
impl Drop for ChatTui {
    fn drop(&mut self) {
        self.suspend();
    }
}

fn trigger_force_send(handle: &TuiHandle, state: &mut ChatViewState, task_finished: bool) {
    if !state.composer.is_empty() {
        let text = state.take_prompt();
        if let Ok(mut queued) = handle.queued.lock() {
            queued.push(text);
            state.queued_items = queued.clone();
        }
    }
    let has_queued = handle
        .queued
        .lock()
        .map(|queued| !queued.is_empty())
        .unwrap_or(false);
    if has_queued {
        if task_finished {
            state.flush_assistant_reveal();
        } else {
            state.set_notice("Interrupting turn to send queued message…");
            handle.request_force_send();
        }
    }
}

fn drop_last_queued(handle: &TuiHandle, state: &mut ChatViewState) {
    if let Ok(mut queued) = handle.queued.lock() {
        queued.pop();
        state.queued_items = queued.clone();
        if state.queued_items.is_empty() {
            state.hovered_queue_action = None;
        }
    }
}

/// Handles hover and left-click actions on the Queue Tray buttons
/// (`[↵ Send now · Ctrl+S]` and `[✕ Drop · Ctrl+D]`).
fn handle_queue_tray_mouse(
    targets: &[(Rect, QueueTrayAction)],
    mouse: event::MouseEvent,
    handle: &TuiHandle,
    state: &mut ChatViewState,
    task_finished: bool,
) -> bool {
    let pos = Position::new(mouse.column, mouse.row);
    let hit = targets
        .iter()
        .find(|(rect, _)| rect.contains(pos))
        .map(|(_, action)| *action);
    match mouse.kind {
        event::MouseEventKind::Moved => {
            state.hovered_queue_action = hit;
            false
        }
        event::MouseEventKind::Down(event::MouseButton::Left) => {
            if let Some(action) = hit {
                match action {
                    QueueTrayAction::SendNow => trigger_force_send(handle, state, task_finished),
                    QueueTrayAction::Drop => drop_last_queued(handle, state),
                }
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

/// Handles composer keystrokes while an agent/co-op turn is running in
/// `drive_agent`: typing drafts, queueing follow-ups (`Enter`), dropping the
/// latest queued prompt (`Ctrl+D`), and Force-Sending (`Ctrl+S`, `Ctrl+Enter`,
/// or `Alt+Enter` when the composer is empty).
pub(super) fn handle_busy_composer_key(
    handle: &TuiHandle,
    state: &mut ChatViewState,
    key: event::KeyEvent,
    composer_width: usize,
    task_finished: bool,
) {
    use event::{KeyCode, KeyModifiers};

    let is_force_send = (key.code == KeyCode::Char('s')
        && key.modifiers.contains(KeyModifiers::CONTROL)
        && !key.modifiers.contains(KeyModifiers::ALT))
        || (key.code == KeyCode::Enter && key.modifiers.contains(KeyModifiers::CONTROL))
        || (key.code == KeyCode::Enter
            && key.modifiers.contains(KeyModifiers::ALT)
            && state.composer.is_empty());

    if is_force_send {
        trigger_force_send(handle, state, task_finished);
        return;
    }

    if state.edit_composer_key(key) {
        return;
    }

    match key.code {
        KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            drop_last_queued(handle, state);
        }
        KeyCode::Up | KeyCode::Down | KeyCode::Home | KeyCode::End
            if state.navigate_composer(key, composer_width) => {}
        KeyCode::End => state.scroll_from_bottom = 0,
        KeyCode::Enter => {
            if !state.composer.is_empty() {
                let text = state.take_prompt();
                if let Ok(mut queued) = handle.queued.lock() {
                    queued.push(text);
                    state.queued_items = queued.clone();
                }
            }
        }
        _ => {}
    }
}
