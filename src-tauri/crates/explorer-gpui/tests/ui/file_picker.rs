//! The file picker window (`e2e/file-picker.spec.ts`,
//! `tests/state/file-picker-{prefs,session}.test.ts`; #2087, #2090,
//! #2102, #2103): a workspace window in picker mode over real temp
//! folders, driven with simulated clicks and keys. Each test asserts what
//! the requester receives (`ui::open_file_picker`'s answer) or what the
//! user sees, never the picker's internals.

use crate::common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::layout::{self, Axis, Rect, Role};
use explorer_gpui::domain::file_dialog::Filter;
use explorer_gpui::domain::file_picker::{PickerMode, PickerPrefs, PickerRequest};
use explorer_gpui::domain::navigation::ViewMode;
use explorer_gpui::domain::{paths, wire};
use explorer_gpui::model::history::Op;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::picker::Item;
use explorer_gpui::ui::workspace::{PickerAnswer, WorkspaceView};
use futures::channel::oneshot;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, ElementId, Entity, TestAppContext};

struct Root {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Root {
    fn path(&self, rel: &str) -> String {
        common::wire(&self.root.join(rel))
    }
}

/// `/home/user` of the mock backend: files, folders and a package.
fn app(cx: &mut TestAppContext) -> Root {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    for d in ["Documents", "Downloads"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    for f in [
        "notes.md",
        "readme.txt",
        "demo.teplugin",
        "Documents/inner.md",
    ] {
        std::fs::write(root.join(f), f).unwrap();
    }
    let home = wire::to_wire(&root);
    cx.executor().allow_parking();
    cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = home;
        state.watcher = std::rc::Rc::new(explorer_gpui::model::watch::ManualWatcher::default());
        explorer_gpui::ui::init(state, cx);
        cx.set_reduce_motion(true);
    });
    Root { _dir: dir, root }
}

struct Picker {
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    answer: oneshot::Receiver<PickerAnswer>,
}

fn open(cx: &mut TestAppContext, request: PickerRequest) -> Picker {
    let before = cx.windows();
    let (answer, handle) = cx
        .update(|cx| explorer_gpui::ui::open_file_picker(request, None, cx))
        .expect("a picker opens");
    assert!(!before.contains(&handle), "the picker opened a window");
    let ws = cx
        .update(|cx| explorer_gpui::ui::workspace_of(handle, cx))
        .expect("a workspace in it");
    let p = Picker { handle, ws, answer };
    settle(cx, &p);
    p
}

fn request_in(folder: &Path) -> PickerRequest {
    PickerRequest {
        folder: Some(wire::to_wire(folder)),
        ..Default::default()
    }
}

/// Runs the scheduler and draws while the window is open; a closed
/// picker draws nothing.
fn settle(cx: &mut TestAppContext, p: &Picker) {
    for _ in 0..4 {
        cx.run_until_parked();
        let _ = cx.update_window(p.handle, |_, w, cx| {
            w.simulate_next_frame(cx);
            w.render_frame(cx)
        });
    }
}

fn is_open(cx: &mut TestAppContext, p: &Picker) -> bool {
    cx.windows().contains(&p.handle)
}

/// The requester's answer, once given: `Some(None)` is a cancel.
fn answered(p: &mut Picker) -> Option<PickerAnswer> {
    match p.answer.try_recv() {
        Ok(answer) => answer,
        Err(oneshot::Canceled) => Some(None),
    }
}

fn click(cx: &mut TestAppContext, p: &Picker, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(p.handle, |_, w, cx| w.click(id, cx))
        .unwrap();
    settle(cx, p);
}

fn double_click(cx: &mut TestAppContext, p: &Picker, path: &str) {
    let id = format!("entry-{path}");
    cx.update_window(p.handle, |_, w, cx| w.double_click(id, cx))
        .unwrap();
    settle(cx, p);
}

fn keys(cx: &mut TestAppContext, p: &Picker, keys: &str) {
    cx.simulate_keystrokes(p.handle, keys);
    settle(cx, p);
}

fn listed(cx: &mut TestAppContext, p: &Picker) -> Vec<String> {
    p.ws.read_with(cx, |ws, cx| {
        let state = &ws.active_pane().read(cx).state;
        (0..state.len()).map(|i| state.path_at(i)).collect()
    })
}

fn folder(cx: &mut TestAppContext, p: &Picker) -> String {
    p.ws.read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).state.path().to_string()
    })
}

fn texts_in(cx: &mut TestAppContext, p: &Picker, scope: &str) -> Vec<String> {
    let want = ElementId::from(gpui_kit::SharedString::from(scope.to_string()));
    cx.update_window(p.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .filter(|t| t.path().contains(&want))
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

fn entry(home: &Root, rel: &str) -> String {
    format!("entry-{}", home.path(rel))
}

fn ctrl_click(cx: &mut TestAppContext, p: &Picker, id: String) {
    cx.update_window(p.handle, |_, w, cx| {
        w.click_with_modifiers(id, gpui_kit::Modifiers::control(), cx)
    })
    .unwrap();
    settle(cx, p);
}

fn selected(cx: &mut TestAppContext, p: &Picker) -> Vec<String> {
    p.ws.read_with(cx, |ws, cx| {
        let state = &ws.active_pane().read(cx).state;
        state
            .selected_entries()
            .into_iter()
            .map(|(path, _)| path)
            .collect()
    })
}

fn name(cx: &mut TestAppContext, p: &Picker) -> Option<String> {
    p.ws.read_with(cx, |ws, cx| ws.picker_name(cx))
}

/// Quick Open's rows, as paths.
fn quick_open_rows(cx: &mut TestAppContext, p: &Picker) -> Vec<String> {
    p.ws.read_with(cx, |ws, cx| {
        let Some(quick_open) = ws.picker() else {
            return Vec::new();
        };
        quick_open
            .read(cx)
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Path(hit) => Some(hit.path.clone()),
                _ => None,
            })
            .collect()
    })
}

/// Types `query` into Quick Open and lets its search finish (the walk
/// runs on a real thread, slow under load).
fn quick_open_query(cx: &mut TestAppContext, p: &Picker, query: &str) {
    cx.update_window(p.handle, |_, w, cx| w.input(query, cx))
        .unwrap();
    for _ in 0..1000 {
        cx.executor()
            .advance_clock(explorer_gpui::domain::quick_open::SEARCH_DEBOUNCE);
        settle(cx, p);
        let searching = p.ws.read_with(cx, |ws, cx| {
            ws.picker().is_some_and(|q| q.read(cx).searching)
        });
        if !searching {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("Quick Open's search never finished");
}

fn shown(cx: &mut TestAppContext, p: &Picker, id: &str) -> bool {
    let id = id.to_string();
    cx.update_window(p.handle, |_, w, _| w.try_find(id).is_some())
        .unwrap()
}

/// `double-clicking a directory navigates; double-clicking a file
/// confirms`: the requester gets the file and the window closes.
#[gpui_kit::test]
fn double_clicking_a_folder_navigates_and_a_file_answers_with_it(cx: &mut TestAppContext) {
    let home = app(cx);
    let mut p = open(cx, request_in(&home.root));
    double_click(cx, &p, &home.path("Documents"));
    assert_eq!(folder(cx, &p), home.path("Documents"));
    assert_eq!(answered(&mut p), None, "navigating answers nothing");
    double_click(cx, &p, &home.path("Documents/inner.md"));
    assert_eq!(
        answered(&mut p),
        Some(Some(vec![home.path("Documents/inner.md")]))
    );
    assert!(!is_open(cx, &p), "the picker closes once it answers");
}

/// The default title and the list's starting view and the header's
/// panel switches (`renders Explorer sidebar …, no status bar`,
/// `defaults to List view`): the sidebar is the Explorer's, the Miller
/// column starts off, and nothing of the Explorer's chrome (tabs, status
/// bar) is drawn.
#[gpui_kit::test]
fn the_picker_shows_the_explorer_sidebar_and_list_view_without_tabs_or_status_bar(
    cx: &mut TestAppContext,
) {
    let home = app(cx);
    cx.update(|cx| {
        AppState::update_settings(cx, |s| {
            s.show_sidebar = false;
            s.show_status_bar = true;
            s.view_mode = "details".into();
        })
    });
    let p = open(cx, request_in(&home.root));
    assert_eq!(texts_in(cx, &p, "picker-title"), ["Select File"]);
    assert_eq!(
        gpui_kit::VisualTestContext::from_window(p.handle, cx).window_title(),
        Some("Select File".into()),
        "the window is titled for the request, not its folder"
    );
    assert!(
        cx.update(|cx| AppState::get(cx).store.session.is_empty()),
        "a picker is no part of the saved session"
    );
    assert!(
        shown(cx, &p, "sidebar"),
        "the picker's own sidebar switch, on by default"
    );
    assert!(!shown(cx, &p, "status-bar"));
    assert!(!shown(cx, &p, "tab-strip"));
    assert!(!shown(cx, &p, "miller-col-1-0"), "no Miller column");
    assert_eq!(
        p.ws.read_with(cx, |ws, cx| ws.active_pane().read(cx).state.view),
        ViewMode::List
    );
    assert_eq!(texts_in(cx, &p, "picker-hint"), ["No file selected"]);
}

/// `directory mode lists only folders and selects the current directory`.
#[gpui_kit::test]
fn directory_mode_lists_folders_and_answers_with_the_current_one(cx: &mut TestAppContext) {
    let home = app(cx);
    let mut p = open(
        cx,
        PickerRequest {
            directory: true,
            ..request_in(&home.root)
        },
    );
    assert_eq!(texts_in(cx, &p, "picker-title"), ["Select Folder"]);
    assert_eq!(
        listed(cx, &p),
        [home.path("Documents"), home.path("Downloads")]
    );
    double_click(cx, &p, &home.path("Documents"));
    assert_eq!(texts_in(cx, &p, "picker-hint"), [home.path("Documents")]);
    click(cx, &p, "picker-confirm");
    assert_eq!(answered(&mut p), Some(Some(vec![home.path("Documents")])));
}

/// Another program's file types (#2357): the footer names the chosen one,
/// and another choice changes which files are listed.
#[gpui_kit::test]
fn the_requesters_file_types_can_be_changed_between(cx: &mut TestAppContext) {
    let home = app(cx);
    let filter = |name: &str, extensions: &[&str]| Filter {
        name: name.into(),
        extensions: extensions.iter().map(|e| e.to_string()).collect(),
    };
    let mut p = open(
        cx,
        PickerRequest {
            filters: vec![filter("Notes", &["md"]), filter("All files", &[])],
            ..request_in(&home.root)
        }
        .with_filter(0),
    );
    assert_eq!(texts_in(cx, &p, "picker-filter"), ["Notes"]);
    assert!(!listed(cx, &p).contains(&home.path("readme.txt")));
    click(cx, &p, "picker-filter");
    keys(cx, &p, "down enter");
    assert_eq!(texts_in(cx, &p, "picker-filter"), ["All files"]);
    double_click(cx, &p, &home.path("readme.txt"));
    assert_eq!(answered(&mut p), Some(Some(vec![home.path("readme.txt")])));
}

/// `save mode joins the typed name with the current directory`, and a
/// file opened from the list gives the field its name instead of
/// answering (`handleFileActivate` in save mode).
#[gpui_kit::test]
fn save_mode_answers_with_the_typed_name_in_the_current_folder(cx: &mut TestAppContext) {
    let home = app(cx);
    let mut p = open(
        cx,
        PickerRequest {
            mode: PickerMode::Save,
            name: "download.bin".into(),
            ..request_in(&home.root)
        },
    );
    assert_eq!(texts_in(cx, &p, "picker-confirm"), ["Save"]);
    assert_eq!(
        p.ws.read_with(cx, |ws, cx| ws.picker_name(cx)),
        Some("download.bin".into())
    );
    double_click(cx, &p, &home.path("notes.md"));
    assert_eq!(
        answered(&mut p),
        None,
        "a file opened in save mode is not the answer"
    );
    assert_eq!(
        p.ws.read_with(cx, |ws, cx| ws.picker_name(cx)),
        Some("notes.md".into())
    );
    let field =
        p.ws.read_with(cx, |ws, _| ws.picker_name_field().unwrap().entity_id());
    click(cx, &p, ElementId::from(("input", field)));
    keys(cx, &p, &common::field_chord("ctrl-a"));
    cx.update_window(p.handle, |_, w, cx| w.input("renamed.bin", cx))
        .unwrap();
    settle(cx, &p);
    click(cx, &p, "picker-confirm");
    assert_eq!(answered(&mut p), Some(Some(vec![home.path("renamed.bin")])));
}

/// A blank name cannot be saved: Save does nothing.
#[gpui_kit::test]
fn save_mode_without_a_name_cannot_confirm(cx: &mut TestAppContext) {
    let home = app(cx);
    let mut p = open(
        cx,
        PickerRequest {
            mode: PickerMode::Save,
            ..request_in(&home.root)
        },
    );
    click(cx, &p, "picker-confirm");
    assert_eq!(answered(&mut p), None);
    assert!(is_open(cx, &p));
}

/// `Escape cancels the request`; so do Cancel and closing the window.
#[gpui_kit::test]
fn escape_cancel_and_closing_the_window_each_answer_cancelled(cx: &mut TestAppContext) {
    let home = app(cx);
    let mut p = open(cx, request_in(&home.root));
    keys(cx, &p, "escape");
    assert_eq!(answered(&mut p), Some(None));
    assert!(!is_open(cx, &p));

    let mut p = open(cx, request_in(&home.root));
    click(cx, &p, "picker-cancel");
    assert_eq!(answered(&mut p), Some(None));

    let mut p = open(cx, request_in(&home.root));
    // The test keeps a strong handle to the view, as a task could.
    let _held = p.ws.clone();
    cx.update_window(p.handle, |_, w, _| w.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(answered(&mut p), Some(None), "closing the window cancels");
}

/// `Ctrl+F filters the current folder and Escape clears it without
/// cancelling`; Enter in the filter then Enter on the match answers.
#[gpui_kit::test]
fn escape_closes_the_filter_before_it_cancels(cx: &mut TestAppContext) {
    let home = app(cx);
    let mut p = open(cx, request_in(&home.root));
    keys(cx, &p, "ctrl-f");
    cx.update_window(p.handle, |_, w, cx| w.input("NOTES", cx))
        .unwrap();
    settle(cx, &p);
    assert_eq!(listed(cx, &p), [home.path("notes.md")]);
    keys(cx, &p, "escape");
    assert_eq!(answered(&mut p), None, "Escape closed the filter only");
    assert!(listed(cx, &p).contains(&home.path("Documents")));
    keys(cx, &p, "ctrl-f");
    cx.update_window(p.handle, |_, w, cx| w.input("notes", cx))
        .unwrap();
    settle(cx, &p);
    keys(cx, &p, "enter");
    keys(cx, &p, "enter");
    assert_eq!(answered(&mut p), Some(Some(vec![home.path("notes.md")])));
}

/// `typing selects a folder and Enter navigates before picking a file`.
#[gpui_kit::test]
fn type_ahead_and_enter_navigate_then_answer(cx: &mut TestAppContext) {
    let home = app(cx);
    let mut p = open(cx, request_in(&home.root));
    keys(cx, &p, "d o c");
    keys(cx, &p, "enter");
    assert_eq!(folder(cx, &p), home.path("Documents"));
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    keys(cx, &p, "i");
    keys(cx, &p, "enter");
    assert_eq!(
        answered(&mut p),
        Some(Some(vec![home.path("Documents/inner.md")]))
    );
}

/// `extension filter hides unrelated files while folders remain
/// navigable`.
#[gpui_kit::test]
fn an_extension_filter_lists_matching_files_and_every_folder(cx: &mut TestAppContext) {
    let home = app(cx);
    let p = open(
        cx,
        PickerRequest {
            extensions: vec!["MD".into()],
            ..request_in(&home.root)
        },
    );
    assert_eq!(
        listed(cx, &p),
        [
            home.path("Documents"),
            home.path("Downloads"),
            home.path("notes.md")
        ]
    );
}

/// Several files are answered together in a multiple-choice picker; a
/// single-choice one answers with the first.
#[gpui_kit::test]
fn a_multiple_picker_answers_with_every_selected_file(cx: &mut TestAppContext) {
    let home = app(cx);
    let mut p = open(
        cx,
        PickerRequest {
            multiple: true,
            ..request_in(&home.root)
        },
    );
    click(cx, &p, entry(&home, "demo.teplugin"));
    for name in ["notes.md", "readme.txt"] {
        ctrl_click(cx, &p, entry(&home, name));
    }
    assert_eq!(
        texts_in(cx, &p, "picker-hint"),
        ["demo.teplugin, notes.md, readme.txt"]
    );
    click(cx, &p, "picker-confirm");
    assert_eq!(
        answered(&mut p),
        Some(Some(vec![
            home.path("demo.teplugin"),
            home.path("notes.md"),
            home.path("readme.txt")
        ]))
    );
}

/// `a history file deleted after Quick Open appears is not confirmed`:
/// an open request's choice must still exist when it is answered.
#[gpui_kit::test]
fn a_file_deleted_before_it_is_confirmed_is_not_answered(cx: &mut TestAppContext) {
    let home = app(cx);
    let mut p = open(cx, request_in(&home.root));
    keys(cx, &p, "n");
    std::fs::remove_file(home.root.join("notes.md")).unwrap();
    click(cx, &p, "picker-confirm");
    assert_eq!(answered(&mut p), None);
    assert!(is_open(cx, &p));
    let toasts = p.ws.read_with(cx, |ws, _| ws.toasts());
    assert!(
        toasts.iter().any(|(_, m)| m.contains("no longer exists")),
        "{toasts:?}"
    );
}

/// `remembers sidebar and Miller column expand/collapse state across
/// picker openings (#2103)`, and the picker's switches never change the
/// Explorer's settings (`Picker toggles must not mutate persisted
/// Explorer settings`).
#[gpui_kit::test]
fn panel_switches_are_remembered_apart_from_the_explorer_settings(cx: &mut TestAppContext) {
    let home = app(cx);
    let p = open(cx, request_in(&home.root.join("Documents")));
    let before = cx.update(|cx| AppState::get(cx).settings.clone());
    click(cx, &p, "picker-toggle-sidebar");
    click(cx, &p, "picker-toggle-miller");
    assert!(!shown(cx, &p, "sidebar"));
    assert!(shown(cx, &p, "miller-col-1-0"), "one Miller column");
    assert!(!shown(cx, &p, "miller-col-1-1"));
    click(cx, &p, "picker-view-tiles");
    assert_eq!(
        p.ws.read_with(cx, |ws, cx| ws.active_pane().read(cx).state.view),
        ViewMode::Tiles
    );
    assert_eq!(cx.update(|cx| AppState::get(cx).settings.clone()), before);
    click(cx, &p, "picker-cancel");

    let p = open(cx, request_in(&home.root.join("Documents")));
    assert_eq!(
        p.ws.read_with(cx, |ws, _| ws.picker_prefs()),
        Some(PickerPrefs {
            show_sidebar: false,
            show_miller: true
        })
    );
    assert!(!shown(cx, &p, "sidebar"));
    assert!(shown(cx, &p, "miller-col-1-0"));
    assert_eq!(
        p.ws.read_with(cx, |ws, cx| ws.active_pane().read(cx).state.view),
        ViewMode::List,
        "the view starts in List each time"
    );
}

/// The picker runs no command that changes files, tabs or windows (it
/// mounts no command registry in the WebView): Delete leaves the file and
/// Ctrl+N and Ctrl+T open nothing.
#[gpui_kit::test]
fn file_and_window_commands_do_not_run_in_a_picker(cx: &mut TestAppContext) {
    let home = app(cx);
    cx.update(|cx| AppState::update_settings(cx, |s| s.confirm_delete = false));
    let mut p = open(cx, request_in(&home.root));
    keys(cx, &p, "n");
    let windows = cx.windows().len();
    keys(cx, &p, "f2");
    keys(cx, &p, "ctrl-n");
    keys(cx, &p, "ctrl-t");
    keys(cx, &p, "delete");
    // Nor does the list open its file menu (`disableContextMenu`).
    let row = format!("entry-{}", home.path("notes.md"));
    cx.update_window(p.handle, |_, w, cx| w.right_click(row, cx))
        .unwrap();
    settle(cx, &p);
    assert!(!shown(cx, &p, "popup-menu"), "no file menu");
    assert!(home.root.join("notes.md").exists());
    assert_eq!(cx.windows().len(), windows);
    assert_eq!(p.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()), 1);
    assert!(p
        .ws
        .read_with(cx, |ws, cx| ws.active_pane().read(cx).state.edit.is_none()));
    assert_eq!(answered(&mut p), None);
}

/// A launch handed over while only a picker is open opens its own window;
/// the picker takes no launches.
#[gpui_kit::test]
fn a_handed_over_launch_never_opens_in_the_picker(cx: &mut TestAppContext) {
    let home = app(cx);
    let p = open(cx, request_in(&home.root));
    let client = p.handle.window_id().as_u64();
    cx.update(|cx| AppState::window_focused(client, cx));
    let windows = cx.windows().len();
    cx.update(|cx| {
        explorer_gpui::ui::route_launch(
            explorer_gpui::domain::launch_routing::LaunchRequest {
                path: home.path("Downloads"),
                new_tab: true,
            },
            cx,
        )
    });
    settle(cx, &p);
    assert_eq!(cx.windows().len(), windows + 1, "a new window took it");
    assert_eq!(p.ws.read_with(cx, |ws, _| ws.workspace().tabs().len()), 1);
    assert_eq!(
        folder(cx, &p),
        wire::to_wire(&home.root),
        "the picker stays where it was"
    );
}

/// The header and footer keep their controls inside the window and apart
/// at the picker's size and narrower (#2102's viewport fit).
#[gpui_kit::test]
fn header_and_footer_controls_stay_inside_and_apart(cx: &mut TestAppContext) {
    let home = app(cx);
    for mode in [PickerMode::Open, PickerMode::Save] {
        let p = open(
            cx,
            PickerRequest {
                mode,
                title: "A long requester title that must give way to the controls".into(),
                ..request_in(&home.root)
            },
        );
        for width in [900., 640., 480.] {
            gpui_kit::VisualTestContext::from_window(p.handle, cx)
                .simulate_resize(gpui_kit::size(gpui_kit::px(width), gpui_kit::px(560.)));
            settle(cx, &p);
            let surface = cx
                .update_window(p.handle, |_, w, _| {
                    let size = w.viewport_size();
                    let window = Rect::new(0., 0., f32::from(size.width), f32::from(size.height));
                    layout::collect(
                        w,
                        "picker chrome",
                        &["picker-header", "picker-actions"],
                        window,
                        Axis::Y,
                        |id| match id {
                            "picker-header" | "picker-actions" => Some(Role::Container),
                            "picker-toggle-sidebar"
                            | "picker-toggle-miller"
                            | "picker-view-list"
                            | "picker-view-details"
                            | "picker-view-tiles"
                            | "picker-quick-open"
                            | "picker-close"
                            | "picker-title"
                            | "picker-name"
                            | "picker-hint"
                            | "picker-cancel"
                            | "picker-confirm" => Some(Role::Item),
                            _ => None,
                        },
                    )
                })
                .unwrap();
            assert!(surface.nodes.len() >= 10, "{}", surface.nodes.len());
            layout::assert_clean(&surface, &format!("picker {mode:?} at {width}px"));
        }
        click(cx, &p, "picker-cancel");
    }
}

/// `Ctrl+P fuzzy-finds a file and picking it responds immediately`:
/// a file Quick Open picks is the answer.
#[gpui_kit::test]
fn a_file_quick_open_picks_is_the_answer(cx: &mut TestAppContext) {
    let home = app(cx);
    let mut p = open(cx, request_in(&home.root));
    keys(cx, &p, "ctrl-p");
    cx.update_window(p.handle, |_, w, cx| {
        w.input(&home.path("Documents/inner.md"), cx)
    })
    .unwrap();
    settle(cx, &p);
    keys(cx, &p, "enter");
    assert_eq!(
        answered(&mut p),
        Some(Some(vec![home.path("Documents/inner.md")]))
    );
}

/// `quick open in save mode prefills the name instead of responding`,
/// from the picked file's folder.
#[gpui_kit::test]
fn a_file_quick_open_picks_in_save_mode_names_the_file_there(cx: &mut TestAppContext) {
    let home = app(cx);
    let mut p = open(
        cx,
        PickerRequest {
            mode: PickerMode::Save,
            ..request_in(&home.root)
        },
    );
    keys(cx, &p, "ctrl-p");
    cx.update_window(p.handle, |_, w, cx| {
        w.input(&home.path("Documents/inner.md"), cx)
    })
    .unwrap();
    settle(cx, &p);
    keys(cx, &p, "enter");
    assert_eq!(answered(&mut p), None);
    assert_eq!(folder(cx, &p), home.path("Documents"));
    assert_eq!(
        p.ws.read_with(cx, |ws, cx| ws.picker_name(cx)),
        Some("inner.md".into())
    );
}

/// Escape in the name field cancels too (`handleKeydown` checks Escape
/// before it lets a field keep a key).
#[gpui_kit::test]
fn escape_in_the_name_field_cancels(cx: &mut TestAppContext) {
    let home = app(cx);
    let mut p = open(
        cx,
        PickerRequest {
            mode: PickerMode::Save,
            name: "a.txt".into(),
            ..request_in(&home.root)
        },
    );
    let field =
        p.ws.read_with(cx, |ws, _| ws.picker_name_field().unwrap().entity_id());
    click(cx, &p, ElementId::from(("input", field)));
    keys(cx, &p, "escape");
    assert_eq!(answered(&mut p), Some(None));
}

/// Enter on a file of a multiple selection answers with all its files.
#[gpui_kit::test]
fn enter_in_a_multiple_selection_answers_with_every_selected_file(cx: &mut TestAppContext) {
    let home = app(cx);
    let mut p = open(
        cx,
        PickerRequest {
            multiple: true,
            ..request_in(&home.root)
        },
    );
    click(cx, &p, format!("entry-{}", home.path("notes.md")));
    let other = format!("entry-{}", home.path("readme.txt"));
    cx.update_window(p.handle, |_, w, cx| {
        w.click_with_modifiers(other, gpui_kit::Modifiers::control(), cx)
    })
    .unwrap();
    settle(cx, &p);
    keys(cx, &p, "enter");
    assert_eq!(
        answered(&mut p),
        Some(Some(vec![home.path("notes.md"), home.path("readme.txt")]))
    );
}

/// `PickerPane.svelte`'s Enter goes by the cursor row: on a file it
/// confirms the selected files, though a folder is selected too.
#[gpui_kit::test]
fn enter_on_a_file_confirms_though_a_folder_is_selected(cx: &mut TestAppContext) {
    let home = app(cx);
    let mut p = open(
        cx,
        PickerRequest {
            multiple: true,
            ..request_in(&home.root)
        },
    );
    click(cx, &p, entry(&home, "Documents"));
    ctrl_click(cx, &p, entry(&home, "notes.md"));
    keys(cx, &p, "enter");
    assert_eq!(answered(&mut p), Some(Some(vec![home.path("notes.md")])));
}

/// `a delayed history folder pick cannot undo newer navigation` (#1003):
/// a choice still being checked yields to a navigation made meanwhile.
#[gpui_kit::test]
fn a_choice_still_being_checked_yields_to_a_newer_navigation(cx: &mut TestAppContext) {
    let home = app(cx);
    let mut p = open(cx, request_in(&home.root));
    keys(cx, &p, "n");
    let documents = home.path("Documents");
    let ws = p.ws.clone();
    // The confirm and the navigation in one update: the check has not run.
    cx.update_window(p.handle, |_, w, cx| {
        w.click("picker-confirm", cx);
        ws.update(cx, |ws, cx| ws.navigate_active(&documents, cx));
    })
    .unwrap();
    settle(cx, &p);
    assert_eq!(answered(&mut p), None, "the older choice was dropped");
    assert_eq!(folder(cx, &p), home.path("Documents"));
}

/// `intentRevision`: navigating away and back while the choice is checked
/// still drops it, though the pane shows what it showed.
#[gpui_kit::test]
fn a_choice_still_being_checked_yields_to_a_navigation_away_and_back(cx: &mut TestAppContext) {
    let home = app(cx);
    let mut p = open(cx, request_in(&home.root));
    keys(cx, &p, "n");
    let (documents, here) = (home.path("Documents"), home.path(""));
    let here = here.trim_end_matches('/').to_string();
    let ws = p.ws.clone();
    cx.update_window(p.handle, |_, w, cx| {
        w.click("picker-confirm", cx);
        ws.update(cx, |ws, cx| {
            ws.navigate_active(&documents, cx);
            ws.navigate_active(&here, cx);
        });
    })
    .unwrap();
    settle(cx, &p);
    assert_eq!(folder(cx, &p), here);
    assert_eq!(answered(&mut p), None, "the older choice was dropped");
}

/// Review finding: a picker shows no preview (`FilePicker.svelte` mounts
/// none), so selecting a file there loads none, even while the Explorer's
/// preview pane is on.
#[gpui_kit::test]
fn a_picker_loads_no_preview_while_the_explorer_shows_one(cx: &mut TestAppContext) {
    let home = app(cx);
    cx.update(|cx| AppState::update_settings(cx, |s| s.show_preview_pane = true));
    let p = open(cx, request_in(&home.root));
    click(cx, &p, entry(&home, "notes.md"));
    assert_eq!(selected(cx, &p), [home.path("notes.md")]);
    assert!(
        p.ws.read_with(cx, |ws, cx| ws.preview().read(cx).subject().is_none()),
        "nothing loads behind the picker"
    );
}

/// Review finding: an answer nobody waits for any more (the requester
/// went away) is no use of the file, so it records no history.
#[gpui_kit::test]
fn an_answer_nobody_waits_for_records_no_history(cx: &mut TestAppContext) {
    let home = app(cx);
    let mut p = open(cx, request_in(&home.root));
    p.answer = oneshot::channel().1;
    double_click(cx, &p, &home.path("notes.md"));
    assert!(!is_open(cx, &p), "the picker still closes");
    let recent = cx.update(|cx| AppState::get(cx).store.recent.clone());
    assert!(
        recent.iter().all(|e| e.path != home.path("notes.md")),
        "{recent:?}"
    );
}

/// `PickerQuickOpen.svelte` (`rankPickerResults`, `fuzzySearch(…,
/// { extensions })`): Quick Open offers only files the request accepts,
/// from the history as from the search.
#[gpui_kit::test]
fn quick_open_offers_only_files_the_request_accepts(cx: &mut TestAppContext) {
    let home = app(cx);
    cx.update(|cx| {
        AppState::update_history(
            cx,
            [Op::Visit {
                path: home.path("notes.md"),
                is_dir: false,
            }],
        )
    });
    let p = open(
        cx,
        PickerRequest {
            extensions: vec!["teplugin".into()],
            ..request_in(&home.root)
        },
    );
    keys(cx, &p, "ctrl-p");
    let recent = quick_open_rows(cx, &p);
    assert!(!recent.contains(&home.path("notes.md")), "{recent:?}");
    quick_open_query(cx, &p, "e");
    let rows = quick_open_rows(cx, &p);
    assert!(rows.contains(&home.path("demo.teplugin")), "{rows:?}");
    assert!(
        !rows
            .iter()
            .any(|r| r.ends_with(".md") || r.ends_with(".txt")),
        "{rows:?}"
    );
}

/// `directoriesOnly` and `root={searchRoot}`: a folder picker's Quick
/// Open offers folders only, searched from where the picker started.
#[gpui_kit::test]
fn quick_open_in_a_folder_picker_offers_folders_from_where_it_started(cx: &mut TestAppContext) {
    let home = app(cx);
    let p = open(
        cx,
        PickerRequest {
            directory: true,
            ..request_in(&home.root)
        },
    );
    double_click(cx, &p, &home.path("Documents"));
    keys(cx, &p, "ctrl-p");
    quick_open_query(cx, &p, "o");
    let rows = quick_open_rows(cx, &p);
    assert!(rows.contains(&home.path("Downloads")), "{rows:?}");
    assert!(
        rows.iter().all(|r| Path::new(r).is_dir()),
        "folders only: {rows:?}"
    );
}

/// `handleUserSelect`: in save mode, selecting a file (click, arrows,
/// type-ahead) takes its name; a folder leaves the name.
#[gpui_kit::test]
fn selecting_a_file_in_save_mode_takes_its_name(cx: &mut TestAppContext) {
    let home = app(cx);
    let p = open(
        cx,
        PickerRequest {
            mode: PickerMode::Save,
            name: "new.txt".into(),
            ..request_in(&home.root)
        },
    );
    click(cx, &p, entry(&home, "Documents"));
    assert_eq!(name(cx, &p).as_deref(), Some("new.txt"));
    click(cx, &p, entry(&home, "notes.md"));
    assert_eq!(name(cx, &p).as_deref(), Some("notes.md"));
    keys(cx, &p, "down");
    assert_eq!(name(cx, &p).as_deref(), Some("readme.txt"));
    keys(cx, &p, "d e");
    assert_eq!(name(cx, &p).as_deref(), Some("demo.teplugin"));
    assert_eq!(folder(cx, &p), home.path("").trim_end_matches('/'));
}

/// `singleSelect`: a one-file picker never selects more than one row:
/// Ctrl and Shift clicks and Shift+arrows select the row alone.
#[gpui_kit::test]
fn a_one_file_picker_selects_one_row_at_a_time(cx: &mut TestAppContext) {
    let home = app(cx);
    let p = open(cx, request_in(&home.root));
    click(cx, &p, entry(&home, "notes.md"));
    ctrl_click(cx, &p, entry(&home, "readme.txt"));
    assert_eq!(selected(cx, &p), [home.path("readme.txt")]);
    keys(cx, &p, "shift-up");
    assert_eq!(selected(cx, &p), [home.path("notes.md")]);
    cx.update_window(p.handle, |_, w, cx| {
        w.click_with_modifiers(
            entry(&home, "demo.teplugin"),
            gpui_kit::Modifiers::shift(),
            cx,
        )
    })
    .unwrap();
    settle(cx, &p);
    assert_eq!(selected(cx, &p), [home.path("demo.teplugin")]);
}

/// `singleSelect` (`FileList.svelte`'s marquee returns early): a one-file
/// picker draws no selection band over its rows.
#[gpui_kit::test]
fn a_one_file_picker_draws_no_selection_band(cx: &mut TestAppContext) {
    use gpui_kit::{
        point, px, InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
        MouseUpEvent, PlatformInput,
    };
    let home = app(cx);
    let p = open(cx, request_in(&home.root));
    let (first, last) = cx
        .update_window(p.handle, |_, w, _| {
            (
                w.find(entry(&home, "demo.teplugin")).bounds(),
                w.find(entry(&home, "readme.txt")).bounds(),
            )
        })
        .unwrap();
    let from = point(last.right() - px(20.), last.bottom() + px(40.));
    let to = point(first.left() + px(20.), first.top() + px(2.));
    let send = |cx: &mut TestAppContext, event: PlatformInput| {
        cx.update_window(p.handle, |_, w, cx| {
            w.dispatch_event(event, cx);
        })
        .unwrap();
        settle(cx, &p);
    };
    let moved = |at, button| {
        MouseMoveEvent {
            position: at,
            pressed_button: button,
            modifiers: Modifiers::default(),
        }
        .to_platform_input()
    };
    send(cx, moved(from, None));
    send(
        cx,
        MouseDownEvent {
            button: MouseButton::Left,
            position: from,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
    );
    for step in 1..=4 {
        let f = step as f32 / 4.0;
        let at = point(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f);
        send(cx, moved(at, Some(MouseButton::Left)));
    }
    send(
        cx,
        MouseUpEvent {
            button: MouseButton::Left,
            position: to,
            modifiers: Modifiers::default(),
            click_count: 1,
        }
        .to_platform_input(),
    );
    assert!(selected(cx, &p).len() <= 1, "{:?}", selected(cx, &p));
}

/// The picker binds no Select All (`PickerPane.svelte` has none and the
/// command registry is not mounted), even when it takes several files.
#[gpui_kit::test]
fn select_all_selects_nothing_in_a_picker(cx: &mut TestAppContext) {
    let home = app(cx);
    let p = open(
        cx,
        PickerRequest {
            multiple: true,
            ..request_in(&home.root)
        },
    );
    let before = selected(cx, &p);
    keys(cx, &p, "ctrl-a");
    assert_eq!(selected(cx, &p), before);
    assert_eq!(texts_in(cx, &p, "picker-hint"), ["No file selected"]);
}

/// The picker window takes no drop from other apps (its session mounts no
/// native drop handler).
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn a_drop_from_another_app_changes_nothing_in_a_picker(cx: &mut TestAppContext) {
    use gpui_kit::{ExternalPaths, FileDropEvent};
    let home = app(cx);
    let outside = tempfile::tempdir().unwrap();
    let file = explorer_gpui::domain::wire::canonicalize(outside.path())
        .unwrap()
        .join("ext.txt");
    std::fs::write(&file, "x").unwrap();
    let p = open(cx, request_in(&home.root));
    for target in [entry(&home, "Documents"), entry(&home, "notes.md")] {
        let at = cx
            .update_window(p.handle, |_, w, _| w.find(target).bounds().center())
            .unwrap();
        let mut vcx = gpui_kit::VisualTestContext::from_window(p.handle, cx);
        vcx.simulate_event(FileDropEvent::Entered {
            position: at,
            paths: ExternalPaths([file.clone()].into_iter().collect()),
        });
        vcx.simulate_event(FileDropEvent::Submit { position: at });
        settle(cx, &p);
    }
    assert!(!home.root.join("Documents/ext.txt").exists());
    assert!(!home.root.join("ext.txt").exists());
}

/// `pick_file` refuses a ninth picker ("Too many file pickers are open");
/// one closing frees its place.
#[gpui_kit::test]
fn at_most_eight_pickers_are_open_at_once(cx: &mut TestAppContext) {
    let home = app(cx);
    let pickers: Vec<Picker> = (0..8).map(|_| open(cx, request_in(&home.root))).collect();
    let refused =
        cx.update(|cx| explorer_gpui::ui::open_file_picker(request_in(&home.root), None, cx).err());
    assert_eq!(refused.as_deref(), Some("Too many file pickers are open"));
    click(cx, &pickers[0], "picker-cancel");
    let again =
        cx.update(|cx| explorer_gpui::ui::open_file_picker(request_in(&home.root), None, cx));
    assert!(again.is_ok());
}

/// `FilePicker.svelte` mounts no command registry: a user binding for a
/// view, sort or Go Home, and F5, do nothing in a picker, while its own
/// keys (`handleKeydown`, `PickerPane.svelte`) navigate: Alt+Up and
/// Backspace go up, Alt+Left and Alt+Right go back and forward.
#[gpui_kit::test]
fn the_picker_takes_only_the_keys_its_webview_window_binds(cx: &mut TestAppContext) {
    let home = app(cx);
    let overrides = [
        ("view.tiles", "Ctrl+3"),
        ("view.sortBySize", "Ctrl+4"),
        ("navigation.goHome", "Alt+Home"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), Some(v.to_string())))
    .collect();
    cx.update(|cx| AppState::set_keybindings(cx, overrides));
    let documents = home.root.join("Documents");
    let p = open(cx, request_in(&documents));
    let sort =
        p.ws.read_with(cx, |ws, cx| ws.active_pane().read(cx).state.sort());
    keys(cx, &p, "ctrl-3");
    keys(cx, &p, "ctrl-4");
    keys(cx, &p, "alt-home");
    keys(cx, &p, "f5");
    p.ws.read_with(cx, |ws, cx| {
        let state = &ws.active_pane().read(cx).state;
        assert_eq!(state.view, ViewMode::List, "no view shortcut");
        assert_eq!(state.sort(), sort, "no sort shortcut");
    });
    assert_eq!(folder(cx, &p), home.path("Documents"), "no Go Home");

    keys(cx, &p, "alt-up");
    assert_eq!(folder(cx, &p), wire::to_wire(&home.root), "Alt+Up goes up");
    keys(cx, &p, "alt-left");
    assert_eq!(folder(cx, &p), home.path("Documents"), "Alt+Left goes back");
    keys(cx, &p, "alt-right");
    assert_eq!(
        folder(cx, &p),
        wire::to_wire(&home.root),
        "Alt+Right goes forward"
    );
    keys(cx, &p, "d o c");
    keys(cx, &p, "enter");
    assert_eq!(folder(cx, &p), home.path("Documents"));
    keys(cx, &p, "backspace");
    assert_eq!(
        folder(cx, &p),
        wire::to_wire(&home.root),
        "Backspace goes up"
    );
    click(cx, &p, "picker-cancel");

    // In a text field Backspace edits (`handleWindowKeydown` skips inputs).
    let p = open(
        cx,
        PickerRequest {
            mode: PickerMode::Save,
            name: "x.txt".into(),
            ..request_in(&documents)
        },
    );
    click(cx, &p, "picker-name");
    keys(cx, &p, "end backspace");
    assert_eq!(name(cx, &p).as_deref(), Some("x.tx"));
    assert_eq!(folder(cx, &p), home.path("Documents"));
}

/// The header's Quick Open button (`.quick-open-trigger`) opens the
/// picker's Quick Open, prompting for what the request takes
/// (`PickerQuickOpen.svelte`'s placeholder).
#[gpui_kit::test]
fn the_header_quick_open_button_prompts_for_what_the_picker_takes(cx: &mut TestAppContext) {
    let home = app(cx);
    for (directory, prompt) in [
        (false, "Find recent files and folders\u{2026}"),
        (true, "Find recent folders\u{2026}"),
    ] {
        let p = open(
            cx,
            PickerRequest {
                directory,
                ..request_in(&home.root)
            },
        );
        assert_eq!(texts_in(cx, &p, "picker-quick-open"), ["Quick Open"]);
        click(cx, &p, "picker-quick-open");
        let input = p.ws.read_with(cx, |ws, cx| {
            ws.picker()
                .expect("Quick Open is open")
                .read(cx)
                .prompt_input()
                .clone()
        });
        let text = input.read_with(cx, |s, _| s.presentation().placeholder().to_string());
        assert_eq!(text, prompt, "directory {directory}");
        keys(cx, &p, "escape");
        keys(cx, &p, "escape");
    }
}

/// #2102 (`stays within the viewport ... under root CSS zoom`): at 125%
/// zoom the picker's 900x560 window keeps its footer, and so Cancel and
/// Select, inside it.
#[gpui_kit::test]
fn at_125_percent_zoom_the_footer_stays_in_the_window(cx: &mut TestAppContext) {
    let home = app(cx);
    cx.update(|cx| AppState::update_settings(cx, |s| s.zoom_level = 125.));
    let p = open(cx, request_in(&home.root));
    let (window, actions, confirm) = cx
        .update_window(p.handle, |_, w, _| {
            (
                w.viewport_size(),
                w.find("picker-actions").bounds(),
                w.find("picker-confirm").bounds(),
            )
        })
        .unwrap();
    assert_eq!(
        (f32::from(window.width), f32::from(window.height)),
        (900., 560.)
    );
    for (what, b) in [("footer", actions), ("Select", confirm)] {
        assert!(
            f32::from(b.bottom()) <= 560.5 && f32::from(b.right()) <= 900.5,
            "the {what} ends inside the window: {b:?}"
        );
    }
}

fn type_text(cx: &mut TestAppContext, p: &Picker, text: &str) {
    cx.update_window(p.handle, |_, w, cx| w.input(text, cx))
        .unwrap();
    settle(cx, p);
}

fn suggestions(cx: &mut TestAppContext, p: &Picker) -> Vec<String> {
    p.ws.read_with(cx, |ws, _| ws.address_suggestions().to_vec())
}

fn address(cx: &mut TestAppContext, p: &Picker) -> Option<String> {
    p.ws.read_with(cx, |ws, cx| ws.address_field(cx).map(|(v, _)| v))
}

/// Opens the address field, types `text` and lets the suggestions land.
fn type_address(cx: &mut TestAppContext, p: &Picker, text: &str) {
    keys(cx, p, "ctrl-l");
    type_text(cx, p, text);
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, p);
}

/// `address bar supports BreadcrumbAutocomplete when typing`: the picker's
/// address bar suggests folders as a partial path is typed, Tab completes
/// the suggestion and Enter opens it.
#[gpui_kit::test]
fn the_pickers_address_bar_suggests_folders_and_tab_completes(cx: &mut TestAppContext) {
    let home = app(cx);
    let p = open(cx, request_in(&home.root));
    let root = wire::to_wire(&home.root);
    type_address(cx, &p, &paths::join(&root, "Doc"));
    assert_eq!(suggestions(cx, &p), [home.path("Documents")]);
    keys(cx, &p, "tab");
    assert_eq!(
        address(cx, &p),
        Some(paths::join(&home.path("Documents"), ""))
    );
    keys(cx, &p, "enter");
    assert_eq!(folder(cx, &p), home.path("Documents"));
    assert!(listed(cx, &p).contains(&home.path("Documents/inner.md")));
    assert!(address(cx, &p).is_none(), "the field closed");
}

/// `Escape in address bar closes autocomplete before cancelling the
/// picker`: the first Escape closes the suggestions, the second leaves the
/// field, and the picker stays open and unanswered throughout.
#[gpui_kit::test]
fn escape_in_the_pickers_address_bar_closes_suggestions_first(cx: &mut TestAppContext) {
    let home = app(cx);
    let mut p = open(cx, request_in(&home.root));
    let root = wire::to_wire(&home.root);
    type_address(cx, &p, &paths::join(&root, "Doc"));
    assert!(!suggestions(cx, &p).is_empty(), "suggestions are showing");
    keys(cx, &p, "escape");
    assert!(
        suggestions(cx, &p).is_empty(),
        "the first Escape closes them"
    );
    assert!(address(cx, &p).is_some(), "the field is still open");
    keys(cx, &p, "escape");
    assert!(
        address(cx, &p).is_none(),
        "the second Escape leaves the field"
    );
    assert!(is_open(cx, &p), "the picker is still open");
    assert_eq!(answered(&mut p), None, "and nothing was answered");
}

/// `package matches survive more unrelated hits than the search limit`:
/// with a `.teplugin` filter, 150 unrelated `plugin-N.txt` files do not
/// crowd the package out of Quick Open, and the package is the answer.
#[gpui_kit::test]
fn a_package_survives_more_unrelated_hits_than_the_search_limit(cx: &mut TestAppContext) {
    let home = app(cx);
    for i in 0..150 {
        std::fs::write(home.root.join(format!("plugin-{i}.txt")), "x").unwrap();
    }
    std::fs::remove_file(home.root.join("demo.teplugin")).unwrap();
    std::fs::write(
        home.root.join("Documents/TraceExplorer.TEPLUGIN"),
        "package",
    )
    .unwrap();
    let mut p = open(
        cx,
        PickerRequest {
            extensions: vec!["teplugin".into()],
            ..request_in(&home.root)
        },
    );
    keys(cx, &p, "ctrl-p");
    quick_open_query(cx, &p, "plugin");
    let rows = quick_open_rows(cx, &p);
    assert!(
        rows.contains(&home.path("Documents/TraceExplorer.TEPLUGIN")),
        "{} rows, the package missing",
        rows.len()
    );
    assert!(
        !rows.iter().any(|r| r.ends_with(".txt")),
        "unrelated files are filtered out first"
    );
    keys(cx, &p, "enter");
    assert_eq!(
        answered(&mut p),
        Some(Some(vec![home.path("Documents/TraceExplorer.TEPLUGIN")]))
    );
}

/// `Ctrl+P refreshes history written by another window and preserves it on
/// pick`: a file another picker window answered with is offered in this
/// one's Quick Open, and answering here keeps both in the history.
#[gpui_kit::test]
fn quick_open_offers_a_pick_another_window_recorded_and_keeps_it(cx: &mut TestAppContext) {
    let home = app(cx);
    let mut reader = open(cx, request_in(&home.root));
    let mut writer = open(cx, request_in(&home.root));
    double_click(cx, &writer, &home.path("notes.md"));
    assert_eq!(
        answered(&mut writer),
        Some(Some(vec![home.path("notes.md")]))
    );
    keys(cx, &reader, "ctrl-p");
    assert!(
        quick_open_rows(cx, &reader).contains(&home.path("notes.md")),
        "the other window's pick is offered: {:?}",
        quick_open_rows(cx, &reader)
    );
    keys(cx, &reader, "escape");
    assert!(is_open(cx, &reader), "Escape closes Quick Open only");
    double_click(cx, &reader, &home.path("readme.txt"));
    assert_eq!(
        answered(&mut reader),
        Some(Some(vec![home.path("readme.txt")]))
    );
    let recent = cx.update(|cx| AppState::get(cx).store.recent.clone());
    for kept in ["notes.md", "readme.txt"] {
        assert!(
            recent.iter().any(|e| e.path == home.path(kept)),
            "{kept} stays in the history: {recent:?}"
        );
    }
}
