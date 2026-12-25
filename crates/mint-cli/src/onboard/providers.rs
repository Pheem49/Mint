use super::*;

pub(super) async fn fetch_models_for_provider_async(
    config: &MintConfig,
    provider: &str,
) -> Vec<String> {
    match provider {
        "anthropic" | "openai" | "opencode" | "deepseek" | "openrouter" | "local_openai" => {
            mint_core::slash::models::model_options_for_provider_async(config, provider).await
        }
        "img_nanobanana" => {
            mint_core::media::image_models::image_model_options_for_provider_async(
                config,
                "nanobanana",
            )
            .await
        }
        "img_dalle" => {
            mint_core::media::image_models::image_model_options_for_provider_async(config, "dalle")
                .await
        }
        "img_stability" => {
            mint_core::media::image_models::image_model_options_for_provider_async(
                config,
                "stability",
            )
            .await
        }
        "img_ideogram" => {
            mint_core::media::image_models::image_model_options_for_provider_async(
                config, "ideogram",
            )
            .await
        }
        "img_replicate" => {
            mint_core::media::image_models::image_model_options_for_provider_async(
                config,
                "replicate",
            )
            .await
        }
        "img_bfl" => {
            mint_core::media::image_models::image_model_options_for_provider_async(config, "bfl")
                .await
        }
        "vid_veo" => {
            mint_core::media::video_models::video_model_options_for_provider_async(config, "veo")
                .await
        }
        "gemini_live" => mint_core::model_catalog::live_models(config, "").await,
        _ => Vec::new(),
    }
}

pub fn format_masked_key(key: &str) -> String {
    let key = key.trim();
    if key.is_empty() {
        return "none".to_string();
    }
    let len = key.chars().count();
    if len <= 10 {
        "***".to_string()
    } else {
        let first: String = key.chars().take(6).collect();
        let last: String = key.chars().skip(len - 4).collect();
        format!("{}...****...{}", first, last)
    }
}

/// Backward-compatible prompt helper used by `cron_wizard.rs` and `subagent_wizard.rs`.

#[allow(dead_code)]
pub(crate) fn installed_ollama_models() -> Vec<String> {
    if let Ok(output) = Command::new("ollama").arg("list").output() {
        if output.status.success() {
            let models: Vec<String> = String::from_utf8_lossy(&output.stdout)
                .lines()
                .skip(1)
                .filter_map(|line| line.split_whitespace().next())
                .filter(|name| !name.trim().is_empty())
                .map(str::to_string)
                .collect();
            if !models.is_empty() {
                return models;
            }
        }
    }

    if let Some(body) = ollama_http_get("http://localhost:11434", "/api/tags") {
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&body) {
            if let Some(models) = json.get("models").and_then(|m| m.as_array()) {
                return models
                    .iter()
                    .filter_map(|m| m.get("name").and_then(|n| n.as_str()))
                    .map(str::to_string)
                    .collect();
            }
        }
    }
    Vec::new()
}

#[allow(dead_code)]
pub(super) fn ollama_http_get(base: &str, path: &str) -> Option<String> {
    let base = base.trim().trim_end_matches('/');
    let hostport = base
        .strip_prefix("http://")
        .or_else(|| base.strip_prefix("https://"))
        .unwrap_or(base);
    let hostport = if hostport.contains(':') {
        hostport.to_string()
    } else {
        format!("{hostport}:11434")
    };

    for addr in hostport.to_socket_addrs().ok()?.collect::<Vec<_>>() {
        let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_secs(2)) else {
            continue;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
        let request =
            format!("GET {path} HTTP/1.1\r\nHost: {hostport}\r\nConnection: close\r\n\r\n");
        if stream.write_all(request.as_bytes()).is_err() {
            continue;
        }
        let mut raw = String::new();
        let _ = stream.read_to_string(&mut raw);
        let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((raw.as_str(), ""));
        if head.lines().next().is_some_and(|l| l.contains("200")) {
            return Some(body.to_string());
        }
    }
    None
}
