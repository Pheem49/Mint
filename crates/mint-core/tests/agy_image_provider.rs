//! The `agy` image provider against a stand-in `agy` script.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;

use mint_core::MintConfig;
use mint_core::image_gen::{ImageGenRequest, available_image_providers, generate_images};

const RUN_ID: &str = "11111111-aaaa";
const SUBAGENT_ID: &str = "22222222-bbbb";

// One test: it rewrites PATH and HOME for the whole process.
#[tokio::test(flavor = "current_thread")]
async fn saves_the_subagent_image_and_reports_why_there_is_none() {
    let root = std::env::temp_dir().join(format!("mint-agy-test-{}", uuid::Uuid::new_v4()));
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let script = bin.join("agy");
    fs::write(
        &script,
        format!(
            r#"#!/bin/sh
printf '%s\n' "$@" > "$HOME/args"
echo '{{"event":"init","conversation_id":"{RUN_ID}"}}'
echo '{{"event":"step_update","step_update":{{"subagent_info":{{"subagents":[{{"conversation_id":"{SUBAGENT_ID}"}}]}}}}}}'
if [ ! -e "$HOME/busy" ]; then
  mkdir -p "$HOME/.gemini/antigravity-cli/brain/{SUBAGENT_ID}"
  printf '\377\330\377fake' > "$HOME/.gemini/antigravity-cli/brain/{SUBAGENT_ID}/puppy.jpg"
fi
echo '{{"event":"result","result":{{"response":"No capacity available for the image model"}}}}'
"#
        ),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    // SAFETY: the only test in this binary, on a single-threaded runtime.
    unsafe {
        std::env::set_var("PATH", path);
        std::env::set_var("HOME", &root);
    }

    let config = MintConfig::default();
    assert!(available_image_providers(&config).contains(&"agy".to_string()));

    let request = ImageGenRequest {
        prompt: "a puppy".into(),
        aspect_ratio: Some("16:9".into()),
        provider: Some("agy".into()),
        ..Default::default()
    };
    let response = generate_images(&config, &request).await.unwrap();
    assert_eq!(response.provider, "agy");
    assert_eq!(response.images.len(), 1);
    assert!(
        response.images[0]
            .data_uri
            .starts_with("data:image/jpeg;base64,")
    );

    let args = fs::read_to_string(root.join("args")).unwrap();
    assert!(args.contains("--sandbox"));
    assert!(args.contains("16:9 aspect ratio"));

    fs::write(root.join("busy"), "").unwrap();
    fs::remove_dir_all(root.join(".gemini")).unwrap();
    let error = generate_images(&config, &request).await.unwrap_err();
    assert!(
        error.to_string().contains("No capacity available"),
        "{error}"
    );

    fs::remove_dir_all(root).unwrap();
}
