//! External-system bridges: messaging platforms, MCP servers, OAuth
//! providers, native plugins, and git hooks.

pub mod bridge_health;
pub mod channels;
pub mod hooks;
pub mod mcp;
pub mod mcp_result;
pub mod oauth;
pub mod plugins;
pub mod remote_session;
pub mod webhooks;
