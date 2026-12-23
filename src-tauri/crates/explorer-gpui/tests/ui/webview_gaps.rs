//! WebView behaviour the shell lacked until #2293: a refresh says what it
//! found (#2284), code and work bookmarks (#2286), a view switch stays in its
//! pane (#2288), "Show Image" of a missing file (#2289), the commit graph read
//! ahead (#2291), and hover text (#2292). The others' tests sit with their
//! features: `ui_recovery` (#2285), `ui_entry_lineage` (#2287), `ui_trash`
//! (#2290).

use crate::common;

use std::fs;
use std::time::Duration;

use common::ai::{fixture, Fixture, Scripted};
use common::graph;
use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::navigation::ViewMode;
use explorer_gpui::domain::toast::ToastKind;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::pane::REVEAL_MISSING;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, InputEvent as _, SharedString, TestAppContext};

fn open(cx: &mut TestAppContext, files: &[&str], dirs: &[&str]) -> Fixture {
    fixture(cx, Scripted::available(), files, dirs, |_| {})
}

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run::keys(id));
    fx.settle(cx);
}

fn messages(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    fx.toasts(cx).into_iter().map(|(_, m)| m).collect()
}

fn pass(cx: &mut TestAppContext, fx: &Fixture, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    fx.settle(cx);
}

/// `pane-refresh.ts`: F5 reports its result for 1.5 s.
#[gpui_kit::test]
fn a_refresh_says_whether_anything_changed(cx: &mut TestAppContext) {
    let fx = open(cx, &["a.txt"], &[]);
    assert!(
        messages(cx, &fx).is_empty(),
        "opening a folder says nothing"
    );

    fx.keys(cx, "f5");
    assert_eq!(messages(cx, &fx), ["Already up to date"]);
    pass(cx, &fx, 1400);
    assert_eq!(messages(cx, &fx).len(), 1, "still shown at 1.4 s");
    pass(cx, &fx, 1000);
    assert!(messages(cx, &fx).is_empty(), "gone after 1.5 s");

    fs::write(fx.root.join("b.txt"), "b").unwrap();
    fx.keys(cx, "f5");
    assert_eq!(messages(cx, &fx), ["Refreshed"]);
}

/// F5 in a folder that is gone lands in its parent: that is not "Refreshed",
/// then or by the parent's own load.
#[gpui_kit::test]
fn a_refresh_of_a_vanished_folder_does_not_claim_success(cx: &mut TestAppContext) {
    let fx = open(cx, &[], &["sub"]);
    let sub = fx.path("sub");
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    pane.update(cx, |p, cx| p.navigate(&sub, cx));
    fx.settle(cx);
    fs::remove_dir(fx.root.join("sub")).unwrap();
    fx.keys(cx, "f5");
    assert_eq!(
        pane.read_with(cx, |p, _| p.state.path().to_string()),
        common::wire(&fx.root)
    );
    let said = messages(cx, &fx);
    assert!(
        !said
            .iter()
            .any(|m| m == "Refreshed" || m == "Already up to date"),
        "{said:?}"
    );
}

/// `setViewMode`: the switch is the pane's; only the command changes what
/// new panes open with.
#[gpui_kit::test]
fn a_view_switch_leaves_the_default_until_it_is_set(cx: &mut TestAppContext) {
    let fx = open(cx, &["a.txt"], &[]);
    let default = |cx: &mut TestAppContext| cx.update(|cx| AppState::get(cx).settings.view_mode());
    let view = |cx: &mut TestAppContext| {
        let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
        pane.read_with(cx, |p, _| p.state.view)
    };
    assert_eq!(default(cx), ViewMode::Details);

    run(cx, &fx, CommandId::ViewTiles);
    assert_eq!(
        (view(cx), default(cx)),
        (ViewMode::Tiles, ViewMode::Details)
    );

    let rows = fx.palette(cx, "Set Current View Mode as Default");
    assert!(
        rows.iter().any(|r| r == "Set Current View Mode as Default"),
        "{rows:?}"
    );
    fx.keys(cx, "enter");
    assert_eq!(default(cx), ViewMode::Tiles);
}

/// `job-reveal.ts`: an output that was moved or deleted is said to be, one
/// that is there is selected, and one hidden by the listing is not "gone".
#[gpui_kit::test]
fn showing_an_image_that_is_gone_says_so(cx: &mut TestAppContext) {
    let fx = open(cx, &["here.png", ".hidden.png"], &["out"]);
    fs::write(fx.root.join("out/made.png"), "x").unwrap();
    let show = |cx: &mut TestAppContext, name: &str| {
        let (ws, path) = (fx.ws.clone(), fx.path(name));
        fx.with_window(cx, |w, cx| {
            ws.update(cx, |ws, cx| ws.reveal_job_output(path, w, cx))
        });
        fx.settle(cx);
    };
    let selected = |cx: &mut TestAppContext| {
        let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
        pane.read_with(cx, |p, _| p.state.selected_paths())
    };

    show(cx, "here.png");
    show(cx, ".hidden.png");
    assert!(messages(cx, &fx).is_empty(), "{:?}", messages(cx, &fx));
    show(cx, "out/made.png");
    assert_eq!(selected(cx), [fx.path("out/made.png")]);
    assert!(messages(cx, &fx).is_empty(), "{:?}", messages(cx, &fx));

    show(cx, "out/deleted.png");
    assert_eq!(
        fx.toasts(cx),
        [(ToastKind::Info, REVEAL_MISSING.to_string())]
    );
}

/// Hover text: the label shows after the pointer rests.
#[gpui_kit::test]
fn controls_with_a_webview_title_say_it_on_hover(cx: &mut TestAppContext) {
    let fx = fixture(cx, Scripted::available(), &[], &["code"], |state| {
        state.settings.show_status_bar = true;
    });
    let code = fx.path("code");
    cx.update(|cx| {
        AppState::update_store(cx, |s| {
            s.add_bookmark(&code);
        })
    });
    fx.settle(cx);
    let start = common::slashed(&fx.root);
    let tip = |cx: &mut TestAppContext, id: &str| {
        let id = ElementId::from(SharedString::from(id.to_string()));
        // Twice: the row's hover draws the button under the pointer first.
        for x in [0., 1.] {
            let id = id.clone();
            fx.with_window(cx, |w, cx| {
                let at = w.find(id).bounds().center();
                w.dispatch_event(
                    gpui_kit::MouseMoveEvent {
                        position: at + gpui_kit::point(gpui_kit::px(x), gpui_kit::px(0.)),
                        pressed_button: None,
                        modifiers: gpui_kit::Modifiers::default(),
                    }
                    .to_platform_input(),
                    cx,
                );
            });
            fx.settle(cx);
        }
        pass(cx, &fx, 700);
        fx.texts_in(cx, "tooltip-label")
            .iter()
            .map(|t| t.replace('\\', "/"))
            .collect::<Vec<_>>()
    };
    assert_eq!(tip(cx, "status-path"), [start]);
    let remove = (0..12)
        .map(|i| format!("side-row-Bookmarks-{i}-x-btn"))
        .find(|id| {
            let id = ElementId::from(SharedString::from(id.clone()));
            fx.with_window(cx, |w, _| w.try_find(id).is_some())
        })
        .expect("the bookmark's remove button");
    assert_eq!(tip(cx, &remove), ["Remove from Bookmarks"]);
}

/// Opens the graph and says whether it had rows before its own read.
fn opens_filled(cx: &mut TestAppContext, fx: &graph::Fixture) -> bool {
    graph::show_graph(cx, fx);
    graph::graph(cx, fx).read_with(cx, |g, _| g.hydrated_from_cache())
}

fn stay(cx: &mut TestAppContext, fx: &graph::Fixture) {
    cx.executor().advance_clock(Duration::from_millis(400));
    graph::settle(cx, fx);
}

/// `git-warm.ts` (#287): a pane that stays in a repository has its commit
/// graph read before it is opened. The graph still loads, so a commit no
/// watch reported is there too.
#[gpui_kit::test]
fn a_graph_read_ahead_opens_filled_and_up_to_date(cx: &mut TestAppContext) {
    let (dir, root, _other) = graph::repo_with_origin();
    let fx = graph::open(cx, dir, root);
    stay(cx, &fx);
    let unheard = graph::commit(&fx.root, "c.txt", "c\n", "unheard", graph::T0 + 900);
    assert!(opens_filled(cx, &fx));
    assert!(graph::exists(cx, &fx, &graph::row(&unheard)));
}

/// Nothing is read for a pane that left, or that has just come, or while
/// the graph is off.
#[gpui_kit::test]
fn a_graph_is_not_read_ahead_for_a_pane_passing_through(cx: &mut TestAppContext) {
    let (dir, root, _other) = graph::repo_with_origin();
    let fx = graph::open_with(cx, dir, root, |state| {
        state.settings.enable_git_graph = false;
    });
    stay(cx, &fx);
    cx.update(|cx| AppState::update_settings(cx, |s| s.enable_git_graph = true));
    assert!(!opens_filled(cx, &fx), "the graph was off");
    graph::run(cx, &fx, CommandId::GitShowGraph);

    // The cache keeps the graph just closed; only the read-ahead is asked.
    cx.update(|cx| {
        let root = common::slashed(&fx.root);
        cx.global_mut::<AppState>()
            .git_graph_cache
            .evict_repo(&root)
    });
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    for to in [fx.root.parent().unwrap(), &fx.root] {
        let to = common::wire(to);
        pane.update(cx, |p, cx| p.navigate(&to, cx));
        graph::settle(cx, &fx);
    }
    assert!(!opens_filled(cx, &fx), "it only just came");
}
