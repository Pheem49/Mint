use super::*;

pub(super) fn is_reachable(host: &str, port: u16) -> bool {
    use std::net::{TcpStream, ToSocketAddrs};
    use std::time::Duration;
    (host, port)
        .to_socket_addrs()
        .ok()
        .and_then(|mut addrs| addrs.next())
        .is_some_and(|addr| TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok())
}

struct CompanionService {
    name: &'static str,
    host: &'static str,
    port: u16,
    mcp_key: &'static str,
    setup_doc: &'static str,
}

const COMPANION_SERVICES: &[CompanionService] = &[
    CompanionService {
        name: "n8n",
        host: "127.0.0.1",
        port: 5678,
        mcp_key: "n8n",
        setup_doc: "docs/N8N_INTEGRATION.md",
    },
    CompanionService {
        name: "SurfSense",
        host: "127.0.0.1",
        port: 3929,
        mcp_key: "surfsense",
        setup_doc: "docs/SURFSENSE_INTEGRATION.md",
    },
];

/// Flash a small inline status panel for the companion services (n8n, Mint
/// Notebook, ...) instead of printing a wall of warning text — reuses the
/// same "inline ratatui `Terminal`, draw once, `clear()` to finalize into
/// scrollback" pattern `picker.rs` uses for `/mcp` and `/models`, just
/// without the interactive redraw loop since there's nothing to select here.
pub(super) fn render_companion_status_panel() {
    use ansi_to_tui::IntoText;
    use crossterm::tty::IsTty;

    let mcp_servers = crate::mcp::list().unwrap_or_default();
    let name_width = COMPANION_SERVICES
        .iter()
        .map(|s| s.name.len())
        .max()
        .unwrap_or(0);

    let mut lines = vec![format!("{BLUE}Companion Services{RESET}")];
    for service in COMPANION_SERVICES {
        let up = is_reachable(service.host, service.port);
        let (dot, color, status_label) = if up {
            ("●", MINT, "running")
        } else {
            ("○", DIM, "not running")
        };
        let mcp_connected = mcp_servers.contains_key(service.mcp_key);
        let mcp_label = if mcp_connected {
            format!("{MINT}MCP: connected{RESET}")
        } else {
            format!("{DIM}MCP: not configured{RESET}")
        };
        lines.push(format!(
            "  {color}{dot}{RESET} {:<name_width$}  {color}{status_label:<11}{RESET} {mcp_label}",
            service.name
        ));
        if !up || !mcp_connected {
            lines.push(format!("      {DIM}setup: {}{RESET}", service.setup_doc));
        }
    }
    let text = lines.join("\n");

    if !io::stdout().is_tty() {
        println!("{text}\n");
        return;
    }

    let height = (lines.len() as u16).saturating_add(1);
    let backend = ratatui::backend::CrosstermBackend::new(io::stdout());
    let terminal = agent::with_raw_mode_for_cursor_query(move || {
        ratatui::Terminal::with_options(
            backend,
            ratatui::TerminalOptions {
                viewport: ratatui::Viewport::Inline(height),
            },
        )
    });
    let Ok(mut terminal) = terminal else {
        println!("{text}\n");
        return;
    };
    if let Ok(rendered) = text.into_text() {
        let _ = terminal.draw(|frame| {
            let area = frame.area();
            frame.render_widget(ratatui::widgets::Paragraph::new(rendered), area);
        });
    }
    let _ = terminal.clear();
    println!();
}


