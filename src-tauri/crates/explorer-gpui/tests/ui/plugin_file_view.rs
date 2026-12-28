//! Plugin file views (ADR 0035, #2307) through the real workspace: a
//! scripted backend stands in for the package, the pane is the real one.
//! What a view shows, that its tiles select, open, drag and menu as entries
//! do, that clicks and keys send the right events, and that the pane falls
//! back to its own view.

use crate::common;

use std::sync::{Arc, Mutex};

use common::ai::{fixture, Fixture, Scripted};
use common::layout::{self, Axis, Role};
use explorer_gpui::domain::clipboard::Op;
use explorer_gpui::domain::commands::{CommandId, Origin};
use explorer_gpui::domain::navigation::ViewMode;
use explorer_gpui::model::plugins::{Memory, Package};
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::plugins;
use explorer_gpui::ui::{self, actions::Run};
use explorer_platform::installed_plugins::file_view::{FileViewUpdate, UPDATE};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    point, px, AppContext as _, InputEvent as _, Modifiers, MouseButton, TestAppContext,
};
use serde_json::{json, Value};

const VIEW: &str = "graph";
type Calls = Arc<Mutex<Vec<(String, Value)>>>;
type Answer = Arc<Mutex<Option<Result<Value, String>>>>;
/// What a method answers while `Answer` is unset, by its name.
type Replies = Arc<Mutex<std::collections::HashMap<String, Value>>>;

struct View {
    fx: Fixture,
    calls: Calls,
    /// The next event's answer; `{}` when unset.
    answer: Answer,
    replies: Replies,
}

fn package() -> Package {
    Package {
        id: "test.graph".into(),
        name: "Graph".into(),
        description: String::new(),
        version: "1.0.0".into(),
        enabled: true,
        sdk_version: 4,
        ui_protocol: Some(3),
        contributes: Some(
            serde_json::from_value(json!({
                "fileViews": [{"id": VIEW, "title": "Graph", "surfaceId": "graph"}],
                "commands": [{
                    "id": "graph.toggle", "label": "Toggle Graph View",
                    "action": {"kind": "toggleFileView", "viewId": VIEW}
                }, {
                    "id": "graph.edit", "label": "Edit in Graph", "shortcut": "Ctrl+Alt+E",
                    "action": {"kind": "openDialog", "dialogId": "graph.edit"}
                }, {
                    "id": "graph.taken", "label": "Taken in Graph", "shortcut": "Ctrl+C",
                    "action": {"kind": "toggleFileView", "viewId": VIEW}
                }],
                "contextMenu": [{
                    "id": "graph.edit", "label": "Edit\u{2026}", "command": "graph.edit",
                    "when": {"minCount": 1, "kinds": ["file"]},
                    "action": {"kind": "openDialog", "dialogId": "graph.edit"}
                }],
                "dialogs": [{
                    "id": "graph.edit", "title": "Edit", "surfaceId": "edit",
                    "width": 480.0, "scope": "pane"
                }],
                "previewInfo": [{
                    "id": "graph.info", "when": {"kinds": ["file"], "extensions": ["png"]},
                    "method": "info"
                }]
            }))
            .unwrap(),
        ),
    }
}

impl View {
    /// A folder of `files` whose pane shows the view, answered with nothing.
    fn open(cx: &mut TestAppContext, files: &[&str], dirs: &[&str]) -> View {
        let (calls, answer) = (Calls::default(), Answer::default());
        let replies = Replies::default();
        let packages = Memory::default();
        let mut inner = packages.0.lock().unwrap();
        inner.packages = vec![package()];
        let (c, a, r) = (calls.clone(), answer.clone(), replies.clone());
        inner.invoker = Some(Arc::new(move |_, method, params| {
            c.lock().unwrap().push((method.to_string(), params));
            let once = a.lock().unwrap().take();
            once.unwrap_or_else(|| {
                let known = r.lock().unwrap().get(method).cloned();
                Ok(known.unwrap_or_else(|| json!({})))
            })
        }));
        drop(inner);
        let fx = fixture(cx, Scripted::available(), files, dirs, move |s| {
            s.packages = Arc::new(packages)
        });
        cx.update(plugins::refresh_installed_packages);
        fx.settle(cx);
        let view = View {
            fx,
            calls,
            answer,
            replies,
        };
        view.choose(cx);
        view
    }

    fn choose(&self, cx: &mut TestAppContext) {
        self.pane(cx, |p, cx| p.choose_file_view(Some(VIEW.into()), cx));
        self.fx.settle(cx);
    }

    fn pane<R>(
        &self,
        cx: &mut TestAppContext,
        f: impl FnOnce(
            &mut explorer_gpui::ui::pane::PaneView,
            &mut gpui_kit::Context<explorer_gpui::ui::pane::PaneView>,
        ) -> R,
    ) -> R {
        self.fx
            .ws
            .read_with(cx, |ws, _| ws.active_pane())
            .update(cx, f)
    }

    /// The parameters of the last call of `method`.
    fn last(&self, method: &str) -> Option<Value> {
        let calls = self.calls.lock().unwrap();
        let found = calls.iter().rev().find(|(m, _)| m == method);
        found.map(|(_, p)| p.clone())
    }

    fn session(&self) -> String {
        let open = self.last("fileView.open").expect("the view was opened");
        open["sessionId"].as_str().unwrap().to_string()
    }

    /// The events sent since the last look.
    fn events(&self) -> Vec<Value> {
        let mut calls = self.calls.lock().unwrap();
        let (events, rest) = std::mem::take(&mut *calls)
            .into_iter()
            .partition(|(m, _)| m == "fileView.event");
        *calls = rest;
        let events: Vec<(String, Value)> = events;
        events
            .into_iter()
            .map(|(_, p)| p["event"].clone())
            .collect()
    }

    fn push(&self, cx: &mut TestAppContext, mut update: Value) {
        update["sessionId"] = json!(self.session());
        let update: FileViewUpdate = serde_json::from_value(update).unwrap();
        cx.update(|cx| plugins::deliver_file_view_update(update, cx));
        self.fx.settle(cx);
    }

    fn click(&self, cx: &mut TestAppContext, id: String) {
        self.fx
            .with_window(cx, |w, cx| w.click(gpui_kit::SharedString::from(id), cx));
        self.fx.settle(cx);
    }

    fn click_with(&self, cx: &mut TestAppContext, id: String, mods: Modifiers) {
        let at = self.fx.with_window(cx, |w, _| {
            w.find(gpui_kit::SharedString::from(id)).bounds().center()
        });
        self.fx.with_window(cx, |w, cx| {
            for down in [true, false] {
                let event = if down {
                    gpui_kit::MouseDownEvent {
                        position: at,
                        button: MouseButton::Left,
                        modifiers: mods,
                        click_count: 1,
                        first_mouse: false,
                    }
                    .to_platform_input()
                } else {
                    gpui_kit::MouseUpEvent {
                        position: at,
                        button: MouseButton::Left,
                        modifiers: mods,
                        click_count: 1,
                    }
                    .to_platform_input()
                };
                w.dispatch_event(event, cx);
            }
        });
        self.fx.settle(cx);
    }

    fn entry(&self, name: &str) -> String {
        format!("entry-{}", self.fx.path(name))
    }

    fn drawn(&self, cx: &mut TestAppContext, id: String) -> bool {
        self.fx.with_window(cx, |w, _| {
            w.try_find(gpui_kit::SharedString::from(id)).is_some()
        })
    }

    fn selected(&self, cx: &mut TestAppContext) -> Vec<String> {
        let mut names = self.pane(cx, |p, _| {
            p.state
                .selection
                .iter()
                .map(|p| p.rsplit(['/', '\\']).next().unwrap().to_string())
                .collect::<Vec<_>>()
        });
        names.sort();
        names
    }

    fn view(&self, cx: &mut TestAppContext) -> ViewMode {
        self.pane(cx, |p, _| p.state.drawn_view())
    }

    /// `root.png` with two edits, one of them edited again.
    fn family(&self, open: bool) -> Value {
        let p = |n: &str| self.fx.path(n);
        let items = json!([
            {"id": "g", "title": "root.png", "path": p("root.png"), "available": true, "expanded": true},
            {"id": "a", "title": "a.png", "path": p("a.png"), "available": true,
             "parents": ["g"], "expanded": false, "hint": "1 edit"},
            {"id": "b", "title": "b.png", "path": p("b.png"), "available": true, "parents": ["g"]},
            {"id": "t", "title": "Draft", "path": "/elsewhere/t.png", "available": true,
             "parents": ["b"], "unsaved": true, "description": "a prompt",
             "place": {"kind": "outside", "location": "/elsewhere"},
             "actions": [{"id": "save", "label": "Save"}, {"id": "delete", "label": "Delete", "danger": true}]}
        ]);
        json!({
            "id": "g", "title": "root.png", "path": p("root.png"), "available": true,
            "members": [p("a.png"), p("b.png")], "count": 4, "open": open,
            "items": if open { items } else { json!([]) }
        })
    }
}

const FILES: [&str; 5] = ["a.png", "b.png", "notes.md", "root.png", "zeta.md"];

fn opened(cx: &mut TestAppContext) -> View {
    let v = View::open(cx, &FILES, &["folder"]);
    v.push(cx, json!({"reset": true, "groups": [v.family(true)]}));
    v.events();
    v
}

/// The view's tiles as `layout::check` wants them: no two overlap and none
/// leaves the pane or lies under its scrollbar.
fn assert_layout(cx: &mut TestAppContext, v: &View, context: &str) {
    let surface = v.fx.with_window(cx, |w, _| {
        let content = layout::Rect::of(w.find("file-view").bounds());
        layout::collect(w, "file view", &["file-view"], content, Axis::Y, |id| {
            let tile = id.starts_with("item-")
                && !id.starts_with("item-caret")
                && !id.starts_with("item-unsaved");
            (id.starts_with("entry-") || tile || id.starts_with("group-cover-"))
                .then_some(Role::Item)
        })
    });
    assert!(!surface.nodes.is_empty(), "{context}: tiles are drawn");
    layout::assert_clean(&surface, context);
}

#[gpui_kit::test]
fn a_group_stands_for_its_files_and_opens_into_tiles(cx: &mut TestAppContext) {
    let v = View::open(cx, &FILES, &["folder"]);
    let open = v.last("fileView.open").unwrap();
    assert_eq!(open["surfaceId"], "graph");
    assert_eq!(
        open["directory"],
        json!(v.fx.path(""))
            .as_str()
            .unwrap()
            .trim_end_matches(['/', '\\'])
    );
    assert_eq!(v.view(cx), ViewMode::Details, "nothing answered yet");
    v.push(cx, json!({"reset": true, "groups": [v.family(false)]}));
    assert_eq!(v.view(cx), ViewMode::Tiles);
    for (name, shown) in [
        ("root.png", true),
        ("notes.md", true),
        ("a.png", false),
        ("b.png", false),
    ] {
        assert_eq!(v.drawn(cx, v.entry(name)), shown, "{name} while closed");
    }
    v.push(cx, json!({"groups": [v.family(true)]}));
    for name in ["root.png", "notes.md", "a.png", "b.png"] {
        assert!(v.drawn(cx, v.entry(name)), "{name} while open");
    }
    let texts = v.fx.texts_in(cx, "file-view");
    for want in ["Draft", "Outside", "/elsewhere", "1 edit"] {
        assert!(texts.iter().any(|t| t == want), "{want} in {texts:?}");
    }
    assert!(v.drawn(cx, "file-view-lines".into()));
}

#[gpui_kit::test]
fn tiles_never_overlap_at_any_size_or_zoom(cx: &mut TestAppContext) {
    let v = opened(cx);
    for zoom in [100.0, 140.0, 75.0] {
        cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = zoom));
        for (w, h) in [(1200., 800.), (700., 500.), (460., 900.), (1600., 1000.)] {
            let vcx = &mut gpui_kit::VisualTestContext::from_window(v.fx.handle, cx);
            vcx.simulate_resize(gpui_kit::size(px(w), px(h)));
            v.fx.settle(cx);
            assert_layout(cx, &v, &format!("{w}x{h} at {zoom}%"));
        }
    }
}

#[gpui_kit::test]
fn the_first_click_selects_and_shows_more_and_the_next_one_flips(cx: &mut TestAppContext) {
    let v = opened(cx);
    v.click(cx, v.entry("a.png"));
    assert_eq!(v.selected(cx), ["a.png"]);
    assert_eq!(
        v.events(),
        [json!({"kind": "expand", "group": "g", "item": "a"})]
    );
    v.click(cx, v.entry("a.png"));
    assert_eq!(
        v.events(),
        [json!({"kind": "toggle", "group": "g", "item": "a"})]
    );
    // A leaf has nothing to flip.
    v.click(cx, v.entry("b.png"));
    v.events();
    v.click(cx, v.entry("b.png"));
    assert_eq!(v.events(), [] as [Value; 0]);
    // The caret flips without selecting.
    v.click(cx, "item-caret-a".into());
    assert_eq!(v.selected(cx), ["b.png"]);
    assert_eq!(
        v.events(),
        [json!({"kind": "toggle", "group": "g", "item": "a"})]
    );
    // The cover's own button closes the group.
    v.click(cx, "group-caret-g".into());
    assert_eq!(
        v.events(),
        [json!({"kind": "openGroup", "group": "g", "open": false})]
    );
}

#[gpui_kit::test]
fn ctrl_and_shift_clicks_only_select(cx: &mut TestAppContext) {
    let v = opened(cx);
    v.click(cx, v.entry("b.png"));
    v.events();
    v.click_with(cx, "item-t".into(), Modifiers::control());
    assert_eq!(v.selected(cx), ["b.png", "t.png"]);
    v.click_with(cx, "item-t".into(), Modifiers::control());
    assert_eq!(v.selected(cx), ["b.png"]);
    v.click(cx, v.entry("folder"));
    v.click_with(cx, v.entry("root.png"), Modifiers::shift());
    assert_eq!(v.selected(cx), ["folder", "notes.md", "root.png"]);
    assert_eq!(v.events(), [] as [Value; 0]);
}

#[gpui_kit::test]
fn a_file_from_elsewhere_is_selected_but_file_commands_leave_it_alone(cx: &mut TestAppContext) {
    let v = opened(cx);
    v.click(cx, "item-t".into());
    assert_eq!(v.selected(cx), ["t.png"]);
    let (roots, picked) = v.pane(cx, |p, _| {
        (p.state.operation_roots(), p.state.picked_entries())
    });
    assert!(
        roots.is_empty(),
        "nothing to cut, delete or move: {roots:?}"
    );
    assert_eq!(picked.len(), 1, "plugins act on it");
    // It leaves the selection with its tile.
    v.push(cx, json!({"groups": [v.family(false)]}));
    assert!(v.selected(cx).is_empty());
}

#[gpui_kit::test]
fn the_menu_of_a_file_from_elsewhere_has_the_views_actions(cx: &mut TestAppContext) {
    let v = opened(cx);
    v.fx.with_window(cx, |w, cx| w.right_click("item-t", cx));
    v.fx.settle(cx);
    let texts = v.fx.texts_in(cx, "popup-menu");
    for want in ["Open", "Save", "Delete"] {
        assert!(texts.iter().any(|t| t == want), "{want} in {texts:?}");
    }
    assert!(
        !texts.iter().any(|t| t == "Cut" || t == "Rename"),
        "{texts:?}"
    );
    *v.answer.lock().unwrap() = Some(Ok(json!({"effects": [
        {"kind": "toast", "tone": "critical", "message": "The disk is full"}
    ]})));
    v.events();
    v.fx.menu_click(cx, "Save");
    assert_eq!(
        v.events(),
        [json!({"kind": "act", "group": "g", "item": "t", "action": "save"})]
    );
    assert!(v.fx.toasts(cx).iter().any(|(_, t)| t == "The disk is full"));
    assert_eq!(
        v.view(cx),
        ViewMode::Tiles,
        "a refused action keeps the view"
    );
}

#[gpui_kit::test]
fn arrow_keys_walk_the_tiles_in_reading_order(cx: &mut TestAppContext) {
    let v = opened(cx);
    v.click(cx, v.entry("folder"));
    let mut seen = Vec::new();
    for _ in 0..8 {
        v.fx.keys(cx, "right");
        seen.extend(v.selected(cx));
    }
    seen.dedup();
    let mut all = seen.clone();
    all.sort();
    assert_eq!(
        all,
        ["a.png", "b.png", "notes.md", "root.png", "t.png", "zeta.md"],
        "{seen:?}"
    );
    v.fx.keys(cx, "home");
    assert_eq!(v.selected(cx), ["folder"]);
    v.fx.keys(cx, "shift-end");
    assert!(v.selected(cx).len() >= 6);
}

#[gpui_kit::test]
fn a_marquee_selects_the_tiles_it_covers(cx: &mut TestAppContext) {
    let v = opened(cx);
    let (from, to) = v.fx.with_window(cx, |w, _| {
        let view = w.find("file-view").bounds();
        let b = w.find("item-t").bounds();
        (
            point(view.right() - px(20.), view.bottom() - px(4.)),
            point(b.left() + px(4.), b.top() + px(4.)),
        )
    });
    let mods = Modifiers::none();
    cx.simulate_mouse_down_in(v.fx.handle, from, mods);
    cx.simulate_mouse_move_in(v.fx.handle, to, mods);
    v.fx.settle(cx);
    cx.simulate_mouse_up_in(v.fx.handle, to, mods);
    v.fx.settle(cx);
    assert!(
        v.selected(cx).contains(&"t.png".to_string()),
        "{:?}",
        v.selected(cx)
    );
}

/// The view's small controls keep their press to themselves: the next press
/// on empty background starts a band, whatever was pressed before it.
#[gpui_kit::test]
fn the_first_drag_after_a_tiles_control_draws_the_band(cx: &mut TestAppContext) {
    let v = opened(cx);
    let mut family = v.family(true);
    let reference = |n: usize| {
        json!({"id": format!("r{n}"), "title": "r.png",
            "path": format!("/elsewhere/r{n}.png"), "available": true, "place": "outside"})
    };
    // One more than a tile draws, which "+1" stands for.
    family["items"][2]["references"] = (0..4).map(reference).collect();
    let mut without = Vec::new();
    for (control, group, sends) in [
        ("group-caret-g", &family, "openGroup"),
        ("group-caret-g", &v.family(false), "openGroup"),
        ("item-caret-a", &family, "toggle"),
        ("act-save-t", &family, "act"),
        ("ref-b-r0", &family, "expand"),
        ("refs-more-b", &family, ""),
    ] {
        v.push(cx, json!({"reset": true, "groups": [group]}));
        v.events();
        if control.starts_with("act-") {
            // Drawn while the pointer is on its tile.
            let over =
                v.fx.with_window(cx, |w, _| w.find("item-t").bounds().center());
            gpui_kit::VisualTestContext::from_window(v.fx.handle, cx).simulate_mouse_move(
                over,
                None,
                Modifiers::none(),
            );
            v.fx.settle(cx);
        }
        v.click(cx, control.into());
        match v.events().as_slice() {
            [] => assert!(
                sends.is_empty() && v.drawn(cx, "ref-b-r3".into()),
                "{control} took the press"
            ),
            [event] => assert_eq!(event["kind"], sends, "{control}"),
            more => panic!("{control}: {more:?}"),
        }
        let from = v.fx.with_window(cx, |w, _| {
            let view = w.find("file-view").bounds();
            point(view.right() - px(20.), view.bottom() - px(4.))
        });
        let to = from - point(px(120.), px(90.));
        let mods = Modifiers::none();
        cx.simulate_mouse_down_in(v.fx.handle, from, mods);
        cx.simulate_mouse_move_in(v.fx.handle, to, mods);
        v.fx.settle(cx);
        if !v.drawn(cx, "marquee-band".into()) {
            without.push((control, group["open"].clone()));
        }
        cx.simulate_mouse_up_in(v.fx.handle, to, mods);
        v.fx.settle(cx);
        // Without the fix this press takes the stale mark, so each control
        // is tried on its own.
        cx.simulate_mouse_down_in(v.fx.handle, from, mods);
        cx.simulate_mouse_up_in(v.fx.handle, from, mods);
        v.fx.settle(cx);
    }
    assert!(without.is_empty(), "no band after {without:?}");
}

trait Mouse {
    fn simulate_mouse_down_in(
        &mut self,
        w: gpui_kit::AnyWindowHandle,
        at: gpui_kit::Point<gpui_kit::Pixels>,
        m: Modifiers,
    );
    fn simulate_mouse_move_in(
        &mut self,
        w: gpui_kit::AnyWindowHandle,
        at: gpui_kit::Point<gpui_kit::Pixels>,
        m: Modifiers,
    );
    fn simulate_mouse_up_in(
        &mut self,
        w: gpui_kit::AnyWindowHandle,
        at: gpui_kit::Point<gpui_kit::Pixels>,
        m: Modifiers,
    );
}

impl Mouse for TestAppContext {
    fn simulate_mouse_down_in(
        &mut self,
        w: gpui_kit::AnyWindowHandle,
        at: gpui_kit::Point<gpui_kit::Pixels>,
        m: Modifiers,
    ) {
        gpui_kit::VisualTestContext::from_window(w, self).simulate_mouse_down(
            at,
            MouseButton::Left,
            m,
        )
    }
    fn simulate_mouse_move_in(
        &mut self,
        w: gpui_kit::AnyWindowHandle,
        at: gpui_kit::Point<gpui_kit::Pixels>,
        m: Modifiers,
    ) {
        gpui_kit::VisualTestContext::from_window(w, self).simulate_mouse_move(
            at,
            MouseButton::Left,
            m,
        )
    }
    fn simulate_mouse_up_in(
        &mut self,
        w: gpui_kit::AnyWindowHandle,
        at: gpui_kit::Point<gpui_kit::Pixels>,
        m: Modifiers,
    ) {
        gpui_kit::VisualTestContext::from_window(w, self).simulate_mouse_up(
            at,
            MouseButton::Left,
            m,
        )
    }
}

#[gpui_kit::test]
fn a_view_with_nothing_leaves_the_pane_its_own(cx: &mut TestAppContext) {
    let v = View::open(cx, &FILES, &[]);
    v.push(cx, json!({"reset": true}));
    assert_eq!(v.view(cx), ViewMode::Details);
    assert!(v.drawn(cx, v.entry("a.png")));
    assert!(
        v.fx.toasts(cx)
            .iter()
            .any(|(_, t)| t.contains("nothing to show")),
        "asked for by hand, it says why nothing happened"
    );
    // Groups found later show; choosing a view of the pane's own leaves.
    v.push(cx, json!({"groups": [v.family(false)]}));
    assert_eq!(v.view(cx), ViewMode::Tiles);
    let session = v.session();
    v.fx.with_window(cx, |w, cx| {
        w.dispatch_action(Box::new(Run(CommandId::ViewList, Origin::Palette)), cx)
    });
    v.fx.settle(cx);
    assert_eq!(v.view(cx), ViewMode::List);
    assert_eq!(
        v.last("fileView.close").unwrap()["sessionId"],
        json!(session)
    );
}

#[gpui_kit::test]
fn the_palette_command_turns_the_view_on_and_off(cx: &mut TestAppContext) {
    let v = opened(cx);
    for want in [ViewMode::Details, ViewMode::Tiles] {
        assert_eq!(
            v.fx.palette(cx, "Toggle Graph View")[0],
            "Toggle Graph View"
        );
        v.fx.keys(cx, "enter");
        if want == ViewMode::Tiles {
            v.push(cx, json!({"reset": true, "groups": [v.family(false)]}));
        }
        assert_eq!(v.view(cx), want);
    }
}

#[gpui_kit::test]
fn the_view_follows_the_pane_into_other_folders(cx: &mut TestAppContext) {
    let v = opened(cx);
    let first = v.session();
    v.pane(cx, |p, cx| {
        let to = p.state.path().to_string() + std::path::MAIN_SEPARATOR_STR + "folder";
        p.navigate(&to, cx)
    });
    v.fx.settle(cx);
    assert_ne!(v.session(), first);
    assert!(v.last("fileView.open").unwrap()["directory"]
        .as_str()
        .unwrap()
        .ends_with("folder"));
    assert_eq!(v.last("fileView.close").unwrap()["sessionId"], json!(first));
    // The old session's late update changes nothing.
    let late = json!({"sessionId": first, "groups": [v.family(false)]});
    cx.update(|cx| plugins::deliver_file_view_update(serde_json::from_value(late).unwrap(), cx));
    v.fx.settle(cx);
    assert_eq!(v.view(cx), ViewMode::Details);
}

#[gpui_kit::test]
fn a_backend_that_lost_the_session_gets_a_new_one(cx: &mut TestAppContext) {
    let v = opened(cx);
    let first = v.session();
    *v.answer.lock().unwrap() = Some(Err("Unknown session".into()));
    v.click(cx, v.entry("a.png"));
    assert_ne!(v.session(), first, "opened again");
    let opens = v
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(m, _)| m == "fileView.open")
        .count();
    assert_eq!(opens, 2, "once");
}

#[gpui_kit::test]
fn an_invalid_update_ends_the_view_not_the_app(cx: &mut TestAppContext) {
    let v = opened(cx);
    let mut bad = v.family(true);
    bad["items"][1]["parents"] = json!(["nobody"]);
    v.push(cx, json!({"groups": [bad]}));
    assert_eq!(v.view(cx), ViewMode::Details);
    assert!(!v.fx.toasts(cx).is_empty());
    assert_eq!(UPDATE, "plugin:file-view-update");
}

#[gpui_kit::test]
fn a_hidden_file_selected_elsewhere_is_asked_for(cx: &mut TestAppContext) {
    let v = View::open(cx, &FILES, &[]);
    v.push(cx, json!({"reset": true, "groups": [v.family(false)]}));
    v.events();
    let path = v.fx.path("b.png");
    v.pane(cx, |p, cx| {
        p.state.selection.select_only(path.clone());
        cx.notify();
    });
    v.fx.settle(cx);
    assert_eq!(v.events(), [json!({"kind": "reveal", "paths": [path]})]);
}

#[gpui_kit::test]
fn renaming_a_tile_edits_the_file(cx: &mut TestAppContext) {
    let v = opened(cx);
    v.click(cx, v.entry("b.png"));
    v.fx.keys(cx, "f2");
    cx.simulate_input(v.fx.handle, "renamed");
    v.fx.keys(cx, "enter");
    assert!(v.fx.root.join("renamed.png").exists());
    assert!(!v.fx.root.join("b.png").exists());
}

/// The last tile scrolls clear of the clipboard icon (#2470).
#[gpui_kit::test]
fn the_last_tile_scrolls_clear_of_the_clipboard_icon(cx: &mut TestAppContext) {
    let names: Vec<String> = (0..300).map(|i| format!("f{i:03}.txt")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let v = View::open(cx, &refs, &[]);
    v.push(
        cx,
        json!({"reset": true, "groups": [{"id": "g0", "title": "cover",
            "path": v.fx.path(&names[0]), "available": true, "count": 2,
            "members": [v.fx.path(&names[1])]}]}),
    );
    let elsewhere = tempfile::tempdir().unwrap();
    let copied = elsewhere.path().join("photo.txt");
    std::fs::write(&copied, "").unwrap();
    let copied = vec![copied.to_str().unwrap().to_string()];
    cx.update(|cx| ui::clipboard::publish(copied, Op::Copy, cx).detach());
    v.fx.settle(cx);
    v.fx.keys(cx, "end");
    let pane = v.fx.ws.read_with(cx, |ws, _| ws.workspace().active_pane());
    let last = v.entry(&names[299]);
    let (last, icon) = v.fx.with_window(cx, |w, _| {
        let icon = gpui_kit::SharedString::from(format!("clipboard-icon-{pane}"));
        let last = gpui_kit::SharedString::from(last);
        (w.find(last).bounds(), w.find(icon).bounds())
    });
    assert!(last.bottom() <= icon.top(), "{last:?} {icon:?}");
}

#[gpui_kit::test]
fn a_large_folder_draws_only_the_tiles_near_the_viewport(cx: &mut TestAppContext) {
    let names: Vec<String> = (0..10_000).map(|i| format!("f{i:05}.txt")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let v = View::open(cx, &refs, &[]);
    let items: Vec<Value> = (0..1_000)
        .map(|i| match i {
            0 => json!({"id": "g0", "title": "cover", "path": v.fx.path(&names[0]), "available": true}),
            _ => json!({"id": format!("i{i}"), "title": format!("item {i}"),
                "path": format!("/elsewhere/{i}.txt"), "available": true,
                "parents": [if i < 4 { "g0".to_string() } else { format!("i{}", i / 3) }]}),
        })
        .collect();
    let mut groups = vec![
        json!({"id": "g0", "title": "cover", "path": v.fx.path(&names[0]),
        "available": true, "count": 1000, "open": true, "items": items}),
    ];
    groups.extend((1..2_000).map(|i| {
        json!({"id": format!("g{i}"), "title": names[i * 4], "path": v.fx.path(&names[i * 4]),
            "available": true, "count": 2, "members": [v.fx.path(&names[i * 4 + 1])]})
    }));
    v.push(cx, json!({"reset": true, "groups": groups}));
    let drawn = v.fx.with_window(cx, |w, _| {
        gpui_kit::base::test_support::snapshots(w)
            .into_iter()
            .filter(|e| {
                let id = e.path().last().map(|p| p.to_string()).unwrap_or_default();
                id.starts_with("entry-") || id.starts_with("tile-item-")
            })
            .count()
    });
    assert!((1..200).contains(&drawn), "{drawn} tiles drawn");
    let mut worst = std::time::Duration::ZERO;
    let mut total = std::time::Duration::ZERO;
    const FRAMES: u32 = 40;
    for _ in 0..FRAMES {
        v.fx.with_window(cx, |w, cx| {
            w.scroll(
                "file-view",
                gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-300.))),
                cx,
            )
        });
        let took = v.fx.with_window(cx, |w, cx| {
            let start = std::time::Instant::now();
            w.render_frame(cx);
            start.elapsed()
        });
        worst = worst.max(took);
        total += took;
    }
    println!(
        "scrolling 10,000 files, 1,000 open: mean {:?}, worst {worst:?}",
        total / FRAMES
    );
}

// --- Dialogs beside the panes, and what else the package adds ---

/// An image form with two images, in a dialog over its pane.
fn image_form(v: &View, paths: &[&str]) {
    let paths: Vec<String> = paths.iter().map(|n| v.fx.path(n)).collect();
    let view = json!({"title": "Edit image", "width": 480.0, "body": {
        "kind": "fileDropZone", "id": "inputs", "label": "Add images", "paths": paths,
        "acceptExtensions": ["png"], "maxFiles": 8, "thumbnails": true, "reorderable": true
    }});
    let mut replies = v.replies.lock().unwrap();
    replies.insert("ui.open".into(), json!({ "view": view }));
}

fn run(cx: &mut TestAppContext, v: &View, id: CommandId) {
    let ws = v.fx.ws.clone();
    v.fx.with_window(cx, |w, cx| {
        ws.update(cx, |ws, cx| ws.run(id, w, cx));
    });
    v.fx.settle(cx);
}

/// The events the dialog's backend got since the last look.
fn dialog_events(v: &View) -> Vec<Value> {
    let mut calls = v.calls.lock().unwrap();
    let found = calls.iter().filter(|(m, _)| m == "ui.event");
    let events = found.map(|(_, p)| p["event"].clone()).collect();
    calls.retain(|(m, _)| m != "ui.event");
    events
}

fn names(paths: &Value, field: Option<&str>) -> Vec<String> {
    let name = |p: &Value| {
        let path = field.map_or(p, |f| &p[f]).as_str().unwrap();
        path.rsplit(['/', '\\']).next().unwrap().to_string()
    };
    paths.as_array().unwrap().iter().map(name).collect()
}

/// Where the entry `name` is drawn in the pane at `side` of a split tab.
fn entry_in(
    cx: &mut TestAppContext,
    v: &View,
    name: &str,
    right: bool,
) -> gpui_kit::Point<gpui_kit::Pixels> {
    let id = gpui_kit::SharedString::from(v.entry(name));
    v.fx.with_window(cx, |w, _| {
        let entries = w.find_all(id).into_iter().map(|e| e.bounds());
        let mut at: Vec<_> = entries
            .map(|b| point(b.left() + px(24.), b.center().y))
            .collect();
        assert_eq!(at.len(), 2, "one in each pane");
        at.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap());
        if right {
            *at.last().unwrap()
        } else {
            at[0]
        }
    })
}

fn press(cx: &mut TestAppContext, v: &View, at: gpui_kit::Point<gpui_kit::Pixels>) {
    let none = Modifiers::none();
    cx.simulate_mouse_down_in(v.fx.handle, at, none);
    cx.simulate_mouse_up_in(v.fx.handle, at, none);
    v.fx.settle(cx);
}

#[gpui_kit::test]
fn a_dialog_gets_every_panes_picks_in_the_order_they_were_clicked(cx: &mut TestAppContext) {
    let v = View::open(cx, &FILES, &[]);
    v.pane(cx, |p, cx| p.choose_file_view(None, cx));
    image_form(&v, &[]);
    run(cx, &v, CommandId::SplitRight);
    let at = entry_in(cx, &v, "root.png", true);
    press(cx, &v, at);
    let at = entry_in(cx, &v, "a.png", false);
    press(cx, &v, at);
    v.fx.keys(cx, "ctrl-alt-e");
    v.fx.settle(cx);
    let context = v.last("ui.open").expect("the dialog opened")["context"].clone();
    assert_eq!(names(&context["selection"], Some("path")), ["a.png"]);
    assert_eq!(
        names(&context["picks"], Some("path")),
        ["root.png", "a.png"]
    );
}

#[gpui_kit::test]
fn a_file_dragged_from_the_other_pane_drops_on_a_dialogs_image_area(cx: &mut TestAppContext) {
    let v = View::open(cx, &FILES, &[]);
    v.pane(cx, |p, cx| p.choose_file_view(None, cx));
    image_form(&v, &["a.png"]);
    run(cx, &v, CommandId::SplitRight);
    v.fx.keys(cx, "ctrl-alt-e");
    v.fx.settle(cx);
    let window = v.fx.with_window(cx, |w, _| w.viewport_size());
    let (dialog, zone) = v.fx.with_window(cx, |w, _| {
        (
            w.find("pane-dialog").bounds(),
            w.find("ps-drop-inputs").bounds().center(),
        )
    });
    assert!(
        dialog.size.width < window.width * 0.7,
        "over its own pane: {dialog:?}"
    );
    let from = entry_in(cx, &v, "b.png", dialog.left() < window.width * 0.3);
    common::drag(cx, v.fx.handle, from, zone);
    v.fx.settle(cx);
    let events = dialog_events(&v);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["kind"], "dropFiles");
    assert_eq!(names(&events[0]["paths"], None), ["b.png"]);
    // The other pane still takes clicks, and the dialog stays.
    press(cx, &v, from);
    assert!(v.drawn(cx, "pane-dialog".into()));
}

#[gpui_kit::test]
fn an_only_pane_is_covered_whole(cx: &mut TestAppContext) {
    let v = View::open(cx, &FILES, &[]);
    image_form(&v, &[]);
    v.fx.keys(cx, "ctrl-alt-e");
    v.fx.settle(cx);
    assert!(!v.drawn(cx, "pane-dialog".into()));
    assert!(v.drawn(cx, "plugin-surface".into()));
}

#[gpui_kit::test]
fn image_tiles_move_by_mouse_and_by_keyboard(cx: &mut TestAppContext) {
    let v = View::open(cx, &FILES, &[]);
    image_form(&v, &["a.png", "b.png", "root.png"]);
    v.fx.keys(cx, "ctrl-alt-e");
    v.fx.settle(cx);
    let tile = |cx: &mut TestAppContext, name: &str| {
        let id = gpui_kit::SharedString::from(format!("ps-tile-inputs-{}", v.fx.path(name)));
        v.fx.with_window(cx, |w, _| w.find(id).bounds().center())
    };
    let (from, to) = (tile(cx, "root.png"), tile(cx, "a.png"));
    common::drag(cx, v.fx.handle, from, to);
    v.fx.settle(cx);
    let events = dialog_events(&v);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["kind"], "reorderFiles");
    assert_eq!(
        names(&events[0]["paths"], None),
        ["root.png", "a.png", "b.png"]
    );
    let at = tile(cx, "a.png");
    press(cx, &v, at);
    v.fx.keys(cx, "right");
    v.fx.settle(cx);
    let events = dialog_events(&v);
    assert_eq!(
        names(&events[0]["paths"], None),
        ["b.png", "a.png", "root.png"]
    );
    // The first cannot go further left.
    v.fx.keys(cx, "left");
    v.fx.settle(cx);
    assert_eq!(dialog_events(&v), [] as [Value; 0]);
}

#[gpui_kit::test]
fn closing_the_window_ends_what_it_had_open(cx: &mut TestAppContext) {
    let v = View::open(cx, &FILES, &[]);
    image_form(&v, &[]);
    v.fx.keys(cx, "ctrl-alt-e");
    v.fx.settle(cx);
    let ids = ["ui.open", "fileView.open"].map(|m| v.last(m).unwrap()["sessionId"].clone());
    assert!(v.last("ui.close").is_none());
    let View { fx, calls, .. } = v;
    fx.with_window(cx, |w, _| w.remove_window());
    drop(fx);
    cx.update(|_| {});
    cx.run_until_parked();
    let calls = calls.lock().unwrap();
    for (method, id) in ["ui.close", "fileView.close"].into_iter().zip(ids) {
        let closed = calls
            .iter()
            .filter(|(m, p)| m == method && p["sessionId"] == id);
        assert_eq!(closed.count(), 1, "{method}");
    }
}

#[gpui_kit::test]
fn plugin_items_show_the_shortcut_that_runs_them(cx: &mut TestAppContext) {
    let v = View::open(cx, &FILES, &[]);
    v.pane(cx, |p, cx| p.choose_file_view(None, cx));
    let hint = |cx: &mut TestAppContext, command: &str| {
        cx.update(|cx| plugins::command_shortcut(command, cx))
    };
    assert_eq!(hint(cx, "graph.edit").as_deref(), Some("Ctrl+Alt+E"));
    assert_eq!(hint(cx, "graph.taken"), None, "Ctrl+C copies");
    assert_eq!(hint(cx, "graph.toggle"), None);
    v.fx.right_click(cx, "a.png");
    v.fx.settle(cx);
    let texts = v.fx.with_window(cx, |w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .map(|t| t.text().to_string())
            .collect::<Vec<_>>()
    });
    assert!(texts.iter().any(|t| t == "Ctrl+Alt+E"), "{texts:?}");
}

fn info(heading: &str, path: &str) -> Value {
    json!({"heading": heading, "paragraphs": ["a cat"], "filesLabel": "Inputs",
           "files": [{"label": "zeta.md", "detail": "This folder", "path": path}, {"label": "gone.png"}]})
}

#[gpui_kit::test]
fn preview_info_follows_the_record_and_shows_the_files_it_names(cx: &mut TestAppContext) {
    let v = View::open(cx, &FILES, &[]);
    v.pane(cx, |p, cx| p.choose_file_view(None, cx));
    let zeta = v.fx.path("zeta.md");
    let reply = |heading| {
        let mut replies = v.replies.lock().unwrap();
        replies.insert("info".into(), info(heading, &zeta));
    };
    reply("First");
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_preview_pane = true));
    v.click(cx, v.entry("a.png"));
    let shows = |cx: &mut TestAppContext, text: &str| {
        v.fx.texts_in(cx, "preview-sections")
            .iter()
            .any(|t| t == text)
    };
    assert!(shows(cx, "First") && shows(cx, "gone.png"));
    // Recorded provenance changed: asked again without a new selection.
    reply("Second");
    cx.update(|cx| cx.global_mut::<AppState>().provenance_revision += 1);
    v.fx.settle(cx);
    assert!(shows(cx, "Second") && !shows(cx, "First"));
    // Its press is its own: it does not drag the pane it is on (#2473).
    let file = "preview-section-test.graph:graph.info-file-0";
    let (from, files) = v.fx.with_window(cx, |w, _| {
        let id = gpui_kit::ElementId::from(gpui_kit::SharedString::from(file));
        let from = w.find(id).bounds().center();
        (from, w.find("pane-column").bounds())
    });
    let to = gpui_kit::point(files.center().x, files.bottom() - gpui_kit::px(30.));
    common::drag(cx, v.fx.handle, from, to);
    v.fx.settle(cx);
    let docked = cx.update(|cx| AppState::get(cx).settings.preview_pane_position.clone());
    assert_eq!(docked, "right");
    v.click(cx, file.into());
    assert_eq!(v.selected(cx), ["zeta.md"]);
}

// --- What the independent review of #2307 found ---

fn double_click(cx: &mut TestAppContext, v: &View, id: String) {
    v.fx.with_window(cx, |w, cx| {
        w.double_click(gpui_kit::SharedString::from(id), cx)
    });
    v.fx.settle(cx);
}

#[gpui_kit::test]
fn double_clicking_a_folder_goes_into_it(cx: &mut TestAppContext) {
    let v = opened(cx);
    double_click(cx, &v, v.entry("folder"));
    let at = v.pane(cx, |p, _| p.state.path().to_string());
    assert!(at.ends_with("folder"), "{at}");
}

/// Lists `packages` again, as an install, update or switch in the Plugins
/// dialog does.
fn list_packages(cx: &mut TestAppContext, v: &View, packages: Vec<Package>) {
    cx.update(|cx| plugins::sync_installed_packages(packages, cx));
    v.fx.settle(cx);
}

fn count(v: &View, method: &str) -> usize {
    let calls = v.calls.lock().unwrap();
    calls.iter().filter(|(m, _)| m == method).count()
}

#[gpui_kit::test]
fn a_chosen_view_follows_its_package(cx: &mut TestAppContext) {
    let v = opened(cx);
    let off = Package {
        enabled: false,
        ..package()
    };
    list_packages(cx, &v, vec![off]);
    assert_eq!(v.view(cx), ViewMode::Details, "disabled");
    assert_eq!(count(&v, "fileView.close"), 1);
    // Listed late, as when a window is restored before the packages are.
    list_packages(cx, &v, vec![package()]);
    assert_eq!(count(&v, "fileView.open"), 2);
    v.push(cx, json!({"reset": true, "groups": [v.family(false)]}));
    assert_eq!(v.view(cx), ViewMode::Tiles);
    list_packages(cx, &v, vec![package()]);
    assert_eq!(count(&v, "fileView.open"), 2, "nothing changed");
    let updated = Package {
        version: "1.0.1".into(),
        ..package()
    };
    list_packages(cx, &v, vec![updated]);
    assert_eq!(count(&v, "fileView.open"), 3, "its backend is a new one");
}

#[gpui_kit::test]
fn a_view_left_while_it_opens_is_closed_after_it_opened(cx: &mut TestAppContext) {
    let v = View::open(cx, &FILES, &[]);
    v.pane(cx, |p, cx| p.choose_file_view(None, cx));
    v.fx.settle(cx);
    let before = count(&v, "fileView.close");
    let early = v.pane(cx, |p, cx| {
        p.choose_file_view(Some(VIEW.into()), cx);
        p.choose_file_view(None, cx);
        count(&v, "fileView.close")
    });
    assert_eq!(early, before, "the open is not answered yet");
    v.fx.settle(cx);
    assert_eq!(count(&v, "fileView.close"), before + 1);
    assert_eq!(
        v.last("fileView.close").unwrap()["sessionId"],
        json!(v.session())
    );
}

/// Asks to save the loose image and answers the file picker with its folder
/// after `meanwhile`.
fn save_as(cx: &mut TestAppContext, v: &View, meanwhile: impl FnOnce(&mut TestAppContext)) {
    *v.answer.lock().unwrap() = Some(Ok(json!({"effects": [{
        "kind": "pickSaveFile", "group": "g", "item": "t", "action": "save",
        "directory": v.fx.path("").trim_end_matches(['/', '\\']), "filename": "kept.png"
    }]})));
    v.fx.with_window(cx, |w, cx| w.right_click("item-t", cx));
    v.fx.settle(cx);
    v.fx.menu_click(cx, "Save");
    v.events();
    let window = cx.windows().into_iter().find(|w| *w != v.fx.handle);
    let picker = window.expect("a file picker");
    meanwhile(cx);
    for _ in 0..3 {
        cx.update_window(picker, |_, w, cx| w.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
    }
    cx.update_window(picker, |_, w, cx| w.click("picker-confirm", cx))
        .unwrap();
    v.fx.settle(cx);
}

#[gpui_kit::test]
fn a_chosen_place_goes_to_the_view_that_asked_or_says_it_did_not(cx: &mut TestAppContext) {
    let v = opened(cx);
    save_as(cx, &v, |_| {});
    let events = v.events();
    assert_eq!(events.len(), 1, "{events:?}");
    assert!(events[0]["target"].as_str().unwrap().ends_with("kept.png"));
    save_as(cx, &v, |cx| {
        v.pane(cx, |p, cx| p.choose_file_view(None, cx))
    });
    assert_eq!(v.events(), [] as [Value; 0]);
    let toasts = v.fx.toasts(cx);
    assert!(
        toasts.iter().any(|(_, t)| t.contains("Nothing was saved")),
        "{toasts:?}"
    );
}

#[gpui_kit::test]
fn a_dialog_opened_from_the_other_pane_brings_the_first_back(cx: &mut TestAppContext) {
    let v = View::open(cx, &FILES, &[]);
    v.pane(cx, |p, cx| p.choose_file_view(None, cx));
    image_form(&v, &["a.png"]);
    run(cx, &v, CommandId::SplitRight);
    v.fx.keys(cx, "ctrl-alt-e");
    let first = v.last("ui.open").unwrap()["sessionId"].clone();
    let (dialog, window) = v.fx.with_window(cx, |w, _| {
        (w.find("pane-dialog").bounds(), w.viewport_size())
    });
    let other = entry_in(cx, &v, "b.png", dialog.left() < window.width * 0.3);
    press(cx, &v, other);
    v.fx.keys(cx, "ctrl-alt-e");
    assert_ne!(v.last("ui.open").unwrap()["sessionId"], first);
    assert!(v.last("ui.close").is_none(), "the first one waits");
    let close = json!({"effects": [{"kind": "close"}]});
    *v.answer.lock().unwrap() = Some(Ok(close));
    v.fx.keys(cx, "escape");
    v.fx.settle(cx);
    let closed = v.last("ui.close").unwrap()["sessionId"].clone();
    assert_ne!(closed, first);
    assert!(v.drawn(cx, "pane-dialog".into()), "the first one is back");
}

#[gpui_kit::test]
fn ctrl_enter_opens_and_closes_as_a_second_click_does(cx: &mut TestAppContext) {
    let v = opened(cx);
    v.click(cx, v.entry("folder"));
    v.fx.keys(cx, "ctrl-enter");
    assert_eq!(
        v.events(),
        [] as [Value; 0],
        "a folder is no tile of the view"
    );
    v.click(cx, v.entry("b.png"));
    v.events();
    v.fx.keys(cx, "left");
    assert_eq!(v.selected(cx), ["a.png"]);
    v.fx.keys(cx, "ctrl-enter");
    assert_eq!(
        v.events(),
        [json!({"kind": "toggle", "group": "g", "item": "a"})]
    );
    v.click(cx, v.entry("root.png"));
    v.events();
    v.fx.keys(cx, "ctrl-enter");
    assert_eq!(
        v.events(),
        [json!({"kind": "openGroup", "group": "g", "open": false})]
    );
}

#[gpui_kit::test]
fn a_cover_with_a_later_image_at_its_path_still_closes_its_group(cx: &mut TestAppContext) {
    let v = View::open(cx, &FILES, &[]);
    let mut family = v.family(true);
    family["items"][3]["path"] = json!(v.fx.path("root.png"));
    v.push(cx, json!({"reset": true, "groups": [family]}));
    v.events();
    v.click(cx, "item-caret-a".into());
    v.events();
    let at = v.fx.with_window(cx, |w, _| {
        let tiles = w.find_all(gpui_kit::SharedString::from(v.entry("root.png")));
        let mut at: Vec<_> = tiles.into_iter().map(|t| t.bounds().center()).collect();
        at.sort_by(|a, b| a.y.partial_cmp(&b.y).unwrap());
        at
    });
    assert_eq!(at.len(), 2);
    press(cx, &v, at[0]);
    press(cx, &v, at[0]);
    let close = json!({"kind": "openGroup", "group": "g", "open": false});
    assert_eq!(v.events().last(), Some(&close), "the cover");
    press(cx, &v, at[1]);
    let events = v.events();
    assert!(
        events.iter().all(|e| *e != close),
        "the later image: {events:?}"
    );
}

/// #2569: the first drag after a group's badge opened or closed it draws a
/// selection box, as every later one does.
#[gpui_kit::test]
fn the_first_drag_after_a_groups_badge_selects(cx: &mut TestAppContext) {
    let v = opened(cx);
    let mods = Modifiers::none();
    for open in [false, true] {
        let badge =
            v.fx.with_window(cx, |w, _| w.find("group-caret-g").bounds().center());
        cx.simulate_mouse_down_in(v.fx.handle, badge, mods);
        cx.simulate_mouse_up_in(v.fx.handle, badge, mods);
        v.push(cx, json!({"groups": [v.family(open)]}));
        let from = v.fx.with_window(cx, |w, _| {
            let view = w.find("file-view").bounds();
            point(view.right() - px(20.), view.bottom() - px(4.))
        });
        cx.simulate_mouse_down_in(v.fx.handle, from, mods);
        cx.simulate_mouse_move_in(v.fx.handle, from - point(px(90.), px(90.)), mods);
        v.fx.settle(cx);
        assert!(v.drawn(cx, "marquee-band".into()), "after open: {open}");
        cx.simulate_mouse_up_in(v.fx.handle, from - point(px(90.), px(90.)), mods);
        v.fx.settle(cx);
    }
}

/// #2568: a plugin dialog's header is as tall as its close button and a
/// little room, with its title and buttons on one centre line.
#[gpui_kit::test]
fn a_dialogs_header_is_low_and_centred(cx: &mut TestAppContext) {
    let v = opened(cx);
    image_form(&v, &["t.png"]);
    v.fx.keys(cx, "ctrl-alt-e");
    v.fx.settle(cx);
    let (header, close) = v.fx.with_window(cx, |w, _| {
        let of = |id: &'static str| w.find(id).bounds();
        (of("plugin-surface-header"), of("plugin-surface-close"))
    });
    let height = f32::from(header.size.height);
    assert!((44.0..=46.0).contains(&height), "{height}");
    let off = f32::from(header.center().y - close.center().y);
    assert!(off.abs() <= 1.0, "{off}");
}
