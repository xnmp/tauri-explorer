//! The AI plugins' Gemini key rows against the real plugin storage
//! (`PlatformKeys`): each key lands in its own `plugin.<id>.json` under
//! `apiKey`, other storage kept, and AI Organize seeds its key from AI
//! Rename's (`seedApiKeyFromAiRename`). The profile is a private config
//! root and the keys are placeholders. One test per binary: it sets
//! process-wide state.

use explorer_gpui::model::ai::Secret;
use explorer_gpui::model::image_jobs::{KeyedPlugin, PlatformKeys, PluginKeys};
use futures::executor::block_on;
use serde_json::{json, Value};

#[test]
fn gemini_keys_land_in_their_plugin_storage_files() {
    let base = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(base.path()).unwrap();
    let _profile = explorer_platform::config_paths::ConfigRootOverride::new(root.join("config"));
    std::env::set_var("XDG_CONFIG_HOME", root.join("config"));
    explorer_gpui::model::platform::install();
    let dir = root.join("config").join("tauri-explorer");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("plugin.ai-rename.json"), r#"{"count": 3}"#).unwrap();
    let on_disk = |name: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(dir.join(name)).unwrap()).unwrap()
    };
    let read = |plugin| {
        block_on(PlatformKeys.key(plugin))
            .unwrap()
            .map(|k| k.expose())
    };

    block_on(PlatformKeys.set_key(
        KeyedPlugin::AiRename,
        Secret::new("rename-placeholder".into()),
    ))
    .unwrap();
    assert_eq!(
        on_disk("plugin.ai-rename.json"),
        json!({"count": 3, "apiKey": "rename-placeholder"}),
        "the key joins the plugin's other storage"
    );
    assert!(
        !dir.join("plugin.ai-organize.json").exists(),
        "only its own file"
    );
    assert_eq!(
        read(KeyedPlugin::AiRename).as_deref(),
        Some("rename-placeholder")
    );

    // AI Organize has no key yet: it takes AI Rename's.
    block_on(PlatformKeys.seed_ai_organize_key()).unwrap();
    assert_eq!(
        on_disk("plugin.ai-organize.json"),
        json!({"apiKey": "rename-placeholder"})
    );

    block_on(PlatformKeys.set_key(
        KeyedPlugin::AiOrganize,
        Secret::new("organize-placeholder".into()),
    ))
    .unwrap();
    assert_eq!(
        on_disk("plugin.ai-organize.json"),
        json!({"apiKey": "organize-placeholder"})
    );
    assert_eq!(
        on_disk("plugin.ai-rename.json")["apiKey"],
        json!("rename-placeholder"),
        "the rename key is its own"
    );

    // Clearing stores "", the WebView's cleared-on-purpose, which a later
    // seed respects.
    block_on(PlatformKeys.set_key(KeyedPlugin::AiOrganize, Secret::new(String::new()))).unwrap();
    assert_eq!(on_disk("plugin.ai-organize.json"), json!({"apiKey": ""}));
    assert_eq!(read(KeyedPlugin::AiOrganize), None);
    block_on(PlatformKeys.seed_ai_organize_key()).unwrap();
    assert_eq!(on_disk("plugin.ai-organize.json"), json!({"apiKey": ""}));

    // #2093: a key save is a per-key merge, so a key the WebView's plugin
    // storage merged in since (here a direct platform merge, as its
    // `merge_config_file` does) survives the shell's next save.
    use explorer_platform::config_merge::{merge_write_at, ConfigChanges};
    merge_write_at(
        &dir.join("plugin.ai-rename.json"),
        &ConfigChanges {
            set: json!({"count": 4, "model": "flash"})
                .as_object()
                .unwrap()
                .clone(),
            ..ConfigChanges::default()
        },
    )
    .unwrap();
    block_on(PlatformKeys.set_key(KeyedPlugin::AiRename, Secret::new("rename-second".into())))
        .unwrap();
    assert_eq!(
        on_disk("plugin.ai-rename.json"),
        json!({"count": 4, "model": "flash", "apiKey": "rename-second"})
    );

    // A corrupt storage document is refused, never replaced, and the save
    // reports it; once fixed, the next save lands beside what the fix holds.
    std::fs::write(dir.join("plugin.ai-rename.json"), "{oops").unwrap();
    assert!(block_on(
        PlatformKeys.set_key(KeyedPlugin::AiRename, Secret::new("rename-third".into()),)
    )
    .is_err());
    assert_eq!(
        std::fs::read_to_string(dir.join("plugin.ai-rename.json")).unwrap(),
        "{oops"
    );
    std::fs::write(dir.join("plugin.ai-rename.json"), r#"{"count": 5}"#).unwrap();
    block_on(PlatformKeys.set_key(KeyedPlugin::AiRename, Secret::new("rename-third".into())))
        .unwrap();
    assert_eq!(
        on_disk("plugin.ai-rename.json"),
        json!({"count": 5, "apiKey": "rename-third"})
    );
}
