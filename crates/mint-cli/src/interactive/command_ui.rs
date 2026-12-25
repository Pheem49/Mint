//! CommandUi abstraction for slash commands and skill interaction.
//! Provides unified interaction for FullScreen (Ratatui TUI) and Classic (stdout/stdin) modes.

use super::chat_tui::{ChatTui, ChatViewState, TuiHandle};
use crate::{DIM, ERROR, RESET};
use anyhow::Result;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone)]
pub struct ChoiceItem {
    pub label: String,
    pub description: Option<String>,
    pub value: String,
}

impl ChoiceItem {
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            description: None,
            value: value.into(),
        }
    }

    pub fn with_description(
        label: impl Into<String>,
        description: impl Into<String>,
        value: impl Into<String>,
    ) -> Self {
        Self {
            label: label.into(),
            description: Some(description.into()),
            value: value.into(),
        }
    }
}

pub trait CommandUi {
    fn push_notice_str(&mut self, text: &str);
    fn push_command_output_str(&mut self, text: &str);
    fn push_release_notes(&mut self, notes: &str) {
        self.push_command_output(notes);
    }
    #[allow(dead_code)]
    fn push_plan(&mut self, plan: &str) {
        self.push_command_output(plan);
    }
    fn set_status(&mut self, lines: Vec<String>);
    fn clear_status(&mut self);
    fn open_thought_viewer(&mut self) -> Result<()> {
        Ok(())
    }
    fn prompt_choice(
        &mut self,
        title: &str,
        body: &str,
        options: &[ChoiceItem],
    ) -> Result<Option<usize>>;
    fn prompt_theme(&mut self, _current: usize) -> Result<Option<usize>> {
        self.prompt_choice(
            "Theme",
            "Choose the text style that looks best with your terminal",
            &[
                ChoiceItem::new("Auto (match terminal)", "system"),
                ChoiceItem::new("Dark mode", "dark"),
                ChoiceItem::new("Light mode", "light"),
            ],
        )
    }
    fn set_theme(&mut self, _theme: crate::terminal_theme::TuiTheme) {}
    fn prompt_resume_picker(
        &mut self,
        sessions: Vec<mint_core::ChatSession>,
        _current_dir: &std::path::Path,
        _current_branch: Option<String>,
        _active_chat_id: &str,
    ) -> Result<Option<String>> {
        let options: Vec<ChoiceItem> = sessions
            .iter()
            .map(|session| ChoiceItem::new(session.title.clone(), session.id.clone()))
            .collect();
        match self.prompt_choice("Resume Session", "Type to search", &options)? {
            Some(index) => Ok(options.get(index).map(|item| item.value.clone())),
            None => Ok(None),
        }
    }
    #[allow(dead_code)]
    fn prompt_multi_choice(
        &mut self,
        title: &str,
        body: &str,
        options: &[ChoiceItem],
    ) -> Result<Option<Vec<usize>>>;
    fn prompt_text(
        &mut self,
        title: &str,
        body: &str,
        initial: Option<&str>,
    ) -> Result<Option<String>>;
    fn prompt_confirm(&mut self, question: &str, default: bool) -> Result<bool>;
    fn prompt_onboard(&mut self, _config: &mut mint_core::MintConfig) -> Result<bool> {
        Ok(false)
    }
    fn show_usage_popup(
        &mut self,
        _config: &mint_core::MintConfig,
        _tab: super::chat_tui::UsagePopupTab,
        _days: u32,
        _force_refresh: bool,
    ) -> Result<bool> {
        Ok(false)
    }
    fn show_auth_popup(&mut self, _config: &mut mint_core::MintConfig) -> Result<bool> {
        Ok(false)
    }
    fn show_models_popup(
        &mut self,
        _config: &mut mint_core::MintConfig,
        _initial_provider: Option<&str>,
    ) -> Result<Option<Option<String>>> {
        // None = unsupported (fall back to legacy / core slash handler)
        Ok(None)
    }
    fn pick_model_popup(
        &mut self,
        _config: &mut mint_core::MintConfig,
        _title: &str,
        _initial_provider: Option<&str>,
        _current_model: Option<&str>,
    ) -> Result<Option<Option<super::chat_tui::ModelsPopupSelection>>> {
        // None = unsupported (Classic CLI falls back to provider + model prompts)
        Ok(None)
    }
    fn show_memory_popup(
        &mut self,
        _config: &mut mint_core::MintConfig,
        _workspace_dir: &std::path::Path,
        _tab: super::chat_tui::MemoryPopupTab,
    ) -> Result<bool> {
        Ok(false)
    }
    fn prompt_skill_activation(
        &mut self,
        skill: &mint_core::LearnedSkill,
        location_label: &str,
        task: Option<&str>,
        workspace_dir: Option<&std::path::Path>,
    ) -> Result<bool> {
        let stripped = mint_core::skills::strip_skill_frontmatter(&skill.content);
        let summary = super::chat_tui::resolve_skill_summary(skill, stripped);
        let path = super::chat_tui::format_skill_display_path(&skill.source_path, workspace_dir);
        let mut preview = format!("Skill: {} [{location_label}]", skill.name);
        if !path.is_empty() {
            preview.push_str(&format!(" ({path})"));
        }
        if !summary.is_empty() {
            preview.push_str(&format!("\n{summary}"));
        }
        if let Some(t) = task.map(str::trim).filter(|t| !t.is_empty()) {
            preview.push_str(&format!("\nTask: {t}"));
        }
        self.push_notice(preview);
        self.prompt_confirm(&format!("Activate skill '{}'?", skill.name), true)
    }
    fn report_error(&mut self, error: &anyhow::Error);
    fn clear_transcript(&mut self) {}
    fn reload_transcript(&mut self, _chat_id: &str, _workspace: &std::path::Path) {}
    fn set_coop_banner(&mut self, _banner: Option<String>) {}
    fn set_coop_context(&mut self, _ctx: Option<super::chat_tui::CoopViewContext>) {}
    fn set_coop_mentions(&mut self, _mentions: Vec<(String, String)>) {}
    fn push_coop_message(&mut self, header: &str, _color_hex: &str, content: &str) {
        self.push_command_output_str(&format!("[{header}]\n{content}"));
    }
}

pub trait CommandUiExt {
    fn push_notice(&mut self, text: impl AsRef<str>);
    fn push_command_output(&mut self, text: impl AsRef<str>);
}

impl<T: ?Sized + CommandUi> CommandUiExt for T {
    fn push_notice(&mut self, text: impl AsRef<str>) {
        self.push_notice_str(text.as_ref());
    }
    fn push_command_output(&mut self, text: impl AsRef<str>) {
        self.push_command_output_str(text.as_ref());
    }
}

pub struct FullScreenCommandUi<'a> {
    terminal: &'a mut ChatTui,
    state: &'a Arc<Mutex<ChatViewState>>,
    handle: &'a TuiHandle,
}

impl<'a> FullScreenCommandUi<'a> {
    pub fn new(
        terminal: &'a mut ChatTui,
        state: &'a Arc<Mutex<ChatViewState>>,
        handle: &'a TuiHandle,
    ) -> Self {
        Self {
            terminal,
            state,
            handle,
        }
    }
}

impl CommandUi for FullScreenCommandUi<'_> {
    fn prompt_theme(&mut self, current: usize) -> Result<Option<usize>> {
        self.terminal.prompt_theme(self.handle, current)
    }
    fn show_usage_popup(
        &mut self,
        config: &mint_core::MintConfig,
        tab: super::chat_tui::UsagePopupTab,
        days: u32,
        force_refresh: bool,
    ) -> Result<bool> {
        self.terminal
            .show_usage_popup(self.handle, config.clone(), tab, days, force_refresh)?;
        Ok(true)
    }
    fn show_auth_popup(&mut self, config: &mut mint_core::MintConfig) -> Result<bool> {
        self.terminal.show_auth_popup(self.handle, config)?;
        Ok(true)
    }
    fn show_models_popup(
        &mut self,
        config: &mut mint_core::MintConfig,
        initial_provider: Option<&str>,
    ) -> Result<Option<Option<String>>> {
        let applied = self
            .terminal
            .show_models_popup(self.handle, config, initial_provider)?;
        Ok(Some(applied))
    }
    fn pick_model_popup(
        &mut self,
        config: &mut mint_core::MintConfig,
        title: &str,
        initial_provider: Option<&str>,
        current_model: Option<&str>,
    ) -> Result<Option<Option<super::chat_tui::ModelsPopupSelection>>> {
        let picked = self.terminal.pick_model_popup(
            self.handle,
            config,
            title,
            initial_provider,
            current_model,
        )?;
        Ok(Some(picked))
    }
    fn show_memory_popup(
        &mut self,
        config: &mut mint_core::MintConfig,
        workspace_dir: &std::path::Path,
        tab: super::chat_tui::MemoryPopupTab,
    ) -> Result<bool> {
        self.terminal
            .show_memory_popup(self.handle, config, workspace_dir, tab)?;
        Ok(true)
    }
    fn prompt_skill_activation(
        &mut self,
        skill: &mint_core::LearnedSkill,
        location_label: &str,
        task: Option<&str>,
        workspace_dir: Option<&std::path::Path>,
    ) -> Result<bool> {
        self.terminal.show_skill_popup(
            self.handle,
            skill.clone(),
            location_label.to_string(),
            task.map(str::to_owned),
            workspace_dir,
        )
    }

    fn set_theme(&mut self, theme: crate::terminal_theme::TuiTheme) {
        if let Ok(mut state) = self.state.lock() {
            state.theme = theme;
        }
    }

    fn push_notice_str(&mut self, text: &str) {
        self.handle.push_notice(text);
    }

    fn push_command_output_str(&mut self, text: &str) {
        self.handle.push_command(text);
    }

    fn push_release_notes(&mut self, notes: &str) {
        self.handle.push_release_notes(notes);
    }

    fn push_plan(&mut self, plan: &str) {
        self.handle.push_plan(plan);
    }

    fn set_status(&mut self, lines: Vec<String>) {
        self.handle.set_status(lines);
    }

    fn clear_status(&mut self) {
        self.handle.clear_status();
    }

    fn prompt_choice(
        &mut self,
        title: &str,
        body: &str,
        options: &[ChoiceItem],
    ) -> Result<Option<usize>> {
        let labels = options
            .iter()
            .map(|opt| match &opt.description {
                Some(desc) => format!("{} — {desc}", opt.label),
                None => opt.label.clone(),
            })
            .collect::<Vec<_>>();
        self.terminal
            .prompt_choice(self.handle, title, body, labels)
    }

    fn prompt_resume_picker(
        &mut self,
        sessions: Vec<mint_core::ChatSession>,
        current_dir: &std::path::Path,
        current_branch: Option<String>,
        active_chat_id: &str,
    ) -> Result<Option<String>> {
        let selected = self.terminal.prompt_resume_picker(
            self.handle,
            sessions.clone(),
            current_dir,
            current_branch,
            active_chat_id,
        )?;
        Ok(selected.and_then(|index| sessions.get(index).map(|session| session.id.clone())))
    }

    fn prompt_multi_choice(
        &mut self,
        title: &str,
        body: &str,
        options: &[ChoiceItem],
    ) -> Result<Option<Vec<usize>>> {
        let labels = options
            .iter()
            .map(|opt| match &opt.description {
                Some(desc) => format!("{} — {desc}", opt.label),
                None => opt.label.clone(),
            })
            .collect::<Vec<_>>();
        self.terminal
            .prompt_multi_choice(self.handle, title, body, labels)
    }

    fn prompt_text(
        &mut self,
        title: &str,
        body: &str,
        initial: Option<&str>,
    ) -> Result<Option<String>> {
        self.terminal.prompt_text(self.handle, title, body, initial)
    }

    fn prompt_confirm(&mut self, question: &str, _default: bool) -> Result<bool> {
        let options = vec![ChoiceItem::new("Yes", "yes"), ChoiceItem::new("No", "no")];
        match self.prompt_choice(question, "", &options)? {
            Some(idx) => Ok(idx == 0),
            None => Ok(false),
        }
    }

    fn prompt_onboard(&mut self, config: &mut mint_core::MintConfig) -> Result<bool> {
        self.terminal.run_onboard_wizard(config)
    }

    fn report_error(&mut self, error: &anyhow::Error) {
        self.handle.push_notice(format!("Error: {error}"));
    }

    fn clear_transcript(&mut self) {
        if let Ok(mut state) = self.state.lock() {
            state.clear_transcript();
        }
    }

    fn open_thought_viewer(&mut self) -> Result<()> {
        if let Ok(mut state) = self.state.lock() {
            state.open_thought_modal();
        }
        Ok(())
    }

    fn reload_transcript(&mut self, chat_id: &str, workspace: &std::path::Path) {
        if let Ok(mut state) = self.state.lock() {
            state.reload_transcript(chat_id, workspace);
        }
    }

    fn set_coop_banner(&mut self, banner: Option<String>) {
        self.handle.set_coop_banner(banner);
    }

    fn set_coop_context(&mut self, ctx: Option<super::chat_tui::CoopViewContext>) {
        self.handle.set_coop_context(ctx);
    }

    fn set_coop_mentions(&mut self, mentions: Vec<(String, String)>) {
        self.handle.set_coop_mentions(mentions);
    }

    fn push_coop_message(&mut self, header: &str, color_hex: &str, content: &str) {
        self.handle
            .push_coop_message(header.to_string(), color_hex, content.to_string());
    }
}

#[derive(Default)]
pub struct ClassicCommandUi;

impl ClassicCommandUi {
    pub fn new() -> Self {
        Self
    }
}

impl CommandUi for ClassicCommandUi {
    fn open_thought_viewer(&mut self) -> Result<()> {
        if let Some(record) = crate::interactive::get_last_thought() {
            let _ = crate::interactive::show_thought_viewer(&record.thought, &record.elapsed_str);
        } else {
            self.push_notice_str("No recent thought process recorded for this turn.");
        }
        Ok(())
    }

    fn prompt_resume_picker(
        &mut self,
        _sessions: Vec<mint_core::ChatSession>,
        current_dir: &std::path::Path,
        _current_branch: Option<String>,
        active_chat_id: &str,
    ) -> Result<Option<String>> {
        crate::interactive::prompt_resume_session_picker(current_dir, active_chat_id)
    }

    fn push_notice_str(&mut self, text: &str) {
        println!("{DIM}{text}{RESET}");
    }

    fn push_command_output_str(&mut self, text: &str) {
        println!("{text}");
    }

    fn set_status(&mut self, lines: Vec<String>) {
        if !lines.is_empty() {
            println!("{DIM}[Status] {}{RESET}", lines.join(" · "));
        }
    }

    fn clear_status(&mut self) {}

    fn prompt_choice(
        &mut self,
        title: &str,
        _body: &str,
        options: &[ChoiceItem],
    ) -> Result<Option<usize>> {
        let labels = options
            .iter()
            .map(|opt| match &opt.description {
                Some(desc) => format!("{} — {desc}", opt.label),
                None => opt.label.clone(),
            })
            .collect::<Vec<_>>();
        let default_val = labels.first().map(|s| s.as_str()).unwrap_or("");
        match crate::interactive::prompt_interactive_select(title, &labels, default_val) {
            Ok(Some(choice)) => Ok(labels.iter().position(|l| l == &choice)),
            Ok(None) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn prompt_multi_choice(
        &mut self,
        title: &str,
        _body: &str,
        options: &[ChoiceItem],
    ) -> Result<Option<Vec<usize>>> {
        use std::io::Write;
        if options.is_empty() {
            return Ok(Some(Vec::new()));
        }
        println!(
            "\n{}{title}{}",
            crate::terminal_theme::ANSI_ACCENT,
            crate::terminal_theme::ANSI_RESET
        );
        for (i, opt) in options.iter().enumerate() {
            if let Some(desc) = &opt.description {
                println!("  [{}] {} — \x1b[90m{desc}\x1b[0m", i + 1, opt.label);
            } else {
                println!("  [{}] {}", i + 1, opt.label);
            }
        }
        print!("Enter comma-separated numbers (or press Enter to cancel): ");
        std::io::stdout().flush()?;
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let indices = trimmed
            .split(',')
            .filter_map(|s| s.trim().parse::<usize>().ok())
            .filter(|&num| num >= 1 && num <= options.len())
            .map(|num| num - 1)
            .collect();
        Ok(Some(indices))
    }

    fn prompt_text(
        &mut self,
        title: &str,
        body: &str,
        initial: Option<&str>,
    ) -> Result<Option<String>> {
        use std::io::Write;
        let prompt = if body.is_empty() { title } else { body };
        if let Some(init) = initial {
            print!("{prompt} [{init}]: ");
        } else {
            print!("{prompt}: ");
        }
        std::io::stdout().flush()?;
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            Ok(initial.map(str::to_string))
        } else {
            Ok(Some(trimmed.to_string()))
        }
    }

    fn prompt_confirm(&mut self, question: &str, default: bool) -> Result<bool> {
        let suffix = if default { "[Y/n]" } else { "[y/N]" };
        crate::interactive::confirm(&format!("{question} {suffix} "))
    }

    fn prompt_onboard(&mut self, config: &mut mint_core::MintConfig) -> Result<bool> {
        let mut wizard = crate::onboard::OnboardWizard::new(config.clone());
        crossterm::terminal::enable_raw_mode()?;
        let mut stdout = std::io::stdout();
        let _ = crossterm::execute!(
            stdout,
            crossterm::terminal::EnterAlternateScreen,
            crossterm::cursor::Hide
        );
        let backend = ratatui::backend::CrosstermBackend::new(stdout);
        let mut terminal = ratatui::Terminal::new(backend)?;

        let outcome = wizard.run_with_terminal(&mut terminal);

        let _ = crossterm::terminal::disable_raw_mode();
        let mut stdout = std::io::stdout();
        let _ = crossterm::execute!(
            stdout,
            crossterm::terminal::LeaveAlternateScreen,
            crossterm::cursor::Show
        );

        match outcome? {
            crate::onboard::OnboardOutcome::SavedAndLaunch
            | crate::onboard::OnboardOutcome::SavedAndExit => {
                *config = wizard.take_config();
                Ok(true)
            }
            crate::onboard::OnboardOutcome::Cancelled => Ok(false),
        }
    }

    fn report_error(&mut self, error: &anyhow::Error) {
        eprintln!("{ERROR}Error:{RESET} {error}");
    }
}

#[allow(dead_code)]
#[derive(Default, Debug)]
pub struct MockCommandUi {
    pub notices: Vec<String>,
    pub command_outputs: Vec<String>,
    pub release_notes: Vec<String>,
    pub plans: Vec<String>,
    pub status: Vec<String>,
    pub choice_answers: Vec<Option<usize>>,
    pub text_answers: Vec<Option<String>>,
    pub confirm_answers: Vec<bool>,
}

#[allow(dead_code)]
impl MockCommandUi {
    pub fn new() -> Self {
        Self::default()
    }
}

impl CommandUi for MockCommandUi {
    fn push_notice_str(&mut self, text: &str) {
        self.notices.push(text.to_string());
    }

    fn push_command_output_str(&mut self, text: &str) {
        self.command_outputs.push(text.to_string());
    }

    fn push_release_notes(&mut self, notes: &str) {
        self.release_notes.push(notes.to_string());
    }

    fn push_plan(&mut self, plan: &str) {
        self.plans.push(plan.to_string());
        self.command_outputs.push(plan.to_string());
    }

    fn set_status(&mut self, lines: Vec<String>) {
        self.status = lines;
    }

    fn clear_status(&mut self) {
        self.status.clear();
    }

    fn prompt_choice(
        &mut self,
        _title: &str,
        _body: &str,
        _options: &[ChoiceItem],
    ) -> Result<Option<usize>> {
        if !self.choice_answers.is_empty() {
            Ok(self.choice_answers.remove(0))
        } else {
            Ok(None)
        }
    }

    fn prompt_multi_choice(
        &mut self,
        _title: &str,
        _body: &str,
        _options: &[ChoiceItem],
    ) -> Result<Option<Vec<usize>>> {
        Ok(None)
    }

    fn prompt_text(
        &mut self,
        _title: &str,
        _body: &str,
        _initial: Option<&str>,
    ) -> Result<Option<String>> {
        if !self.text_answers.is_empty() {
            Ok(self.text_answers.remove(0))
        } else {
            Ok(None)
        }
    }

    fn prompt_confirm(&mut self, _question: &str, _default: bool) -> Result<bool> {
        if !self.confirm_answers.is_empty() {
            Ok(self.confirm_answers.remove(0))
        } else {
            Ok(true)
        }
    }

    fn report_error(&mut self, error: &anyhow::Error) {
        self.notices.push(format!("Error: {error}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mock_command_ui_flow() {
        let mut ui = MockCommandUi::new();
        ui.push_notice("Notice 1");
        ui.push_command_output("Output 1");
        assert_eq!(ui.notices, vec!["Notice 1"]);
        assert_eq!(ui.command_outputs, vec!["Output 1"]);

        ui.choice_answers.push(Some(2));
        let choice = ui.prompt_choice("Select", "Body", &[]).unwrap();
        assert_eq!(choice, Some(2));

        ui.text_answers.push(Some("hello".into()));
        let text = ui.prompt_text("Input", "Body", None).unwrap();
        assert_eq!(text, Some("hello".into()));

        ui.confirm_answers.push(false);
        let confirmed = ui.prompt_confirm("Confirm?", true).unwrap();
        assert!(!confirmed);
    }
}
