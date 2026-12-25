use mint_core::MintConfig;
use serde_json::{Value, json};

pub fn channel_inventory(config: &MintConfig) -> Value {
    json!([
        channel(
            config,
            "telegram",
            &["telegramBotToken"],
            "native-long-poll"
        ),
        channel(config, "discord", &["discordBotToken"], "native-gateway"),
        channel(
            config,
            "slack",
            &["slackBotToken", "slackAppToken"],
            "native-socket-mode"
        ),
        channel(
            config,
            "line",
            &["lineChannelAccessToken", "lineChannelSecret"],
            "native-webhook-127.0.0.1:3000"
        ),
        channel(
            config,
            "whatsapp",
            &[
                "whatsappCloudAccessToken",
                "whatsappPhoneNumberId",
                "whatsappVerifyToken"
            ],
            "native-cloud-api-webhook-127.0.0.1:3001"
        )
    ])
}

fn channel(config: &MintConfig, name: &str, keys: &[&str], runtime: &str) -> Value {
    json!({ "name": name, "configured": has_values(config, keys), "runtime": runtime })
}

fn has_values(config: &MintConfig, keys: &[&str]) -> bool {
    keys.iter().all(|key| {
        config
            .extra
            .get(*key)
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty())
    })
}
