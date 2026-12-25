//! The `auto` image provider and the move of older configs onto it.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;

use mint_core::image_gen::resolve_image_provider;
use mint_core::{MintConfig, load_config, save_config};

// One test: it rewrites the process environment.
#[test]
fn auto_follows_the_chat_and_replaces_only_the_old_default() {
    let root = std::env::temp_dir().join(format!("mint-auto-test-{}", uuid::Uuid::new_v4()));
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let agy = bin.join("agy");
    fs::write(&agy, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&agy, fs::Permissions::from_mode(0o755)).unwrap();
    let path = root.join("mint-config.json");
    // SAFETY: the only test in this binary.
    unsafe {
        std::env::set_var("PATH", &bin);
        std::env::set_var("MINT_CONFIG_PATH", &path);
        for key in [
            "GEMINI_API_KEY",
            "OPENAI_API_KEY",
            "STABILITY_API_KEY",
            "IDEOGRAM_API_KEY",
            "REPLICATE_API_TOKEN",
            "BFL_API_KEY",
        ] {
            std::env::remove_var(key);
        }
    }

    let mut config = MintConfig::default();
    assert_eq!(config.image_gen_provider, "auto");
    config.api_key = "key".into();
    config.ai_provider = "anthropic".into();
    assert_eq!(resolve_image_provider(&config), "nanobanana");
    config.ai_provider = "gemini".into();
    config.gemini_auth_method = "cli".into();
    assert_eq!(resolve_image_provider(&config), "agy");
    config.image_gen_provider = "dalle".into();
    assert_eq!(resolve_image_provider(&config), "dalle");
    config.image_gen_provider = "auto".into();
    config.api_key.clear();
    config.ai_provider = "anthropic".into();
    assert_eq!(resolve_image_provider(&config), "agy");

    // A file from before `auto`: no marker.
    for (saved, key, expected) in [
        ("nanobanana", "key", "auto"),
        ("dalle", "", "auto"),
        ("dalle", "key", "dalle"),
        ("gemini", "key", "gemini"),
        ("agy", "", "agy"),
    ] {
        let old =
            format!(r#"{{"imageGenProvider":"{saved}","apiKey":"{key}","openaiApiKey":"{key}"}}"#);
        fs::write(&path, old).unwrap();
        assert_eq!(
            load_config().unwrap().image_gen_provider,
            expected,
            "{saved} {key:?}"
        );
    }

    // Choosing NanoBanana afterwards sticks.
    let mut chosen = load_config().unwrap();
    chosen.image_gen_provider = "nanobanana".into();
    save_config(&chosen).unwrap();
    assert_eq!(load_config().unwrap().image_gen_provider, "nanobanana");

    fs::remove_dir_all(root).unwrap();
}
