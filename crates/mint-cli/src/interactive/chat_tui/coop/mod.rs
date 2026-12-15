//! Dedicated Co-op TUI sub-module: domain view state, mouse hit-testing,
//! responsive layout, and Ratatui rendering for the Co-op workspace.

pub(crate) mod mouse;
pub(crate) mod render;
pub(crate) mod state;

pub(crate) use mouse::{
    action_to_slash_command, resolve_coop_hover, resolve_coop_left_click, resolve_coop_right_click,
};
pub(crate) use render::{
    coop_panel_layout, render_coop_footer, render_coop_header, render_coop_team_panel,
};
pub(crate) use state::{CoopClickTarget, CoopMemberBadge, CoopUiAction, CoopViewContext};
