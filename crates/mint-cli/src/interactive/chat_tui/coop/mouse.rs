//! Pure mouse hit-testing and slash-command routing for the Co-op TUI controls.

use ratatui::layout::Position;

use super::state::{CoopClickTarget, CoopUiAction};

/// Resolves the hovered Co-op action under `point` (checks later/more-specific
/// targets first so an inline `[⋯]` button wins over its surrounding agent row).
pub(crate) fn resolve_coop_hover(
    targets: &[CoopClickTarget],
    point: Position,
) -> Option<CoopUiAction> {
    targets
        .iter()
        .rev()
        .find(|t| t.area.contains(point))
        .map(|t| t.action.clone())
}

/// Resolves the left-click action under `point`.
pub(crate) fn resolve_coop_left_click(
    targets: &[CoopClickTarget],
    point: Position,
) -> Option<CoopUiAction> {
    resolve_coop_hover(targets, point)
}

/// Resolves the right-click context agent handle under `point`.
pub(crate) fn resolve_coop_right_click(
    targets: &[CoopClickTarget],
    point: Position,
) -> Option<String> {
    targets
        .iter()
        .rev()
        .find(|t| t.area.contains(point) && t.context_agent_handle.is_some())
        .and_then(|t| t.context_agent_handle.clone())
}

/// Translates slash-backed Co-op UI actions into `/co-op ...` commands so all
/// room/agent mutations go through the single canonical slash command handler.
pub(crate) fn action_to_slash_command(action: &CoopUiAction) -> Option<String> {
    match action {
        CoopUiAction::SwitchRoom => Some("/co-op".to_string()),
        CoopUiAction::SwitchSession => Some("/co-op sessions".to_string()),
        CoopUiAction::NewSession => Some("/co-op new-session".to_string()),
        CoopUiAction::ToggleMode => Some("/co-op mode".to_string()),
        CoopUiAction::NewMenu => Some("/co-op new".to_string()),
        CoopUiAction::LeaveCoop => Some("/co-op leave".to_string()),
        CoopUiAction::ChangeModel(handle) => Some(format!("/co-op model @{handle}")),
        CoopUiAction::AgentMenu(handle) => Some(format!("/co-op agent @{handle}")),
        CoopUiAction::Mention(_) | CoopUiAction::ToggleTeamPanel => None,
    }
}
