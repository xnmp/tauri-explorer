//! Show Folder Title (#2402): one setting names each pane's folder in every
//! layout, on the frame the layout draws or, while the address bar is
//! hidden, on the pane's own edge.

use crate::common;

use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::layout::{
    BEVEL_ID, DEFAULT_ID, FLOATING_ISLANDS_ID, FRAME_ID, TERMINAL_ID,
};
use explorer_gpui::domain::settings::Settings;
use explorer_gpui::domain::titlebar::WindowOs;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::model::workspace::PaneId;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::theme::{hsla, Tokens};
use explorer_gpui::ui::workspace::{NavigateTo, WorkspaceView};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Hsla, Pixels,
    Point, SharedString, TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

const LONG: &str = "a folder whose name is far too long to fit on the edge of half a window";

fn fixture(
    cx: &mut TestAppContext,
    layout: &str,
    width: f32,
    settings: impl FnOnce(&mut Settings),
) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    for d in ["proj/src", "docs", LONG] {
        fs::create_dir_all(root.join(d)).unwrap();
    }
    fs::write(root.join("proj/notes.txt"), "notes").unwrap();
    let start = common::wire(&root.join("proj"));
    let home = common::wire(&root);
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.settings.new_tab_home = false;
        state.blocking = ui::app_state::BlockingPool::Executor;
        state.home = home;
        state.watcher = Rc::new(ManualWatcher::default());
        // macOS never draws the window controls that hold a lone tab's strip
        // open, so the tests that ask for the strip name another system.
        state.window_os = WindowOs::Linux;
        state.settings.layout_theme = layout.into();
        state.settings.show_address_bar = false;
        settings(&mut state.settings);
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(width), px(800.)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, move |w, cx| {
            cx.new(|cx| WorkspaceView::new(start, w, cx))
        })
        .expect("window")
    });
    cx.update_window(handle, |_, w, _| w.activate_window())
        .unwrap();
    let fx = Fixture {
        _dir: dir,
        root,
        handle,
        ws,
    };
    settle(cx, &fx);
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

fn run(cx: &mut TestAppContext, fx: &Fixture, id: CommandId) {
    cx.dispatch_action(fx.handle, Run::keys(id));
    settle(cx, fx);
}

fn go(cx: &mut TestAppContext, fx: &Fixture, rel: &str) {
    let path = common::wire(&fx.root.join(rel));
    cx.dispatch_action(fx.handle, NavigateTo(path));
    settle(cx, fx);
}

fn find(cx: &mut TestAppContext, fx: &Fixture, id: String) -> Option<Bounds<Pixels>> {
    let id = ElementId::from(SharedString::from(id));
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
        .unwrap()
}

fn panes(cx: &mut TestAppContext, fx: &Fixture) -> Vec<PaneId> {
    fx.ws
        .read_with(cx, |ws, _| ws.workspace().active_tab().panes())
}

fn active(cx: &mut TestAppContext, fx: &Fixture) -> PaneId {
    fx.ws.read_with(cx, |ws, _| ws.workspace().active_pane())
}

/// The texts drawn among the panes that say `name`: not the sidebar's, nor
/// the tab strip's, which is not always there.
fn named(cx: &mut TestAppContext, fx: &Fixture, name: &str) -> Vec<Bounds<Pixels>> {
    let panes = find(cx, fx, "pane-column".into()).expect("the panes");
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.visible() && t.text() == name)
            .map(|t| t.bounds())
            .filter(|b| panes.contains(&b.center()))
            .collect()
    })
    .unwrap()
}

fn has_text(cx: &mut TestAppContext, fx: &Fixture, text: &str) -> bool {
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .iter()
            .any(|t| t.visible() && t.text() == text)
    })
    .unwrap()
}

/// One toggle for every layout. Those that frame their panes title them
/// whatever the address bar does; the others only in its place. None does
/// where the tab already names a lone pane's folder (#2409).
#[gpui_kit::test]
fn one_toggle_titles_the_panes_of_every_layout(cx: &mut TestAppContext) {
    for (layout, framed) in [
        (DEFAULT_ID, false),
        (FLOATING_ISLANDS_ID, false),
        (TERMINAL_ID, true),
        (BEVEL_ID, true),
    ] {
        for address_bar in [false, true] {
            for split in [false, true] {
                // Without window controls, as on macOS, a lone tab hides the strip.
                for strip in [false, true] {
                    the_toggle_titles(cx, layout, framed, address_bar, split, strip);
                }
            }
        }
    }
}

fn the_toggle_titles(
    cx: &mut TestAppContext,
    layout: &str,
    framed: bool,
    address_bar: bool,
    split: bool,
    strip: bool,
) {
    let fx = fixture(cx, layout, 1280., |s| {
        s.show_address_bar = address_bar;
        s.show_window_controls = strip;
    });
    if split {
        run(cx, &fx, CommandId::SplitRight);
    }
    let case = format!("{layout}, address bar {address_bar}, split {split}, strip {strip}");
    let count = |cx: &mut TestAppContext| named(cx, &fx, "proj").len();
    let titles = match (framed || !address_bar) && (split || !strip) {
        true => 1 + usize::from(split),
        false => 0,
    };
    assert_eq!(count(cx), titles, "{case}");
    run(cx, &fx, CommandId::ToggleFolderTitle);
    assert_eq!(count(cx), 0, "{case}: off");
    run(cx, &fx, CommandId::ToggleFolderTitle);
    assert_eq!(count(cx), titles, "{case}: on again");
    cx.update_window(fx.handle, |_, w, _| w.remove_window())
        .unwrap();
}

/// #2443: panes on different folders of one name say which parent each is in,
/// on their titles and in the split's tab, until they no longer clash.
#[gpui_kit::test]
fn panes_with_the_same_name_are_told_apart(cx: &mut TestAppContext) {
    for layout in [DEFAULT_ID, FLOATING_ISLANDS_ID, TERMINAL_ID] {
        let fx = fixture(cx, layout, 1280., |s| s.show_window_controls = true);
        for folder in ["one/src", "two/src"] {
            fs::create_dir_all(fx.root.join(folder)).unwrap();
        }
        go(cx, &fx, "one/src");
        run(cx, &fx, CommandId::SplitRight);
        assert_eq!(named(cx, &fx, "src").len(), 2, "{layout}: one folder twice");
        go(cx, &fx, "two/src");
        for name in ["src \u{b7} one", "src \u{b7} two"] {
            assert_eq!(named(cx, &fx, name).len(), 1, "{layout}: {name}");
        }
        let tab = fx.ws.read_with(cx, |ws, cx| ws.tab_pane_names(cx));
        assert_eq!(tab, ["src \u{b7} one", "src \u{b7} two"], "{layout}");
        go(cx, &fx, "docs");
        assert_eq!(named(cx, &fx, "src").len(), 1, "{layout}: no clash");
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
    }
}

/// The title comes and goes with the tab strip and the split, as tabs and
/// panes open and close (#2409).
#[gpui_kit::test]
fn a_title_shows_only_while_no_tab_says_the_same(cx: &mut TestAppContext) {
    for layout in [DEFAULT_ID, FLOATING_ISLANDS_ID, TERMINAL_ID, BEVEL_ID] {
        let fx = fixture(cx, layout, 1280., |s| s.show_window_controls = false);
        let mut titles = |id: Option<CommandId>, expected: usize, case: &str| {
            if let Some(id) = id {
                run(cx, &fx, id);
            }
            let shown = named(cx, &fx, "proj").len();
            assert_eq!(shown, expected, "{layout}: {case}");
        };
        titles(None, 1, "one tab, no strip");
        titles(Some(CommandId::NewTab), 0, "two tabs");
        titles(Some(CommandId::SplitRight), 2, "split");
        titles(Some(CommandId::ClosePane), 0, "back to one pane");
        titles(Some(CommandId::CloseTab), 1, "back to one tab");
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
    }
}

/// Default's split is one flat surface (#2425): the panes meet at a 1px line,
/// nothing is drawn round either, and the title is the pane's first line.
/// The pane without the focus dims, but its title does not.
#[gpui_kit::test]
fn default_splits_one_flat_surface(cx: &mut TestAppContext) {
    for (theme, zoom, translucency, address_bar, view) in [
        ("light", 100., false, false, CommandId::ViewDetails),
        ("dark", 125., false, false, CommandId::ViewTiles),
        ("light", 200., true, false, CommandId::ViewList),
        ("dark", 100., true, true, CommandId::ViewDetails),
    ] {
        let fx = fixture(cx, DEFAULT_ID, 1280., |s| {
            s.theme = theme.into();
            s.zoom_level = zoom;
            s.translucency = translucency;
            s.show_address_bar = address_bar;
            s.dim_unfocused_panes = true;
        });
        run(cx, &fx, view);
        run(cx, &fx, CommandId::SplitRight);
        run(cx, &fx, CommandId::SplitDown);
        let case = format!("{theme} at {zoom}, translucency {translucency}");
        let k = zoom as f32 / 100.;
        let ids = panes(cx, &fx);
        let frames: Vec<_> = ids
            .iter()
            .map(|id| find(cx, &fx, format!("pane-frame-{id}")).unwrap())
            .collect();
        let near = |a: Pixels, b: Pixels| (f32::from(a) - f32::from(b)).abs() <= 1.;
        assert!(
            near(frames[0].right(), frames[1].left()),
            "{case}: side by side"
        );
        assert!(near(frames[1].bottom(), frames[2].top()), "{case}: stacked");
        // Each pane's edge is its own fill, but where the line runs.
        for (id, f) in ids.iter().zip(&frames) {
            let inside = colour(cx, &fx, point(f.left() + px(3.), f.bottom() - px(9.)));
            let corner = colour(
                cx,
                &fx,
                point(f.right() - px(2. * k), f.bottom() - px(2. * k)),
            );
            assert!(
                common::paint::same(inside, corner),
                "{case}, pane {id}: {inside:?} {corner:?}"
            );
        }
        let lit = active(cx, &fx);
        let shadows = cx
            .update_window(fx.handle, |_, w, _| {
                let scale = w.scale_factor();
                let own = frames[2].scale(scale);
                let of = |s: &&gpui_kit::Shadow| s.shape_bounds.intersects(&own);
                w.painted_shadows().iter().filter(of).count()
            })
            .unwrap();
        assert_eq!(shadows, 0, "{case}: no ring round the focused pane");
        let fill = |cx: &mut TestAppContext, f: &Bounds<Pixels>| {
            colour(cx, &fx, point(f.left() + px(3.), f.bottom() - px(9.)))
        };
        let (idle, focused) = (fill(cx, &frames[0]), fill(cx, &frames[2]));
        assert_ne!(idle, focused, "{case}: the others are dimmed");
        // Untitled, a line along its top tells the focus.
        for id in &ids {
            let line = find(cx, &fx, format!("pane-focus-line-{id}"));
            assert_eq!(line.is_some(), address_bar && *id == lit, "{case}: {id}");
        }
        for (id, f) in ids.iter().zip(&frames) {
            let title = find(cx, &fx, format!("pane-title-{id}"));
            assert_eq!(title.is_none(), address_bar, "{case}, pane {id}");
            let Some(title) = title else { continue };
            assert!(
                near(title.left(), f.left() + px(15. * k)),
                "{case}: {title:?}"
            );
            assert!(
                near(title.top(), f.top() + px(10. * k)),
                "{case}: {title:?}"
            );
            let ink = cx
                .update_window(fx.handle, |_, w, _| {
                    let texts = gpui_kit::base::test_support::texts(w);
                    let own = texts.iter().find(|t| title.contains(&t.bounds().center()));
                    let ink = own.expect("the name").color();
                    let scale = w.scale_factor();
                    let icon = w.painted_images().into_iter().find(|i| {
                        let b = common::paint::f32_bounds_scaled(i.bounds, scale);
                        title.contains(&point(px(b.center().x), px(b.center().y)))
                    });
                    (ink, icon.expect("the icon").opacity)
                })
                .unwrap();
            let want = cx.update(|cx| match *id == lit {
                true => Tokens::get(cx).t.text_primary,
                false => Tokens::get(cx).t.text_secondary,
            });
            assert!(common::paint::same(ink.0, hsla(want)), "{case}: {ink:?}");
            assert_eq!(ink.1, 1., "{case}: not dimmed");
        }
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
    }
}

/// A press on a pane's title makes it the active pane, wherever the layout
/// draws the title, and leaves its selection alone (#2517). All of a raised
/// corner is the title, not the text only.
#[gpui_kit::test]
fn a_press_on_a_title_activates_its_pane(cx: &mut TestAppContext) {
    for layout in [DEFAULT_ID, FLOATING_ISLANDS_ID, TERMINAL_ID, BEVEL_ID] {
        let fx = fixture(cx, layout, 1280., |_| {});
        cx.simulate_keystrokes(fx.handle, "down");
        run(cx, &fx, CommandId::SplitRight);
        let [left, right] = panes(cx, &fx)[..] else {
            panic!("two panes")
        };
        let selected = |cx: &mut TestAppContext| {
            fx.ws.read_with(cx, |ws, cx| {
                let pane = ws.pane(left).expect("the left pane").read(cx);
                pane.state.selected_paths()
            })
        };
        let before = selected(cx);
        assert!(!before.is_empty(), "{layout}: something selected");
        let title = named(cx, &fx, "proj")
            .into_iter()
            .min_by(|a, b| a.left().partial_cmp(&b.left()).unwrap())
            .expect("the left pane's title");
        let raised = find(cx, &fx, format!("pane-slot-{left}")).is_some();
        let mut presses = vec![title.center()];
        if raised {
            // Left of the icon, and over the name.
            let grip = find(cx, &fx, format!("pane-title-{left}")).unwrap();
            presses.push(point(grip.left() - px(8.), grip.center().y));
            presses.push(point(title.center().x, grip.top() - px(3.)));
        }
        for at in presses {
            gpui_kit::VisualTestContext::from_window(fx.handle, cx)
                .simulate_click(at, Default::default());
            settle(cx, &fx);
            assert_eq!(active(cx, &fx), left, "{layout}: a press at {at:?}");
            assert_eq!(selected(cx), before, "{layout}: the selection stays");
            // The pane has the keyboard too.
            cx.simulate_keystrokes(fx.handle, "up");
            settle(cx, &fx);
            assert_ne!(selected(cx), before, "{layout}: its list has the keys");
            cx.simulate_keystrokes(fx.handle, "down");
            settle(cx, &fx);
            assert_eq!(selected(cx), before, "{layout}");
            run(cx, &fx, CommandId::FocusNextPane);
            assert_eq!(active(cx, &fx), right, "{layout}");
        }
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
    }
}

/// #2630: a right press on a title offers to copy its folder's path, wherever
/// the layout draws the title, and makes its pane the active one.
#[gpui_kit::test]
fn a_titles_menu_copies_its_folders_path(cx: &mut TestAppContext) {
    for layout in [DEFAULT_ID, FLOATING_ISLANDS_ID, TERMINAL_ID, BEVEL_ID] {
        let fx = fixture(cx, layout, 1280., |_| {});
        run(cx, &fx, CommandId::SplitRight);
        go(cx, &fx, "docs");
        let [left, _] = panes(cx, &fx)[..] else {
            panic!("two panes")
        };
        let title = named(cx, &fx, "proj")
            .into_iter()
            .min_by(|a, b| a.left().partial_cmp(&b.left()).unwrap())
            .expect("the left pane's title");
        let mut window = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
        let (button, at) = (gpui_kit::MouseButton::Right, title.center());
        window.simulate_mouse_down(at, button, Default::default());
        window.simulate_mouse_up(at, button, Default::default());
        settle(cx, &fx);
        assert_eq!(active(cx, &fx), left, "{layout}");
        let row = cx
            .update_window(fx.handle, |_, w, _| {
                (gpui_kit::base::test_support::texts(w).into_iter())
                    .find(|t| t.visible() && t.text() == "Copy path")
                    .map(|t| t.bounds().center())
            })
            .unwrap()
            .unwrap_or_else(|| panic!("{layout}: the menu"));
        gpui_kit::VisualTestContext::from_window(fx.handle, cx)
            .simulate_click(row, Default::default());
        settle(cx, &fx);
        let copied = cx.read_from_clipboard().and_then(|c| c.text());
        let path = explorer_gpui::domain::wire::display(&common::wire(&fx.root.join("proj")));
        assert_eq!(copied, Some(path), "{layout}");
        assert!(!has_text(cx, &fx, "Copy path"), "{layout}: it closes");
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
    }
}

/// The names change with the first frame of a closing pane, not once it has
/// slid away (#2424): the tab names the one folder left, and the pane left
/// has its title only where a lone pane has.
#[gpui_kit::test]
fn names_change_as_a_pane_starts_to_close(cx: &mut TestAppContext) {
    for layout in [DEFAULT_ID, FLOATING_ISLANDS_ID, TERMINAL_ID, BEVEL_ID] {
        let fx = fixture(cx, layout, 1280., |s| s.show_window_controls = true);
        run(cx, &fx, CommandId::SplitRight);
        go(cx, &fx, "docs");
        let [left, right] = panes(cx, &fx)[..] else {
            panic!("two panes")
        };
        // The survivor's title, and the tab's names.
        let names = |cx: &mut TestAppContext| {
            cx.update_window(fx.handle, |_, w, cx| {
                w.render_frame(cx);
                let texts = gpui_kit::base::test_support::texts(w);
                let count = |name: &str, among: Bounds<Pixels>| {
                    let of = |t: &&gpui_kit::base::test_support::TextSnapshot| {
                        t.visible() && t.text() == name && among.contains(&t.bounds().center())
                    };
                    texts.iter().filter(of).count()
                };
                let find = |id: &str| w.find(SharedString::from(id.to_string())).bounds();
                let (panes, tabs) = (find("pane-column"), find("tab-strip"));
                (
                    count("proj", panes),
                    count("proj", tabs),
                    count("docs", tabs),
                )
            })
            .unwrap()
        };
        assert_eq!(names(cx), (1, 1, 1), "{layout}: split");
        cx.update(|cx| cx.set_reduce_motion(false));
        cx.dispatch_action(fx.handle, Run::keys(CommandId::ClosePane));
        cx.run_until_parked();
        assert_eq!(names(cx), (0, 1, 0), "{layout}: at once");
        let line = find(cx, &fx, format!("pane-focus-line-{left}"));
        assert!(line.is_none(), "{layout}: a lone pane marks no focus");
        assert_eq!(panes(cx, &fx), [left, right], "{layout}: still sliding");
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(400));
        cx.run_until_parked();
        assert_eq!(names(cx), (0, 1, 0), "{layout}: and after");
        assert_eq!(panes(cx, &fx), [left], "{layout}: gone");
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
    }
}

/// The address bar is each pane's own, and so is the title in its place.
#[gpui_kit::test]
fn a_split_titles_each_pane_with_its_own_folder(cx: &mut TestAppContext) {
    for strip in [false, true] {
        each_pane_has_its_own_title(cx, strip);
    }
}

fn each_pane_has_its_own_title(cx: &mut TestAppContext, strip: bool) {
    let fx = fixture(cx, FLOATING_ISLANDS_ID, 1280., |s| {
        s.show_window_controls = strip;
    });
    run(cx, &fx, CommandId::SplitRight);
    go(cx, &fx, "docs");
    let [left, right] = panes(cx, &fx)[..] else {
        panic!("two panes")
    };
    for (pane, name) in [(left, "proj"), (right, "docs")] {
        let title = find(cx, &fx, format!("pane-title-{pane}")).expect("a title");
        let text = named(cx, &fx, name);
        assert_eq!(text.len(), 1, "{name}");
        assert!(title.contains(&text[0].center()), "{name} in {title:?}");
    }
    run(cx, &fx, CommandId::ToggleAddressBar);
    assert_eq!(active(cx, &fx), right);
    assert!(find(cx, &fx, format!("pane-title-{right}")).is_none());
    assert!(find(cx, &fx, format!("pane-title-{left}")).is_some());
}

/// The title is in the pane, or stands on its edge, clear of the list under
/// it and of the strip above, and a long name is cut short inside the pane.
#[gpui_kit::test]
fn a_title_keeps_inside_its_pane_at_every_size(cx: &mut TestAppContext) {
    for layout in [DEFAULT_ID, FLOATING_ISLANDS_ID] {
        for (width, zoom, compact) in [(1280., 100., false), (760., 140., false), (560., 80., true)]
        {
            let fx = fixture(cx, layout, width, |s| {
                s.zoom_level = zoom;
                s.compact = compact;
            });
            run(cx, &fx, CommandId::SplitRight);
            go(cx, &fx, LONG);
            run(cx, &fx, CommandId::SplitDown);
            for pane in panes(cx, &fx) {
                let case = format!("{layout}, {width} at {zoom}, pane {pane}");
                let title = find(cx, &fx, format!("pane-title-{pane}")).expect("a title");
                let frame = find(cx, &fx, format!("pane-frame-{pane}")).unwrap();
                let raised = layout != DEFAULT_ID;
                let slot = match raised {
                    true => find(cx, &fx, format!("pane-slot-{pane}")).unwrap(),
                    false => frame,
                };
                assert!(
                    title.left() > slot.left() && title.right() < slot.right(),
                    "{case}: {title:?} in {slot:?}"
                );
                assert!(title.top() >= slot.top(), "{case}: under the strip");
                assert_eq!(
                    title.top() < frame.top() && title.bottom() > frame.top(),
                    raised,
                    "{case}: on the edge, {title:?} {frame:?}"
                );
                let list = find(cx, &fx, format!("pane-{pane}")).expect("the files");
                assert!(
                    raised || title.bottom() <= list.top(),
                    "{case}: {title:?} {list:?}"
                );
                let (surface, header) = cx
                    .update_window(fx.handle, |_, w, cx| {
                        let view = fx.ws.read(cx).pane(pane).unwrap().read(cx);
                        let surface = common::layout::pane_surface(w, view, cx);
                        (surface, view.state.path().to_string())
                    })
                    .unwrap();
                common::layout::assert_clean(&surface, &format!("{case} {header}"));
            }
            cx.update_window(fx.handle, |_, w, _| w.remove_window())
                .unwrap();
        }
    }
}

/// Opaque colour at `at`, as every quad there adds up.
fn colour(cx: &mut TestAppContext, fx: &Fixture, at: Point<Pixels>) -> Hsla {
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    let p = point(f32::from(at.x), f32::from(at.y));
    common::paint::composite_at(&quads, scale, p).into()
}

/// Floating Islands raises the pane's corner round the title,
/// filled as the pane is, with nothing drawn between the title and the list.
#[gpui_kit::test]
fn the_corner_rises_round_the_title(cx: &mut TestAppContext) {
    let layout = FLOATING_ISLANDS_ID;
    let fx = fixture(cx, layout, 1280., |s| s.theme = "dark".into());
    run(cx, &fx, CommandId::SplitRight);
    let pane = active(cx, &fx);
    let title = find(cx, &fx, format!("pane-title-{pane}")).unwrap();
    let frame = find(cx, &fx, format!("pane-frame-{pane}")).unwrap();
    // Between the icon and the name nothing but the pane is drawn.
    let gap = title.left() + px(16.);
    let inside = colour(cx, &fx, point(gap, title.bottom() + px(1.)));
    let on_edge = colour(cx, &fx, point(gap, frame.top() + px(0.5)));
    assert!(
        common::paint::same(inside, on_edge),
        "{layout}: a line crosses the title: {inside:?} {on_edge:?}"
    );
    let beyond = point(frame.right() - px(60.), frame.top() + px(0.5));
    let line = colour(cx, &fx, beyond);
    assert!(!common::paint::same(line, inside), "{layout}: the edge");
    // Where the pane's outline runs, over the title and beyond it.
    let edge_at = |cx: &mut TestAppContext, x: Pixels| {
        (-12..12)
            .map(|y| frame.top() + px(y as f32 + 0.5))
            .find(|y| common::paint::same(colour(cx, &fx, point(x, *y)), line))
    };
    let (over, right) = (edge_at(cx, gap), edge_at(cx, beyond.x).unwrap());
    assert_eq!(
        over.map(|y| right - y),
        Some(px(9.)),
        "{layout}: the outline over the title"
    );
    cx.update_window(fx.handle, |_, w, _| w.remove_window())
        .unwrap();
}

/// Without its title bars, Bevel marks a split's focused pane by its box.
#[gpui_kit::test]
fn bevel_marks_the_focused_pane_without_its_title(cx: &mut TestAppContext) {
    let fx = fixture(cx, BEVEL_ID, 1280., |s| s.show_folder_title = false);
    run(cx, &fx, CommandId::SplitRight);
    let accent = cx.update(|cx| Tokens::get(cx).t.accent);
    let lit: Vec<bool> = panes(cx, &fx)
        .into_iter()
        .map(|pane| {
            let b = find(cx, &fx, format!("pane-frame-{pane}")).unwrap();
            let edge = colour(cx, &fx, point(b.left() + px(2.5), b.center().y));
            common::paint::same(edge, hsla(accent))
        })
        .collect();
    assert_eq!(lit, [false, true]);
}

/// The count in a Terminal pane's edge is the status bar's detail.
#[gpui_kit::test]
fn terminal_counts_only_with_the_status_bar(cx: &mut TestAppContext) {
    let fx = fixture(cx, TERMINAL_ID, 1280., |s| s.show_status_bar = true);
    let count = "1 of 2";
    assert!(has_text(cx, &fx, count));
    run(cx, &fx, CommandId::ToggleStatusBar);
    assert!(!has_text(cx, &fx, count));
    run(cx, &fx, CommandId::ToggleStatusBar);
    assert!(has_text(cx, &fx, count));
}

/// The pieces a titled pane's box is painted in meet at every zoom: none
/// covers a pixel of another, which would darken a translucent fill, and
/// their edge is as thick as every other pane's.
#[gpui_kit::test]
fn the_pieces_of_a_titled_pane_never_overlap(cx: &mut TestAppContext) {
    for layout in [FLOATING_ISLANDS_ID] {
        for zoom in [70., 90., 100., 110., 125., 130., 150.] {
            let fx = fixture(cx, layout, 1280., |s| s.zoom_level = zoom);
            run(cx, &fx, CommandId::SplitRight);
            let pane = active(cx, &fx);
            let slot = find(cx, &fx, format!("pane-slot-{pane}")).unwrap();
            let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
            let whole = |v: Pixels| (f32::from(v) * scale).round();
            let (left, right) = (whole(slot.left()), whole(slot.right()));
            let pieces: Vec<_> = quads
                .iter()
                .filter(|q| {
                    let b = q.bounds;
                    q.border_widths.top.0 > 0.
                        && (b.left().0 - left).abs() < 0.1
                        && (b.right().0 - right).abs() < 0.1
                })
                .collect();
            let case = format!("{layout} at {zoom}");
            assert!(pieces.len() >= 3, "{case}: {}", pieces.len());
            let stroke = (zoom as f32 / 100. * scale - 0.5).ceil().max(1.);
            for q in &pieces {
                assert_eq!(q.border_widths.top.0, stroke, "{case}: the edge");
            }
            for y in whole(slot.top()) as i32..whole(slot.top()) as i32 + 120 {
                for x in left as i32..right as i32 {
                    let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
                    let over = pieces.iter().filter(|q| {
                        [q.bounds, q.content_mask.bounds].iter().all(|b| {
                            b.left().0 < x && x < b.right().0 && b.top().0 < y && y < b.bottom().0
                        })
                    });
                    assert!(over.count() <= 1, "{case}: twice at {x}, {y}");
                }
            }
            cx.update_window(fx.handle, |_, w, _| w.remove_window())
                .unwrap();
        }
    }
}

/// The column header's fill runs on up round the title, but not over the
/// Miller columns beside the list, which it does not head.
#[gpui_kit::test]
fn the_header_fill_stays_off_the_miller_columns(cx: &mut TestAppContext) {
    let fx = fixture(cx, FLOATING_ISLANDS_ID, 1280., |s| s.theme = "dark".into());
    run(cx, &fx, CommandId::SplitRight);
    let pane = active(cx, &fx);
    let tinted = |cx: &mut TestAppContext| {
        let b = find(cx, &fx, format!("pane-frame-{pane}")).unwrap();
        let over = colour(cx, &fx, point(b.right() - px(40.), b.top() + px(4.)));
        let under = colour(cx, &fx, point(b.right() - px(40.), b.bottom() - px(8.)));
        !common::paint::same(over, under)
    };
    assert!(tinted(cx), "over the list alone");
    run(cx, &fx, CommandId::ToggleMillerColumns);
    assert!(!tinted(cx), "beside Miller columns");
}

/// Two panes with minimal address bars, the left at `proj/src` and the right,
/// which is active, at `proj`.
fn minimal(cx: &mut TestAppContext, layout: &str, width: f32) -> Fixture {
    let fx = fixture(cx, layout, width, |s| {
        s.show_address_bar = true;
        s.address_bar_style = "minimal".into();
    });
    go(cx, &fx, "proj/src");
    run(cx, &fx, CommandId::SplitRight);
    go(cx, &fx, "proj");
    fx
}

/// The boxes of every pane's `id`, from the left.
fn all(cx: &mut TestAppContext, fx: &Fixture, id: &str) -> Vec<Bounds<Pixels>> {
    let id = ElementId::from(SharedString::from(id.to_string()));
    let mut all: Vec<_> = cx
        .update_window(fx.handle, |_, w, _| {
            w.find_all(id).iter().map(|e| e.bounds()).collect()
        })
        .unwrap();
    all.sort_by(|a: &Bounds<Pixels>, b| a.left().partial_cmp(&b.left()).unwrap());
    all
}

fn press(cx: &mut TestAppContext, fx: &Fixture, at: Bounds<Pixels>) {
    gpui_kit::VisualTestContext::from_window(fx.handle, cx)
        .simulate_click(at.center(), Default::default());
    settle(cx, fx);
}

fn typed(cx: &mut TestAppContext, fx: &Fixture) -> Option<String> {
    (fx.ws.read_with(cx, |ws, cx| ws.address_field(cx))).map(|(text, _)| text)
}

fn folder(cx: &mut TestAppContext, fx: &Fixture, pane: PaneId) -> String {
    (fx.ws).read_with(cx, |ws, cx| {
        ws.pane(pane).unwrap().read(cx).state.path().into()
    })
}

/// #2678: each pane's crumbs are its title, without the bar's buttons. A
/// press on another pane's folder goes to that pane and no further; on the
/// active one's it types a path where the crumbs were, and the files stay put.
#[gpui_kit::test]
fn minimal_crumbs_title_each_pane(cx: &mut TestAppContext) {
    let layouts = [
        DEFAULT_ID,
        FLOATING_ISLANDS_ID,
        FRAME_ID,
        TERMINAL_ID,
        BEVEL_ID,
    ];
    for layout in layouts {
        let fx = minimal(cx, layout, 1400.);
        let [left, right] = panes(cx, &fx)[..] else {
            panic!("two panes")
        };
        let root = common::wire(&fx.root);
        assert!(
            all(cx, &fx, "nav-controls").is_empty(),
            "{layout}: no buttons"
        );
        assert_eq!(all(cx, &fx, "crumb-0").len(), 2, "{layout}: proj in each");

        let leaf = all(cx, &fx, "crumb-1")[0];
        press(cx, &fx, leaf);
        assert_eq!(active(cx, &fx), left, "{layout}");
        assert_eq!(typed(cx, &fx), None, "{layout}: the pane first");

        // So does one beside the crumbs: all of the title is pressed.
        let beside = |cx: &mut TestAppContext, pane: usize| {
            let anchor = all(cx, &fx, "crumb-anchor")[pane];
            let at = point(anchor.left() - px(5.), anchor.center().y);
            press(cx, &fx, Bounds::new(at, Default::default()));
        };
        beside(cx, 1);
        assert_eq!(active(cx, &fx), right, "{layout}: beside the crumbs");
        beside(cx, 1);
        assert!(typed(cx, &fx).is_some(), "{layout}: beside the crumbs");
        // A drag over the field is for its text, and not the pane's.
        let field = all(cx, &fx, "address-bar-edit")[0];
        let order = panes(cx, &fx);
        let mut vcx = gpui_kit::VisualTestContext::from_window(fx.handle, cx);
        let y = field.center().y;
        vcx.simulate_mouse_down(
            point(field.right() - px(20.), y),
            gpui_kit::MouseButton::Left,
            Default::default(),
        );
        for x in [60., 0., -200.] {
            vcx.simulate_mouse_move(
                point(field.left() + px(x), y),
                gpui_kit::MouseButton::Left,
                Default::default(),
            );
        }
        vcx.simulate_mouse_up(
            point(field.left() - px(200.), y),
            gpui_kit::MouseButton::Left,
            Default::default(),
        );
        settle(cx, &fx);
        assert_eq!(panes(cx, &fx), order, "{layout}: the panes stay");
        assert!(typed(cx, &fx).is_some(), "{layout}: still typed in");
        cx.simulate_keystrokes(fx.handle, "escape");
        press(cx, &fx, leaf);

        let files = find(cx, &fx, format!("pane-{left}")).unwrap();
        let leaf = all(cx, &fx, "crumb-1")[0];
        press(cx, &fx, leaf);
        assert_eq!(typed(cx, &fx), Some(format!("{root}/proj/src")), "{layout}");
        let field = all(cx, &fx, "address-bar-edit")[0];
        assert!(
            field.size.width > leaf.size.width * 3.,
            "{layout}: {field:?}"
        );
        assert!(
            field.right() < all(cx, &fx, "crumb-0")[0].left(),
            "{layout}"
        );
        let moved = find(cx, &fx, format!("pane-{left}")).unwrap();
        assert_eq!(moved, files, "{layout}: the files stay put");
        cx.simulate_keystrokes(fx.handle, "escape");
        settle(cx, &fx);
        assert_eq!(all(cx, &fx, "crumb-1")[0], leaf, "{layout}: as it was");

        // An ancestor is opened, whichever pane it is in.
        run(cx, &fx, CommandId::FocusNextPane);
        assert_eq!(active(cx, &fx), right, "{layout}");
        let proj = all(cx, &fx, "crumb-0")[0];
        press(cx, &fx, proj);
        assert_eq!(folder(cx, &fx, left), format!("{root}/proj"), "{layout}");
        assert_eq!(active(cx, &fx), left, "{layout}");
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
    }
}

/// Minimal crumbs keep inside their pane, however narrow, and at home they
/// name the folder, so that there is something to press.
#[gpui_kit::test]
fn minimal_crumbs_fit_their_pane(cx: &mut TestAppContext) {
    for layout in [DEFAULT_ID, FLOATING_ISLANDS_ID, FRAME_ID] {
        for width in [1280., 760.] {
            let fx = minimal(cx, layout, width);
            go(cx, &fx, LONG);
            for (pane, crumbs) in (panes(cx, &fx).into_iter()).zip(all(cx, &fx, "breadcrumbs")) {
                let files = find(cx, &fx, format!("pane-{pane}")).unwrap();
                assert!(
                    crumbs.left() >= files.left() && crumbs.right() <= files.right(),
                    "{layout} at {width}: {crumbs:?} in {files:?}"
                );
            }
            go(cx, &fx, "");
            let own = all(cx, &fx, "crumb-0")
                .pop()
                .expect("the home folder's name");
            assert!(
                all(cx, &fx, "crumb-caret-0").len() < panes(cx, &fx).len(),
                "nothing lies between home and itself"
            );
            press(cx, &fx, own);
            let root = common::wire(&fx.root);
            let field = typed(cx, &fx)
                .unwrap_or_else(|| panic!("{layout} at {width}: no field from {own:?}"));
            assert_eq!(field.trim_end_matches('/'), root, "{layout} at {width}");
            cx.update_window(fx.handle, |_, w, _| w.remove_window())
                .unwrap();
        }
    }
}
