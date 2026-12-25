//! First-run environment discovery for local AI servers and environment API keys.
//!
//! Shared across CLI (`mint onboard`), Web (`GET /api/discover-environment`), and
//! Desktop (`discover_environment` Tauri command) so all three surfaces offer the
//! same zero-friction first-run detection.

use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use super::config::MintConfig;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DetectedProvider {
    pub provider: String,
    pub label: String,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    pub models: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentDiscovery {
    pub has_configured_provider: bool,
    pub detected: Vec<DetectedProvider>,
}

const ENV_KEY_PROVIDERS: &[(&str, &str, &str, &str)] = &[
    (
        "gemini",
        "Google Gemini",
        "GEMINI_API_KEY",
        "gemini-2.5-flash",
    ),
    ("openai", "OpenAI", "OPENAI_API_KEY", "gpt-4o"),
    (
        "anthropic",
        "Anthropic (Claude)",
        "ANTHROPIC_API_KEY",
        "claude-sonnet-4-5",
    ),
    (
        "openrouter",
        "OpenRouter",
        "OPENROUTER_API_KEY",
        "anthropic/claude-sonnet-4.5",
    ),
    ("deepseek", "DeepSeek", "DEEPSEEK_API_KEY", "deepseek-chat"),
];

const LOCAL_OPENAI_CANDIDATES: &[(&str, &str)] = &[
    ("http://127.0.0.1:8080/v1", "llama-server (localhost:8080)"),
    ("http://127.0.0.1:1234/v1", "LM Studio (localhost:1234)"),
    ("http://127.0.0.1:8000/v1", "Local OpenAI (localhost:8000)"),
];

pub fn has_env_key(var_name: &str) -> bool {
    std::env::var(var_name)
        .map(|val| !val.trim().is_empty())
        .unwrap_or(false)
}

pub fn has_configured_provider(config: &MintConfig) -> bool {
    let provider = config.ai_provider.trim().to_ascii_lowercase();
    match provider.as_str() {
        "gemini" | "openai" | "anthropic" | "opencode" => {
            crate::provider_auth::provider_is_configured(config, provider.as_str())
        }
        "openrouter" => {
            !config.openrouter_api_key.trim().is_empty() || has_env_key("OPENROUTER_API_KEY")
        }
        "deepseek" => !config.deepseek_api_key.trim().is_empty() || has_env_key("DEEPSEEK_API_KEY"),
        "huggingface" => {
            !config.hf_api_key.trim().is_empty()
                || has_env_key("HF_TOKEN")
                || has_env_key("HUGGINGFACE_API_KEY")
        }
        "local_openai" => !config.local_api_base_url.trim().is_empty(),
        "ollama" => {
            !config.ollama_model.trim().is_empty() && config.ollama_model != "llama3:latest"
        }
        _ => true,
    }
}

pub fn discover_environment(config: &MintConfig) -> EnvironmentDiscovery {
    let mut detected = Vec::new();

    // 1. Probe Ollama on configured host or default localhost:11434
    let ollama_host = if config.ollama_host.trim().is_empty() {
        "http://127.0.0.1:11434"
    } else {
        config.ollama_host.trim_end_matches('/')
    };
    if let Some(body) = probe_http_get(ollama_host, "/api/tags", 11434) {
        let models = parse_ollama_tags(&body);
        let default_model = models.first().cloned();
        detected.push(DetectedProvider {
            provider: "ollama".to_owned(),
            label: if models.is_empty() {
                "Ollama (running)".to_owned()
            } else {
                format!("Ollama ({} models)", models.len())
            },
            source: "local".to_owned(),
            base_url: Some(ollama_host.to_owned()),
            models,
            default_model,
        });
    }

    // 2. Probe common local OpenAI-compatible servers (llama-server, LM Studio, vLLM)
    for (base_url, label) in LOCAL_OPENAI_CANDIDATES {
        if let Some(body) = probe_http_get(base_url, "/v1/models", 8080) {
            let models = parse_openai_models(&body);
            let default_model = models.first().cloned();
            detected.push(DetectedProvider {
                provider: "local_openai".to_owned(),
                label: (*label).to_owned(),
                source: "local".to_owned(),
                base_url: Some((*base_url).to_owned()),
                models,
                default_model,
            });
        }
    }

    // 3. Check environment API keys
    for (provider, label, env_var, default_model) in ENV_KEY_PROVIDERS {
        if has_env_key(env_var) {
            detected.push(DetectedProvider {
                provider: (*provider).to_owned(),
                label: format!("{label} ({env_var})"),
                source: "env".to_owned(),
                base_url: None,
                models: vec![(*default_model).to_owned()],
                default_model: Some((*default_model).to_owned()),
            });
        }
    }
    if has_env_key("HF_TOKEN") || has_env_key("HUGGINGFACE_API_KEY") {
        let var = if has_env_key("HF_TOKEN") {
            "HF_TOKEN"
        } else {
            "HUGGINGFACE_API_KEY"
        };
        detected.push(DetectedProvider {
            provider: "huggingface".to_owned(),
            label: format!("Hugging Face ({var})"),
            source: "env".to_owned(),
            base_url: None,
            models: vec!["meta-llama/Llama-3.3-70B-Instruct".to_owned()],
            default_model: Some("meta-llama/Llama-3.3-70B-Instruct".to_owned()),
        });
    }

    let configured = has_configured_provider(config)
        || (config.ai_provider == "ollama"
            && detected
                .iter()
                .any(|d| d.provider == "ollama" && !d.models.is_empty()));

    EnvironmentDiscovery {
        has_configured_provider: configured,
        detected,
    }
}

fn probe_http_get(base: &str, path: &str, default_port: u16) -> Option<String> {
    let trimmed = base.trim().trim_end_matches('/');
    let without_scheme = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .unwrap_or(trimmed);
    let hostport = without_scheme.split('/').next().unwrap_or(without_scheme);
    let hostport = if hostport.contains(':') {
        hostport.to_owned()
    } else {
        format!("{hostport}:{default_port}")
    };

    for addr in hostport.to_socket_addrs().ok()? {
        let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(350)) else {
            continue;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_millis(700)));
        let request =
            format!("GET {path} HTTP/1.1\r\nHost: {hostport}\r\nConnection: close\r\n\r\n");
        if stream.write_all(request.as_bytes()).is_err() {
            continue;
        }
        let mut raw = String::new();
        let _ = stream.read_to_string(&mut raw);
        let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((raw.as_str(), ""));
        if head.lines().next().is_some_and(|line| line.contains("200")) {
            return Some(body.to_owned());
        }
    }
    None
}

pub fn parse_ollama_tags(body: &str) -> Vec<String> {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|json| json.get("models")?.as_array().cloned())
        .map(|models| {
            models
                .into_iter()
                .filter_map(|m| m.get("name").and_then(|n| n.as_str()).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_openai_models(body: &str) -> Vec<String> {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|json| json.get("data")?.as_array().cloned())
        .map(|models| {
            models
                .into_iter()
                .filter_map(|m| m.get("id").and_then(|n| n.as_str()).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_ollama_tags_extracts_model_names() {
        let body = r#"{"models":[{"name":"qwen3.5:2b-q4_K_M"},{"name":"llama3.2:latest"}]}"#;
        assert_eq!(
            parse_ollama_tags(body),
            vec!["qwen3.5:2b-q4_K_M", "llama3.2:latest"]
        );
    }

    #[test]
    fn parse_openai_models_extracts_model_ids() {
        let body = r#"{"object":"list","data":[{"id":"qwen3.5-2b-instruct"}]}"#;
        assert_eq!(parse_openai_models(body), vec!["qwen3.5-2b-instruct"]);
    }

    #[test]
    fn has_configured_provider_reflects_explicit_keys() {
        let mut cfg = MintConfig::default();
        cfg.ai_provider = "gemini".into();
        cfg.api_key = "test-key".into();
        assert!(has_configured_provider(&cfg));

        cfg.ai_provider = "local_openai".into();
        cfg.local_api_base_url = "http://localhost:8080/v1".into();
        assert!(has_configured_provider(&cfg));

        cfg.local_api_base_url.clear();
        assert!(!has_configured_provider(&cfg));

        // Dual-auth providers (`gemini`, `openai`, `anthropic`, `opencode`) delegate to
        // `provider_is_configured` so CLI-bridge auth matches API-key auth consistently.
        for (provider, auth_setter) in [
            (
                "anthropic",
                (|c: &mut MintConfig| c.anthropic_auth_method = "cli".into())
                    as fn(&mut MintConfig),
            ),
            ("openai", |c: &mut MintConfig| {
                c.openai_auth_method = "cli".into()
            }),
            ("gemini", |c: &mut MintConfig| {
                c.gemini_auth_method = "cli".into()
            }),
        ] {
            let mut cli_cfg = MintConfig::default();
            cli_cfg.ai_provider = provider.into();
            auth_setter(&mut cli_cfg);
            assert_eq!(
                has_configured_provider(&cli_cfg),
                crate::provider_auth::provider_is_configured(&cli_cfg, provider)
            );
        }
    }
}
