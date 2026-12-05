use super::*;

pub struct OnboardWizard {
    pub config: MintConfig,
    pub step: OnboardStep,
    #[allow(dead_code)]
    pub theme: terminal_theme::TuiTheme,

    // Step 1: Core AI (Google Gemini API Key / OAuth / CLI + Model Selection)
    pub gemini_key: String,
    pub gemini_masked: bool,
    pub gemini_auth_method: String,
    pub openai_auth_method: String,
    pub anthropic_auth_method: String,
    pub oauth_rx: Option<mpsc::Receiver<(String, Result<String, String>)>>,
    pub oauth_in_progress: Option<String>,
    pub oauth_feedback: Option<(bool, String)>,
    pub is_verifying: bool,
    pub verify_error: Option<String>,
    pub verify_rx: Option<mpsc::Receiver<Result<Vec<String>, String>>>,
    pub spinner_tick: usize,
    pub gemini_models: Vec<String>,
    pub gemini_model_idx: usize,
    pub custom_gemini_model: String,
    pub is_custom_gemini_model: bool,
    pub gemini_focus: usize, // 0: API Key, 1: Model List

    // Step 2: Services Checklist
    pub services: Vec<OnboardService>,
    #[allow(dead_code)]
    pub categories: Vec<&'static str>,
    pub service_cursor: usize,
    #[allow(dead_code)]
    pub service_scroll_offset: usize,

    // Step 3: Service Configurations (Grouped by service)
    pub fields: Vec<FormField>,
    pub service_groups: Vec<ConfigServiceGroup>,
    pub service_group_idx: usize,
    #[allow(dead_code)]
    pub field_scroll_offset: usize,
    pub service_fetch_rx: Option<mpsc::Receiver<(String, Vec<String>)>>,
    pub is_fetching_service_models: bool,

    // Step 4: Summary & Save
    pub summary_action: usize, // 0: Save & Launch, 1: Save & Exit, 2: Back
}

impl OnboardWizard {
    pub fn new(mut config: MintConfig) -> Self {
        let discovery = mint_core::discover_environment(&config);
        let has_detected = |provider: &str| {
            discovery
                .detected
                .iter()
                .any(|item| item.provider == provider)
        };
        if config.local_api_base_url.is_empty()
            && let Some(local) = discovery
                .detected
                .iter()
                .find(|item| item.provider == "local_openai")
            && let Some(base_url) = &local.base_url
        {
            config.local_api_base_url = base_url.clone();
        }
        if (config.ollama_model.is_empty() || config.ollama_model == "llama3:latest")
            && let Some(ollama) = discovery
                .detected
                .iter()
                .find(|item| item.provider == "ollama")
            && let Some(model) = &ollama.default_model
        {
            config.ollama_model = model.clone();
        }

        let default_gemini_models = vec![
            "gemini-2.5-flash".to_string(),
            "gemini-2.5-pro".to_string(),
            "gemini-2.0-flash".to_string(),
            "gemini-1.5-pro".to_string(),
            "gemini-1.5-flash".to_string(),
            "Custom model...".to_string(),
        ];

        let current_model = if config.gemini_model.is_empty() {
            "gemini-2.5-flash".to_string()
        } else {
            config.gemini_model.clone()
        };

        let (gemini_model_idx, is_custom_gemini_model, custom_gemini_model) = if let Some(pos) =
            default_gemini_models
                .iter()
                .position(|m| m == &current_model)
        {
            (pos, false, String::new())
        } else {
            (default_gemini_models.len() - 1, true, current_model.clone())
        };

        let services = vec![
            // AI Providers
            OnboardService {
                category: "AI Providers",
                name: "Anthropic (Claude) API",
                key: "anthropic",
                description: "Claude 3.7 Sonnet, 3.5 Sonnet, Haiku models",
                enabled: !config.anthropic_api_key.is_empty()
                    || mint_core::provider_auth::provider_is_configured(&config, "anthropic")
                    || has_detected("anthropic"),
            },
            OnboardService {
                category: "AI Providers",
                name: "OpenAI API",
                key: "openai",
                description: "GPT-4o, o1, o3-mini models",
                enabled: !config.openai_api_key.is_empty()
                    || mint_core::provider_auth::provider_is_configured(&config, "openai")
                    || has_detected("openai"),
            },
            OnboardService {
                category: "AI Providers",
                name: "OpenRouter API",
                key: "openrouter",
                description: "Aggregated access to 200+ models",
                enabled: !config.openrouter_api_key.is_empty() || has_detected("openrouter"),
            },
            OnboardService {
                category: "AI Providers",
                name: "DeepSeek API",
                key: "deepseek",
                description: "DeepSeek V3 / R1 reasoning models",
                enabled: !config.deepseek_api_key.is_empty() || has_detected("deepseek"),
            },
            OnboardService {
                category: "AI Providers",
                name: "Hugging Face API",
                key: "huggingface",
                description: "Inference API for open-source LLMs",
                enabled: !config.hf_api_key.is_empty() || has_detected("huggingface"),
            },
            OnboardService {
                category: "AI Providers",
                name: "Local OpenAI (e.g. LM Studio)",
                key: "local_openai",
                description: "OpenAI-compatible local server",
                enabled: !config.local_api_base_url.is_empty() || has_detected("local_openai"),
            },
            OnboardService {
                category: "AI Providers",
                name: "Ollama",
                key: "ollama",
                description: "Self-hosted local models (Llama 3, Mistral)",
                enabled: !config.ollama_model.is_empty() || has_detected("ollama"),
            },
            // Search Engines
            OnboardService {
                category: "Search Engines",
                name: "Google Search API",
                key: "google_search",
                description: "Official Google Custom Search Engine",
                enabled: !config
                    .extra
                    .get("googleSearchApiKey")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .is_empty(),
            },
            OnboardService {
                category: "Search Engines",
                name: "Brave Search API",
                key: "brave_search",
                description: "Fast, privacy-focused search results",
                enabled: !config
                    .extra
                    .get("braveSearchApiKey")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .is_empty(),
            },
            OnboardService {
                category: "Search Engines",
                name: "SearXNG (self-hosted)",
                key: "searxng",
                description: "Self-hosted metasearch aggregator",
                enabled: !config
                    .extra
                    .get("searxngBaseUrl")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .is_empty(),
            },
            // Messaging Bridges
            OnboardService {
                category: "Messaging Bridges",
                name: "Telegram Bot Bridge (Recommended)",
                key: "telegram",
                description: "Easiest remote coding — no public webhook needed, mobile Approve/Undo",
                enabled: config
                    .extra
                    .get("enableTelegramBridge")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            },
            OnboardService {
                category: "Messaging Bridges",
                name: "Slack Bot Bridge (Recommended)",
                key: "slack",
                description: "Socket-mode Slack bridge with interactive Approve/Undo buttons",
                enabled: config
                    .extra
                    .get("enableSlackBridge")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            },
            OnboardService {
                category: "Messaging Bridges",
                name: "LINE Bot Bridge (Recommended)",
                key: "line",
                description: "Webhook-based LINE Messaging bridge with mobile Approve/Undo",
                enabled: config
                    .extra
                    .get("enableLineBridge")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            },
            OnboardService {
                category: "Messaging Bridges",
                name: "Discord Bot Bridge",
                key: "discord",
                description: "Connect Mint to your Discord server",
                enabled: config
                    .extra
                    .get("enableDiscordBridge")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            },
            OnboardService {
                category: "Messaging Bridges",
                name: "WhatsApp Cloud Bridge",
                key: "whatsapp",
                description: "Official WhatsApp Cloud API bridge",
                enabled: config
                    .extra
                    .get("enableWhatsappBridge")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            },
            OnboardService {
                category: "Messaging Bridges",
                name: "Signal Bridge",
                key: "signal",
                description: "Signal messenger via signal-cli-rest-api",
                enabled: config
                    .extra
                    .get("enableSignalBridge")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            },
            OnboardService {
                category: "Messaging Bridges",
                name: "Email Bridge (Gmail)",
                key: "email",
                description: "OAuth-based Gmail inbox bridge for Mint",
                enabled: config
                    .extra
                    .get("enableEmailBridge")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            },
            // Image Generation
            OnboardService {
                category: "Image Generation",
                name: "Google NanoBanana (Gemini Images)",
                key: "img_nanobanana",
                description: "Uses same Gemini API key (Imagen 3)",
                enabled: !config.api_key.is_empty() && !config.nanobanana_model.is_empty(),
            },
            OnboardService {
                category: "Image Generation",
                name: "OpenAI DALL·E",
                key: "img_dalle",
                description: "Uses same OpenAI key (DALL·E 3 / DALL·E 2)",
                enabled: !config.openai_api_key.is_empty() && !config.dalle_model.is_empty(),
            },
            OnboardService {
                category: "Image Generation",
                name: "Stability AI (Stable Diffusion)",
                key: "img_stability",
                description: "Stable Diffusion 3.5 Large, SD3 Medium, Core",
                enabled: !config.stability_api_key.is_empty(),
            },
            OnboardService {
                category: "Image Generation",
                name: "Ideogram v3",
                key: "img_ideogram",
                description: "Ideogram V_3, V_2, V_2_TURBO",
                enabled: !config.ideogram_api_key.is_empty(),
            },
            OnboardService {
                category: "Image Generation",
                name: "Replicate (FLUX / SDXL)",
                key: "img_replicate",
                description: "FLUX.1 Schnell, Dev, and community models",
                enabled: !config.replicate_api_key.is_empty(),
            },
            OnboardService {
                category: "Image Generation",
                name: "Black Forest Labs (FLUX API)",
                key: "img_bfl",
                description: "Official BFL API (flux-pro-1.1, flux-dev)",
                enabled: !config.bfl_api_key.is_empty(),
            },
            // Video Generation
            OnboardService {
                category: "Video Generation",
                name: "Google Veo (Gemini Videos)",
                key: "vid_veo",
                description: "Uses same Gemini API key (Veo 3.1 preview)",
                enabled: !config.api_key.is_empty()
                    && config
                        .extra
                        .get("veoModel")
                        .and_then(|v| v.as_str())
                        .is_some_and(|s| !s.is_empty()),
            },
            // Voice Mode
            OnboardService {
                category: "Voice Mode",
                name: "Realtime Live Model (Gemini Live)",
                key: "gemini_live",
                description: "Realtime duplex voice interactions with Gemini Live",
                enabled: config.extra.get("voiceMode").and_then(|v| v.as_str())
                    == Some("geminiLive"),
            },
        ];

        let categories = vec![
            "AI Providers",
            "Search Engines",
            "Messaging Bridges",
            "Image Generation",
            "Video Generation",
            "Voice Mode",
        ];

        let gemini_key = if config.api_key.is_empty() {
            std::env::var("GEMINI_API_KEY").unwrap_or_default()
        } else {
            config.api_key.clone()
        };

        let gemini_auth_method = mint_core::provider_auth::auth_method_for_provider(&config, "gemini")
            .as_str()
            .to_string();
        let openai_auth_method = mint_core::provider_auth::auth_method_for_provider(&config, "openai")
            .as_str()
            .to_string();
        let anthropic_auth_method =
            mint_core::provider_auth::auth_method_for_provider(&config, "anthropic")
                .as_str()
                .to_string();

        let mut wizard = Self {
            config,
            step: OnboardStep::CoreAi,
            theme: terminal_theme::TuiTheme::Auto,
            gemini_key,
            gemini_masked: true,
            gemini_auth_method,
            openai_auth_method,
            anthropic_auth_method,
            oauth_rx: None,
            oauth_in_progress: None,
            oauth_feedback: None,
            is_verifying: false,
            verify_error: None,
            verify_rx: None,
            spinner_tick: 0,

            gemini_models: default_gemini_models,
            gemini_model_idx,
            custom_gemini_model,
            is_custom_gemini_model,
            gemini_focus: 0,

            services,
            categories,
            service_cursor: 0,
            service_scroll_offset: 0,

            fields: Vec::new(),
            service_groups: Vec::new(),
            service_group_idx: 0,
            field_scroll_offset: 0,
            service_fetch_rx: None,
            is_fetching_service_models: false,

            summary_action: 0,
        };

        if !wizard.gemini_key.trim().is_empty() {
            wizard.trigger_gemini_verify();
        }

        wizard
    }

    pub fn take_config(self) -> MintConfig {
        self.config
    }

    pub fn is_service_enabled(&self, key: &str) -> bool {
        self.services.iter().any(|s| s.key == key && s.enabled)
    }

    pub fn build_config_fields(&mut self) {
        let mut fields = Vec::new();

        // 1. Anthropic
        if self.is_service_enabled("anthropic") {
            fields.push(make_text_field(
                "anthropic_key",
                "anthropic",
                "Anthropic (Claude)",
                "API Key",
                "sk-ant-...",
                self.config.anthropic_api_key.clone(),
                true,
            ));
            let anthropic_presets = vec![
                "claude-3-7-sonnet".to_string(),
                "claude-3-5-sonnet".to_string(),
                "claude-3-5-haiku".to_string(),
                "claude-3-opus".to_string(),
            ];
            fields.push(make_choice_field(
                "anthropic_model",
                "anthropic",
                "Anthropic (Claude)",
                "Model",
                "Select default Claude model",
                &self.config.anthropic_model,
                anthropic_presets,
            ));
        }

        // 2. OpenAI
        if self.is_service_enabled("openai") {
            fields.push(make_text_field(
                "openai_key",
                "openai",
                "OpenAI",
                "API Key",
                "sk-proj-...",
                self.config.openai_api_key.clone(),
                true,
            ));
            let openai_presets = vec![
                "gpt-4o".to_string(),
                "gpt-4o-mini".to_string(),
                "o1".to_string(),
                "o3-mini".to_string(),
            ];
            fields.push(make_choice_field(
                "openai_model",
                "openai",
                "OpenAI",
                "Model",
                "Select default OpenAI model",
                &self.config.openai_model,
                openai_presets,
            ));
        }

        // 3. OpenRouter
        if self.is_service_enabled("openrouter") {
            fields.push(make_text_field(
                "openrouter_key",
                "openrouter",
                "OpenRouter",
                "API Key",
                "sk-or-v1-...",
                self.config.openrouter_api_key.clone(),
                true,
            ));
            let openrouter_presets = vec![
                "openai/gpt-4o-mini".to_string(),
                "anthropic/claude-3.5-sonnet".to_string(),
                "meta-llama/llama-3.3-70b-instruct".to_string(),
                "deepseek/deepseek-chat".to_string(),
                "mistralai/mistral-large".to_string(),
                "google/gemini-2.5-flash".to_string(),
            ];
            fields.push(make_choice_field(
                "openrouter_model",
                "openrouter",
                "OpenRouter",
                "Model",
                "Select OpenRouter model slug",
                &self.config.openrouter_model,
                openrouter_presets,
            ));
        }

        // 4. DeepSeek
        if self.is_service_enabled("deepseek") {
            fields.push(make_text_field(
                "deepseek_key",
                "deepseek",
                "DeepSeek",
                "API Key",
                "sk-...",
                self.config.deepseek_api_key.clone(),
                true,
            ));
            let deepseek_presets = vec![
                "deepseek-chat".to_string(),
                "deepseek-reasoner".to_string(),
                "deepseek-v4-flash".to_string(),
            ];
            fields.push(make_choice_field(
                "deepseek_model",
                "deepseek",
                "DeepSeek",
                "Model",
                "Select DeepSeek model",
                &self.config.deepseek_model,
                deepseek_presets,
            ));
        }

        // 5. Hugging Face
        if self.is_service_enabled("huggingface") {
            fields.push(make_text_field(
                "hf_key",
                "huggingface",
                "Hugging Face",
                "User Access Token",
                "hf_...",
                self.config.hf_api_key.clone(),
                true,
            ));
            let hf_presets: Vec<String> = HUGGINGFACE_MODEL_PRESETS
                .iter()
                .map(|s| s.to_string())
                .collect();
            fields.push(make_choice_field(
                "hf_model",
                "huggingface",
                "Hugging Face",
                "Model",
                "Select preset Hugging Face model",
                &self.config.hf_model,
                hf_presets,
            ));
        }

        // 6. Local OpenAI
        if self.is_service_enabled("local_openai") {
            fields.push(make_text_field(
                "local_url",
                "local_openai",
                "Local OpenAI",
                "Base URL",
                "http://localhost:1234/v1",
                if self.config.local_api_base_url.is_empty() {
                    "http://localhost:1234/v1".to_string()
                } else {
                    self.config.local_api_base_url.clone()
                },
                false,
            ));
            fields.push(make_choice_field(
                "local_model",
                "local_openai",
                "Local OpenAI",
                "Model Identifier",
                "Local server model identifier",
                &self.config.local_model_name,
                vec!["default".to_string(), "local-model".to_string()],
            ));
        }

        // 7. Ollama
        if self.is_service_enabled("ollama") {
            fields.push(make_text_field(
                "ollama_host",
                "ollama",
                "Ollama",
                "Ollama Host",
                "http://localhost:11434",
                if self.config.ollama_host.is_empty() {
                    "http://localhost:11434".to_string()
                } else {
                    self.config.ollama_host.clone()
                },
                false,
            ));
            let mut ollama_presets = installed_ollama_models();
            if ollama_presets.is_empty() {
                ollama_presets = vec![
                    "llama3.2".to_string(),
                    "llama3.1".to_string(),
                    "qwen2.5-coder".to_string(),
                    "mistral".to_string(),
                    "deepseek-r1".to_string(),
                ];
            }
            fields.push(make_choice_field(
                "ollama_model",
                "ollama",
                "Ollama",
                "Model Tag",
                "Installed Ollama model tag",
                &self.config.ollama_model,
                ollama_presets,
            ));
        }

        // 8. Google Search
        if self.is_service_enabled("google_search") {
            let key = self
                .config
                .extra
                .get("googleSearchApiKey")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let cx = self
                .config
                .extra
                .get("googleSearchCx")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            fields.push(make_text_field(
                "google_search_key",
                "google_search",
                "Google Search",
                "API Key",
                "Google Custom Search API Key",
                key,
                true,
            ));
            fields.push(make_text_field(
                "google_search_cx",
                "google_search",
                "Google Search",
                "Search Engine ID (cx)",
                "Search engine identifier from cse.google.com",
                cx,
                false,
            ));
        }

        // 9. Brave Search
        if self.is_service_enabled("brave_search") {
            let key = self
                .config
                .extra
                .get("braveSearchApiKey")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            fields.push(make_text_field(
                "brave_search_key",
                "brave_search",
                "Brave Search",
                "API Key",
                "BSA...",
                key,
                true,
            ));
        }

        // 10. SearXNG
        if self.is_service_enabled("searxng") {
            let url = self
                .config
                .extra
                .get("searxngBaseUrl")
                .and_then(|v| v.as_str())
                .unwrap_or("http://localhost:8080")
                .to_string();
            fields.push(make_text_field(
                "searxng_url",
                "searxng",
                "SearXNG",
                "Base URL",
                "http://localhost:8080",
                url,
                false,
            ));
        }

        // 11. Telegram Bridge
        if self.is_service_enabled("telegram") {
            let token = self
                .config
                .extra
                .get("telegramBotToken")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            fields.push(make_text_field(
                "telegram_token",
                "telegram",
                "Telegram Bridge",
                "Bot Token",
                "123456:ABC-DEF...",
                token,
                true,
            ));
        }

        // 12. Discord Bridge
        if self.is_service_enabled("discord") {
            let token = self
                .config
                .extra
                .get("discordBotToken")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let app_id = self
                .config
                .extra
                .get("discordApplicationId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            fields.push(make_text_field(
                "discord_token",
                "discord",
                "Discord Bridge",
                "Bot Token",
                "Bot token from Discord Developer Portal",
                token,
                true,
            ));
            fields.push(make_text_field(
                "discord_app_id",
                "discord",
                "Discord Bridge",
                "Application ID",
                "Client ID from OAuth2 General",
                app_id,
                false,
            ));
        }

        // 13. Slack Bridge
        if self.is_service_enabled("slack") {
            let bot = self
                .config
                .extra
                .get("slackBotToken")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let app = self
                .config
                .extra
                .get("slackAppToken")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            fields.push(make_text_field(
                "slack_bot_token",
                "slack",
                "Slack Bridge",
                "Bot Token (xoxb-)",
                "xoxb-...",
                bot,
                true,
            ));
            fields.push(make_text_field(
                "slack_app_token",
                "slack",
                "Slack Bridge",
                "App-level Token (xapp-)",
                "xapp-...",
                app,
                true,
            ));
        }

        // 14. LINE Bridge
        if self.is_service_enabled("line") {
            let token = self
                .config
                .extra
                .get("lineChannelAccessToken")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let secret = self
                .config
                .extra
                .get("lineChannelSecret")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            fields.push(make_text_field(
                "line_token",
                "line",
                "LINE Bridge",
                "Channel Access Token",
                "Long-lived access token",
                token,
                true,
            ));
            fields.push(make_text_field(
                "line_secret",
                "line",
                "LINE Bridge",
                "Channel Secret",
                "Channel secret from Basic Settings",
                secret,
                true,
            ));
        }

        // 15. WhatsApp Bridge
        if self.is_service_enabled("whatsapp") {
            let token = self
                .config
                .extra
                .get("whatsappCloudAccessToken")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let phone = self
                .config
                .extra
                .get("whatsappPhoneNumberId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            fields.push(make_text_field(
                "whatsapp_token",
                "whatsapp",
                "WhatsApp Bridge",
                "Access Token",
                "Permanent access token",
                token,
                true,
            ));
            fields.push(make_text_field(
                "whatsapp_phone",
                "whatsapp",
                "WhatsApp Bridge",
                "Phone Number ID",
                "Numerical ID from WhatsApp dashboard",
                phone,
                false,
            ));
        }

        // 16. Signal Bridge
        if self.is_service_enabled("signal") {
            let url = self
                .config
                .extra
                .get("signalApiUrl")
                .and_then(|v| v.as_str())
                .unwrap_or("http://localhost:8080")
                .to_string();
            let number = self
                .config
                .extra
                .get("signalNumber")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            fields.push(make_text_field(
                "signal_url",
                "signal",
                "Signal Bridge",
                "API URL",
                "http://localhost:8080",
                url,
                false,
            ));
            fields.push(make_text_field(
                "signal_number",
                "signal",
                "Signal Bridge",
                "Phone Number (E.164)",
                "+15551234567",
                number,
                false,
            ));
        }

        // 17. Email Bridge
        if self.is_service_enabled("email") {
            let client_id = self
                .config
                .extra
                .get("gmailClientId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let client_secret = self
                .config
                .extra
                .get("gmailClientSecret")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            fields.push(make_text_field(
                "gmail_client_id",
                "email",
                "Email Bridge (Gmail)",
                "Client ID",
                "Google Cloud OAuth Client ID",
                client_id,
                false,
            ));
            fields.push(make_text_field(
                "gmail_client_secret",
                "email",
                "Email Bridge (Gmail)",
                "Client Secret",
                "Google Cloud OAuth Client Secret",
                client_secret,
                true,
            ));
        }

        // 18. Image: NanoBanana
        if self.is_service_enabled("img_nanobanana") {
            let presets = vec![
                "imagen-3.0-generate-002".to_string(),
                "imagen-3.0-fast-generate-001".to_string(),
            ];
            fields.push(make_choice_field(
                "nanobanana_model",
                "img_nanobanana",
                "NanoBanana (Gemini Images)",
                "Model",
                "Imagen 3 image generation model",
                &self.config.nanobanana_model,
                presets,
            ));
        }

        // 19. Image: DALL·E
        if self.is_service_enabled("img_dalle") {
            let presets = vec!["dall-e-3".to_string(), "dall-e-2".to_string()];
            fields.push(make_choice_field(
                "dalle_model",
                "img_dalle",
                "OpenAI DALL·E",
                "Model",
                "DALL·E image generation model",
                &self.config.dalle_model,
                presets,
            ));
        }

        // 20. Image: Stability AI
        if self.is_service_enabled("img_stability") {
            fields.push(make_text_field(
                "stability_key",
                "img_stability",
                "Stability AI",
                "API Key",
                "sk-...",
                self.config.stability_api_key.clone(),
                true,
            ));
            let presets = vec![
                "sd3.5-large".to_string(),
                "sd3.5-large-turbo".to_string(),
                "sd3-medium".to_string(),
                "stable-image-core".to_string(),
            ];
            fields.push(make_choice_field(
                "stability_model",
                "img_stability",
                "Stability AI",
                "Model",
                "Stable Diffusion image model",
                &self.config.stability_model,
                presets,
            ));
        }

        // 21. Image: Ideogram
        if self.is_service_enabled("img_ideogram") {
            fields.push(make_text_field(
                "ideogram_key",
                "img_ideogram",
                "Ideogram v3",
                "API Key",
                "Ideogram API key",
                self.config.ideogram_api_key.clone(),
                true,
            ));
            let presets = vec![
                "V_3".to_string(),
                "V_2".to_string(),
                "V_2_TURBO".to_string(),
            ];
            fields.push(make_choice_field(
                "ideogram_model",
                "img_ideogram",
                "Ideogram v3",
                "Model Version",
                "Ideogram model version",
                &self.config.ideogram_model,
                presets,
            ));
        }

        // 22. Image: Replicate
        if self.is_service_enabled("img_replicate") {
            fields.push(make_text_field(
                "replicate_key",
                "img_replicate",
                "Replicate (FLUX / SDXL)",
                "API Token",
                "r8_...",
                self.config.replicate_api_key.clone(),
                true,
            ));
            let presets = vec![
                "black-forest-labs/flux-schnell".to_string(),
                "black-forest-labs/flux-dev".to_string(),
                "stability-ai/sdxl".to_string(),
            ];
            fields.push(make_choice_field(
                "replicate_model",
                "img_replicate",
                "Replicate (FLUX / SDXL)",
                "Model",
                "FLUX or SDXL model",
                &self.config.replicate_model,
                presets,
            ));
        }

        // 23. Image: BFL
        if self.is_service_enabled("img_bfl") {
            fields.push(make_text_field(
                "bfl_key",
                "img_bfl",
                "Black Forest Labs (FLUX API)",
                "API Key",
                "BFL API key",
                self.config.bfl_api_key.clone(),
                true,
            ));
            let presets = vec![
                "flux-pro-1.1".to_string(),
                "flux-pro-1.1-ultra".to_string(),
                "flux-dev".to_string(),
                "flux-pro-1.0-fill".to_string(),
            ];
            fields.push(make_choice_field(
                "bfl_model",
                "img_bfl",
                "Black Forest Labs (FLUX API)",
                "Model",
                "Official FLUX model",
                &self.config.bfl_model,
                presets,
            ));
        }

        // 24. Video: Veo
        if self.is_service_enabled("vid_veo") {
            let curr = self
                .config
                .extra
                .get("veoModel")
                .and_then(|v| v.as_str())
                .unwrap_or("veo-3.1-generate-preview");
            let presets = vec![
                "veo-3.1-generate-preview".to_string(),
                "veo-2.0-generate-preview".to_string(),
            ];
            fields.push(make_choice_field(
                "veo_model",
                "vid_veo",
                "Google Veo (Gemini Videos)",
                "Model",
                "Veo video generation model",
                curr,
                presets,
            ));
        }

        // 25. Voice: Gemini Live
        if self.is_service_enabled("gemini_live") {
            let curr = self
                .config
                .extra
                .get("geminiLiveModel")
                .and_then(|v| v.as_str())
                .unwrap_or("gemini-2.5-flash-native-audio-preview-12-2025");
            let presets = vec![
                "gemini-2.5-flash-native-audio-preview-12-2025".to_string(),
                "gemini-2.0-flash-exp".to_string(),
            ];
            fields.push(make_choice_field(
                "gemini_live_model",
                "gemini_live",
                "Realtime Live Model (Gemini Live)",
                "Realtime Voice Model",
                "Gemini Live realtime audio model",
                curr,
                presets,
            ));
        }

        let mut service_groups: Vec<ConfigServiceGroup> = Vec::new();
        for (i, field) in fields.iter().enumerate() {
            if let Some(group) = service_groups
                .iter_mut()
                .find(|g| g.service_key == field.service_key)
            {
                group.field_indices.push(i);
            } else {
                let desc = self
                    .services
                    .iter()
                    .find(|s| s.key == field.service_key)
                    .map(|s| s.description)
                    .unwrap_or(field.hint);
                service_groups.push(ConfigServiceGroup {
                    service_key: field.service_key,
                    service_name: field.service_name,
                    description: desc,
                    field_indices: vec![i],
                    focused_field: 0,
                });
            }
        }

        self.fields = fields;
        self.service_groups = service_groups;
        self.service_group_idx = 0;
        self.field_scroll_offset = 0;
    }

    pub fn apply_all_to_config(&mut self) {
        // Step 1: Gemini API Key
        self.config.api_key = self.gemini_key.trim().to_string();

        // Step 2: Gemini Model Selection
        if self.is_custom_gemini_model {
            self.config.gemini_model = self.custom_gemini_model.trim().to_string();
        } else if let Some(m) = self.gemini_models.get(self.gemini_model_idx) {
            if m != "Custom model..." {
                self.config.gemini_model = m.clone();
            }
        }

        // Step 3 & 4: Clear disabled services
        for svc in &self.services {
            if !svc.enabled {
                match svc.key {
                    "anthropic" => {
                        self.config.anthropic_api_key.clear();
                    }
                    "openai" => {
                        self.config.openai_api_key.clear();
                    }
                    "openrouter" => {
                        self.config.openrouter_api_key.clear();
                    }
                    "deepseek" => {
                        self.config.deepseek_api_key.clear();
                    }
                    "huggingface" => {
                        self.config.hf_api_key.clear();
                    }
                    "local_openai" => {
                        self.config.local_api_base_url.clear();
                    }
                    "ollama" => {
                        self.config.ollama_host.clear();
                        self.config.ollama_model.clear();
                    }
                    "google_search" => {
                        self.config.extra.insert(
                            "googleSearchApiKey".to_string(),
                            serde_json::Value::String(String::new()),
                        );
                        self.config.extra.insert(
                            "googleSearchCx".to_string(),
                            serde_json::Value::String(String::new()),
                        );
                    }
                    "brave_search" => {
                        self.config.extra.insert(
                            "braveSearchApiKey".to_string(),
                            serde_json::Value::String(String::new()),
                        );
                    }
                    "searxng" => {
                        self.config.extra.insert(
                            "searxngBaseUrl".to_string(),
                            serde_json::Value::String(String::new()),
                        );
                    }
                    "telegram" => {
                        self.config.extra.insert(
                            "enableTelegramBridge".to_string(),
                            serde_json::Value::Bool(false),
                        );
                    }
                    "discord" => {
                        self.config.extra.insert(
                            "enableDiscordBridge".to_string(),
                            serde_json::Value::Bool(false),
                        );
                    }
                    "slack" => {
                        self.config.extra.insert(
                            "enableSlackBridge".to_string(),
                            serde_json::Value::Bool(false),
                        );
                    }
                    "line" => {
                        self.config.extra.insert(
                            "enableLineBridge".to_string(),
                            serde_json::Value::Bool(false),
                        );
                    }
                    "whatsapp" => {
                        self.config.extra.insert(
                            "enableWhatsappBridge".to_string(),
                            serde_json::Value::Bool(false),
                        );
                    }
                    "signal" => {
                        self.config.extra.insert(
                            "enableSignalBridge".to_string(),
                            serde_json::Value::Bool(false),
                        );
                    }
                    "email" => {
                        self.config.extra.insert(
                            "enableEmailBridge".to_string(),
                            serde_json::Value::Bool(false),
                        );
                    }
                    "img_stability" => {
                        self.config.stability_api_key.clear();
                    }
                    "img_ideogram" => {
                        self.config.ideogram_api_key.clear();
                    }
                    "img_replicate" => {
                        self.config.replicate_api_key.clear();
                    }
                    "img_bfl" => {
                        self.config.bfl_api_key.clear();
                    }
                    "vid_veo" => {
                        if self
                            .config
                            .extra
                            .get("videoGenProvider")
                            .and_then(|v| v.as_str())
                            == Some("veo")
                        {
                            self.config.extra.remove("videoGenProvider");
                        }
                    }
                    "gemini_live" => {
                        if self.config.extra.get("voiceMode").and_then(|v| v.as_str())
                            == Some("geminiLive")
                        {
                            self.config.extra.remove("voiceMode");
                        }
                    }
                    _ => {}
                }
            }
        }

        // Apply updated form fields
        for field in &self.fields {
            let chosen_val = if field.is_custom {
                field.custom_value.trim().to_string()
            } else if let FieldType::Choice {
                ref options,
                selected,
            } = field.field_type
            {
                options
                    .get(selected)
                    .cloned()
                    .unwrap_or_else(|| field.value.clone())
            } else {
                field.value.trim().to_string()
            };

            match field.id {
                "anthropic_key" => self.config.anthropic_api_key = chosen_val,
                "anthropic_model" => self.config.anthropic_model = chosen_val,
                "openai_key" => self.config.openai_api_key = chosen_val,
                "openai_model" => self.config.openai_model = chosen_val,
                "openrouter_key" => self.config.openrouter_api_key = chosen_val,
                "openrouter_model" => self.config.openrouter_model = chosen_val,
                "deepseek_key" => self.config.deepseek_api_key = chosen_val,
                "deepseek_model" => self.config.deepseek_model = chosen_val,
                "hf_key" => self.config.hf_api_key = chosen_val,
                "hf_model" => self.config.hf_model = chosen_val,
                "local_url" => self.config.local_api_base_url = chosen_val,
                "local_model" => self.config.local_model_name = chosen_val,
                "ollama_host" => self.config.ollama_host = chosen_val,
                "ollama_model" => self.config.ollama_model = chosen_val,
                "google_search_key" => {
                    self.config.extra.insert(
                        "googleSearchApiKey".to_string(),
                        serde_json::Value::String(chosen_val),
                    );
                }
                "google_search_cx" => {
                    self.config.extra.insert(
                        "googleSearchCx".to_string(),
                        serde_json::Value::String(chosen_val),
                    );
                }
                "brave_search_key" => {
                    self.config.extra.insert(
                        "braveSearchApiKey".to_string(),
                        serde_json::Value::String(chosen_val),
                    );
                }
                "searxng_url" => {
                    self.config.extra.insert(
                        "searxngBaseUrl".to_string(),
                        serde_json::Value::String(chosen_val.trim_end_matches('/').to_string()),
                    );
                }
                "telegram_token" => {
                    self.config.extra.insert(
                        "telegramBotToken".to_string(),
                        serde_json::Value::String(chosen_val),
                    );
                    self.config.extra.insert(
                        "enableTelegramBridge".to_string(),
                        serde_json::Value::Bool(true),
                    );
                }
                "discord_token" => {
                    self.config.extra.insert(
                        "discordBotToken".to_string(),
                        serde_json::Value::String(chosen_val),
                    );
                    self.config.extra.insert(
                        "enableDiscordBridge".to_string(),
                        serde_json::Value::Bool(true),
                    );
                }
                "discord_app_id" => {
                    self.config.extra.insert(
                        "discordApplicationId".to_string(),
                        serde_json::Value::String(chosen_val),
                    );
                }
                "slack_bot_token" => {
                    self.config.extra.insert(
                        "slackBotToken".to_string(),
                        serde_json::Value::String(chosen_val),
                    );
                    self.config.extra.insert(
                        "enableSlackBridge".to_string(),
                        serde_json::Value::Bool(true),
                    );
                }
                "slack_app_token" => {
                    self.config.extra.insert(
                        "slackAppToken".to_string(),
                        serde_json::Value::String(chosen_val),
                    );
                }
                "line_token" => {
                    self.config.extra.insert(
                        "lineChannelAccessToken".to_string(),
                        serde_json::Value::String(chosen_val),
                    );
                    self.config.extra.insert(
                        "enableLineBridge".to_string(),
                        serde_json::Value::Bool(true),
                    );
                }
                "line_secret" => {
                    self.config.extra.insert(
                        "lineChannelSecret".to_string(),
                        serde_json::Value::String(chosen_val),
                    );
                }
                "whatsapp_token" => {
                    self.config.extra.insert(
                        "whatsappCloudAccessToken".to_string(),
                        serde_json::Value::String(chosen_val),
                    );
                    self.config.extra.insert(
                        "enableWhatsappBridge".to_string(),
                        serde_json::Value::Bool(true),
                    );
                }
                "whatsapp_phone" => {
                    self.config.extra.insert(
                        "whatsappPhoneNumberId".to_string(),
                        serde_json::Value::String(chosen_val),
                    );
                }
                "signal_url" => {
                    self.config.extra.insert(
                        "signalApiUrl".to_string(),
                        serde_json::Value::String(chosen_val),
                    );
                    self.config.extra.insert(
                        "enableSignalBridge".to_string(),
                        serde_json::Value::Bool(true),
                    );
                }
                "signal_number" => {
                    self.config.extra.insert(
                        "signalNumber".to_string(),
                        serde_json::Value::String(chosen_val),
                    );
                }
                "gmail_client_id" => {
                    self.config.extra.insert(
                        "gmailClientId".to_string(),
                        serde_json::Value::String(chosen_val),
                    );
                    self.config.extra.insert(
                        "enableEmailBridge".to_string(),
                        serde_json::Value::Bool(true),
                    );
                }
                "gmail_client_secret" => {
                    self.config.extra.insert(
                        "gmailClientSecret".to_string(),
                        serde_json::Value::String(chosen_val),
                    );
                }
                "nanobanana_model" => self.config.nanobanana_model = chosen_val,
                "dalle_model" => self.config.dalle_model = chosen_val,
                "stability_key" => self.config.stability_api_key = chosen_val,
                "stability_model" => self.config.stability_model = chosen_val,
                "ideogram_key" => self.config.ideogram_api_key = chosen_val,
                "ideogram_model" => self.config.ideogram_model = chosen_val,
                "replicate_key" => self.config.replicate_api_key = chosen_val,
                "replicate_model" => self.config.replicate_model = chosen_val,
                "bfl_key" => self.config.bfl_api_key = chosen_val,
                "bfl_model" => self.config.bfl_model = chosen_val,
                "veo_model" => {
                    self.config.extra.insert(
                        "veoModel".to_string(),
                        serde_json::Value::String(chosen_val),
                    );
                    self.config.extra.insert(
                        "videoGenProvider".to_string(),
                        serde_json::Value::String("veo".to_string()),
                    );
                }
                "gemini_live_model" => {
                    self.config.extra.insert(
                        "geminiLiveModel".to_string(),
                        serde_json::Value::String(chosen_val),
                    );
                    self.config.extra.insert(
                        "voiceMode".to_string(),
                        serde_json::Value::String("geminiLive".to_string()),
                    );
                }
                _ => {}
            }
        }
        self.config.gemini_auth_method = self.gemini_auth_method.clone();
        self.config.openai_auth_method = self.openai_auth_method.clone();
        self.config.anthropic_auth_method = self.anthropic_auth_method.clone();
    }

    pub fn auth_method_for(&self, provider: &str) -> &str {
        match provider {
            "gemini" => self.gemini_auth_method.as_str(),
            "openai" => self.openai_auth_method.as_str(),
            "anthropic" => self.anthropic_auth_method.as_str(),
            _ => "api_key",
        }
    }

    pub fn cycle_auth_method(&mut self, provider: &str, delta: isize) {
        let options: &[&str] = match provider {
            "gemini" | "openai" => &["api_key", "oauth", "cli"],
            "anthropic" => &["api_key", "cli"],
            _ => return,
        };
        let current = self.auth_method_for(provider);
        let idx = options.iter().position(|&m| m == current).unwrap_or(0) as isize;
        let next_idx = (idx + delta).rem_euclid(options.len() as isize) as usize;
        let next = options[next_idx].to_string();
        match provider {
            "gemini" => {
                self.gemini_auth_method = next.clone();
                self.config.gemini_auth_method = next;
            }
            "openai" => {
                self.openai_auth_method = next.clone();
                self.config.openai_auth_method = next;
            }
            "anthropic" => {
                self.anthropic_auth_method = next.clone();
                self.config.anthropic_auth_method = next;
            }
            _ => {}
        }
        self.oauth_feedback = None;
    }

    fn trigger_provider_oauth(&mut self, provider: &str) {
        if self.oauth_rx.is_some() {
            return;
        }
        let provider_owned = provider.to_string();
        let cfg = self.config.clone();
        let (tx, rx) = mpsc::channel();
        self.oauth_rx = Some(rx);
        self.oauth_in_progress = Some(provider_owned.clone());
        self.oauth_feedback = None;

        tokio::spawn(async move {
            let res = mint_core::provider_auth::start_provider_oauth(&cfg, &provider_owned)
                .await
                .map(|rec| {
                    let who = rec
                        .email
                        .as_deref()
                        .or(rec.account_id.as_deref())
                        .unwrap_or("active session");
                    format!("Signed in ({who}, via {})", rec.source)
                })
                .map_err(|e| e.to_string());
            let _ = tx.send((provider_owned, res));
        });
    }

    fn trigger_provider_cli_import(&mut self, provider: &str) {
        match mint_core::provider_auth::import_cli_credentials(provider) {
            Ok(rec) => {
                let who = rec
                    .email
                    .as_deref()
                    .or(rec.account_id.as_deref())
                    .unwrap_or("imported session");
                match provider {
                    "gemini" => {
                        self.gemini_auth_method = "oauth".to_string();
                        self.config.gemini_auth_method = "oauth".to_string();
                    }
                    "openai" => {
                        self.openai_auth_method = "oauth".to_string();
                        self.config.openai_auth_method = "oauth".to_string();
                    }
                    _ => {}
                }
                self.oauth_feedback = Some((true, format!("Imported {who} ({})", rec.source)));
            }
            Err(e) => {
                self.oauth_feedback = Some((false, e.to_string()));
            }
        }
    }

    fn render_auth_method_bar(&self, provider: &str) -> Line<'static> {
        let current = self.auth_method_for(provider);
        let items: &[(&str, &str)] = match provider {
            "gemini" => &[
                ("api_key", "API Key"),
                ("oauth", "Google OAuth"),
                ("cli", "CLI Bridge"),
            ],
            "openai" => &[
                ("api_key", "API Key"),
                ("oauth", "ChatGPT OAuth"),
                ("cli", "Codex CLI"),
            ],
            "anthropic" => &[("api_key", "API Key"), ("cli", "Claude Code CLI")],
            _ => return Line::from(""),
        };

        let mut spans = vec![Span::styled(" Auth: ", Style::default().fg(MUTED))];
        for (i, (id, label)) in items.iter().enumerate() {
            if i > 0 {
                spans.push(Span::raw(" "));
            }
            if *id == current {
                spans.push(Span::styled(
                    format!(" ● {label} "),
                    Style::default()
                        .fg(SELECTION_TEXT)
                        .bg(SELECTION_BACKGROUND)
                        .add_modifier(Modifier::BOLD),
                ));
            } else {
                spans.push(Span::styled(
                    format!(" ○ {label} "),
                    Style::default().fg(MUTED),
                ));
            }
        }
        spans.push(Span::styled(
            "  [Ctrl+A: Switch]",
            Style::default().fg(BLUE),
        ));
        Line::from(spans)
    }

    fn render_non_apikey_box(&self, provider: &str, method: &str, is_focused: bool) -> Paragraph<'static> {
        let status = mint_core::provider_auth::provider_auth_status(&self.config, provider);
        let border_color = if is_focused { TEXT } else { SUBTLE };
        let title_label = match (provider, method) {
            ("gemini", "oauth") => " Google Account (OAuth) ",
            ("openai", "oauth") => " ChatGPT Subscription (OAuth) ",
            ("gemini", "cli") => " agy / Gemini CLI Bridge ",
            ("openai", "cli") => " Codex CLI Bridge ",
            ("anthropic", "cli") => " Claude Code CLI Bridge ",
            _ => " Authentication ",
        };

        let mut line_spans = Vec::new();
        if method == "oauth" {
            if self.oauth_in_progress.as_deref() == Some(provider) {
                let spinner_chars = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
                let sp = spinner_chars[self.spinner_tick % spinner_chars.len()];
                line_spans.push(Span::styled(
                    format!("{sp} Waiting for browser sign-in..."),
                    Style::default().fg(BLUE).add_modifier(Modifier::BOLD),
                ));
            } else if status.oauth_connected {
                let who = status
                    .account_label
                    .as_deref()
                    .unwrap_or("active session");
                line_spans.push(Span::styled(
                    format!("✔ Connected ({who})  "),
                    Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                ));
                line_spans.push(Span::styled(
                    "[Ctrl+O: Re-sign in · Tab: Models]",
                    Style::default().fg(MUTED),
                ));
            } else {
                let action = if provider == "openai" {
                    "Sign in with ChatGPT"
                } else {
                    "Sign in with Google"
                };
                line_spans.push(Span::styled(
                    format!("Not connected — [Ctrl+O] {action}"),
                    Style::default().fg(BLUE).add_modifier(Modifier::BOLD),
                ));
                if status.cli_credentials_detected {
                    line_spans.push(Span::styled(
                        " · [Ctrl+I] Import CLI Session",
                        Style::default().fg(TEXT),
                    ));
                }
            }
        } else if status.cli.installed {
            let ver = status
                .cli
                .version
                .as_deref()
                .map(|v| format!(" ({v})"))
                .unwrap_or_default();
            line_spans.push(Span::styled(
                format!("✔ Detected `{}`{ver}", status.cli.binary),
                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
            ));
        } else {
            line_spans.push(Span::styled(
                format!("⚠ CLI binary `{}` not found on PATH", status.cli.binary),
                Style::default().fg(MUTED),
            ));
        }

        if let Some((ok, ref msg)) = self.oauth_feedback {
            line_spans.push(Span::styled(
                format!("  • {msg}"),
                Style::default().fg(if ok { TEXT } else { Color::Red }),
            ));
        }

        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(border_color))
            .title(Span::styled(
                title_label,
                Style::default().fg(if is_focused { TEXT } else { MUTED }).add_modifier(Modifier::BOLD),
            ));
        Paragraph::new(Line::from(line_spans)).block(block)
    }

    fn trigger_gemini_verify(&mut self) {
        let key = self.gemini_key.trim().to_string();
        if key.is_empty() {
            return;
        }

        self.is_verifying = true;
        self.verify_error = None;
        let (tx, rx) = mpsc::channel();
        self.verify_rx = Some(rx);

        let mut test_config = self.config.clone();
        test_config.api_key = key;

        tokio::spawn(async move {
            let models =
                mint_core::slash::models::model_options_for_provider_async(&test_config, "gemini")
                    .await;
            if models.is_empty() {
                let _ = tx.send(Err("Could not retrieve models with this key. Check internet connection or key validity.".to_string()));
            } else {
                let _ = tx.send(Ok(models));
            }
        });
    }

    fn trigger_active_service_fetch(&mut self) {
        if self.service_group_idx >= self.service_groups.len() {
            return;
        }
        let group = &self.service_groups[self.service_group_idx];
        let svc_key = group.service_key.to_string();

        let has_choice = group.field_indices.iter().any(|&idx| {
            matches!(
                self.fields.get(idx).map(|f| &f.field_type),
                Some(FieldType::Choice { .. })
            )
        });
        if !has_choice {
            return;
        }

        let key_val = if let Some(&first_idx) = group.field_indices.first() {
            if let Some(f) = self.fields.get(first_idx) {
                if matches!(f.field_type, FieldType::Text) {
                    f.value.trim().to_string()
                } else {
                    String::new()
                }
            } else {
                String::new()
            }
        } else {
            String::new()
        };

        let mut test_config = self.config.clone();
        test_config.gemini_auth_method = self.gemini_auth_method.clone();
        test_config.openai_auth_method = self.openai_auth_method.clone();
        test_config.anthropic_auth_method = self.anthropic_auth_method.clone();
        match svc_key.as_str() {
            "anthropic" => test_config.anthropic_api_key = key_val,
            "openai" => test_config.openai_api_key = key_val,
            "deepseek" => test_config.deepseek_api_key = key_val,
            "openrouter" => test_config.openrouter_api_key = key_val,
            "local_openai" => test_config.local_api_base_url = key_val,
            "ollama" => test_config.ollama_host = key_val,
            "img_stability" => test_config.stability_api_key = key_val,
            "img_ideogram" => test_config.ideogram_api_key = key_val,
            "img_replicate" => test_config.replicate_api_key = key_val,
            "img_bfl" => test_config.bfl_api_key = key_val,
            _ => {}
        }

        let (tx, rx) = mpsc::channel();
        self.service_fetch_rx = Some(rx);
        self.is_fetching_service_models = true;

        tokio::spawn(async move {
            let models = fetch_models_for_provider_async(&test_config, &svc_key).await;
            let _ = tx.send((svc_key, models));
        });
    }

    fn poll_async_tasks(&mut self) {
        // Provider OAuth browser sign-in callback
        if let Some(rx) = &self.oauth_rx {
            if let Ok((provider, res)) = rx.try_recv() {
                self.oauth_in_progress = None;
                match res {
                    Ok(msg) => {
                        match provider.as_str() {
                            "gemini" => {
                                self.gemini_auth_method = "oauth".to_string();
                                self.config.gemini_auth_method = "oauth".to_string();
                            }
                            "openai" => {
                                self.openai_auth_method = "oauth".to_string();
                                self.config.openai_auth_method = "oauth".to_string();
                            }
                            _ => {}
                        }
                        self.oauth_feedback = Some((true, msg));
                    }
                    Err(err) => {
                        self.oauth_feedback = Some((false, err));
                    }
                }
                self.oauth_rx = None;
            }
        }

        // Step 1: Gemini verification
        if let Some(rx) = &self.verify_rx {
            if let Ok(res) = rx.try_recv() {
                self.is_verifying = false;
                match res {
                    Ok(models) => {
                        let mut updated = models;
                        if !updated.iter().any(|m| m == "Custom model...") {
                            updated.push("Custom model...".to_string());
                        }
                        let curr_sel = if self.is_custom_gemini_model {
                            self.custom_gemini_model.clone()
                        } else {
                            self.gemini_models
                                .get(self.gemini_model_idx)
                                .cloned()
                                .unwrap_or_default()
                        };
                        self.gemini_models = updated;
                        if let Some(pos) = self.gemini_models.iter().position(|m| m == &curr_sel) {
                            self.gemini_model_idx = pos;
                            self.is_custom_gemini_model = false;
                        } else if self.is_custom_gemini_model {
                            self.gemini_model_idx = self.gemini_models.len().saturating_sub(1);
                        } else if self.gemini_model_idx >= self.gemini_models.len() {
                            self.gemini_model_idx = 0;
                        }
                    }
                    Err(err) => {
                        self.verify_error = Some(err);
                    }
                }
                self.verify_rx = None;
            }
        }

        // Step 3: Service models discovery
        if let Some(rx) = &self.service_fetch_rx {
            if let Ok((service_key, models)) = rx.try_recv() {
                self.is_fetching_service_models = false;
                if !models.is_empty() {
                    for f in &mut self.fields {
                        if f.service_key == service_key {
                            if let FieldType::Choice {
                                ref mut options,
                                ref mut selected,
                            } = f.field_type
                            {
                                let curr = if f.is_custom {
                                    f.custom_value.clone()
                                } else {
                                    options.get(*selected).cloned().unwrap_or_default()
                                };

                                let mut new_options = models.clone();
                                if !new_options.iter().any(|m| m == "Custom model...") {
                                    new_options.push("Custom model...".to_string());
                                }

                                if let Some(pos) = new_options.iter().position(|m| m == &curr) {
                                    *selected = pos;
                                    f.is_custom = false;
                                } else if f.is_custom {
                                    *selected = new_options.len().saturating_sub(1);
                                } else {
                                    *selected = 0;
                                }
                                *options = new_options;
                            }
                        }
                    }
                }
                self.service_fetch_rx = None;
            }
        }
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Key Handling
    // ─────────────────────────────────────────────────────────────────────────

    pub fn handle_key(&mut self, key: crossterm::event::KeyEvent) -> Option<OnboardOutcome> {
        let is_ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let is_shift = key.modifiers.contains(KeyModifiers::SHIFT);

        if is_ctrl && key.code == KeyCode::Char('c') {
            return Some(OnboardOutcome::Cancelled);
        }

        // Global Back: Esc or Ctrl+B
        if (is_ctrl && key.code == KeyCode::Char('b')) || key.code == KeyCode::Esc {
            match self.step {
                OnboardStep::CoreAi => return Some(OnboardOutcome::Cancelled),
                OnboardStep::Services => {
                    self.step = OnboardStep::CoreAi;
                    return None;
                }
                OnboardStep::Config => {
                    if self.service_group_idx > 0 {
                        self.service_group_idx -= 1;
                    } else {
                        self.step = OnboardStep::Services;
                    }
                    return None;
                }
                OnboardStep::Summary => {
                    if !self.service_groups.is_empty() {
                        self.service_group_idx = self.service_groups.len().saturating_sub(1);
                        self.step = OnboardStep::Config;
                    } else {
                        self.step = OnboardStep::Services;
                    }
                    return None;
                }
            }
        }

        match self.step {
            OnboardStep::CoreAi => self.handle_step1_core_ai_key(key, is_ctrl),
            OnboardStep::Services => self.handle_step2_services_key(key, is_ctrl),
            OnboardStep::Config => self.handle_step3_config_key(key, is_ctrl, is_shift),
            OnboardStep::Summary => self.handle_step4_summary_key(key, is_ctrl),
        }
    }

    fn handle_step1_core_ai_key(
        &mut self,
        key: crossterm::event::KeyEvent,
        is_ctrl: bool,
    ) -> Option<OnboardOutcome> {
        if is_ctrl && key.code == KeyCode::Char('h') {
            self.gemini_masked = !self.gemini_masked;
            return None;
        }
        if is_ctrl && key.code == KeyCode::Char('a') {
            self.cycle_auth_method("gemini", 1);
            return None;
        }
        if is_ctrl && key.code == KeyCode::Char('o') && self.gemini_auth_method == "oauth" {
            self.trigger_provider_oauth("gemini");
            return None;
        }
        if is_ctrl && key.code == KeyCode::Char('i') && self.gemini_auth_method == "oauth" {
            self.trigger_provider_cli_import("gemini");
            return None;
        }

        // Tab switches focus between Auth/API Key (0) and Model List (1)
        if key.code == KeyCode::Tab || key.code == KeyCode::BackTab {
            self.gemini_focus = if self.gemini_focus == 0 { 1 } else { 0 };
            if self.gemini_focus == 1
                && self.gemini_auth_method == "api_key"
                && !self.gemini_key.trim().is_empty()
                && self.verify_rx.is_none()
                && !self.is_verifying
            {
                self.trigger_gemini_verify();
            }
            return None;
        }

        if self.gemini_focus == 0 {
            if self.gemini_auth_method != "api_key" {
                match key.code {
                    KeyCode::Left => self.cycle_auth_method("gemini", -1),
                    KeyCode::Right => self.cycle_auth_method("gemini", 1),
                    KeyCode::Down => {
                        self.gemini_focus = 1;
                    }
                    KeyCode::Enter => {
                        if self.gemini_auth_method == "oauth" {
                            let st =
                                mint_core::provider_auth::provider_auth_status(&self.config, "gemini");
                            if st.oauth_connected {
                                self.gemini_focus = 1;
                            } else {
                                self.trigger_provider_oauth("gemini");
                            }
                        } else {
                            self.gemini_focus = 1;
                        }
                    }
                    _ => {}
                }
                return None;
            }

            // Focused on API Key
            match key.code {
                KeyCode::Down => {
                    self.gemini_focus = 1;
                    if !self.gemini_key.trim().is_empty()
                        && self.verify_rx.is_none()
                        && !self.is_verifying
                    {
                        self.trigger_gemini_verify();
                    }
                }
                KeyCode::Enter => {
                    if !self.gemini_key.trim().is_empty()
                        && self.verify_rx.is_none()
                        && !self.is_verifying
                    {
                        self.trigger_gemini_verify();
                    }
                    self.gemini_focus = 1;
                }
                _ => {
                    Self::edit_text(&mut self.gemini_key, key, is_ctrl);
                    self.verify_error = None;
                }
            }
        } else {
            // Focused on Model List
            let len = self.gemini_models.len();
            match key.code {
                KeyCode::Up => {
                    if self.is_custom_gemini_model {
                        if len > 0 {
                            self.gemini_model_idx = self.gemini_model_idx.saturating_sub(1);
                            self.is_custom_gemini_model = false;
                        }
                    } else if self.gemini_model_idx > 0 {
                        self.gemini_model_idx -= 1;
                    } else {
                        // At top of model list, Up switches back to API Key
                        self.gemini_focus = 0;
                    }
                }
                KeyCode::Down => {
                    if len > 0 && self.gemini_model_idx < len - 1 {
                        self.gemini_model_idx += 1;
                        self.is_custom_gemini_model = self
                            .gemini_models
                            .get(self.gemini_model_idx)
                            .map(|s| s.as_str())
                            == Some("Custom model...");
                    }
                }
                KeyCode::Enter => {
                    if self.is_custom_gemini_model {
                        if !self.custom_gemini_model.trim().is_empty() {
                            self.config.gemini_model = self.custom_gemini_model.trim().to_string();
                            self.config.api_key = self.gemini_key.trim().to_string();
                            self.config.gemini_auth_method = self.gemini_auth_method.clone();
                            self.step = OnboardStep::Services;
                        }
                    } else {
                        if let Some(m) = self.gemini_models.get(self.gemini_model_idx) {
                            if m == "Custom model..." {
                                self.is_custom_gemini_model = true;
                                return None;
                            }
                            self.config.gemini_model = m.clone();
                        }
                        self.config.api_key = self.gemini_key.trim().to_string();
                        self.config.gemini_auth_method = self.gemini_auth_method.clone();
                        self.step = OnboardStep::Services;
                    }
                }
                _ => {
                    if self.is_custom_gemini_model {
                        Self::edit_text(&mut self.custom_gemini_model, key, is_ctrl);
                    }
                }
            }
        }
        None
    }

    fn handle_step2_services_key(
        &mut self,
        key: crossterm::event::KeyEvent,
        _is_ctrl: bool,
    ) -> Option<OnboardOutcome> {
        match key.code {
            KeyCode::Up => {
                if !self.services.is_empty() {
                    self.service_cursor = if self.service_cursor > 0 {
                        self.service_cursor - 1
                    } else {
                        self.services.len() - 1
                    };
                }
            }
            KeyCode::Down => {
                if !self.services.is_empty() {
                    self.service_cursor = if self.service_cursor < self.services.len() - 1 {
                        self.service_cursor + 1
                    } else {
                        0
                    };
                }
            }
            KeyCode::Char(' ') => {
                if let Some(svc) = self.services.get_mut(self.service_cursor) {
                    svc.enabled = !svc.enabled;
                }
            }
            KeyCode::Char('a') => {
                let any_disabled = self.services.iter().any(|s| !s.enabled);
                for s in &mut self.services {
                    s.enabled = any_disabled;
                }
            }
            KeyCode::Char('i') => {
                for s in &mut self.services {
                    s.enabled = !s.enabled;
                }
            }
            KeyCode::Enter => {
                self.build_config_fields();
                if self.service_groups.is_empty() {
                    self.apply_all_to_config();
                    self.step = OnboardStep::Summary;
                } else {
                    self.service_group_idx = 0;
                    self.step = OnboardStep::Config;
                    self.trigger_active_service_fetch();
                }
            }
            _ => {}
        }
        None
    }

    fn handle_step3_config_key(
        &mut self,
        key: crossterm::event::KeyEvent,
        is_ctrl: bool,
        _is_shift: bool,
    ) -> Option<OnboardOutcome> {
        if self.service_groups.is_empty() {
            self.apply_all_to_config();
            self.step = OnboardStep::Summary;
            return None;
        }

        let group_idx = self.service_group_idx;
        let svc_key = self.service_groups[group_idx].service_key;
        let num_fields = self.service_groups[group_idx].field_indices.len();
        let focused_field_rel = self.service_groups[group_idx].focused_field;
        let field_idx = self.service_groups[group_idx].field_indices[focused_field_rel];

        // Provider Auth Method shortcuts for OpenAI and Anthropic
        if matches!(svc_key, "openai" | "anthropic") {
            if is_ctrl && key.code == KeyCode::Char('a') {
                self.cycle_auth_method(svc_key, 1);
                return None;
            }
            if svc_key == "openai" && self.openai_auth_method == "oauth" {
                if is_ctrl && key.code == KeyCode::Char('o') {
                    self.trigger_provider_oauth("openai");
                    return None;
                }
                if is_ctrl && key.code == KeyCode::Char('i') {
                    self.trigger_provider_cli_import("openai");
                    return None;
                }
            }
        }

        // Ctrl+H toggles show_secret if field is secret
        if is_ctrl && key.code == KeyCode::Char('h') {
            if let Some(field) = self.fields.get_mut(field_idx) {
                if field.is_secret {
                    field.show_secret = !field.show_secret;
                }
            }
            return None;
        }

        // Tab or BackTab switches between fields within this service
        if key.code == KeyCode::Tab || key.code == KeyCode::BackTab {
            if num_fields > 1 {
                let next_rel = if focused_field_rel == 0 { 1 } else { 0 };
                self.service_groups[group_idx].focused_field = next_rel;
                if next_rel == 1 {
                    self.trigger_active_service_fetch();
                }
            }
            return None;
        }

        let is_choice = matches!(
            self.fields.get(field_idx).map(|f| &f.field_type),
            Some(FieldType::Choice { .. })
        );

        if is_choice {
            let field = &mut self.fields[field_idx];
            if let FieldType::Choice {
                ref options,
                ref mut selected,
            } = field.field_type
            {
                let len = options.len();
                match key.code {
                    KeyCode::Up => {
                        if field.is_custom {
                            if len > 0 {
                                *selected = selected.saturating_sub(1);
                                field.is_custom = false;
                            }
                        } else if *selected > 0 {
                            *selected -= 1;
                        } else if num_fields > 1 && focused_field_rel == 1 {
                            // At top of model list, Up switches back to the Key input box
                            self.service_groups[group_idx].focused_field = 0;
                        }
                    }
                    KeyCode::Down => {
                        if len > 0 && *selected < len - 1 {
                            *selected += 1;
                            field.is_custom = options.get(*selected).map(|s| s.as_str())
                                == Some("Custom model...");
                        }
                    }
                    KeyCode::Enter => {
                        if field.is_custom {
                            if !field.custom_value.trim().is_empty() {
                                field.value = field.custom_value.trim().to_string();
                                self.advance_service_group();
                            }
                        } else if let Some(opt) = options.get(*selected) {
                            if opt == "Custom model..." {
                                field.is_custom = true;
                                return None;
                            }
                            field.value = opt.clone();
                            self.advance_service_group();
                        }
                    }
                    _ => {
                        if field.is_custom {
                            Self::edit_text(&mut field.custom_value, key, is_ctrl);
                        }
                    }
                }
            }
        } else {
            // Text field (or OAuth/CLI status box when provider auth != api_key)
            let non_api_key_mode =
                matches!(svc_key, "openai" | "anthropic") && self.auth_method_for(svc_key) != "api_key";
            if non_api_key_mode && focused_field_rel == 0 {
                match key.code {
                    KeyCode::Left => self.cycle_auth_method(svc_key, -1),
                    KeyCode::Right => self.cycle_auth_method(svc_key, 1),
                    KeyCode::Down => {
                        if num_fields > 1 {
                            self.service_groups[group_idx].focused_field = 1;
                            self.trigger_active_service_fetch();
                        }
                    }
                    KeyCode::Enter => {
                        if svc_key == "openai" && self.openai_auth_method == "oauth" {
                            let st =
                                mint_core::provider_auth::provider_auth_status(&self.config, "openai");
                            if !st.oauth_connected {
                                self.trigger_provider_oauth("openai");
                                return None;
                            }
                        }
                        if num_fields > 1 {
                            self.service_groups[group_idx].focused_field = 1;
                            self.trigger_active_service_fetch();
                        } else {
                            self.advance_service_group();
                        }
                    }
                    _ => {}
                }
                return None;
            }

            // Text field
            match key.code {
                KeyCode::Down => {
                    if num_fields > 1 && focused_field_rel == 0 {
                        self.service_groups[group_idx].focused_field = 1;
                        self.trigger_active_service_fetch();
                    }
                }
                KeyCode::Up => {
                    if num_fields > 1 && focused_field_rel == 1 {
                        self.service_groups[group_idx].focused_field = 0;
                    }
                }
                KeyCode::Enter => {
                    if num_fields > 1 && focused_field_rel == 0 {
                        // Advance to the model picker in the same service
                        self.service_groups[group_idx].focused_field = 1;
                        self.trigger_active_service_fetch();
                    } else {
                        // Advance to the next service
                        self.advance_service_group();
                    }
                }
                _ => {
                    if let Some(field) = self.fields.get_mut(field_idx) {
                        Self::edit_text(&mut field.value, key, is_ctrl);
                    }
                }
            }
        }
        None
    }

    fn advance_service_group(&mut self) {
        if self.service_group_idx + 1 < self.service_groups.len() {
            self.service_group_idx += 1;
            self.trigger_active_service_fetch();
        } else {
            self.apply_all_to_config();
            self.step = OnboardStep::Summary;
        }
    }

    fn handle_step4_summary_key(
        &mut self,
        key: crossterm::event::KeyEvent,
        _is_ctrl: bool,
    ) -> Option<OnboardOutcome> {
        match key.code {
            KeyCode::Left | KeyCode::Up => {
                self.summary_action = if self.summary_action > 0 {
                    self.summary_action - 1
                } else {
                    2
                };
            }
            KeyCode::Right | KeyCode::Down | KeyCode::Tab => {
                self.summary_action = if self.summary_action < 2 {
                    self.summary_action + 1
                } else {
                    0
                };
            }
            KeyCode::Enter => match self.summary_action {
                0 => {
                    self.apply_all_to_config();
                    let _ = save_config(&self.config);
                    return Some(OnboardOutcome::SavedAndLaunch);
                }
                1 => {
                    self.apply_all_to_config();
                    let _ = save_config(&self.config);
                    return Some(OnboardOutcome::SavedAndExit);
                }
                _ => {
                    if !self.service_groups.is_empty() {
                        self.service_group_idx = self.service_groups.len().saturating_sub(1);
                        self.step = OnboardStep::Config;
                    } else {
                        self.step = OnboardStep::Services;
                    }
                    return None;
                }
            },
            _ => {}
        }
        None
    }

    fn edit_text(target: &mut String, key: crossterm::event::KeyEvent, is_ctrl: bool) {
        if is_ctrl && key.code == KeyCode::Char('v') {
            if let Ok(mut clipboard) = arboard::Clipboard::new() {
                if let Ok(text) = clipboard.get_text() {
                    target.push_str(text.trim());
                }
            }
            return;
        }
        if is_ctrl && key.code == KeyCode::Char('u') {
            target.clear();
            return;
        }

        match key.code {
            KeyCode::Backspace => {
                target.pop();
            }
            KeyCode::Char(c) if !is_ctrl => {
                target.push(c);
            }
            _ => {}
        }
    }

    // ─────────────────────────────────────────────────────────────────────────
    // UI Rendering
    // ─────────────────────────────────────────────────────────────────────────

    pub fn render(&mut self, frame: &mut ratatui::Frame) {
        let area = frame.area();
        frame.render_widget(Clear, area);

        // Full-screen layout filling the entire terminal window
        let main_chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3), // Stepper Header
                Constraint::Min(10),   // Body (Takes all remaining screen space)
                Constraint::Length(1), // Footer Shortcuts
            ])
            .split(area);

        self.render_stepper_header(frame, main_chunks[0]);

        match self.step {
            OnboardStep::CoreAi => self.render_step_1_core_ai(frame, main_chunks[1]),
            OnboardStep::Services => self.render_step_2_services(frame, main_chunks[1]),
            OnboardStep::Config => self.render_step_3_config(frame, main_chunks[1]),
            OnboardStep::Summary => self.render_step_4_summary(frame, main_chunks[1]),
        }

        self.render_footer(frame, main_chunks[2]);
    }

    fn render_stepper_header(&self, frame: &mut ratatui::Frame, area: Rect) {
        let current_idx = self.step.index();

        let step3_title = if self.step == OnboardStep::Config && !self.service_groups.is_empty() {
            let curr = self.service_group_idx + 1;
            let total = self.service_groups.len();
            format!("3. Config ({curr}/{total})")
        } else {
            "3. Config".to_string()
        };

        let step_spans = vec![
            Self::step_badge("1. Core AI", current_idx == 0, current_idx > 0),
            Span::styled(" ── ", Style::default().fg(MUTED)),
            Self::step_badge("2. Services", current_idx == 1, current_idx > 1),
            Span::styled(" ── ", Style::default().fg(MUTED)),
            Self::step_badge(&step3_title, current_idx == 2, current_idx > 2),
            Span::styled(" ── ", Style::default().fg(MUTED)),
            Self::step_badge("4. Finish", current_idx == 3, false),
        ];

        let header_line = Line::from(step_spans);

        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(SUBTLE))
            .title(Span::styled(
                " Mint Setup Wizard ",
                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
            ));

        let paragraph = Paragraph::new(header_line)
            .block(block)
            .alignment(Alignment::Center);

        frame.render_widget(paragraph, area);
    }

    fn step_badge(title: &str, is_current: bool, is_done: bool) -> Span<'static> {
        if is_current {
            Span::styled(
                format!(" [{title}] "),
                Style::default()
                    .fg(SELECTION_TEXT)
                    .bg(SELECTION_BACKGROUND)
                    .add_modifier(Modifier::BOLD),
            )
        } else if is_done {
            Span::styled(
                format!(" ✔ {title} "),
                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(format!(" {title} "), Style::default().fg(MUTED))
        }
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Screen 1: Core AI (Google Gemini API Key + Model Selection)
    // ─────────────────────────────────────────────────────────────────────────

    fn render_step_1_core_ai(&self, frame: &mut ratatui::Frame, area: Rect) {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(SUBTLE))
            .title(Span::styled(
                " Step 1: Core AI (Google Gemini) ",
                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
            ));

        let inner = block.inner(area);
        frame.render_widget(block, area);

        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .margin(1)
            .constraints([
                Constraint::Length(1),                                               // Subtitle
                Constraint::Length(1),                                               // Auth method bar
                Constraint::Length(3),                                               // Key input / OAuth box
                Constraint::Length(1),                                               // Tip line
                Constraint::Min(8), // Vertical Model List
                Constraint::Length(if self.is_custom_gemini_model { 3 } else { 0 }), // Custom input
                Constraint::Length(2), // Bottom Action Hint
            ])
            .split(inner);

        // Subtitle
        let subtitle = Paragraph::new(
            "Gemini is the primary engine powering Mint CLI. Choose API Key, Google OAuth, or CLI Bridge."
        ).style(Style::default().fg(MUTED));
        frame.render_widget(subtitle, chunks[0]);
        frame.render_widget(Paragraph::new(self.render_auth_method_bar("gemini")), chunks[1]);

        // Key Input Box (or OAuth / CLI box)
        let is_key_focused = self.gemini_focus == 0;
        if self.gemini_auth_method != "api_key" {
            let box_widget =
                self.render_non_apikey_box("gemini", &self.gemini_auth_method, is_key_focused);
            frame.render_widget(box_widget, chunks[2]);
        } else {
            let mut key_spans = Vec::new();
            if self.gemini_key.is_empty() {
                key_spans.push(Span::styled(
                    "(Paste your Gemini API key here with Ctrl+V)",
                    Style::default().fg(MUTED),
                ));
            } else if self.gemini_masked {
                key_spans.push(Span::styled(
                    "•".repeat(self.gemini_key.chars().count().min(50)),
                    Style::default().fg(TEXT),
                ));
            } else {
                key_spans.push(Span::styled(&self.gemini_key, Style::default().fg(TEXT)));
            }
            if is_key_focused {
                key_spans.push(Span::styled("█", Style::default().fg(TEXT)));
            }
            let key_disp = Line::from(key_spans);

            let mask_hint = if self.gemini_masked {
                "[Ctrl+H: Show]"
            } else {
                "[Ctrl+H: Hide]"
            };

            let key_border_color = if is_key_focused { TEXT } else { SUBTLE };
            let key_title = if is_key_focused {
                Line::from(vec![
                    Span::styled(
                        " API Key ",
                        Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        " [ EDITING ] ",
                        Style::default()
                            .fg(SELECTION_TEXT)
                            .bg(SELECTION_BACKGROUND)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(" "),
                    Span::styled(mask_hint, Style::default().fg(BLUE)),
                ])
            } else if !self.gemini_key.is_empty() {
                Line::from(vec![
                    Span::styled(
                        " ✔ API Key (Configured · Tab to edit) ",
                        Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(mask_hint, Style::default().fg(MUTED)),
                ])
            } else {
                Line::from(vec![
                    Span::styled(" API Key (Tab to edit) ", Style::default().fg(MUTED)),
                    Span::styled(mask_hint, Style::default().fg(MUTED)),
                ])
            };

            let key_block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(key_border_color))
                .title(key_title);

            frame.render_widget(Paragraph::new(key_disp).block(key_block), chunks[2]);
        }

        // Tip line
        let tip_text = if is_key_focused {
            match self.gemini_auth_method.as_str() {
                "oauth" => "Press [Ctrl+O] to sign in with Google, [Ctrl+I] to import CLI session, or [Tab] for models.",
                "cli" => "Uses local `agy` or `gemini` CLI. Press [Tab]/[Enter] for models, or [Ctrl+A] to switch auth.",
                _ => "Paste with Ctrl+V. Press [Enter] or [Tab] to switch to model list, or [Ctrl+A] for OAuth/CLI.",
            }
        } else {
            "Use [↑/↓] to select a model. Press [Enter] to continue, or [Tab] to edit credentials."
        };
        let tip_line = Line::from(vec![
            Span::styled("• Tip: ", Style::default().fg(MUTED)),
            Span::styled(tip_text, Style::default().fg(MUTED)),
        ]);
        frame.render_widget(Paragraph::new(tip_line), chunks[3]);

        // Vertical Model List
        let is_model_focused = self.gemini_focus == 1;
        let model_items: Vec<ListItem> = self
            .gemini_models
            .iter()
            .enumerate()
            .map(|(i, model)| {
                let is_sel = i == self.gemini_model_idx;
                let radio = if is_sel { " ◉ " } else { " ○ " };
                let cursor = if is_sel { " › " } else { "   " };

                let desc = match model.as_str() {
                    "gemini-2.5-flash" => "Recommended · Ultra-fast, multipurpose, thinking",
                    "gemini-2.5-pro" => "Complex reasoning & deep coding",
                    "gemini-3.6-flash" => "Latest experimental release",
                    "gemini-2.0-flash" => "Fast low-latency responses",
                    "gemini-1.5-pro" => "High context window fallback",
                    "gemini-1.5-flash" => "Lightweight fallback",
                    "Custom model..." => "Specify your own model identifier",
                    _ => "",
                };

                if is_model_focused && is_sel {
                    let line = Line::from(vec![
                        Span::styled(
                            cursor,
                            Style::default()
                                .fg(SELECTION_TEXT)
                                .bg(SELECTION_BACKGROUND)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            radio,
                            Style::default()
                                .fg(SELECTION_TEXT)
                                .bg(SELECTION_BACKGROUND)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            format!("{:<20}", model),
                            Style::default()
                                .fg(SELECTION_TEXT)
                                .bg(SELECTION_BACKGROUND)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            "  ",
                            Style::default().fg(SELECTION_TEXT).bg(SELECTION_BACKGROUND),
                        ),
                        Span::styled(
                            desc,
                            Style::default().fg(SELECTION_TEXT).bg(SELECTION_BACKGROUND),
                        ),
                    ]);
                    ListItem::new(line).style(Style::default().bg(SELECTION_BACKGROUND))
                } else if is_sel {
                    let line = Line::from(vec![
                        Span::styled(" › ", Style::default().fg(SUBTLE)),
                        Span::styled(radio, Style::default().fg(SUBTLE)),
                        Span::styled(format!("{:<20}", model), Style::default().fg(TEXT)),
                        Span::raw("  "),
                        Span::styled(format!("{desc} (selected)"), Style::default().fg(MUTED)),
                    ]);
                    ListItem::new(line)
                } else {
                    let line = Line::from(vec![
                        Span::raw("   "),
                        Span::styled(radio, Style::default().fg(MUTED)),
                        Span::styled(format!("{:<20}", model), Style::default().fg(TEXT)),
                        Span::raw("  "),
                        Span::styled(desc, Style::default().fg(MUTED)),
                    ]);
                    ListItem::new(line)
                }
            })
            .collect();

        let spinner_chars = ["⠋", "⠙", "⠹", "⠸"];
        let model_status = if self.is_verifying {
            let sp = spinner_chars[self.spinner_tick % spinner_chars.len()];
            format!("[{sp} Discovering models...]")
        } else if self.verify_error.is_some() {
            "[⚠️ Offline presets]".to_string()
        } else {
            format!(
                "[✓ {} models loaded]",
                self.gemini_models.len().saturating_sub(1).max(1)
            )
        };

        let model_border_color = if is_model_focused { TEXT } else { SUBTLE };
        let model_title = if is_model_focused {
            Line::from(vec![
                Span::styled(
                    " Default Model ",
                    Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    " [ SELECTING ] ",
                    Style::default()
                        .fg(SELECTION_TEXT)
                        .bg(SELECTION_BACKGROUND)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(" (↑/↓ to choose) ", Style::default().fg(MUTED)),
                Span::styled(
                    format!(" {model_status} "),
                    Style::default().fg(if self.is_verifying { ACCENT } else { BLUE }),
                ),
            ])
        } else {
            Line::from(vec![
                Span::styled(
                    " Default Model (Press Tab or ↓ to select) ",
                    Style::default().fg(MUTED),
                ),
                Span::styled(
                    format!(" {model_status} "),
                    Style::default().fg(if self.is_verifying { ACCENT } else { BLUE }),
                ),
            ])
        };

        let list_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(model_border_color))
            .title(model_title);

        let mut list_state = ListState::default();
        list_state.select(Some(self.gemini_model_idx));
        frame.render_stateful_widget(
            List::new(model_items).block(list_block),
            chunks[4],
            &mut list_state,
        );

        // Custom Model Input Box
        if self.is_custom_gemini_model {
            let is_custom_focused = self.gemini_focus == 1;
            let custom_border_color = if is_custom_focused { TEXT } else { SUBTLE };
            let custom_title = if is_custom_focused {
                Line::from(vec![
                    Span::styled(
                        " Custom Model Identifier ",
                        Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        " [ EDITING ] ",
                        Style::default()
                            .fg(SELECTION_TEXT)
                            .bg(SELECTION_BACKGROUND)
                            .add_modifier(Modifier::BOLD),
                    ),
                ])
            } else {
                Line::from(vec![Span::styled(
                    " Custom Model Identifier ",
                    Style::default().fg(MUTED),
                )])
            };
            let custom_block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(custom_border_color))
                .title(custom_title);
            let mut custom_spans = Vec::new();
            if self.custom_gemini_model.is_empty() {
                custom_spans.push(Span::styled(
                    "(Type custom model identifier, e.g. gemini-2.0-flash-exp)",
                    Style::default().fg(MUTED),
                ));
            } else {
                custom_spans.push(Span::styled(
                    &self.custom_gemini_model,
                    Style::default().fg(TEXT),
                ));
            }
            if is_custom_focused {
                custom_spans.push(Span::styled("█", Style::default().fg(TEXT)));
            }
            frame.render_widget(
                Paragraph::new(Line::from(custom_spans)).block(custom_block),
                chunks[5],
            );
        }

        // Bottom Action Hint
        let action_hint = if is_key_focused {
            Paragraph::new(Line::from(vec![
                Span::styled(" [ Esc: Cancel ] ", Style::default().fg(MUTED)),
                Span::raw("   "),
                Span::styled(
                    " [ Enter / Tab: Select Model ➔ ] ",
                    Style::default().fg(TEXT),
                ),
            ]))
            .alignment(Alignment::Right)
        } else {
            Paragraph::new(Line::from(vec![
                Span::styled(" [ Tab: Back to Auth / Key ] ", Style::default().fg(MUTED)),
                Span::raw("   "),
                Span::styled(
                    " [ Enter: Continue to Services ➔ ] ",
                    Style::default()
                        .fg(SELECTION_TEXT)
                        .bg(SELECTION_BACKGROUND)
                        .add_modifier(Modifier::BOLD),
                ),
            ]))
            .alignment(Alignment::Right)
        };
        frame.render_widget(action_hint, chunks[6]);
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Screen 2: Services Checklist (Unified Vertical List)
    // ─────────────────────────────────────────────────────────────────────────

    fn render_step_2_services(&mut self, frame: &mut ratatui::Frame, area: Rect) {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(SUBTLE))
            .title(Span::styled(
                " Step 2: QuickStart Services & Providers ",
                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
            ));

        let inner = block.inner(area);
        frame.render_widget(block, area);

        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .margin(1)
            .constraints([
                Constraint::Length(2), // Subtitle
                Constraint::Min(10),   // Service list
                Constraint::Length(2), // Action hint
            ])
            .split(inner);

        // Subtitle
        let subtitle = Paragraph::new(
            "Select additional AI providers, search engines, and messaging bridges to enable.\nUse ↑/↓ Arrow keys to navigate, Space to toggle [x], and Enter to confirm."
        ).style(Style::default().fg(MUTED));
        frame.render_widget(subtitle, chunks[0]);

        // Build list items with category headers
        let mut list_items = Vec::new();
        let mut cur_category = "";
        let list_inner_width = chunks[1].width.saturating_sub(2) as usize;

        for (i, svc) in self.services.iter().enumerate() {
            let is_cursor = i == self.service_cursor;
            let check_icon = if svc.enabled { " ◉ " } else { " ○ " };
            let cursor_prefix = if is_cursor { " › " } else { "   " };

            let mut lines = Vec::new();
            if svc.category != cur_category {
                cur_category = svc.category;
                lines.push(Line::from(vec![Span::styled(
                    format!("  ── {} ──", svc.category),
                    Style::default().fg(BLUE).add_modifier(Modifier::BOLD),
                )]));
            }

            if is_cursor {
                let check_style = Style::default()
                    .fg(if svc.enabled {
                        Color::Black
                    } else {
                        Color::DarkGray
                    })
                    .bg(SELECTION_BACKGROUND)
                    .add_modifier(Modifier::BOLD);

                let desc_part = format!("  — {}", svc.description);
                let full_row_text = format!("{cursor_prefix}{check_icon}{}{desc_part}", svc.name);
                let visual_width = UnicodeWidthStr::width(full_row_text.as_str());
                let pad_len = list_inner_width.saturating_sub(visual_width);

                lines.push(Line::from(vec![
                    Span::styled(
                        cursor_prefix,
                        Style::default()
                            .fg(SELECTION_TEXT)
                            .bg(SELECTION_BACKGROUND)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(check_icon, check_style),
                    Span::styled(
                        svc.name,
                        Style::default()
                            .fg(SELECTION_TEXT)
                            .bg(SELECTION_BACKGROUND)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        desc_part,
                        Style::default().fg(SELECTION_TEXT).bg(SELECTION_BACKGROUND),
                    ),
                    Span::styled(
                        " ".repeat(pad_len),
                        Style::default().bg(SELECTION_BACKGROUND),
                    ),
                ]));
                list_items.push(ListItem::new(lines));
            } else {
                let name_style = if svc.enabled {
                    Style::default().fg(TEXT)
                } else {
                    Style::default().fg(MUTED)
                };
                let check_color = if svc.enabled { ACCENT } else { MUTED };

                lines.push(Line::from(vec![
                    Span::raw(cursor_prefix),
                    Span::styled(
                        check_icon,
                        Style::default()
                            .fg(check_color)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(svc.name, name_style),
                    Span::styled(
                        format!("  — {}", svc.description),
                        Style::default().fg(MUTED),
                    ),
                ]));
                list_items.push(ListItem::new(lines));
            }
        }

        let list_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(TEXT))
            .title(Line::from(vec![
                Span::styled(
                    " Available Services ",
                    Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    " [ SELECTING ] ",
                    Style::default()
                        .fg(SELECTION_TEXT)
                        .bg(SELECTION_BACKGROUND)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    " [Space: Toggle | a: All | i: Invert] ",
                    Style::default().fg(MUTED),
                ),
            ]));

        let mut list_state = ListState::default();
        list_state.select(Some(self.service_cursor));
        frame.render_stateful_widget(
            List::new(list_items).block(list_block),
            chunks[1],
            &mut list_state,
        );

        // Action Line
        let enabled_count = self.services.iter().filter(|s| s.enabled).count();
        let action_hint = Paragraph::new(Line::from(vec![
            Span::styled(
                format!("Enabled: {enabled_count} services   "),
                Style::default().fg(TEXT),
            ),
            Span::styled(" [ ⬅ Back (Esc) ] ", Style::default().fg(MUTED)),
            Span::raw("   "),
            Span::styled(
                " [ Enter: Configure Selected Services ➔ ] ",
                Style::default()
                    .fg(SELECTION_TEXT)
                    .bg(SELECTION_BACKGROUND)
                    .add_modifier(Modifier::BOLD),
            ),
        ]))
        .alignment(Alignment::Right);
        frame.render_widget(action_hint, chunks[2]);
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Screen 3: Configuration Form (Grouped per Service, Key + Model unified)
    // ─────────────────────────────────────────────────────────────────────────

    fn render_step_3_config(&self, frame: &mut ratatui::Frame, area: Rect) {
        if self.service_groups.is_empty() {
            let block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(SUBTLE))
                .title(Span::styled(
                    " Step 3: Service Configurations ",
                    Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                ));
            let inner = block.inner(area);
            frame.render_widget(block, area);
            let notice = Paragraph::new(
                "\n  ✔ Core AI (Gemini) is configured.\n\n  No additional services were selected in Step 2.\n  Press [Enter] to proceed to Summary and Save.",
            )
            .style(Style::default().fg(TEXT));
            frame.render_widget(notice, inner);
            return;
        }

        let group = &self.service_groups[self.service_group_idx];
        let curr_idx = self.service_group_idx + 1;
        let total_services = self.service_groups.len();

        let title = format!(
            " Step 3: Configure {} ({curr_idx} of {total_services}) ",
            group.service_name
        );

        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(SUBTLE))
            .title(Span::styled(
                title,
                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
            ));

        let inner = block.inner(area);
        frame.render_widget(block, area);

        let num_fields = group.field_indices.len();
        let focused_rel = group.focused_field;

        if num_fields == 2 {
            let f0 = &self.fields[group.field_indices[0]];
            let f1 = &self.fields[group.field_indices[1]];

            if matches!(f0.field_type, FieldType::Text)
                && matches!(f1.field_type, FieldType::Choice { .. })
            {
                // Unified: Key on top, Model picker below
                let is_custom = f1.is_custom;
                let is_f0_focused = focused_rel == 0;
                let is_f1_focused = focused_rel == 1;

                let chunks = Layout::default()
                    .direction(Direction::Vertical)
                    .margin(1)
                    .constraints([
                        Constraint::Length(2),                             // Subtitle
                        Constraint::Length(3),                             // Field 0: API Key / URL
                        Constraint::Length(1),                             // Tip line
                        Constraint::Min(8),                                // Field 1: Model Picker
                        Constraint::Length(if is_custom { 3 } else { 0 }), // Custom input box
                        Constraint::Length(2),                             // Bottom Action Hint
                    ])
                    .split(inner);

                let supports_multi_auth = matches!(group.service_key, "openai" | "anthropic");
                let active_auth_method = self.auth_method_for(group.service_key);

                if supports_multi_auth {
                    let header_lines = vec![
                        Line::from(Span::styled(
                            format!("{}.", group.description),
                            Style::default().fg(MUTED),
                        )),
                        self.render_auth_method_bar(group.service_key),
                    ];
                    frame.render_widget(Paragraph::new(header_lines), chunks[0]);
                } else {
                    let subtitle = Paragraph::new(format!(
                        "{}.\nKeys and secrets are stored locally in ~/.config/mint/config.json.",
                        group.description
                    ))
                    .style(Style::default().fg(MUTED));
                    frame.render_widget(subtitle, chunks[0]);
                }

                // Field 0: Text Input (or OAuth/CLI box when provider auth != api_key)
                if supports_multi_auth && active_auth_method != "api_key" {
                    let auth_box = self.render_non_apikey_box(
                        group.service_key,
                        active_auth_method,
                        is_f0_focused,
                    );
                    frame.render_widget(auth_box, chunks[1]);
                } else {
                    let mut val_spans = Vec::new();
                    if f0.value.is_empty() {
                        val_spans.push(Span::styled(
                            format!("(Type or paste {} here)", f0.label),
                            Style::default().fg(MUTED),
                        ));
                    } else if f0.is_secret && !f0.show_secret {
                        val_spans.push(Span::styled(
                            "•".repeat(f0.value.chars().count().min(50)),
                            Style::default().fg(TEXT),
                        ));
                    } else {
                        val_spans.push(Span::styled(&f0.value, Style::default().fg(TEXT)));
                    }
                    if is_f0_focused {
                        val_spans.push(Span::styled("█", Style::default().fg(TEXT)));
                    }

                    let mask_badge = if f0.is_secret {
                        if f0.show_secret {
                            " [Ctrl+H: Hide]"
                        } else {
                            " [Ctrl+H: Show]"
                        }
                    } else {
                        ""
                    };

                    let f0_border = if is_f0_focused { TEXT } else { SUBTLE };
                    let f0_title = if is_f0_focused {
                        Line::from(vec![
                            Span::styled(
                                format!(" {} ", f0.label),
                                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                            ),
                            Span::styled(
                                " [ EDITING ] ",
                                Style::default()
                                    .fg(SELECTION_TEXT)
                                    .bg(SELECTION_BACKGROUND)
                                    .add_modifier(Modifier::BOLD),
                            ),
                            Span::raw(" "),
                            Span::styled(mask_badge, Style::default().fg(BLUE)),
                        ])
                    } else if !f0.value.is_empty() {
                        Line::from(vec![
                            Span::styled(
                                format!(" ✔ {} (Configured · Tab to edit) ", f0.label),
                                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                            ),
                            Span::styled(mask_badge, Style::default().fg(MUTED)),
                        ])
                    } else {
                        Line::from(vec![
                            Span::styled(
                                format!(" {} (Tab to edit) ", f0.label),
                                Style::default().fg(MUTED),
                            ),
                            Span::styled(mask_badge, Style::default().fg(MUTED)),
                        ])
                    };

                    let f0_block = Block::default()
                        .borders(Borders::ALL)
                        .border_type(BorderType::Rounded)
                        .border_style(Style::default().fg(f0_border))
                        .title(f0_title);

                    frame.render_widget(
                        Paragraph::new(Line::from(val_spans)).block(f0_block),
                        chunks[1],
                    );
                }

                let tip_text = if is_f0_focused {
                    "Press [Enter] or [Tab] to switch to model selection."
                } else {
                    "Press [↑/↓] to change model. Press [Enter] to continue, or [Tab] to edit key."
                };
                let tip = Line::from(vec![
                    Span::styled("• Tip: ", Style::default().fg(MUTED)),
                    Span::styled(tip_text, Style::default().fg(MUTED)),
                ]);
                frame.render_widget(Paragraph::new(tip), chunks[2]);

                // Field 1: Model Choice Picker
                if let FieldType::Choice {
                    ref options,
                    selected,
                } = f1.field_type
                {
                    let list_items: Vec<ListItem> = options
                        .iter()
                        .enumerate()
                        .map(|(i, opt)| {
                            let is_sel = i == selected;
                            let radio = if is_sel { " ◉ " } else { " ○ " };
                            let cursor = if is_sel { " › " } else { "   " };

                            if is_f1_focused && is_sel {
                                let line = Line::from(vec![
                                    Span::styled(
                                        cursor,
                                        Style::default()
                                            .fg(SELECTION_TEXT)
                                            .bg(SELECTION_BACKGROUND)
                                            .add_modifier(Modifier::BOLD),
                                    ),
                                    Span::styled(
                                        radio,
                                        Style::default()
                                            .fg(SELECTION_TEXT)
                                            .bg(SELECTION_BACKGROUND)
                                            .add_modifier(Modifier::BOLD),
                                    ),
                                    Span::styled(
                                        opt,
                                        Style::default()
                                            .fg(SELECTION_TEXT)
                                            .bg(SELECTION_BACKGROUND)
                                            .add_modifier(Modifier::BOLD),
                                    ),
                                ]);
                                ListItem::new(line).style(Style::default().bg(SELECTION_BACKGROUND))
                            } else if is_sel {
                                let line = Line::from(vec![
                                    Span::styled(" › ", Style::default().fg(SUBTLE)),
                                    Span::styled(radio, Style::default().fg(SUBTLE)),
                                    Span::styled(opt, Style::default().fg(TEXT)),
                                    Span::styled(" (selected)", Style::default().fg(MUTED)),
                                ]);
                                ListItem::new(line)
                            } else {
                                let line = Line::from(vec![
                                    Span::raw("   "),
                                    Span::styled(radio, Style::default().fg(MUTED)),
                                    Span::styled(opt, Style::default().fg(TEXT)),
                                ]);
                                ListItem::new(line)
                            }
                        })
                        .collect();

                    let spinner_chars = ["⠋", "⠙", "⠹", "⠸"];
                    let status_badge = if self.is_fetching_service_models {
                        let sp = spinner_chars[self.spinner_tick % spinner_chars.len()];
                        format!("[{sp} Discovering models...]")
                    } else {
                        format!(
                            "[✓ {} models loaded]",
                            options.len().saturating_sub(1).max(1)
                        )
                    };

                    let f1_border = if is_f1_focused { TEXT } else { SUBTLE };
                    let f1_title = if is_f1_focused {
                        Line::from(vec![
                            Span::styled(
                                format!(" Default {} ", f1.label),
                                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                            ),
                            Span::styled(
                                " [ SELECTING ] ",
                                Style::default()
                                    .fg(SELECTION_TEXT)
                                    .bg(SELECTION_BACKGROUND)
                                    .add_modifier(Modifier::BOLD),
                            ),
                            Span::styled(" (↑/↓ to select) ", Style::default().fg(MUTED)),
                            Span::styled(
                                format!(" {status_badge} "),
                                Style::default().fg(if self.is_fetching_service_models {
                                    ACCENT
                                } else {
                                    BLUE
                                }),
                            ),
                        ])
                    } else {
                        Line::from(vec![
                            Span::styled(
                                format!(" Default {} (Press Tab or ↓ to select) ", f1.label),
                                Style::default().fg(MUTED),
                            ),
                            Span::styled(
                                format!(" {status_badge} "),
                                Style::default().fg(if self.is_fetching_service_models {
                                    ACCENT
                                } else {
                                    BLUE
                                }),
                            ),
                        ])
                    };

                    let list_block = Block::default()
                        .borders(Borders::ALL)
                        .border_type(BorderType::Rounded)
                        .border_style(Style::default().fg(f1_border))
                        .title(f1_title);

                    let mut list_state = ListState::default();
                    list_state.select(Some(selected));
                    frame.render_stateful_widget(
                        List::new(list_items).block(list_block),
                        chunks[3],
                        &mut list_state,
                    );

                    if is_custom {
                        let custom_border = if is_f1_focused { TEXT } else { SUBTLE };
                        let custom_title = if is_f1_focused {
                            Line::from(vec![
                                Span::styled(
                                    format!(" Custom {} Identifier ", f1.label),
                                    Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                                ),
                                Span::styled(
                                    " [ EDITING ] ",
                                    Style::default()
                                        .fg(SELECTION_TEXT)
                                        .bg(SELECTION_BACKGROUND)
                                        .add_modifier(Modifier::BOLD),
                                ),
                            ])
                        } else {
                            Line::from(vec![Span::styled(
                                format!(" Custom {} Identifier ", f1.label),
                                Style::default().fg(MUTED),
                            )])
                        };

                        let custom_block = Block::default()
                            .borders(Borders::ALL)
                            .border_type(BorderType::Rounded)
                            .border_style(Style::default().fg(custom_border))
                            .title(custom_title);

                        let mut custom_spans = Vec::new();
                        if f1.custom_value.is_empty() {
                            custom_spans.push(Span::styled(
                                "(Type custom model identifier)",
                                Style::default().fg(MUTED),
                            ));
                        } else {
                            custom_spans
                                .push(Span::styled(&f1.custom_value, Style::default().fg(TEXT)));
                        }
                        if is_f1_focused {
                            custom_spans.push(Span::styled("█", Style::default().fg(TEXT)));
                        }
                        frame.render_widget(
                            Paragraph::new(Line::from(custom_spans)).block(custom_block),
                            chunks[4],
                        );
                    }
                }

                let next_label = if curr_idx < total_services {
                    " [ Enter: Next Service ➔ ] "
                } else {
                    " [ Enter: Continue to Finish ➔ ] "
                };

                let action_hint = if is_f0_focused {
                    Paragraph::new(Line::from(vec![
                        Span::styled(" [ Esc: Back ] ", Style::default().fg(MUTED)),
                        Span::raw("   "),
                        Span::styled(
                            " [ Enter / Tab: Next Field (Select Model) ➔ ] ",
                            Style::default().fg(TEXT),
                        ),
                    ]))
                    .alignment(Alignment::Right)
                } else {
                    Paragraph::new(Line::from(vec![
                        Span::styled(" [ Tab: Back to Key ] ", Style::default().fg(MUTED)),
                        Span::raw("   "),
                        Span::styled(
                            next_label,
                            Style::default()
                                .fg(SELECTION_TEXT)
                                .bg(SELECTION_BACKGROUND)
                                .add_modifier(Modifier::BOLD),
                        ),
                    ]))
                    .alignment(Alignment::Right)
                };
                frame.render_widget(action_hint, chunks[5]);
                return;
            } else {
                // Two text fields (e.g. Bot Token + Chat ID)
                let chunks = Layout::default()
                    .direction(Direction::Vertical)
                    .margin(1)
                    .constraints([
                        Constraint::Length(2), // Subtitle
                        Constraint::Length(3), // Field 0
                        Constraint::Length(1), // Hint 0
                        Constraint::Length(3), // Field 1
                        Constraint::Length(1), // Hint 1
                        Constraint::Min(2),    // Spacing
                        Constraint::Length(2), // Action buttons
                    ])
                    .split(inner);

                let subtitle = Paragraph::new(format!(
                    "{}.\nKeys and secrets are stored locally in ~/.config/mint/config.json.",
                    group.description
                ))
                .style(Style::default().fg(MUTED));
                frame.render_widget(subtitle, chunks[0]);

                for (slot, (f, idx_rel)) in [(&f0, 0), (&f1, 1)].into_iter().enumerate() {
                    let is_active = focused_rel == idx_rel;
                    let mut val_spans = Vec::new();
                    if f.value.is_empty() {
                        val_spans.push(Span::styled(
                            format!("(Type or paste {} here)", f.label),
                            Style::default().fg(MUTED),
                        ));
                    } else if f.is_secret && !f.show_secret {
                        val_spans.push(Span::styled(
                            "•".repeat(f.value.chars().count().min(50)),
                            Style::default().fg(TEXT),
                        ));
                    } else {
                        val_spans.push(Span::styled(&f.value, Style::default().fg(TEXT)));
                    }
                    if is_active {
                        val_spans.push(Span::styled("█", Style::default().fg(TEXT)));
                    }

                    let mask_badge = if f.is_secret {
                        if f.show_secret {
                            " [Ctrl+H: Hide]"
                        } else {
                            " [Ctrl+H: Show]"
                        }
                    } else {
                        ""
                    };

                    let border_color = if is_active { TEXT } else { SUBTLE };

                    let title = if is_active {
                        Line::from(vec![
                            Span::styled(
                                format!(" {} ", f.label),
                                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                            ),
                            Span::styled(
                                " [ EDITING ] ",
                                Style::default()
                                    .fg(SELECTION_TEXT)
                                    .bg(SELECTION_BACKGROUND)
                                    .add_modifier(Modifier::BOLD),
                            ),
                            Span::raw(" "),
                            Span::styled(mask_badge, Style::default().fg(BLUE)),
                        ])
                    } else if !f.value.is_empty() {
                        Line::from(vec![
                            Span::styled(
                                format!(" ✔ {} (Configured · Tab to edit) ", f.label),
                                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                            ),
                            Span::styled(mask_badge, Style::default().fg(MUTED)),
                        ])
                    } else {
                        Line::from(vec![
                            Span::styled(
                                format!(" {} (Tab to edit) ", f.label),
                                Style::default().fg(MUTED),
                            ),
                            Span::styled(mask_badge, Style::default().fg(MUTED)),
                        ])
                    };

                    let b = Block::default()
                        .borders(Borders::ALL)
                        .border_type(BorderType::Rounded)
                        .border_style(Style::default().fg(border_color))
                        .title(title);

                    let chunk_input = if slot == 0 { chunks[1] } else { chunks[3] };
                    let chunk_hint = if slot == 0 { chunks[2] } else { chunks[4] };
                    frame
                        .render_widget(Paragraph::new(Line::from(val_spans)).block(b), chunk_input);
                    frame.render_widget(
                        Paragraph::new(format!("  Example / Hint: {}", f.hint))
                            .style(Style::default().fg(MUTED)),
                        chunk_hint,
                    );
                }

                let next_label = if curr_idx < total_services {
                    " [ Enter: Next Service ➔ ] "
                } else {
                    " [ Enter: Continue to Finish ➔ ] "
                };

                let action_hint = if focused_rel == 0 {
                    Paragraph::new(Line::from(vec![
                        Span::styled(" [ Esc: Back ] ", Style::default().fg(MUTED)),
                        Span::raw("   "),
                        Span::styled(" [ Enter / Tab: Next Field ➔ ] ", Style::default().fg(TEXT)),
                    ]))
                    .alignment(Alignment::Right)
                } else {
                    Paragraph::new(Line::from(vec![
                        Span::styled(" [ Tab: Back to Field 1 ] ", Style::default().fg(MUTED)),
                        Span::raw("   "),
                        Span::styled(
                            next_label,
                            Style::default()
                                .fg(SELECTION_TEXT)
                                .bg(SELECTION_BACKGROUND)
                                .add_modifier(Modifier::BOLD),
                        ),
                    ]))
                    .alignment(Alignment::Right)
                };
                frame.render_widget(action_hint, chunks[6]);
                return;
            }
        }

        // Single field service
        let f0 = &self.fields[group.field_indices[0]];
        match &f0.field_type {
            FieldType::Choice { options, selected } => {
                let chunks = Layout::default()
                    .direction(Direction::Vertical)
                    .margin(1)
                    .constraints([
                        Constraint::Length(2),                                // Subtitle
                        Constraint::Min(8),                                   // Model Picker
                        Constraint::Length(if f0.is_custom { 3 } else { 0 }), // Custom input box
                        Constraint::Length(2),                                // Bottom Action Hint
                    ])
                    .split(inner);

                let subtitle = Paragraph::new(format!(
                    "{}.\nKeys and secrets are stored locally in ~/.config/mint/config.json.",
                    group.description
                ))
                .style(Style::default().fg(MUTED));
                frame.render_widget(subtitle, chunks[0]);

                let list_items: Vec<ListItem> = options
                    .iter()
                    .enumerate()
                    .map(|(i, opt)| {
                        let is_sel = i == *selected;
                        let radio = if is_sel { " ◉ " } else { " ○ " };
                        let cursor = if is_sel { " › " } else { "   " };

                        if is_sel {
                            let line = Line::from(vec![
                                Span::styled(
                                    cursor,
                                    Style::default()
                                        .fg(SELECTION_TEXT)
                                        .bg(SELECTION_BACKGROUND)
                                        .add_modifier(Modifier::BOLD),
                                ),
                                Span::styled(
                                    radio,
                                    Style::default()
                                        .fg(SELECTION_TEXT)
                                        .bg(SELECTION_BACKGROUND)
                                        .add_modifier(Modifier::BOLD),
                                ),
                                Span::styled(
                                    opt,
                                    Style::default()
                                        .fg(SELECTION_TEXT)
                                        .bg(SELECTION_BACKGROUND)
                                        .add_modifier(Modifier::BOLD),
                                ),
                            ]);
                            ListItem::new(line).style(Style::default().bg(SELECTION_BACKGROUND))
                        } else {
                            let line = Line::from(vec![
                                Span::raw("   "),
                                Span::styled(radio, Style::default().fg(MUTED)),
                                Span::styled(opt, Style::default().fg(TEXT)),
                            ]);
                            ListItem::new(line)
                        }
                    })
                    .collect();

                let list_block = Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(TEXT))
                    .title(Line::from(vec![
                        Span::styled(
                            format!(" Default {} ", f0.label),
                            Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            " [ SELECTING ] ",
                            Style::default()
                                .fg(SELECTION_TEXT)
                                .bg(SELECTION_BACKGROUND)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            format!(
                                " (↑/↓ to select) [✓ {} models loaded] ",
                                options.len().saturating_sub(1).max(1)
                            ),
                            Style::default().fg(MUTED),
                        ),
                    ]));

                let mut list_state = ListState::default();
                list_state.select(Some(*selected));
                frame.render_stateful_widget(
                    List::new(list_items).block(list_block),
                    chunks[1],
                    &mut list_state,
                );

                if f0.is_custom {
                    let custom_block = Block::default()
                        .borders(Borders::ALL)
                        .border_type(BorderType::Rounded)
                        .border_style(Style::default().fg(TEXT))
                        .title(Line::from(vec![
                            Span::styled(
                                format!(" Custom {} Identifier ", f0.label),
                                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                            ),
                            Span::styled(
                                " [ EDITING ] ",
                                Style::default()
                                    .fg(SELECTION_TEXT)
                                    .bg(SELECTION_BACKGROUND)
                                    .add_modifier(Modifier::BOLD),
                            ),
                        ]));
                    let mut custom_spans = Vec::new();
                    if f0.custom_value.is_empty() {
                        custom_spans.push(Span::styled(
                            "(Type custom model identifier)",
                            Style::default().fg(MUTED),
                        ));
                    } else {
                        custom_spans
                            .push(Span::styled(&f0.custom_value, Style::default().fg(TEXT)));
                    }
                    custom_spans.push(Span::styled("█", Style::default().fg(TEXT)));
                    frame.render_widget(
                        Paragraph::new(Line::from(custom_spans)).block(custom_block),
                        chunks[2],
                    );
                }

                let next_label = if curr_idx < total_services {
                    " [ Enter: Next Service ➔ ] "
                } else {
                    " [ Enter: Continue to Finish ➔ ] "
                };

                let action_hint = Paragraph::new(Line::from(vec![
                    Span::styled(" [ Esc: Back ] ", Style::default().fg(MUTED)),
                    Span::raw("   "),
                    Span::styled(
                        next_label,
                        Style::default()
                            .fg(SELECTION_TEXT)
                            .bg(SELECTION_BACKGROUND)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]))
                .alignment(Alignment::Right);
                frame.render_widget(action_hint, chunks[3]);
            }
            FieldType::Text => {
                let chunks = Layout::default()
                    .direction(Direction::Vertical)
                    .margin(1)
                    .constraints([
                        Constraint::Length(2), // Subtitle
                        Constraint::Length(3), // Input box
                        Constraint::Length(2), // Hint / info
                        Constraint::Min(2),    // Spacing
                        Constraint::Length(2), // Bottom Action Hint
                    ])
                    .split(inner);

                let subtitle = Paragraph::new(format!(
                    "{}.\nKeys and secrets are stored locally in ~/.config/mint/config.json.",
                    group.description
                ))
                .style(Style::default().fg(MUTED));
                frame.render_widget(subtitle, chunks[0]);

                let mut val_spans = Vec::new();
                if f0.value.is_empty() {
                    val_spans.push(Span::styled(
                        format!("(Type or paste {} here)", f0.label),
                        Style::default().fg(MUTED),
                    ));
                } else if f0.is_secret && !f0.show_secret {
                    val_spans.push(Span::styled(
                        "•".repeat(f0.value.chars().count().min(50)),
                        Style::default().fg(TEXT),
                    ));
                } else {
                    val_spans.push(Span::styled(&f0.value, Style::default().fg(TEXT)));
                }
                val_spans.push(Span::styled("█", Style::default().fg(TEXT)));

                let mask_badge = if f0.is_secret {
                    if f0.show_secret {
                        " [Ctrl+H: Hide]"
                    } else {
                        " [Ctrl+H: Show]"
                    }
                } else {
                    ""
                };

                let f0_block = Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(TEXT))
                    .title(Line::from(vec![
                        Span::styled(
                            format!(" {} ", f0.label),
                            Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            " [ EDITING ] ",
                            Style::default()
                                .fg(SELECTION_TEXT)
                                .bg(SELECTION_BACKGROUND)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::raw(" "),
                        Span::styled(mask_badge, Style::default().fg(BLUE)),
                    ]));

                frame.render_widget(
                    Paragraph::new(Line::from(val_spans)).block(f0_block),
                    chunks[1],
                );
                frame.render_widget(
                    Paragraph::new(format!("Example / Hint: {}", f0.hint))
                        .style(Style::default().fg(MUTED)),
                    chunks[2],
                );

                let next_label = if curr_idx < total_services {
                    " [ Enter: Next Service ➔ ] "
                } else {
                    " [ Enter: Continue to Finish ➔ ] "
                };

                let action_hint = Paragraph::new(Line::from(vec![
                    Span::styled(" [ Esc: Back ] ", Style::default().fg(MUTED)),
                    Span::raw("   "),
                    Span::styled(
                        next_label,
                        Style::default()
                            .fg(SELECTION_TEXT)
                            .bg(SELECTION_BACKGROUND)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]))
                .alignment(Alignment::Right);
                frame.render_widget(action_hint, chunks[4]);
            }
        }
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Screen 4: Summary & Confirmation
    // ─────────────────────────────────────────────────────────────────────────

    fn render_step_4_summary(&self, frame: &mut ratatui::Frame, area: Rect) {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(SUBTLE))
            .title(Span::styled(
                " Step 4: Summary & Confirmation ",
                Style::default().fg(BLUE).add_modifier(Modifier::BOLD),
            ));

        let inner = block.inner(area);
        frame.render_widget(block, area);

        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .margin(1)
            .constraints([
                Constraint::Length(1), // Subtitle
                Constraint::Min(10),   // Overview card
                Constraint::Length(3), // Action buttons
            ])
            .split(inner);

        frame.render_widget(
            Paragraph::new("Review your workspace configuration before saving:")
                .style(Style::default().fg(MUTED)),
            chunks[0],
        );

        let mut summary_lines = Vec::new();
        let core_model = if self.is_custom_gemini_model {
            &self.custom_gemini_model
        } else {
            self.gemini_models
                .get(self.gemini_model_idx)
                .map(|s| s.as_str())
                .unwrap_or("gemini-2.5-flash")
        };
        let gemini_key_mask = format_masked_key(&self.gemini_key);
        summary_lines.push(Line::from(vec![
            Span::styled(
                "  ✔ Core AI:       ",
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("Google Gemini ({core_model}) • Key: {gemini_key_mask}"),
                Style::default().fg(TEXT),
            ),
        ]));

        let enabled_ai: Vec<&str> = self
            .services
            .iter()
            .filter(|s| s.category == "AI Providers" && s.enabled)
            .map(|s| s.name)
            .collect();
        if !enabled_ai.is_empty() {
            summary_lines.push(Line::from(vec![
                Span::styled(
                    "  ✔ AI Providers:  ",
                    Style::default().fg(BLUE).add_modifier(Modifier::BOLD),
                ),
                Span::styled(enabled_ai.join(", "), Style::default().fg(TEXT)),
            ]));
        }

        let enabled_search: Vec<&str> = self
            .services
            .iter()
            .filter(|s| s.category == "Search Engines" && s.enabled)
            .map(|s| s.name)
            .collect();
        if !enabled_search.is_empty() {
            summary_lines.push(Line::from(vec![
                Span::styled(
                    "  ✔ Web Search:    ",
                    Style::default().fg(BLUE).add_modifier(Modifier::BOLD),
                ),
                Span::styled(enabled_search.join(", "), Style::default().fg(TEXT)),
            ]));
        }

        let enabled_bridges: Vec<&str> = self
            .services
            .iter()
            .filter(|s| s.category == "Messaging Bridges" && s.enabled)
            .map(|s| s.name)
            .collect();
        if !enabled_bridges.is_empty() {
            summary_lines.push(Line::from(vec![
                Span::styled(
                    "  ✔ Bridges:       ",
                    Style::default().fg(BLUE).add_modifier(Modifier::BOLD),
                ),
                Span::styled(enabled_bridges.join(", "), Style::default().fg(TEXT)),
            ]));
        }

        let enabled_media: Vec<&str> = self
            .services
            .iter()
            .filter(|s| {
                (s.category == "Image Generation"
                    || s.category == "Video Generation"
                    || s.category == "Voice Mode")
                    && s.enabled
            })
            .map(|s| s.name)
            .collect();
        if !enabled_media.is_empty() {
            summary_lines.push(Line::from(vec![
                Span::styled(
                    "  ✔ Media & Voice: ",
                    Style::default().fg(BLUE).add_modifier(Modifier::BOLD),
                ),
                Span::styled(enabled_media.join(", "), Style::default().fg(TEXT)),
            ]));
        }

        summary_lines.push(Line::from(Span::raw("")));
        summary_lines.push(Line::from(vec![
            Span::styled("  Config Location: ", Style::default().fg(MUTED)),
            Span::styled("~/.config/mint/config.json", Style::default().fg(TEXT)),
        ]));

        let summary_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(SUBTLE))
            .title(Span::styled(" Config Overview ", Style::default().fg(TEXT)));
        frame.render_widget(
            Paragraph::new(summary_lines).block(summary_block),
            chunks[1],
        );

        let btn_launch = if self.summary_action == 0 {
            Span::styled(
                " [ Save & Launch Mint ] ",
                Style::default()
                    .fg(SELECTION_TEXT)
                    .bg(SELECTION_BACKGROUND)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(" [ Save & Launch Mint ] ", Style::default().fg(TEXT))
        };
        let btn_exit = if self.summary_action == 1 {
            Span::styled(
                " [ Save & Exit ] ",
                Style::default()
                    .fg(SELECTION_TEXT)
                    .bg(SELECTION_BACKGROUND)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(" [ Save & Exit ] ", Style::default().fg(MUTED))
        };
        let btn_back = if self.summary_action == 2 {
            Span::styled(
                " [ ⬅ Back to Edit ] ",
                Style::default()
                    .fg(SELECTION_TEXT)
                    .bg(SELECTION_BACKGROUND)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(" [ ⬅ Back to Edit ] ", Style::default().fg(MUTED))
        };

        let actions_line = Line::from(vec![
            btn_launch,
            Span::raw("    "),
            btn_exit,
            Span::raw("    "),
            btn_back,
        ]);
        let actions_p = Paragraph::new(actions_line).alignment(Alignment::Center);
        frame.render_widget(actions_p, chunks[2]);
    }

    fn render_footer(&self, frame: &mut ratatui::Frame, area: Rect) {
        let shortcuts = match self.step {
            OnboardStep::CoreAi => {
                if self.gemini_focus == 0 {
                    "Focus: [API Key] · Type to edit · [Ctrl+V] Paste · [Enter/Tab] Model List · [Ctrl+H] Mask · [Esc] Cancel"
                } else {
                    "Focus: [Model List] · [↑/↓] Select Model · [Enter] Continue · [Tab] API Key · [Esc] Cancel"
                }
            }
            OnboardStep::Services => {
                "Focus: [Services Checklist] · [↑/↓] Move · [Space] Toggle · [a] All · [i] Invert · [Enter] Next · [Esc] Back"
            }
            OnboardStep::Config => {
                if self.service_groups.is_empty() {
                    "[Enter] Continue to Finish · [Esc] Back"
                } else {
                    let group = &self.service_groups[self.service_group_idx];
                    let focused_rel = group.focused_field;
                    let field_idx = group.field_indices.get(focused_rel).copied().unwrap_or(0);
                    let is_choice = matches!(
                        self.fields.get(field_idx).map(|f| &f.field_type),
                        Some(FieldType::Choice { .. })
                    );
                    if is_choice {
                        "Focus: [Model List] · [↑/↓] Select Model · [Enter] Next · [Tab] Key · [Esc] Back"
                    } else {
                        "Focus: [Input Field] · Type to edit · [Tab] Next Field · [Enter] Next · [Ctrl+H] Mask · [Esc] Back"
                    }
                }
            }
            OnboardStep::Summary => {
                "Focus: [Action Selection] · [←/→ / Tab] Select Action · [Enter] Confirm · [Esc] Back"
            }
        };

        let chunks = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Min(20), Constraint::Length(16)])
            .split(area);

        frame.render_widget(
            Paragraph::new(format!("  {shortcuts}")).style(Style::default().fg(MUTED)),
            chunks[0],
        );
        frame.render_widget(
            Paragraph::new("Mint v1.18.2  ")
                .style(Style::default().fg(SUBTLE))
                .alignment(Alignment::Right),
            chunks[1],
        );
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Run Loops
    // ─────────────────────────────────────────────────────────────────────────

    pub fn run_with_terminal<B: Backend>(
        &mut self,
        terminal: &mut Terminal<B>,
    ) -> Result<OnboardOutcome> {
        loop {
            self.spinner_tick = (self.spinner_tick + 1) % 100;
            self.poll_async_tasks();

            terminal.draw(|f| self.render(f))?;

            if event::poll(Duration::from_millis(50))? {
                if let Event::Key(key) = event::read()? {
                    if key.kind == crossterm::event::KeyEventKind::Press {
                        if let Some(outcome) = self.handle_key(key) {
                            return Ok(outcome);
                        }
                    }
                }
            }
        }
    }
}
