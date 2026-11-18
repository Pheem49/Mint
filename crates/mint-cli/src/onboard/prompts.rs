use super::*;

pub(super) fn make_text_field(
    id: &'static str,
    service_key: &'static str,
    service_name: &'static str,
    label: &'static str,
    hint: &'static str,
    value: String,
    is_secret: bool,
) -> FormField {
    FormField {
        id,
        service_key,
        service_name,
        label,
        hint,
        value,
        is_secret,
        show_secret: !is_secret,
        field_type: FieldType::Text,
        custom_value: String::new(),
        is_custom: false,
    }
}

pub(super) fn make_choice_field(
    id: &'static str,
    service_key: &'static str,
    service_name: &'static str,
    label: &'static str,
    hint: &'static str,
    current_val: &str,
    mut presets: Vec<String>,
) -> FormField {
    if !presets.iter().any(|m| m == "Custom model...") {
        presets.push("Custom model...".to_string());
    }
    let (selected, is_custom, custom_value) = if current_val.is_empty() {
        (0, false, String::new())
    } else if let Some(pos) = presets.iter().position(|m| m == current_val) {
        (pos, false, String::new())
    } else {
        (
            presets.len().saturating_sub(1),
            true,
            current_val.to_string(),
        )
    };

    let initial_val = if is_custom {
        custom_value.clone()
    } else {
        presets.get(selected).cloned().unwrap_or_default()
    };

    FormField {
        id,
        service_key,
        service_name,
        label,
        hint,
        value: initial_val,
        is_secret: false,
        show_secret: true,
        field_type: FieldType::Choice {
            options: presets,
            selected,
        },
        custom_value,
        is_custom,
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Wizard State & Engine
// ─────────────────────────────────────────────────────────────────────────────


pub(crate) fn prompt_choice(label: &str, options: &[String], default_idx: usize) -> Result<String> {
    let mut cursor = default_idx.min(options.len().saturating_sub(1));

    println!("{}", label);
    println!("  \x1b[90m[Keyboard Controls: ↑/↓: Navigate | Enter: Select]\x1b[0m");
    print_select_options(options, cursor);
    enable_raw_mode()?;

    loop {
        match event::poll(std::time::Duration::from_millis(100)) {
            Ok(true) => {
                if let Event::Key(key_event) = event::read()?
                    && key_event.kind == event::KeyEventKind::Press
                {
                    let is_ctrl_c = matches!(key_event.code, KeyCode::Char('c'))
                        && key_event
                            .modifiers
                            .contains(crossterm::event::KeyModifiers::CONTROL);
                    if is_ctrl_c {
                        disable_raw_mode()?;
                        println!("\n\x1b[31mCancelled.\x1b[0m");
                        bail!("cancelled");
                    }

                    match key_event.code {
                        KeyCode::Up => {
                            cursor = if cursor > 0 {
                                cursor - 1
                            } else {
                                options.len() - 1
                            };
                            disable_raw_mode()?;
                            print!("\x1b[{}A\x1b[J", options.len());
                            print_select_options(options, cursor);
                            enable_raw_mode()?;
                        }
                        KeyCode::Down => {
                            cursor = if cursor < options.len() - 1 {
                                cursor + 1
                            } else {
                                0
                            };
                            disable_raw_mode()?;
                            print!("\x1b[{}A\x1b[J", options.len());
                            print_select_options(options, cursor);
                            enable_raw_mode()?;
                        }
                        KeyCode::Enter => {
                            disable_raw_mode()?;
                            println!();
                            return Ok(options[cursor].clone());
                        }
                        _ => {}
                    }
                }
            }
            Ok(false) => {}
            Err(error) => {
                disable_raw_mode()?;
                return Err(error.into());
            }
        }
    }
}

/// Backward-compatible prompt input used by `cron_wizard.rs` and `subagent_wizard.rs`.
pub(crate) fn prompt_input(label: &str, default: Option<&str>) -> Result<String> {
    print!("{}", label);
    if let Some(d) = default
        && !d.is_empty()
    {
        print!(" [\x1b[90m{}\x1b[0m]", d);
    }
    print!(": ");
    io::stdout().flush()?;

    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    let trimmed = input.trim();
    if trimmed.is_empty()
        && let Some(d) = default
    {
        return Ok(d.to_string());
    }
    Ok(trimmed.to_string())
}

pub(crate) fn print_select_options(options: &[String], cursor: usize) {
    for (i, option) in options.iter().enumerate() {
        if i == cursor {
            println!(
                "  \x1b[38;2;96;165;250m❯\x1b[0m \x1b[38;2;96;165;250m{}\x1b[0m",
                option
            );
        } else {
            println!("    {}", option);
        }
    }
    let _ = io::stdout().flush();
}
