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
use gpui_kit::{Entity, Pixels, TestAppContext, VisualTestContext};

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

/// Opens the `<select>` `id` and picks its option `ix`.
fn choose(cx: &mut TestAppContext, fx: &Fixture, id: &'static str, ix: usize) {
    click(cx, fx, id);
    click(cx, fx, (id, ix));
}

fn exists(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<gpui_kit::ElementId>) -> bool {
    let id = id.into();
    fx.with_window(cx, |w, _| w.try_find(id).is_some())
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
    choose(cx, &fx, "lm-protocol", 2); // OpenAI-compatible Chat Completions
    fill(cx, &fx, &lm, Field::Name, "DeepSeek custom");
    fill(cx, &fx, &lm, Field::Model, "deepseek-chat");
    fill(cx, &fx, &lm, Field::Root, "https://api.deepseek.com/v1");
    choose(cx, &fx, "lm-source", 1); // Environment variable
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
    choose(cx, &fx, "lm-default", 1);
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
    // `LanguageModelsSettings.svelte:36`: Delete profile is disabled on
    // the enabled default; a press changes nothing.
    click(cx, &fx, "lm-delete");
    assert_eq!(status(cx, &lm), (None, None));
    assert_eq!(
        lm.read_with(cx, |v, _| v.draft().unwrap().profiles().len()),
        1
    );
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

/// LB:language-models-settings (`language-models-settings.spec.ts`): the
/// form's protocol, source, default and profile pickers are selects. The
/// closed trigger names the current option; a pick closes the list, and
/// Escape closes an open list before the settings.
#[gpui_kit::test]
fn the_pickers_are_selects_that_show_their_value_and_close_on_escape(cx: &mut TestAppContext) {
    let (fx, _lm) = settings(cx);
    click(cx, &fx, "lm-add");
    assert!(!exists(cx, &fx, ("lm-protocol", 2usize)), "closed at first");
    choose(cx, &fx, "lm-protocol", 2);
    assert!(
        !exists(cx, &fx, ("lm-protocol", 2usize)),
        "a pick closes it"
    );
    assert_eq!(
        fx.texts_in(cx, "lm-protocol"),
        vec!["OpenAI-compatible Chat Completions".to_string()]
    );
    click(cx, &fx, "lm-source");
    assert!(exists(cx, &fx, ("lm-source", 1usize)));
    fx.keys(cx, "escape");
    assert!(
        !exists(cx, &fx, ("lm-source", 1usize)),
        "Escape closes the list"
    );
    assert!(
        exists(cx, &fx, "language-models"),
        "and leaves the settings open"
    );
}

/// PIX-2(q) (`.profile-toolbar`, `LanguageModelsSettings.svelte:30-37`):
/// Edit profile, Add profile and Delete profile share one row, the buttons
/// bottom-aligned with the select and at least 32px tall.
#[gpui_kit::test]
fn the_profile_buttons_sit_beside_the_edit_profile_select(cx: &mut TestAppContext) {
    let (fx, _lm) = settings(cx);
    let bounds =
        |cx: &mut TestAppContext, id: &'static str| fx.with_window(cx, |w, _| w.find(id).bounds());
    let select = bounds(cx, "lm-profiles");
    let (add, delete) = (bounds(cx, "lm-add"), bounds(cx, "lm-delete"));
    assert!(add.left() > select.right(), "{select:?} then {add:?}");
    assert_eq!(delete.left() - add.right(), gpui_kit::px(8.));
    for b in [add, delete] {
        assert_eq!(b.bottom(), select.bottom(), "bottom-aligned: {b:?}");
        assert!(b.size.height >= gpui_kit::px(32.), "{b:?}");
    }
}

/// `validateTextConfiguration`: enabling language models with no default
/// profile is refused before anything is sent.
#[gpui_kit::test]
fn enabling_without_a_default_profile_is_refused(cx: &mut TestAppContext) {
    let (fx, lm) = settings(cx);
    click(cx, &fx, "lm-enabled");
    click(cx, &fx, "lm-delete");
    click(cx, &fx, "lm-enabled");
    let saves = fx.ai.lock().saves.len();
    click(cx, &fx, "lm-save");
    assert_eq!(status(cx, &lm).1.as_deref(), Some(tc::NO_DEFAULT));
    assert_eq!(fx.ai.lock().saves.len(), saves, "nothing is saved");
    assert!(fx
        .texts_in(cx, "lm-error")
        .contains(&tc::NO_DEFAULT.to_string()));
}

/// The form fits a 320px-wide settings card: no control runs past the
/// window's right edge.
#[gpui_kit::test]
fn the_form_fits_a_narrow_window(cx: &mut TestAppContext) {
    let (fx, _lm) = settings(cx);
    click(cx, &fx, "lm-add");
    VisualTestContext::from_window(fx.handle, cx)
        .simulate_resize(gpui_kit::size(gpui_kit::px(320.), gpui_kit::px(3000.)));
    fx.settle(cx);
    let right = |cx: &mut TestAppContext, id: &'static str| {
        fx.with_window(cx, |w, _| w.try_find(id).map(|e| e.bounds().right()))
            .unwrap_or_else(|| panic!("{id} drawn"))
    };
    for id in [
        "language-models",
        "lm-protocol",
        "lm-name",
        "lm-model",
        "lm-save",
        "lm-default",
    ] {
        assert!(right(cx, id) <= gpui_kit::px(320.), "{id} fits");
    }
}

/// TEXT-O5 (4) (`LanguageModelsSettings.svelte:17-20,67`): the form sits in
/// the section's column with no inset of its own (`.settings-form`), its
/// `<h4>` 14px at 600, so heading, help and controls start under the
/// section's "AI" title and end at its right edge. Run 2026-12-13-143452
/// (`settings`, 140%): the shell's "Language models" 177px wide at x46
/// against the WebView's 163px at x30, its controls 16px in from each side.
#[gpui_kit::test]
fn the_language_models_form_spans_its_section_with_a_14px_heading(cx: &mut TestAppContext) {
    use explorer_gpui::ui::app_state::AppState;
    use gpui_kit::{px, ElementId, SharedString};
    let (fx, _lm) = settings(cx);
    for zoom in [100f32, 140.] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom as f64));
        fx.settle(cx);
        let section = ElementId::from(SharedString::from("settings-section-ai"));
        let texts = fx.with_window(cx, |w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .filter(|t| t.path().contains(&section))
                .collect::<Vec<_>>()
        });
        let text = |want: &str| {
            texts
                .iter()
                .find(|t| t.text() == want)
                .unwrap_or_else(|| panic!("{want:?} painted"))
                .clone()
        };
        let (title, heading) = (text("AI"), text("Language models"));
        assert!(
            (f32::from(heading.font_size()) - 14. * zoom / 100.).abs() <= 0.01,
            "{zoom}%: the heading at {:?}, CSS 14px",
            heading.font_size()
        );
        assert_eq!(heading.font_weight(), gpui_kit::FontWeight::SEMIBOLD);
        let form = fx.with_window(cx, |w, _| w.find("language-models").bounds());
        let column = fx.with_window(cx, |w, _| w.find(section.clone()).bounds());
        for (what, left) in [
            ("heading", heading.bounds().left()),
            ("help", text(tc::HELP).bounds().left()),
            ("form", form.left()),
        ] {
            assert!(
                (left - title.bounds().left()).abs() <= px(0.5),
                "{zoom}%: the {what} starts at {left:?}, the title at {:?}",
                title.bounds().left()
            );
        }
        assert!(
            (form.right() - column.right()).abs() <= px(0.5),
            "{zoom}%: the form ends at {:?}, its section at {:?}",
            form.right(),
            column.right()
        );
    }
}

/// `TextProfileEditor.svelte`'s "Connection details" `fieldset`
/// (`settings-form.css`): Name, Protocol, Model ID, then Timeout last, in
/// a 1px divider card whose uppercase legend is notched into the top
/// border 10px in, so the border shows beside the legend and not behind
/// it; the fields span the card less its 16px padding.
#[gpui_kit::test]
fn the_connection_details_sit_in_a_legended_group(cx: &mut TestAppContext) {
    use common::layout::{self, Axis, Rect, Role};
    use common::paint::{painted_quads, same, top_paint, Paint};
    use gpui_kit::{point, px, AppContext as _};
    let (fx, _lm) = settings(cx);
    click(cx, &fx, "lm-add");
    let bounds =
        |cx: &mut TestAppContext, id: &'static str| fx.with_window(cx, |w, _| w.find(id).bounds());
    let group = bounds(cx, "lm-connection");
    let legend = bounds(cx, "lm-connection-legend");
    assert!(fx
        .texts_in(cx, "lm-connection-legend")
        .contains(&"CONNECTION DETAILS".to_string()));
    let rows: Vec<_> = ["lm-name", "lm-protocol", "lm-model", "lm-timeout"]
        .into_iter()
        .map(|id| (id, bounds(cx, id)))
        .collect();
    for pair in rows.windows(2) {
        assert!(
            pair[0].1.top() < pair[1].1.top(),
            "{} above {}",
            pair[0].0,
            pair[1].0
        );
    }
    for (id, b) in &rows {
        assert!(
            (b.left() - group.left() - px(17.)).abs() < px(1.)
                && (group.right() - b.right() - px(17.)).abs() < px(1.),
            "{id} spans the group less 1px border and 16px padding: {b:?} in {group:?}"
        );
    }
    assert_eq!(legend.left() - group.left(), px(10.), "{legend:?}");

    // The border runs through the legend's middle: drawn right of the
    // legend, hidden behind it.
    let t = cx.read(|cx| explorer_gpui::ui::theme::Tokens::get(cx).t);
    let divider = explorer_gpui::ui::theme::hsla(t.divider);
    let (quads, scale) = painted_quads(cx, fx.handle);
    let y = f32::from(legend.center().y);
    let divider_at = |x: Pixels| {
        matches!(top_paint(&quads, scale, point(f32::from(x), y)),
            Some(Paint::Solid(c)) if same(c, divider))
    };
    assert!(
        divider_at(legend.right() + px(20.)),
        "the top border beside the legend"
    );
    assert!(
        !divider_at(legend.left() + px(3.)),
        "no border behind the legend"
    );

    let surface = cx
        .update_window(fx.handle, |_, w, _| {
            layout::collect(
                w,
                "lm-connection",
                &["lm-connection"],
                Rect::of(group),
                Axis::Y,
                |id| (id.starts_with("lm-") && id != "lm-connection").then_some(Role::Item),
            )
        })
        .unwrap();
    layout::assert_clean(&surface, "connection details");
}
