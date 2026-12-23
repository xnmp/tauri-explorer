//! Plugin file views (ADR 0035, #2307) through the real workspace: a
//! scripted backend stands in for the package, the pane is the real one.
//! What a view shows, that its tiles select, open, drag and menu as entries
//! do, that clicks and keys send the right events, and that the pane falls
//! back to its own view.

mod common;

use std::sync::{Arc, Mutex};

use common::ai::{fixture, Fixture, Scripted};
use common::layout::{self, Axis, Role};
use explorer_gpui::domain::commands::{CommandId, Origin};
use explorer_gpui::domain::navigation::ViewMode;
use explorer_gpui::model::plugins::{Memory, Package};
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::plugins;
use explorer_platform::installed_plugins::file_view::{FileViewUpdate, UPDATE};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    point, px, InputEvent as _, Modifiers, MouseButton, TestAppContext,
};
use serde_json::{json, Value};

const VIEW: &str = "graph";
type Calls = Arc<Mutex<Vec<(String, Value)>>>;
type Answer = Arc<Mutex<Option<Result<Value, String>>>>;

struct View {
    fx: Fixture,
    calls: Calls,
    /// The next event's answer; `{}` when unset.
    answer: Answer,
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
        let packages = Memory::default();
        let mut inner = packages.0.lock().unwrap();
        inner.packages = vec![package()];
        let (c, a) = (calls.clone(), answer.clone());
        inner.invoker = Some(Arc::new(move |_, method, params| {
            c.lock().unwrap().push((method.to_string(), params));
            a.lock().unwrap().take().unwrap_or(Ok(json!({})))
        }));
        drop(inner);
        let fx = fixture(cx, Scripted::available(), files, dirs, move |s| {
            s.packages = Arc::new(packages)
        });
        cx.update(|cx| plugins::refresh_installed_packages(cx));
        fx.settle(cx);
        let view = View { fx, calls, answer };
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
        events.into_iter().map(|(_, p)| p["event"].clone()).collect()
    }

    fn push(&self, cx: &mut TestAppContext, mut update: Value) {
        update["sessionId"] = json!(self.session());
        let update: FileViewUpdate = serde_json::from_value(update).unwrap();
        cx.update(|cx| plugins::deliver_file_view_update(update, cx));
        self.fx.settle(cx);
    }

    fn click(&self, cx: &mut TestAppContext, id: String) {
        self.fx.with_window(cx, |w, cx| w.click(gpui_kit::SharedString::from(id), cx));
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
    assert_eq!(open["directory"], json!(v.fx.path("")).as_str().unwrap().trim_end_matches(['/', '\\']));
    assert_eq!(v.view(cx), ViewMode::Details, "nothing answered yet");
    v.push(cx, json!({"reset": true, "groups": [v.family(false)]}));
    assert_eq!(v.view(cx), ViewMode::Tiles);
    for (name, shown) in [("root.png", true), ("notes.md", true), ("a.png", false), ("b.png", false)] {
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
    assert_eq!(v.events(), [json!({"kind": "expand", "group": "g", "item": "a"})]);
    v.click(cx, v.entry("a.png"));
    assert_eq!(v.events(), [json!({"kind": "toggle", "group": "g", "item": "a"})]);
    // A leaf has nothing to flip.
    v.click(cx, v.entry("b.png"));
    v.events();
    v.click(cx, v.entry("b.png"));
    assert_eq!(v.events(), [] as [Value; 0]);
    // The caret flips without selecting.
    v.click(cx, "item-caret-a".into());
    assert_eq!(v.selected(cx), ["b.png"]);
    assert_eq!(v.events(), [json!({"kind": "toggle", "group": "g", "item": "a"})]);
    // The cover's own button closes the group.
    v.click(cx, "group-caret-g".into());
    assert_eq!(v.events(), [json!({"kind": "openGroup", "group": "g", "open": false})]);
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
    assert!(roots.is_empty(), "nothing to cut, delete or move: {roots:?}");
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
    assert!(!texts.iter().any(|t| t == "Cut" || t == "Rename"), "{texts:?}");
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
    assert_eq!(v.view(cx), ViewMode::Tiles, "a refused action keeps the view");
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
    assert_eq!(all, ["a.png", "b.png", "notes.md", "root.png", "t.png", "zeta.md"], "{seen:?}");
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
    assert!(v.selected(cx).contains(&"t.png".to_string()), "{:?}", v.selected(cx));
}

trait Mouse {
    fn simulate_mouse_down_in(&mut self, w: gpui_kit::AnyWindowHandle, at: gpui_kit::Point<gpui_kit::Pixels>, m: Modifiers);
    fn simulate_mouse_move_in(&mut self, w: gpui_kit::AnyWindowHandle, at: gpui_kit::Point<gpui_kit::Pixels>, m: Modifiers);
    fn simulate_mouse_up_in(&mut self, w: gpui_kit::AnyWindowHandle, at: gpui_kit::Point<gpui_kit::Pixels>, m: Modifiers);
}

impl Mouse for TestAppContext {
    fn simulate_mouse_down_in(&mut self, w: gpui_kit::AnyWindowHandle, at: gpui_kit::Point<gpui_kit::Pixels>, m: Modifiers) {
        gpui_kit::VisualTestContext::from_window(w, self).simulate_mouse_down(at, MouseButton::Left, m)
    }
    fn simulate_mouse_move_in(&mut self, w: gpui_kit::AnyWindowHandle, at: gpui_kit::Point<gpui_kit::Pixels>, m: Modifiers) {
        gpui_kit::VisualTestContext::from_window(w, self).simulate_mouse_move(at, MouseButton::Left, m)
    }
    fn simulate_mouse_up_in(&mut self, w: gpui_kit::AnyWindowHandle, at: gpui_kit::Point<gpui_kit::Pixels>, m: Modifiers) {
        gpui_kit::VisualTestContext::from_window(w, self).simulate_mouse_up(at, MouseButton::Left, m)
    }
}

#[gpui_kit::test]
fn a_view_with_nothing_leaves_the_pane_its_own(cx: &mut TestAppContext) {
    let v = View::open(cx, &FILES, &[]);
    v.push(cx, json!({"reset": true}));
    assert_eq!(v.view(cx), ViewMode::Details);
    assert!(v.drawn(cx, v.entry("a.png")));
    assert!(
        v.fx.toasts(cx).iter().any(|(_, t)| t.contains("nothing to show")),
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
    assert_eq!(v.last("fileView.close").unwrap()["sessionId"], json!(session));
}

#[gpui_kit::test]
fn the_palette_command_turns_the_view_on_and_off(cx: &mut TestAppContext) {
    let v = opened(cx);
    for want in [ViewMode::Details, ViewMode::Tiles] {
        assert_eq!(v.fx.palette(cx, "Toggle Graph View")[0], "Toggle Graph View");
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
    assert!(v.last("fileView.open").unwrap()["directory"].as_str().unwrap().ends_with("folder"));
    assert_eq!(v.last("fileView.close").unwrap()["sessionId"], json!(first));
    // The old session's late update changes nothing.
    let late = json!({"sessionId": first, "groups": [v.family(false)]});
    cx.update(|cx| {
        plugins::deliver_file_view_update(serde_json::from_value(late).unwrap(), cx)
    });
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
    let opens = v.calls.lock().unwrap().iter().filter(|(m, _)| m == "fileView.open").count();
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
    let mut groups = vec![json!({"id": "g0", "title": "cover", "path": v.fx.path(&names[0]),
        "available": true, "count": 1000, "open": true, "items": items})];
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
            w.scroll("file-view", gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-300.))), cx)
        });
        let took = v.fx.with_window(cx, |w, cx| {
            let start = std::time::Instant::now();
            w.render_frame(cx);
            start.elapsed()
        });
        worst = worst.max(took);
        total += took;
    }
    println!("scrolling 10,000 files, 1,000 open: mean {:?}, worst {worst:?}", total / FRAMES);
}
