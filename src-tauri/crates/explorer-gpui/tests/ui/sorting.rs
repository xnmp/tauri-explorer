//! Headless UI tests for sorting (`e2e/sorting.spec.ts`,
//! `e2e/details-sort-by-length.spec.ts`'s persistence, RM-21): real temp
//! folders, the real persisted store. Each test asserts the order the user
//! sees.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::model::store::Store;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::{AppState, BlockingPool};
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, SharedString,
    TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    docs: PathBuf,
    store: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

/// The key the preference file stores `folder` under (`directoryKey`).
fn pref_key(folder: &Path) -> String {
    explorer_gpui::domain::paths::directory_key(&s(folder))
}

fn s(p: &Path) -> String {
    common::wire(p)
}

/// A minimal MP4 lasting `ms` (see `ui_details_metadata`).
fn mp4(ms: u32) -> Vec<u8> {
    let mut mvhd = Vec::new();
    mvhd.extend(28u32.to_be_bytes());
    mvhd.extend(b"mvhd");
    mvhd.extend([0u8; 4]);
    mvhd.extend([0u8; 8]);
    mvhd.extend(1000u32.to_be_bytes());
    mvhd.extend(ms.to_be_bytes());
    let mut moov = Vec::new();
    moov.extend((8 + mvhd.len() as u32).to_be_bytes());
    moov.extend(b"moov");
    moov.extend(mvhd);
    moov
}

/// The spec's Documents folder: project/, report.pdf (100 KB), budget.xlsx
/// (50 KB), presentation.pptx (200 KB), notes.md (4 KB), modified in that
/// order; and a sibling Videos/ with two clips of different lengths.
/// `saved` is the store document the app starts from (a relaunch).
fn fixture(cx: &mut TestAppContext, saved: impl FnOnce(&Path) -> Option<String>) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let base = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let docs = base.join("Documents");
    fs::create_dir_all(docs.join("project")).unwrap();
    for (i, (name, kb)) in [
        ("report.pdf", 100),
        ("budget.xlsx", 50),
        ("presentation.pptx", 200),
        ("notes.md", 4),
    ]
    .into_iter()
    .enumerate()
    {
        let path = docs.join(name);
        fs::write(&path, vec![b'x'; kb * 1024]).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000 + i as u64 * 60))
            .unwrap();
    }
    let videos = base.join("Videos");
    fs::create_dir_all(&videos).unwrap();
    fs::write(videos.join("a-long.mp4"), mp4(3_725_000)).unwrap();
    fs::write(videos.join("b-short.mp4"), mp4(754_000)).unwrap();
    fs::write(videos.join("c-notes.txt"), "x").unwrap();
    let state = base.join("state");
    fs::create_dir_all(&state).unwrap();
    let store = state.join("gpui-state.json");
    if let Some(doc) = saved(&base) {
        fs::write(&store, doc).unwrap();
    }
    let start = s(&docs);
    let store_for_app = store.clone();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(Some(store_for_app));
        state.settings.new_tab_home = false;
        state.blocking = BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        let columns = &mut state.settings.column_visibility;
        columns.length = true;
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1400.), px(800.)),
        };
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, move |w, cx| {
            cx.new(|cx| WorkspaceView::new(start, w, cx))
        })
        .expect("window")
    });
    let fx = Fixture {
        _dir: dir,
        docs,
        store,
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

fn click(cx: &mut TestAppContext, fx: &Fixture, id: &str) {
    let id = SharedString::from(id.to_string());
    cx.update_window(fx.handle, |_, w, cx| {
        use gpui_kit::test::TestWindowExt as _;
        w.click(id, cx)
    })
    .unwrap();
    settle(cx, fx);
}

fn names(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    fx.ws.read_with(cx, |ws, cx| {
        let st = &ws.active_pane().read(cx).state;
        (0..st.len())
            .map(|i| explorer_gpui::domain::paths::basename(&st.path_at(i)).to_string())
            .collect()
    })
}

/// Waits (lengths are probed on the platform runtime) for `want`.
fn await_names(cx: &mut TestAppContext, fx: &Fixture, want: &[&str]) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        settle(cx, fx);
        let shown = names(cx, fx);
        if shown == want {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{shown:?}, wanted {want:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn navigate(cx: &mut TestAppContext, fx: &Fixture, dir: &Path) {
    let dir = s(dir);
    fx.ws.update(cx, |ws, cx| {
        ws.active_pane().update(cx, |p, cx| p.navigate(&dir, cx))
    });
    settle(cx, fx);
}

fn saved(fx: &Fixture) -> serde_json::Value {
    serde_json::from_slice(&fs::read(&fx.store).unwrap()).unwrap()
}

const NAME_ASC: [&str; 5] = [
    "project",
    "budget.xlsx",
    "notes.md",
    "presentation.pptx",
    "report.pdf",
];
const SIZE_ASC: [&str; 5] = [
    "project",
    "notes.md",
    "budget.xlsx",
    "report.pdf",
    "presentation.pptx",
];
const SIZE_DESC: [&str; 5] = [
    "project",
    "presentation.pptx",
    "report.pdf",
    "budget.xlsx",
    "notes.md",
];
const TYPE_ASC: [&str; 5] = [
    "project",
    "notes.md",
    "report.pdf",
    "presentation.pptx",
    "budget.xlsx",
];
const DATE_ASC: [&str; 5] = [
    "project",
    "report.pdf",
    "budget.xlsx",
    "presentation.pptx",
    "notes.md",
];

/// "defaults to name ascending"; the Size header sorts ascending, then
/// descending; Date modified orders by modified time.
#[gpui_kit::test]
fn headers_sort_by_size_both_ways_and_by_date(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| None);
    assert_eq!(names(cx, &fx), NAME_ASC);
    click(cx, &fx, "col-Size");
    assert_eq!(names(cx, &fx), SIZE_ASC);
    click(cx, &fx, "col-Size");
    assert_eq!(names(cx, &fx), SIZE_DESC);
    click(cx, &fx, "col-Date modified");
    assert_eq!(names(cx, &fx), DATE_ASC);
}

/// "palette Sort by Size matches the header sort", "palette Sort by Type
/// orders by extension"; running the same Sort command again flips the
/// direction as the header does (A:050).
#[gpui_kit::test]
fn palette_sorts_match_the_headers_and_repeat_flips_the_direction(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| None);
    run(cx, &fx, CommandId::SortBySize);
    assert_eq!(names(cx, &fx), SIZE_ASC);
    run(cx, &fx, CommandId::SortBySize);
    assert_eq!(names(cx, &fx), SIZE_DESC, "A:050: a repeat flips it");
    run(cx, &fx, CommandId::SortByType);
    assert_eq!(names(cx, &fx), TYPE_ASC);
    run(cx, &fx, CommandId::SortByName);
    assert_eq!(names(cx, &fx), NAME_ASC);
}

/// "sort preference persists across navigation": leaving the folder and
/// coming back restores its sort, in a fresh pane as well (a new tab
/// reads the remembered sort, not the old pane's memory). A folder never
/// sorted lists by name.
#[gpui_kit::test]
fn a_folders_sort_persists_across_navigation_and_new_tabs(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| None);
    click(cx, &fx, "col-Size");
    assert_eq!(names(cx, &fx), SIZE_ASC);
    let parent = fx.docs.parent().unwrap().to_path_buf();
    navigate(cx, &fx, &parent);
    assert_eq!(names(cx, &fx), ["Documents", "state", "Videos"]);
    navigate(cx, &fx, &fx.docs.clone());
    assert_eq!(names(cx, &fx), SIZE_ASC);
    run(cx, &fx, CommandId::NewTab);
    let docs = fx.docs.clone();
    navigate(cx, &fx, &docs);
    assert_eq!(names(cx, &fx), SIZE_ASC, "the new tab adopts it");
}

/// RM-21: the sort is saved in the WebView's `explorer-sort-prefs` shape
/// (`{ <folder>: { sortBy, sortAscending } }`) and a relaunch restores it.
#[gpui_kit::test]
fn a_folders_sort_is_saved_and_restored_at_launch(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| None);
    click(cx, &fx, "col-Size");
    click(cx, &fx, "col-Size");
    let doc = saved(&fx);
    assert_eq!(
        doc["sortPrefs"][pref_key(&fx.docs)],
        serde_json::json!({"sortBy": "size", "sortAscending": false}),
        "{doc}"
    );
    let store: Store = serde_json::from_value(doc).unwrap();
    let again = fixture(cx, |base| {
        let mut moved = store.clone();
        moved.sort_prefs = Default::default();
        let pref = store.sort_prefs.get(&s(&fx.docs)).unwrap();
        moved.sort_prefs.set(&s(&base.join("Documents")), pref);
        Some(String::from_utf8(moved.to_bytes().unwrap()).unwrap())
    });
    assert_eq!(names(cx, &again), SIZE_DESC, "restored at launch");
}

/// `details-sort-by-length.spec.ts` "the Length sort persists for the
/// folder": Sort by Length is remembered, and a relaunch opens the folder
/// ordered by length again.
#[gpui_kit::test]
fn the_length_sort_persists_for_the_folder(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| None);
    let videos = fx.docs.parent().unwrap().join("Videos");
    navigate(cx, &fx, &videos);
    run(cx, &fx, CommandId::SortByLength);
    let order = ["b-short.mp4", "a-long.mp4", "c-notes.txt"];
    await_names(cx, &fx, &order);
    assert_eq!(
        saved(&fx)["sortPrefs"][pref_key(&videos)],
        serde_json::json!({"sortBy": "length", "sortAscending": true})
    );
    let again = fixture(cx, |base| {
        Some(
            serde_json::json!({"sortPrefs": {
                pref_key(&base.join("Videos")): {"sortBy": "length", "sortAscending": true}
            }})
            .to_string(),
        )
    });
    let videos = again.docs.parent().unwrap().join("Videos");
    navigate(cx, &again, &videos);
    await_names(cx, &again, &order);
}

/// A sort chosen in one pane reaches another pane on the same folder at
/// its next read, as the WebView reads the preference on each load.
#[gpui_kit::test]
fn another_panes_sort_is_adopted_on_the_next_read(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| None);
    run(cx, &fx, CommandId::NewTab);
    run(cx, &fx, CommandId::SortBySize);
    assert_eq!(names(cx, &fx), SIZE_ASC);
    run(cx, &fx, CommandId::PrevTab);
    assert_eq!(names(cx, &fx), NAME_ASC, "not yet re-read");
    cx.simulate_keystrokes(fx.handle, "f5");
    settle(cx, &fx);
    assert_eq!(names(cx, &fx), SIZE_ASC);
}

/// DV2-R1 (`explorer.svelte.ts` publish: `getSortPref` misses, so the
/// pane's `sortBy` stands): a folder with no saved sort opens in the
/// pane's current sort, here Size descending carried from Documents; one
/// with a saved sort takes its own.
#[gpui_kit::test]
fn a_folder_without_a_saved_sort_keeps_the_panes_sort(cx: &mut TestAppContext) {
    let fx = fixture(cx, |_| None);
    let project = fx.docs.join("project");
    for (name, kb) in [("a-small.bin", 1), ("b-big.bin", 64), ("c-mid.bin", 8)] {
        fs::write(project.join(name), vec![b'x'; kb * 1024]).unwrap();
    }
    click(cx, &fx, "col-Size");
    click(cx, &fx, "col-Size");
    assert_eq!(names(cx, &fx), SIZE_DESC);
    navigate(cx, &fx, &project);
    assert_eq!(
        names(cx, &fx),
        ["b-big.bin", "c-mid.bin", "a-small.bin"],
        "the pane's sort carries into a folder without one"
    );
    // A saved sort still wins: Name ascending saved for project, then
    // Documents (Size descending) and back.
    click(cx, &fx, "col-Name");
    navigate(cx, &fx, &fx.docs.clone());
    assert_eq!(names(cx, &fx), SIZE_DESC, "Documents keeps its own");
    navigate(cx, &fx, &project);
    assert_eq!(names(cx, &fx), ["a-small.bin", "b-big.bin", "c-mid.bin"]);
}
