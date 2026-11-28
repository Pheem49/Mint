use crate::MintConfig;

use super::models;
use super::render::{md_heading, md_list};
use super::{SlashChoice, SlashEffect, SlashResponse, error, message};

pub(super) fn cmd_models(rest: &str, config: &mut MintConfig) -> SlashResponse {
    if rest.is_empty() {
        let providers = config.available_providers();
        if providers.is_empty() {
            return error("No providers are configured — add an API key in Settings first.");
        }
        return SlashResponse::NeedsChoice {
            command: "/models".into(),
            title: "Select AI provider".into(),
            options: providers
                .into_iter()
                .map(|p| SlashChoice {
                    label: p.clone(),
                    value: p,
                })
                .collect(),
        };
    }
    // `/models <provider>` (optionally `<provider> <model>` or `<provider>/<model>`).
    let (provider, model) = match rest.split_once(['/', ' ']) {
        Some((p, m)) => (p.trim(), Some(m.trim()).filter(|m| !m.is_empty())),
        None => (rest.trim(), None),
    };

    // Provider given but no model yet — offer the model picker when we know one.
    if model.is_none() {
        let options = models::model_options_for_provider(config, provider);
        if !options.is_empty() {
            let mut choices: Vec<SlashChoice> = options
                .into_iter()
                .map(|m| {
                    let label = if models::is_free_model(&m) {
                        format!("{m} [FREE]")
                    } else {
                        m.clone()
                    };
                    SlashChoice { label, value: m }
                })
                .collect();
            choices.push(SlashChoice {
                label: "[Custom] Enter custom model ID...".into(),
                value: "__action:custom".into(),
            });
            return SlashResponse::NeedsChoice {
                command: format!("/models {provider}"),
                title: format!("Select {provider} model"),
                options: choices,
            };
        }
    }

    let was = (
        config.ai_provider.clone(),
        config.active_model().to_string(),
    );

    // Mutate the config in place and let the caller persist (via the
    // `ConfigChanged` effect) — deliberately NOT `config.set_active_model`,
    // which writes `save_config` to the real config path as a hidden side
    // effect (that made an engine unit test overwrite a user's config once).
    set_active_provider_model(config, provider, model);

    let display = format!(
        "{} • {}",
        models::provider_display_name(config, &config.ai_provider),
        config.active_model()
    );

    // Log a `provider_change` row into the shared "cli" conversation when the
    // active model actually changed, so the other surface picks it up (CLI via
    // live_sync, GUI via its conversation refresh) and renders the same chip —
    // this is the cross-surface sync the old `set_active_model` used to do.
    // Skipped under `cfg!(test)`: `MemoryStore::open_default()` resolves to the
    // real user data dir with no test-scoped override, so without this guard
    // every `cmd_models` test run leaves a junk row in the developer's own chat
    // (same reasoning as `cron::store`'s `ensure_named_chat_session` guard).
    if !cfg!(test)
        && was
            != (
                config.ai_provider.clone(),
                config.active_model().to_string(),
            )
    {
        if let Ok(memory) = crate::MemoryStore::open_default() {
            let _ = memory.add_interaction_for_chat_with_fallback(
                crate::CHAT_CLI_ID,
                &display,
                "",
                "system",
                "provider_change",
                None,
            );
        }
    }

    SlashResponse::Applied {
        // No Markdown body: the `provider_change` chip is the feedback on both
        // surfaces (see the `ProviderChanged` handling in each host).
        markdown: String::new(),
        effects: vec![
            SlashEffect::ConfigChanged,
            SlashEffect::ProviderChanged { display },
        ],
    }
}

fn temperature_presets_choice(
    command: String,
    provider: &str,
    model: &str,
    config: &MintConfig,
) -> SlashResponse {
    let smart = config.resolved_temperature_for_model(provider, model);
    SlashResponse::NeedsChoice {
        command,
        title: format!("Select temperature for {model}"),
        options: vec![
            SlashChoice {
                label: format!("Auto (Smart Default: {smart:.2})"),
                value: "default".into(),
            },
            SlashChoice {
                label: "0.0 — Deterministic / Exact math & analysis".into(),
                value: "0.0".into(),
            },
            SlashChoice {
                label: "0.1 — Codestral / Strict code completion".into(),
                value: "0.1".into(),
            },
            SlashChoice {
                label: "0.2 — Standard coding & agentic tools".into(),
                value: "0.2".into(),
            },
            SlashChoice {
                label: "0.4 — Balanced coding & conversation".into(),
                value: "0.4".into(),
            },
            SlashChoice {
                label: "0.6 — DeepSeek / Reasoning default".into(),
                value: "0.6".into(),
            },
            SlashChoice {
                label: "0.8 — Creative reasoning & drafting".into(),
                value: "0.8".into(),
            },
            SlashChoice {
                label: "1.0 — Highly creative / brainstorming".into(),
                value: "1.0".into(),
            },
        ],
    }
}

fn cmd_temperature_status(config: &MintConfig) -> SlashResponse {
    let active_provider = &config.ai_provider;
    let active_model = config.active_model();
    let resolved = config.resolved_temperature();

    let active_status = if !config.is_temperature_supported() {
        format!("Auto (Omitted — reasoning model `{active_model}` rejects temperature)")
    } else if let Some(custom) = config.model_temperatures.get(active_model) {
        format!("Custom `{custom:.2}` (effective: `{resolved:.2}`)")
    } else if let Some(global) = config.temperature {
        format!("Custom global `{global:.2}` (effective: `{resolved:.2}`)")
    } else {
        let model_lower = active_model.to_ascii_lowercase();
        let prov_lower = active_provider.to_ascii_lowercase();
        let is_reasoning = prov_lower == "deepseek"
            || model_lower.contains("deepseek")
            || model_lower.contains("qwq")
            || model_lower.contains("thinking")
            || model_lower.contains("reasoner")
            || model_lower.contains("r1");
        if is_reasoning {
            format!(
                "Auto `{resolved:.2}` (smart default for DeepSeek / Reasoning models to prevent loops)"
            )
        } else if model_lower.contains("codestral") {
            format!("Auto `{resolved:.2}` (smart default for pure code completion)")
        } else {
            format!("Auto `{resolved:.2}` (smart default for coding & tool calling)")
        }
    };

    let mut md = format!(
        "🌡️ **Model Temperature Status**\n\n\
         - **Active Provider**: `{active_provider}`\n\
         - **Active Model**: `{active_model}`\n\
         - **Effective Temperature**: {active_status}\n\n"
    );

    if config.model_temperatures.is_empty() {
        md.push_str(
            "*No custom per-model temperatures configured. All models use smart defaults.*\n\n",
        );
    } else {
        md.push_str("#### Configured Per-Model Overrides\n\n");
        md.push_str("| Model | Temperature |\n| :--- | :--- |\n");
        let mut sorted: Vec<_> = config.model_temperatures.iter().collect();
        sorted.sort_by_key(|(m, _)| (*m).to_ascii_lowercase());
        for (m, t) in sorted {
            md.push_str(&format!("| `{m}` | `{t:.2}` |\n"));
        }
        md.push('\n');
    }

    md.push_str(
        "**Usage:**\n\
         - `/temperature` — interactive provider & model picker\n\
         - `/temperature <0.0-2.0>` — set temperature for active model\n\
         - `/temperature <model> <0.0-2.0>` — set temperature for specific model\n\
         - `/temperature default` — reset active model to smart default\n\
         - `/temperature <model> default` — reset specific model",
    );

    message(md)
}

fn capitalize_effort(s: &str) -> String {
    if s == "extra_high" {
        return "Extra High".into();
    }
    let mut c = s.chars();
    match c.next() {
        None => String::new(),
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
    }
}

pub(super) fn cmd_thinking(rest: &str, config: &mut MintConfig) -> SlashResponse {
    let model = config.active_model().to_string();
    let supported = config.is_thinking_supported();
    let has_native = MintConfig::has_native_thinking_api(&config.ai_provider, &model);
    let mode_desc = if !supported {
        "Non-text model (image/audio/embedding)"
    } else if has_native {
        "Native Reasoning API"
    } else {
        "Prompted CoT (<think>)"
    };
    let (current_enabled, current_effort) = config.resolved_thinking();
    let raw = rest.trim().to_ascii_lowercase();

    if !supported && raw != "off" && raw != "disable" && raw != "false" {
        return message(format!(
            "⚠️ **Thinking is not available for `{model}`**\n\n\
             `{model}` is classified as a non-text model (image/audio/embedding), which does not support Chain-of-Thought reasoning."
        ));
    }

    if raw.is_empty() {
        let status_label = if current_enabled {
            format!(
                "ON ({}, Effort: {})",
                mode_desc,
                capitalize_effort(current_effort)
            )
        } else {
            format!("OFF ({mode_desc})")
        };

        let mut choices = Vec::new();
        if current_enabled {
            choices.push(SlashChoice {
                label: "Turn Thinking OFF".into(),
                value: "off".into(),
            });
        } else {
            choices.push(SlashChoice {
                label: "Turn Thinking ON".into(),
                value: "on".into(),
            });
        }
        for eff in &["Low", "Medium", "High", "Extra High"] {
            let val = eff.to_ascii_lowercase().replace(' ', "_");
            let is_sel = current_enabled && current_effort.to_ascii_lowercase() == val;
            choices.push(SlashChoice {
                label: if is_sel {
                    format!("Effort: {eff} ✓")
                } else {
                    format!("Effort: {eff}")
                },
                value: val,
            });
        }

        return SlashResponse::NeedsChoice {
            command: "/thinking".into(),
            title: format!("🧠 Thinking Configuration ({model}): {status_label}"),
            options: choices,
        };
    }

    if raw == "status" {
        let status_label = if !supported {
            "⚠️ Thinking is **not supported** by the current active model.".to_string()
        } else if current_enabled {
            format!(
                "✅ Thinking is **ON** (Effort: **{}**, Mode: `{}`)",
                capitalize_effort(current_effort),
                mode_desc
            )
        } else {
            format!("⏸️ Thinking is **OFF** (Mode: `{mode_desc}`)")
        };
        return message(format!(
            "🧠 **Thinking Status**\n\n- Active Model: `{model}`\n- Supported: **{supported}** (`{mode_desc}`)\n- State: {status_label}\n\nUsage: `/thinking [on|off|low|medium|high|extra_high]`"
        ));
    }

    let parts: Vec<&str> = raw.split_whitespace().collect();
    let mut new_enabled = current_enabled;
    let mut new_effort = current_effort.to_string();

    for p in parts {
        match p {
            "on" | "enable" | "true" => new_enabled = true,
            "off" | "disable" | "false" => new_enabled = false,
            "low" => {
                new_effort = "low".into();
                new_enabled = true;
            }
            "medium" | "med" => {
                new_effort = "medium".into();
                new_enabled = true;
            }
            "high" => {
                new_effort = "high".into();
                new_enabled = true;
            }
            "extra_high" | "extra" | "extra-high" | "max" => {
                new_effort = "extra_high".into();
                new_enabled = true;
            }
            _ => {}
        }
    }

    config.set_model_thinking(&model, new_enabled, &new_effort);
    config.thinking_enabled = new_enabled;
    config.thinking_effort = new_effort.clone();

    let text = if new_enabled {
        format!(
            "🧠 Thinking **ON** for `{model}` (Effort: **{}**, Mode: `{}`).",
            capitalize_effort(&new_effort),
            mode_desc
        )
    } else {
        format!("🧠 Thinking **OFF** for `{model}`.")
    };

    SlashResponse::Applied {
        markdown: text,
        effects: vec![
            SlashEffect::ConfigChanged,
            SlashEffect::ThinkingChanged {
                enabled: new_enabled,
                effort: new_effort,
            },
        ],
    }
}

pub(super) fn cmd_temperature(rest: &str, config: &mut MintConfig) -> SlashResponse {
    let raw = rest.trim();
    if raw.is_empty() {
        let active_provider = config.ai_provider.clone();
        let active_model = config.active_model().to_string();
        let active_resolved = config.resolved_temperature();
        let is_custom =
            config.model_temperatures.contains_key(&active_model) || config.temperature.is_some();
        let current_tag = if is_custom {
            format!("Custom: {active_resolved:.2}")
        } else {
            format!("Auto: {active_resolved:.2}")
        };

        let mut options = Vec::new();
        // 1. Current active model shortcut
        options.push(SlashChoice {
            label: format!("Current: {active_provider}/{active_model} [{current_tag}]"),
            value: format!("{active_provider} {active_model}"),
        });

        // 2. Providers list
        let mut providers = config.available_providers();
        if !providers.contains(&active_provider) && !active_provider.is_empty() {
            providers.insert(0, active_provider.clone());
        }
        let standard_providers = [
            "anthropic",
            "openai",
            "gemini",
            "deepseek",
            "groq",
            "openrouter",
            "ollama",
        ];
        for sp in standard_providers {
            if !providers.contains(&sp.to_string()) {
                providers.push(sp.to_string());
            }
        }
        let mut seen = std::collections::HashSet::new();
        providers.retain(|p| seen.insert(p.clone()));

        for p in providers {
            options.push(SlashChoice {
                label: format!("Provider: {p}"),
                value: p,
            });
        }

        return SlashResponse::NeedsChoice {
            command: "/temperature".into(),
            title: "Select AI provider or active model for temperature".into(),
            options,
        };
    }

    let tokens: Vec<&str> = raw.split_whitespace().collect();

    if tokens.len() == 1 {
        let arg = tokens[0];
        if arg.eq_ignore_ascii_case("status") || arg.eq_ignore_ascii_case("list") {
            return cmd_temperature_status(config);
        }
        if arg.eq_ignore_ascii_case("default")
            || arg.eq_ignore_ascii_case("auto")
            || arg.eq_ignore_ascii_case("reset")
        {
            let active_model = config.active_model().to_string();
            config.set_model_temperature(&active_model, None);
            config.temperature = None;
            let resolved = config.resolved_temperature();
            return SlashResponse::Applied {
                markdown: format!(
                    "🌡️ Temperature for **{active_model}** reset to **Auto** (smart default `{resolved:.2}`)."
                ),
                effects: vec![SlashEffect::ConfigChanged],
            };
        }
        if let Ok(val) = arg.parse::<f64>() {
            if (0.0..=2.0).contains(&val) {
                let active_model = config.active_model().to_string();
                config.set_model_temperature(&active_model, Some(val));
                return SlashResponse::Applied {
                    markdown: format!("🌡️ Temperature for **{active_model}** set to **{val:.2}**."),
                    effects: vec![SlashEffect::ConfigChanged],
                };
            } else {
                return error("Temperature must be between 0.0 and 2.0 (e.g. `/temperature 0.6`).");
            }
        }

        // Check if arg is provider/model syntax (e.g. "deepseek/deepseek-chat")
        if let Some((p, m)) = arg.split_once('/') {
            if !p.is_empty() && !m.is_empty() {
                return temperature_presets_choice(format!("/temperature {p} {m}"), p, m, config);
            }
        }

        // Provider chosen — list models for this provider
        let options = models::model_options_for_provider(config, arg);
        if !options.is_empty() {
            return SlashResponse::NeedsChoice {
                command: format!("/temperature {arg}"),
                title: format!("Select {arg} model for temperature"),
                options: options
                    .into_iter()
                    .map(|m| {
                        let label = match config.model_temperatures.get(&m) {
                            Some(cust) => format!("{m} [Custom: {cust:.2}]"),
                            None => {
                                let smart = config.resolved_temperature_for_model(arg, &m);
                                format!("{m} [Auto: {smart:.2}]")
                            }
                        };
                        SlashChoice { label, value: m }
                    })
                    .collect(),
            };
        }

        // Single argument that wasn't a provider with known models — treat as a model name
        return temperature_presets_choice(
            format!("/temperature {arg}"),
            &config.ai_provider,
            arg,
            config,
        );
    }

    if tokens.len() == 2 {
        let t0 = tokens[0];
        let t1 = tokens[1];

        // Check if t1 is reset: e.g. `/temperature deepseek-chat default`
        if t1.eq_ignore_ascii_case("default")
            || t1.eq_ignore_ascii_case("auto")
            || t1.eq_ignore_ascii_case("reset")
        {
            config.set_model_temperature(t0, None);
            let resolved = config.resolved_temperature_for_model(&config.ai_provider, t0);
            return SlashResponse::Applied {
                markdown: format!(
                    "🌡️ Temperature for **{t0}** reset to **Auto** (smart default `{resolved:.2}`)."
                ),
                effects: vec![SlashEffect::ConfigChanged],
            };
        }

        // Check if t1 is a float: e.g. `/temperature deepseek-chat 0.65`
        if let Ok(val) = t1.parse::<f64>() {
            if (0.0..=2.0).contains(&val) {
                config.set_model_temperature(t0, Some(val));
                return SlashResponse::Applied {
                    markdown: format!("🌡️ Temperature for **{t0}** set to **{val:.2}**."),
                    effects: vec![SlashEffect::ConfigChanged],
                };
            } else {
                return error("Temperature must be between 0.0 and 2.0 (e.g. `/temperature 0.6`).");
            }
        }

        // t0 is provider, t1 is model: e.g. `/temperature deepseek deepseek-chat`
        return temperature_presets_choice(format!("/temperature {t0} {t1}"), t0, t1, config);
    }

    // tokens.len() >= 3: e.g. `/temperature deepseek deepseek-chat 0.65` or `/temperature openrouter anthropic/claude-3.7-sonnet 0.2`
    let provider = tokens[0];
    let temp_str = tokens[tokens.len() - 1];
    let model = tokens[1..tokens.len() - 1].join(" ");

    if temp_str.eq_ignore_ascii_case("default")
        || temp_str.eq_ignore_ascii_case("auto")
        || temp_str.eq_ignore_ascii_case("reset")
    {
        config.set_model_temperature(&model, None);
        let resolved = config.resolved_temperature_for_model(provider, &model);
        return SlashResponse::Applied {
            markdown: format!(
                "🌡️ Temperature for **{model}** reset to **Auto** (smart default `{resolved:.2}`)."
            ),
            effects: vec![SlashEffect::ConfigChanged],
        };
    }

    match temp_str.parse::<f64>() {
        Ok(val) if (0.0..=2.0).contains(&val) => {
            config.set_model_temperature(&model, Some(val));
            SlashResponse::Applied {
                markdown: format!("🌡️ Temperature for **{model}** set to **{val:.2}**."),
                effects: vec![SlashEffect::ConfigChanged],
            }
        }
        Ok(_) => error("Temperature must be between 0.0 and 2.0 (e.g. `/temperature 0.6`)."),
        Err(_) => error(format!(
            "Invalid temperature `{temp_str}`. Specify a number between 0.0 and 2.0, or `default`."
        )),
    }
}

pub(super) fn cmd_steps(rest: &str, config: &mut MintConfig) -> SlashResponse {
    let raw = rest.trim();
    let current_steps = config.resolved_agent_max_steps();
    if raw.is_empty() {
        return SlashResponse::NeedsChoice {
            command: "/steps".into(),
            title: format!(
                "⏱️ Agent Step Limit: {} steps per turn\nSelect a preset or run `/steps <10-200>`",
                current_steps
            ),
            options: vec![
                SlashChoice {
                    label: format!(
                        "25 steps — Fast & frugal{}",
                        if current_steps == 25 {
                            " (current)"
                        } else {
                            ""
                        }
                    ),
                    value: "25".into(),
                },
                SlashChoice {
                    label: format!(
                        "40 steps — Default standard{}",
                        if current_steps == 40 {
                            " (current)"
                        } else {
                            ""
                        }
                    ),
                    value: "40".into(),
                },
                SlashChoice {
                    label: format!(
                        "60 steps — Extended workflows{}",
                        if current_steps == 60 {
                            " (current)"
                        } else {
                            ""
                        }
                    ),
                    value: "60".into(),
                },
                SlashChoice {
                    label: format!(
                        "80 steps — Heavy deep coding{}",
                        if current_steps == 80 {
                            " (current)"
                        } else {
                            ""
                        }
                    ),
                    value: "80".into(),
                },
                SlashChoice {
                    label: format!(
                        "100 steps — Long-running autonomous{}",
                        if current_steps == 100 {
                            " (current)"
                        } else {
                            ""
                        }
                    ),
                    value: "100".into(),
                },
                SlashChoice {
                    label: "Reset to default (40 steps)".into(),
                    value: "reset".into(),
                },
            ],
        };
    }

    if raw.eq_ignore_ascii_case("status") {
        return message(format!(
            "⏱️ **Agent Step Budget Status**\n\n\
             - **Current Limit**: `{}` steps per turn\n\
             - **Step Warning**: Injected into prompt & observations at step `{}`\n\
             - **Wrap-up Synthesis**: Enforced on final step `{}` (synthesizes findings without tools)\n\
             - **Allowed Range**: 10 – 200 steps\n\
             - **Default**: {} steps\n\n\
             To adjust: `/steps <number>` or `/steps reset`",
            current_steps,
            current_steps.saturating_sub(5),
            current_steps,
            crate::system::config::DEFAULT_AGENT_MAX_STEPS
        ));
    }

    if raw.eq_ignore_ascii_case("reset") || raw.eq_ignore_ascii_case("default") {
        config.agent_max_steps = crate::system::config::DEFAULT_AGENT_MAX_STEPS;
        return SlashResponse::Applied {
            markdown: format!(
                "🔄 Agent step limit reset to default (**{}** steps per turn).",
                crate::system::config::DEFAULT_AGENT_MAX_STEPS
            ),
            effects: vec![SlashEffect::ConfigChanged],
        };
    }

    match raw.parse::<usize>() {
        Ok(val) => {
            if !(10..=200).contains(&val) {
                return error(format!(
                    "Step limit must be between 10 and 200 steps (received `{val}`)."
                ));
            }
            config.agent_max_steps = val;
            SlashResponse::Applied {
                markdown: format!(
                    "⏱️ Agent step limit set to **{}** steps per turn (Warning at step {}, Wrap-up at step {}).",
                    val,
                    val.saturating_sub(5),
                    val
                ),
                effects: vec![SlashEffect::ConfigChanged],
            }
        }
        Err(_) => error(format!(
            "Invalid step limit `{raw}`. Please specify a number between 10 and 200, or `reset`."
        )),
    }
}

pub(super) async fn cmd_temperature_async(rest: &str, config: &mut MintConfig) -> SlashResponse {
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    if tokens.len() == 1 {
        let arg = tokens[0];
        if !arg.eq_ignore_ascii_case("status")
            && !arg.eq_ignore_ascii_case("list")
            && !arg.eq_ignore_ascii_case("default")
            && !arg.eq_ignore_ascii_case("auto")
            && !arg.eq_ignore_ascii_case("reset")
            && arg.parse::<f64>().is_err()
            && !arg.contains('/')
        {
            let options = models::model_options_for_provider_async(config, arg).await;
            if !options.is_empty() {
                return SlashResponse::NeedsChoice {
                    command: format!("/temperature {arg}"),
                    title: format!("Select {arg} model for temperature"),
                    options: options
                        .into_iter()
                        .map(|m| {
                            let label = match config.model_temperatures.get(&m) {
                                Some(cust) => format!("{m} [Custom: {cust:.2}]"),
                                None => {
                                    let smart = config.resolved_temperature_for_model(arg, &m);
                                    format!("{m} [Auto: {smart:.2}]")
                                }
                            };
                            SlashChoice { label, value: m }
                        })
                        .collect(),
                };
            }
        }
    }
    cmd_temperature(rest, config)
}

pub(super) async fn cmd_models_async(rest: &str, config: &mut MintConfig) -> SlashResponse {
    if rest.is_empty() {
        return cmd_models(rest, config);
    }
    // `/models <provider>` (optionally `<provider> <model>` or `<provider>/<model>`).
    let (provider, model) = match rest.split_once(['/', ' ']) {
        Some((p, m)) => (p.trim(), Some(m.trim()).filter(|m| !m.is_empty())),
        None => (rest.trim(), None),
    };

    let is_action_all = model == Some("__action:all");
    let is_action_free = model == Some("__action:free");
    let search_query = model.and_then(|m| m.strip_prefix("__action:search:"));

    // Provider given but no model yet, or an action requested — offer model picker.
    if model.is_none() || is_action_all || is_action_free || search_query.is_some() {
        let all_options = models::model_options_for_provider_async(config, provider).await;
        if !all_options.is_empty() {
            if let Some(query) = search_query {
                let q_lower = query.trim().to_lowercase();
                let matched: Vec<String> = all_options
                    .into_iter()
                    .filter(|m| m.to_lowercase().contains(&q_lower))
                    .collect();
                if matched.is_empty() {
                    return message(format!(
                        "No models found matching \"{query}\" for provider {provider}."
                    ));
                }
                return SlashResponse::NeedsChoice {
                    command: format!("/models {provider}"),
                    title: format!(
                        "Search results for \"{query}\" in {provider} ({})",
                        matched.len()
                    ),
                    options: matched
                        .into_iter()
                        .map(|m| {
                            let label = if models::is_free_model(&m) {
                                format!("{m} [FREE]")
                            } else {
                                m.clone()
                            };
                            SlashChoice { label, value: m }
                        })
                        .collect(),
                };
            }

            if is_action_free {
                let free_models: Vec<String> = all_options
                    .into_iter()
                    .filter(|m| models::is_free_model(m))
                    .collect();
                if free_models.is_empty() {
                    return message(format!("No free models found for provider {provider}."));
                }
                return SlashResponse::NeedsChoice {
                    command: format!("/models {provider}"),
                    title: format!("Free {provider} models ({})", free_models.len()),
                    options: free_models
                        .into_iter()
                        .map(|m| SlashChoice {
                            label: format!("{m} [FREE]"),
                            value: m,
                        })
                        .collect(),
                };
            }

            if is_action_all {
                return SlashResponse::NeedsChoice {
                    command: format!("/models {provider}"),
                    title: format!("All {provider} models ({})", all_options.len()),
                    options: all_options
                        .into_iter()
                        .map(|m| {
                            let label = if models::is_free_model(&m) {
                                format!("{m} [FREE]")
                            } else {
                                m.clone()
                            };
                            SlashChoice { label, value: m }
                        })
                        .collect(),
                };
            }

            // Normal provider selection menu
            let has_free = all_options.iter().any(|m| models::is_free_model(m));
            let total_count = all_options.len();

            let mut choices: Vec<SlashChoice> = Vec::new();

            if total_count > 8 || provider == "openrouter" {
                let popular_presets = models::popular_models_for_provider(provider);
                let mut added_popular = 0;
                for pop in popular_presets {
                    if all_options.iter().any(|m| m == pop) {
                        let label = if models::is_free_model(pop) {
                            format!("{pop} [FREE]")
                        } else {
                            pop.to_string()
                        };
                        choices.push(SlashChoice {
                            label,
                            value: pop.to_string(),
                        });
                        added_popular += 1;
                    }
                }

                if added_popular == 0 {
                    for m in all_options.iter().take(6) {
                        let label = if models::is_free_model(m) {
                            format!("{m} [FREE]")
                        } else {
                            m.clone()
                        };
                        choices.push(SlashChoice {
                            label,
                            value: m.clone(),
                        });
                    }
                }

                choices.push(SlashChoice {
                    label: "[Search] Filter models by keyword...".into(),
                    value: "__action:search".into(),
                });
                if has_free {
                    choices.push(SlashChoice {
                        label: "[Free] Browse free models only (:free)".into(),
                        value: "__action:free".into(),
                    });
                }
                choices.push(SlashChoice {
                    label: format!("[All] Browse all {total_count} models..."),
                    value: "__action:all".into(),
                });
                choices.push(SlashChoice {
                    label: "[Custom] Enter custom model ID...".into(),
                    value: "__action:custom".into(),
                });

                return SlashResponse::NeedsChoice {
                    command: format!("/models {provider}"),
                    title: format!("Select {provider} model"),
                    options: choices,
                };
            } else {
                for m in &all_options {
                    let label = if models::is_free_model(m) {
                        format!("{m} [FREE]")
                    } else {
                        m.clone()
                    };
                    choices.push(SlashChoice {
                        label,
                        value: m.clone(),
                    });
                }
                choices.push(SlashChoice {
                    label: "[Custom] Enter custom model ID...".into(),
                    value: "__action:custom".into(),
                });

                return SlashResponse::NeedsChoice {
                    command: format!("/models {provider}"),
                    title: format!("Select {provider} model"),
                    options: choices,
                };
            }
        }
    }

    if let Some(m) = model {
        if m.starts_with("__action:") {
            return SlashResponse::NotHandled;
        }
    }

    cmd_models(rest, config)
}

pub(super) async fn cmd_image_provider_async(rest: &str, config: &mut MintConfig) -> SlashResponse {
    use crate::media::image_models;

    let available_providers = vec![
        "nanobanana",
        "dalle",
        "stability",
        "ideogram",
        "replicate",
        "bfl",
    ];

    if rest.is_empty() {
        return SlashResponse::NeedsChoice {
            command: "/image-provider".into(),
            title: "Select Image Generation provider".into(),
            options: available_providers
                .into_iter()
                .map(|p| SlashChoice {
                    label: image_models::image_provider_display_name(p),
                    value: p.to_string(),
                })
                .collect(),
        };
    }

    let (provider, model) = match rest.split_once(['/', ' ']) {
        Some((p, m)) => (p.trim(), Some(m.trim()).filter(|m| !m.is_empty())),
        None => (rest.trim(), None),
    };

    if model.is_none() {
        let options = image_models::image_model_options_for_provider_async(config, provider).await;
        if !options.is_empty() {
            return SlashResponse::NeedsChoice {
                command: format!("/image-provider {provider}"),
                title: format!(
                    "Select {} image model",
                    image_models::image_provider_display_name(provider)
                ),
                options: options
                    .into_iter()
                    .map(|m| SlashChoice {
                        label: m.clone(),
                        value: m,
                    })
                    .collect(),
            };
        }
    }

    image_models::set_active_image_provider_model(config, provider, model);
    let active_model = image_models::active_image_model_for_provider(config, provider);
    let display = format!(
        "{} • {}",
        image_models::image_provider_display_name(provider),
        active_model
    );

    SlashResponse::Applied {
        markdown: String::new(),
        effects: vec![
            SlashEffect::ConfigChanged,
            SlashEffect::ProviderChanged { display },
        ],
    }
}

pub(super) async fn cmd_image_models_async(rest: &str, config: &mut MintConfig) -> SlashResponse {
    use crate::media::image_models;

    let trimmed = rest.trim();
    let known_providers = [
        "nanobanana",
        "gemini",
        "google",
        "dalle",
        "openai",
        "stability",
        "ideogram",
        "replicate",
        "bfl",
        "flux",
    ];

    let (provider, model) = if trimmed.is_empty() {
        let p = if config.image_gen_provider.is_empty() {
            "nanobanana".to_string()
        } else {
            config.image_gen_provider.clone()
        };
        (p, None)
    } else {
        let (first_word, rem) = trimmed
            .split_once(['/', ' '])
            .map(|(p, m)| (p.trim(), Some(m.trim()).filter(|s| !s.is_empty())))
            .unwrap_or((trimmed, None));

        if known_providers.contains(&first_word.to_lowercase().as_str()) {
            (first_word.to_string(), rem.map(|s| s.to_string()))
        } else {
            let p = if config.image_gen_provider.is_empty() {
                "nanobanana".to_string()
            } else {
                config.image_gen_provider.clone()
            };
            (p, Some(trimmed.to_string()))
        }
    };

    if model.is_none() {
        let options = image_models::image_model_options_for_provider_async(config, &provider).await;
        if !options.is_empty() {
            return SlashResponse::NeedsChoice {
                command: format!("/image-models {provider}"),
                title: format!(
                    "Select {} image model",
                    image_models::image_provider_display_name(&provider)
                ),
                options: options
                    .into_iter()
                    .map(|m| SlashChoice {
                        label: m.clone(),
                        value: m,
                    })
                    .collect(),
            };
        }
    }

    let model_str = model.unwrap_or_default();
    image_models::set_active_image_provider_model(config, &provider, Some(&model_str));
    let display = format!(
        "{} • {}",
        image_models::image_provider_display_name(&provider),
        model_str
    );

    SlashResponse::Applied {
        markdown: String::new(),
        effects: vec![
            SlashEffect::ConfigChanged,
            SlashEffect::ProviderChanged { display },
        ],
    }
}

pub(super) async fn cmd_video_provider_async(rest: &str, config: &mut MintConfig) -> SlashResponse {
    use crate::media::video_models;

    let available_providers = vec!["veo"];

    if rest.is_empty() {
        return SlashResponse::NeedsChoice {
            command: "/video-provider".into(),
            title: "Select Video Generation provider".into(),
            options: available_providers
                .into_iter()
                .map(|p| SlashChoice {
                    label: video_models::video_provider_display_name(p),
                    value: p.to_string(),
                })
                .collect(),
        };
    }

    let (provider, model) = match rest.split_once(['/', ' ']) {
        Some((p, m)) => (p.trim(), Some(m.trim()).filter(|m| !m.is_empty())),
        None => (rest.trim(), None),
    };

    if model.is_none() {
        let options = video_models::video_model_options_for_provider_async(config, provider).await;
        if !options.is_empty() {
            return SlashResponse::NeedsChoice {
                command: format!("/video-provider {provider}"),
                title: format!(
                    "Select {} video model",
                    video_models::video_provider_display_name(provider)
                ),
                options: options
                    .into_iter()
                    .map(|m| SlashChoice {
                        label: m.clone(),
                        value: m,
                    })
                    .collect(),
            };
        }
    }

    video_models::set_active_video_provider_model(config, provider, model);
    let active_model = video_models::active_video_model_for_provider(config, provider);
    let display = format!(
        "{} • {}",
        video_models::video_provider_display_name(provider),
        active_model
    );

    SlashResponse::Applied {
        markdown: String::new(),
        effects: vec![
            SlashEffect::ConfigChanged,
            SlashEffect::ProviderChanged { display },
        ],
    }
}

pub(super) async fn cmd_video_models_async(rest: &str, config: &mut MintConfig) -> SlashResponse {
    use crate::media::video_models;

    let trimmed = rest.trim();
    let known_providers = ["veo", "google", "gemini"];

    let (provider, model) = if trimmed.is_empty() {
        let p = config
            .extra
            .get("videoGenProvider")
            .and_then(|v| v.as_str())
            .unwrap_or("veo")
            .to_string();
        (p, None)
    } else {
        let (first_word, rem) = trimmed
            .split_once(['/', ' '])
            .map(|(p, m)| (p.trim(), Some(m.trim()).filter(|s| !s.is_empty())))
            .unwrap_or((trimmed, None));

        if known_providers.contains(&first_word.to_lowercase().as_str()) {
            let canonical_p = if first_word.eq_ignore_ascii_case("google")
                || first_word.eq_ignore_ascii_case("gemini")
            {
                "veo".to_string()
            } else {
                first_word.to_string()
            };
            (canonical_p, rem.map(|s| s.to_string()))
        } else {
            let p = config
                .extra
                .get("videoGenProvider")
                .and_then(|v| v.as_str())
                .unwrap_or("veo")
                .to_string();
            (p, Some(trimmed.to_string()))
        }
    };

    if model.is_none() {
        let options = video_models::video_model_options_for_provider_async(config, &provider).await;
        if !options.is_empty() {
            return SlashResponse::NeedsChoice {
                command: format!("/video-models {provider}"),
                title: format!(
                    "Select {} video model",
                    video_models::video_provider_display_name(&provider)
                ),
                options: options
                    .into_iter()
                    .map(|m| SlashChoice {
                        label: m.clone(),
                        value: m,
                    })
                    .collect(),
            };
        }
    }

    let model_str = model.unwrap_or_default();
    video_models::set_active_video_provider_model(config, &provider, Some(&model_str));
    let display = format!(
        "{} • {}",
        video_models::video_provider_display_name(&provider),
        model_str
    );

    SlashResponse::Applied {
        markdown: String::new(),
        effects: vec![
            SlashEffect::ConfigChanged,
            SlashEffect::ProviderChanged { display },
        ],
    }
}

pub(super) fn cmd_video_models_sync(rest: &str, config: &mut MintConfig) -> SlashResponse {
    use crate::media::video_models;

    let trimmed = rest.trim();
    let known_providers = ["veo", "google", "gemini"];

    let (provider, model) = if trimmed.is_empty() {
        let p = config
            .extra
            .get("videoGenProvider")
            .and_then(|v| v.as_str())
            .unwrap_or("veo")
            .to_string();
        (p, None)
    } else {
        let (first_word, rem) = trimmed
            .split_once(['/', ' '])
            .map(|(p, m)| (p.trim(), Some(m.trim()).filter(|s| !s.is_empty())))
            .unwrap_or((trimmed, None));

        if known_providers.contains(&first_word.to_lowercase().as_str()) {
            let canonical_p = if first_word.eq_ignore_ascii_case("google")
                || first_word.eq_ignore_ascii_case("gemini")
            {
                "veo".to_string()
            } else {
                first_word.to_string()
            };
            (canonical_p, rem.map(|s| s.to_string()))
        } else {
            let p = config
                .extra
                .get("videoGenProvider")
                .and_then(|v| v.as_str())
                .unwrap_or("veo")
                .to_string();
            (p, Some(trimmed.to_string()))
        }
    };

    if model.is_none() {
        let options = video_models::video_model_options_for_provider(config, &provider);
        if !options.is_empty() {
            return SlashResponse::NeedsChoice {
                command: format!("/video-models {provider}"),
                title: format!(
                    "Select {} video model",
                    video_models::video_provider_display_name(&provider)
                ),
                options: options
                    .into_iter()
                    .map(|m| SlashChoice {
                        label: m.clone(),
                        value: m,
                    })
                    .collect(),
            };
        }
    }

    let model_str = model.unwrap_or_default();
    video_models::set_active_video_provider_model(config, &provider, Some(&model_str));
    let display = format!(
        "{} • {}",
        video_models::video_provider_display_name(&provider),
        model_str
    );

    SlashResponse::Applied {
        markdown: String::new(),
        effects: vec![
            SlashEffect::ConfigChanged,
            SlashEffect::ProviderChanged { display },
        ],
    }
}

/// Set `config.ai_provider` and the provider-specific model field. Pure
/// mutation, no persistence — the non-saving half of `MintConfig::set_active_model`.
pub(super) fn set_active_provider_model(
    config: &mut MintConfig,
    provider: &str,
    model: Option<&str>,
) {
    config.ai_provider = provider.to_string();
    if let Some(m) = model.map(str::trim).filter(|m| !m.is_empty()) {
        match provider {
            "anthropic" => config.anthropic_model = m.to_string(),
            "openai" => config.openai_model = m.to_string(),
            "openrouter" => config.openrouter_model = m.to_string(),
            "deepseek" => config.deepseek_model = m.to_string(),
            "huggingface" => config.hf_model = m.to_string(),
            "local_openai" => config.local_model_name = m.to_string(),
            "ollama" => config.ollama_model = m.to_string(),
            "gemini" => config.gemini_model = m.to_string(),
            _ => {}
        }
    }
}

/// `/multi-agent` with no argument: show the current status + configured agents.
pub(super) fn cmd_multi_agent_status(config: &MintConfig) -> SlashResponse {
    let mut md = md_heading("🤖 Multi-Agent Collaboration");
    md.push_str(&format!(
        "Global collaboration: **{}**\n\n",
        if config.enable_agent_collaboration {
            "on"
        } else {
            "off"
        }
    ));
    if config.agents.is_empty() {
        md.push_str("_No agents configured._\n");
    } else {
        let items: Vec<String> = config
            .agents
            .iter()
            .map(|a| {
                format!(
                    "**{}** {} — {} · {}",
                    a.name,
                    if a.enabled { "on" } else { "off" },
                    a.provider,
                    a.model
                )
            })
            .collect();
        md.push_str(&md_list(&items));
    }
    md.push_str("\n\n_Usage: `/multi-agent [on|off]`_");
    message(md)
}

pub(super) fn cmd_extra_provider(
    command: &str,
    rest: &str,
    key: &str,
    label: &str,
    known: &[&str],
    config: &mut MintConfig,
) -> SlashResponse {
    if rest.is_empty() {
        return message(format!(
            "🔎 **{label} providers:** {}.\nUsage: `{command} <name>`",
            known.join(", "),
        ));
    }
    let value = rest.to_ascii_lowercase();
    config
        .extra
        .insert(key.to_string(), serde_json::Value::String(value.clone()));
    SlashResponse::Applied {
        markdown: format!("✅ Default {label} provider set to `{value}`."),
        effects: vec![SlashEffect::ConfigChanged],
    }
}
