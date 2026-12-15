//! View-model types for the Full-Screen TUI Co-op workspace.

use ratatui::layout::Rect;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CoopMemberBadge {
    pub handle: String,
    pub name: String,
    pub role: String,
    pub provider: String,
    pub model: String,
    pub effort: Option<String>,
    pub color_hex: String,
    pub is_lead: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CoopViewContext {
    pub room_name: String,
    pub session_title: String,
    pub is_dm: bool,
    pub routing_mode: String,
    pub workspace_label: String,
    pub members: Vec<CoopMemberBadge>,
}

/// Interactive action triggered by clicking or hovering a Co-op TUI control.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CoopUiAction {
    Mention(String),
    ChangeModel(String),
    AgentMenu(String),
    SwitchRoom,
    SwitchSession,
    NewSession,
    ToggleMode,
    NewMenu,
    LeaveCoop,
    ToggleTeamPanel,
}

/// Hitbox registered during rendering for mouse hover, left-click, and right-click.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CoopClickTarget {
    pub area: Rect,
    pub action: CoopUiAction,
    /// When set, right-clicking anywhere inside `area` opens the agent's action menu.
    pub context_agent_handle: Option<String>,
}
