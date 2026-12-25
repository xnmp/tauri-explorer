//! Show Folder Title (#2402): one setting names each pane's folder in every
//! layout, on the frame the layout draws or, while the address bar is
//! hidden, on the pane's own edge.

use crate::common;

use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::layout::{BEVEL_ID, DEFAULT_ID, FLOATING_ISLANDS_ID, TERMINAL_ID};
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

const SOFT_CARDS_ID: &str = "soft-cards";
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
        (SOFT_CARDS_ID, false),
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

/// The title comes and goes with the tab strip and the split, as tabs and
/// panes open and close (#2409).
#[gpui_kit::test]
fn a_title_shows_only_while_no_tab_says_the_same(cx: &mut TestAppContext) {
    for layout in [
        DEFAULT_ID,
        FLOATING_ISLANDS_ID,
        SOFT_CARDS_ID,
        TERMINAL_ID,
        BEVEL_ID,
    ] {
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

/// Default's title has one background, the pane's, above the edge as under
/// it, and the edge's line fades out on its way there (#2411).
#[gpui_kit::test]
fn a_title_that_breaks_the_edge_stands_on_one_background(cx: &mut TestAppContext) {
    for (theme, zoom, translucency) in [
        ("light", 100., false),
        ("dark", 125., false),
        ("light", 200., true),
    ] {
        let fx = fixture(cx, DEFAULT_ID, 1280., |s| {
            s.theme = theme.into();
            s.zoom_level = zoom;
            s.translucency = translucency;
        });
        run(cx, &fx, CommandId::SplitRight);
        for pane in panes(cx, &fx) {
            let case = format!("{theme} at {zoom}, pane {pane}");
            let k = zoom as f32 / 100.;
            let title = find(cx, &fx, format!("pane-title-{pane}")).unwrap();
            let frame = find(cx, &fx, format!("pane-frame-{pane}")).unwrap();
            // Between the icon and the name.
            let x = title.left() + px(16. * k);
            let over = colour(cx, &fx, point(x, title.top() + px(1.)));
            let under = colour(cx, &fx, point(x, title.bottom() - px(1.)));
            assert!(
                common::paint::same(over, under),
                "{case}: {over:?} {under:?}"
            );
            // The focused pane's glow goes on over the name.
            let above = point(title.center().x, title.top() - px(2.5 * k));
            let glows = cx
                .update_window(fx.handle, |_, w, _| {
                    let scale = w.scale_factor();
                    let at = above.scale(scale);
                    w.painted_shadows().iter().any(|s| {
                        let (glow, seen) = (s.shape_bounds, s.content_mask.bounds);
                        s.color.a > 0. && glow.contains(&at) && seen.contains(&at)
                    })
                })
                .unwrap();
            assert_eq!(glows, pane == active(cx, &fx), "{case}: the glow");
            // The line, from the title on: never a step.
            let line: Vec<Hsla> = (0..24)
                .map(|i| title.right() + px((6. + i as f32) * k))
                .map(|x| colour(cx, &fx, point(x, frame.top() + px(0.5))))
                .collect();
            let far = |a: Hsla, b: Hsla| {
                let (a, b) = (a.to_rgb(), b.to_rgb());
                (a.r - b.r).abs() + (a.g - b.g).abs() + (a.b - b.b).abs() + (a.a - b.a).abs()
            };
            let whole = far(line[0], line[23]);
            assert!(whole > 0.02, "{case}: there is a line");
            for pair in line.windows(2) {
                let step = far(pair[0], pair[1]);
                assert!(step < 0.25 * whole, "{case}: a step of {step} of {whole}");
            }
        }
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

/// The title stands on the pane's edge, clear of the list under it and of
/// the strip above, and a long name is cut short inside the pane.
#[gpui_kit::test]
fn a_title_keeps_inside_its_pane_at_every_size(cx: &mut TestAppContext) {
    for layout in [DEFAULT_ID, FLOATING_ISLANDS_ID, SOFT_CARDS_ID] {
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
                let slot = find(cx, &fx, format!("pane-slot-{pane}")).unwrap();
                assert!(
                    title.left() > slot.left() && title.right() < slot.right(),
                    "{case}: {title:?} in {slot:?}"
                );
                assert!(title.top() >= slot.top(), "{case}: under the strip");
                assert!(
                    title.top() < frame.top() && title.bottom() > frame.top(),
                    "{case}: on the edge, {title:?} {frame:?}"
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

/// Default breaks the pane's top line round the title; Floating Islands and
/// Soft Cards raise the pane's corner, filled as the pane is, with nothing
/// drawn between the title and the list.
#[gpui_kit::test]
fn the_edge_breaks_or_rises_round_the_title(cx: &mut TestAppContext) {
    for (layout, raised) in [
        (DEFAULT_ID, false),
        (FLOATING_ISLANDS_ID, true),
        (SOFT_CARDS_ID, true),
    ] {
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
            raised.then_some(px(9.)),
            "{layout}: the outline over the title"
        );
        cx.update_window(fx.handle, |_, w, _| w.remove_window())
            .unwrap();
    }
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
    for layout in [DEFAULT_ID, FLOATING_ISLANDS_ID] {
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
    let fx = fixture(cx, DEFAULT_ID, 1280., |s| s.theme = "dark".into());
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
