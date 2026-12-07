//! Settings → AI → Language models (`e2e/language-models-settings.spec.ts`)
//! over the scripted text service (`common::ai`): profiles are added and
//! edited, saved with the revision they were read at, checked and tested;
//! an API key is write-only (sent once, the field cleared, never drawn).

mod common;

use common::ai::{fixture, Fixture, Scripted};
use explorer_gpui::domain::text_connections as tc;
use explorer_gpui::ui::ai::language_models::{Field, LanguageModelsView};
use explorer_gpui::ui::workspace::Overlay;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};

fn settings(cx: &mut TestAppContext) -> (Fixture, Entity<LanguageModelsView>) {
    let fx = fixture(cx, Scripted::available(), &["a.txt"], &[], |_| {});
    let vcx = &mut VisualTestContext::from_window(fx.handle, cx);
    vcx.simulate_resize(gpui_kit::size(gpui_kit::px(1400.), gpui_kit::px(3000.)));
    fx.keys(cx, "ctrl-,");
    cx.simulate_input(fx.handle, "LLM");
    fx.settle(cx);
    let lm = fx.ws.read_with(cx, |ws, cx| match ws.overlay() {
        Some(Overlay::Settings(v)) => v.read(cx).language_models().clone(),
        _ => panic!("settings open"),
    });
    (fx, lm)
}

fn click(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<gpui_kit::ElementId>) {
    let id = id.into();
    fx.with_window(cx, |w, cx| w.click(id, cx));
    fx.settle(cx);
}

fn fill(
    cx: &mut TestAppContext,
    fx: &Fixture,
    lm: &Entity<LanguageModelsView>,
    field: Field,
    text: &str,
) {
    let id = lm.read_with(cx, |v, _| v.field_input(field).entity_id());
    click(cx, fx, gpui_kit::ElementId::from(("input", id)));
    fx.keys(cx, "ctrl-a backspace");
    cx.simulate_input(fx.handle, text);
    fx.settle(cx);
}

fn status(
    cx: &mut TestAppContext,
    lm: &Entity<LanguageModelsView>,
) -> (Option<String>, Option<String>) {
    lm.read_with(cx, |v, _| {
        (
            v.status().map(str::to_string),
            v.error().map(str::to_string),
        )
    })
}

#[gpui_kit::test]
fn a_custom_connection_saves_its_fields_and_becomes_the_default(cx: &mut TestAppContext) {
    let (fx, lm) = settings(cx);
    assert!(fx
        .texts_in(cx, "language-models")
        .contains(&"Enable language models".to_string()));
    click(cx, &fx, "lm-add");
    click(cx, &fx, ("lm-protocol", 2usize)); // OpenAI-compatible Chat Completions
    fill(cx, &fx, &lm, Field::Name, "DeepSeek custom");
    fill(cx, &fx, &lm, Field::Model, "deepseek-chat");
    fill(cx, &fx, &lm, Field::Root, "https://api.deepseek.com/v1");
    click(cx, &fx, ("lm-source", 1usize)); // Environment variable
    fill(cx, &fx, &lm, Field::Env, "DEEPSEEK_API_KEY");
    click(cx, &fx, "lm-save");
    assert_eq!(status(cx, &lm).0.as_deref(), Some(tc::SAVED));
    let saved = fx.ai.lock().saves.last().cloned().unwrap();
    let p = saved["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "DeepSeek custom")
        .cloned()
        .unwrap();
    assert_eq!(p["transport"], "openai-chat-completions");
    assert_eq!(p["model"], "deepseek-chat");
    assert_eq!(p["baseUrl"], "https://api.deepseek.com/v1");
    assert_eq!(p["credential"]["kind"], "environment");
    assert_eq!(p["credential"]["name"], "DEEPSEEK_API_KEY");
    // The default moves to it and saves at the new revision.
    click(cx, &fx, ("lm-default", 1usize));
    click(cx, &fx, "lm-save");
    assert_eq!(
        fx.ai.lock().configuration["defaultProfileId"],
        p["id"],
        "{:?}",
        status(cx, &lm)
    );
    click(cx, &fx, "lm-check");
    assert_eq!(status(cx, &lm).0.as_deref(), Some(tc::CHECK_PASSED));
    fx.ai.reply("Ready");
    click(cx, &fx, "lm-test");
    assert_eq!(status(cx, &lm).0.as_deref(), Some("Test generated: Ready"));
    assert!(fx.ai.generated()[0].caller.starts_with("settings:"));
}

#[gpui_kit::test]
fn an_api_key_is_write_only_and_cleared_from_its_field(cx: &mut TestAppContext) {
    let (fx, lm) = settings(cx);
    let key = "sk-test-0123456789abcdef";
    let id = lm.read_with(cx, |v, _| v.key_input().entity_id());
    click(cx, &fx, gpui_kit::ElementId::from(("input", id)));
    cx.simulate_input(fx.handle, key);
    fx.settle(cx);
    click(cx, &fx, "lm-replace-key");
    assert_eq!(
        fx.ai.lock().credentials,
        [("local".to_string(), key.to_string())]
    );
    assert_eq!(
        lm.read_with(cx, |v, cx| v.key_input().read(cx).value().to_string()),
        ""
    );
    let drawn = fx.texts_in(cx, "language-models");
    assert!(
        drawn.iter().all(|t| !t.contains(key)),
        "the key is never drawn"
    );
    assert!(
        drawn.iter().any(|t| t.starts_with("Credential present.")),
        "{drawn:?}"
    );
    click(cx, &fx, "lm-clear-key");
    assert!(fx.ai.lock().credentials.is_empty());
    // A later save never brings the cleared key back (#153).
    fill(cx, &fx, &lm, Field::Name, "Renamed");
    click(cx, &fx, "lm-save");
    assert_eq!(
        fx.ai.lock().saves.last().unwrap()["profiles"][0]["credential"]["kind"],
        "none"
    );
    assert!(fx
        .texts_in(cx, "language-models")
        .iter()
        .any(|t| t.starts_with("No credential available.")));
    // With unsaved edits, a key is refused and nothing is sent.
    fill(cx, &fx, &lm, Field::Name, "Edited");
    click(cx, &fx, gpui_kit::ElementId::from(("input", id)));
    cx.simulate_input(fx.handle, "sk-other");
    fx.settle(cx);
    click(cx, &fx, "lm-replace-key");
    assert_eq!(status(cx, &lm).1.as_deref(), Some(tc::SAVE_FIRST));
    assert!(fx.ai.lock().credentials.is_empty());
}

#[gpui_kit::test]
fn the_enabled_default_cannot_be_deleted_and_a_stale_save_reports_the_conflict(
    cx: &mut TestAppContext,
) {
    let (fx, lm) = settings(cx);
    click(cx, &fx, "lm-delete");
    assert_eq!(status(cx, &lm).1.as_deref(), Some(tc::DELETE_DEFAULT));
    // Another window saved meanwhile.
    fx.ai.lock().revision += 1;
    fill(cx, &fx, &lm, Field::Name, "Mine");
    click(cx, &fx, "lm-save");
    assert_eq!(status(cx, &lm).1.as_deref(), Some(tc::CONFLICT));
    assert_eq!(
        lm.read_with(cx, |v, _| v.draft().unwrap().profiles()[0].name.clone()),
        "Mine",
        "the draft is kept"
    );
    // Disabled, the last profile can go.
    click(cx, &fx, "lm-reload");
    click(cx, &fx, "lm-enabled");
    click(cx, &fx, "lm-delete");
    assert!(fx
        .texts_in(cx, "language-models")
        .contains(&tc::NO_PROFILES.to_string()));
}

#[gpui_kit::test]
fn closing_settings_cancels_a_running_test(cx: &mut TestAppContext) {
    let (fx, lm) = settings(cx);
    fx.ai.lock().hold = true;
    click(cx, &fx, "lm-test");
    let id = fx.ai.generated()[0].request.request_id.clone();
    let owner = fx.ai.generated()[0].owner.clone();
    // Only the dialog holds the editor now.
    drop(lm);
    fx.keys(cx, "escape");
    fx.keys(cx, "escape");
    cx.run_until_parked();
    assert!(
        fx.ai.lock().cancelled.iter().any(|(_, r)| *r == id),
        "the test is cancelled"
    );
    assert!(owner(), "its owner check reports the closed dialog");
}
