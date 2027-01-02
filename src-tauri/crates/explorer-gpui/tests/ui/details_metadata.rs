//! The Details Length and Date opened columns (#995, #1525, #1526;
//! `e2e/details-length-column.spec.ts`, `details-opened-column.spec.ts`,
//! `details-opened-os-sources.spec.ts`): playback lengths from the
//! platform's `media_duration`, open times from the app's open history
//! merged with the OS recent-files record (`os_recent`), all read off the UI
//! thread and keyed by content version.
//!
//! The OS record is read from `$XDG_DATA_HOME/recently-used.xbel`; this
//! binary points that at a private folder before any test reads it.
#![cfg(target_os = "linux")]

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, Once, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use explorer_gpui::domain::settings::Settings;
use explorer_gpui::model::open_history::Persistence;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::app_state::{AppState, BlockingPool};
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Point, SharedString,
    TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

/// 2020-11-12T09:30:00Z, the OS time of the fixture's `report.pdf`.
const OS_TIME_MS: i64 = 1_605_173_400_000;

/// The private data folder holding the OS recent-files record.
fn data_home() -> &'static PathBuf {
    static HOME: OnceLock<PathBuf> = OnceLock::new();
    static ONCE: Once = Once::new();
    let home = HOME.get_or_init(|| tempfile::tempdir().unwrap().keep());
    ONCE.call_once(|| std::env::set_var("XDG_DATA_HOME", home));
    home
}

/// Serializes the tests that write the shared OS record.
static XBEL: Mutex<()> = Mutex::new(());

fn write_xbel(entries: &[(&Path, i64)]) {
    let bookmarks: String = entries
        .iter()
        .map(|(path, ms)| {
            let at = chrono::DateTime::from_timestamp_millis(*ms)
                .unwrap()
                .to_rfc3339();
            format!(
                "<bookmark href=\"file://{}\" added=\"{at}\" modified=\"{at}\" visited=\"{at}\"/>",
                path.display()
            )
        })
        .collect();
    fs::write(
        data_home().join("recently-used.xbel"),
        format!("<?xml version=\"1.0\"?><xbel version=\"1.0\">{bookmarks}</xbel>"),
    )
    .unwrap();
}

/// A minimal MP4: a `moov` holding a version-0 `mvhd` whose duration is
/// `ms` at a 1000 Hz timescale. Every length has the same byte size.
fn mp4(ms: u32) -> Vec<u8> {
    let mut mvhd = Vec::new();
    mvhd.extend(28u32.to_be_bytes());
    mvhd.extend(b"mvhd");
    mvhd.extend([0u8; 4]); // version 0, flags
    mvhd.extend([0u8; 8]); // creation, modification
    mvhd.extend(1000u32.to_be_bytes());
    mvhd.extend(ms.to_be_bytes());
    let mut moov = Vec::new();
    moov.extend((8 + mvhd.len() as u32).to_be_bytes());
    moov.extend(b"moov");
    moov.extend(mvhd);
    moov
}

/// Sets `path`'s modified time to `secs` and `nanos`.
fn set_mtime(path: &Path, secs: u64, nanos: u32) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::new(secs, nanos))
        .unwrap();
}

type Launches = Arc<Mutex<Vec<PathBuf>>>;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    launched: Launches,
    history: Arc<Mutex<String>>,
}

fn s(p: &Path) -> String {
    common::wire(p)
}

/// root/{docs/, clip.mp4 (12:34), tutorial.mp4 (1:02:05), song.mp3,
/// notes.txt, report.pdf}; Details shows Name, Length and Date opened.
/// `launch` answers every launch.
fn fixture(
    cx: &mut TestAppContext,
    launch: Result<(), String>,
    settings: impl FnOnce(&mut Settings),
) -> Fixture {
    fixture_prepared(cx, launch, settings, |_| {})
}

/// [`fixture`], with `prepare(root)` run before the app starts.
fn fixture_prepared(
    cx: &mut TestAppContext,
    launch: Result<(), String>,
    settings: impl FnOnce(&mut Settings),
    prepare: impl FnOnce(&Path),
) -> Fixture {
    fixture_saved(cx, launch, settings, prepare, |_| String::new())
}

/// [`fixture_prepared`], starting from a saved `open-history.json`
/// document, as a relaunch does.
fn fixture_saved(
    cx: &mut TestAppContext,
    launch: Result<(), String>,
    settings: impl FnOnce(&mut Settings),
    prepare: impl FnOnce(&Path),
    saved: impl FnOnce(&Path) -> String,
) -> Fixture {
    data_home();
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::create_dir(root.join("docs")).unwrap();
    fs::write(root.join("clip.mp4"), mp4(754_000)).unwrap();
    fs::write(root.join("tutorial.mp4"), mp4(3_725_000)).unwrap();
    for f in ["song.mp3", "notes.txt", "report.pdf"] {
        fs::write(root.join(f), "x").unwrap();
    }
    prepare(&root);
    let start = s(&root);
    let launched: Launches = Arc::default();
    let (file, history) = Persistence::memory();
    *history.lock().unwrap() = saved(&root);
    cx.executor().allow_parking();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        let log = launched.clone();
        state.launcher = Arc::new(move |p: &Path, _: Option<u32>| {
            log.lock().unwrap().push(p.to_path_buf());
            launch.clone()
        });
        state.open_history_file = file;
        let columns = &mut state.settings.column_visibility;
        (columns.date, columns.kind, columns.size, columns.resolution) =
            (false, false, false, false);
        (columns.length, columns.opened) = (true, true);
        settings(&mut state.settings);
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1200.), px(800.)),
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
        root,
        handle,
        ws,
        launched,
        history,
    };
    settle(cx, &fx);
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

fn keys(cx: &mut TestAppContext, fx: &Fixture, keystrokes: &str) {
    cx.simulate_keystrokes(fx.handle, keystrokes);
    settle(cx, fx);
}

/// The text a cell (`length` or `opened`) draws in `name`'s row.
fn cell(cx: &mut TestAppContext, fx: &Fixture, column: &str, name: &str) -> String {
    let want = ElementId::from(SharedString::from(format!(
        "{column}-{}",
        s(&fx.root.join(name))
    )));
    let texts: Vec<String> = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .filter(|t| t.path().contains(&want))
                .map(|t| t.text().to_string())
                .collect()
        })
        .unwrap();
    assert!(texts.len() <= 1, "{texts:?}");
    texts.into_iter().next().unwrap_or_default()
}

/// Waits (the probes run on the platform runtime) until `name`'s `column`
/// cell reads `want`.
fn await_cell(cx: &mut TestAppContext, fx: &Fixture, column: &str, name: &str, want: &str) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        settle(cx, fx);
        let shown = cell(cx, fx, column, name);
        if shown == want {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{name}: {column} {shown:?}, wanted {want:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Opens `name` from the keyboard: type-ahead selects it, Enter launches it.
fn open(cx: &mut TestAppContext, fx: &Fixture, name: &str) {
    cx.executor().advance_clock(Duration::from_secs(1));
    let typed: Vec<String> = name.chars().map(String::from).collect();
    keys(cx, fx, &typed.join(" "));
    keys(cx, fx, "enter");
}

/// "video rows show m:ss / h:mm:ss; non-video rows stay blank", and
/// "directories and documents keep an empty Length cell".
#[gpui_kit::test]
fn videos_show_their_length_and_other_rows_stay_blank(cx: &mut TestAppContext) {
    let fx = fixture(cx, Ok(()), |_| {});
    await_cell(cx, &fx, "length", "clip.mp4", "12:34");
    await_cell(cx, &fx, "length", "tutorial.mp4", "1:02:05");
    for blank in ["song.mp3", "notes.txt", "docs"] {
        assert_eq!(cell(cx, &fx, "length", blank), "", "{blank}");
    }
}

/// #2046 / L:995: a video rewritten within the same second at the same
/// size (only the nanoseconds of its modified time differ) shows its new
/// length, not the cached one.
#[gpui_kit::test]
fn a_rewritten_video_shows_its_new_length(cx: &mut TestAppContext) {
    let second = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - 60;
    let fx = fixture(cx, Ok(()), |_| {});
    let clip = fx.root.join("clip.mp4");
    set_mtime(&clip, second, 100_000_000);
    keys(cx, &fx, "f5");
    await_cell(cx, &fx, "length", "clip.mp4", "12:34");

    fs::write(&clip, mp4(65_000)).unwrap();
    set_mtime(&clip, second, 600_000_000);
    keys(cx, &fx, "f5");
    await_cell(cx, &fx, "length", "clip.mp4", "1:05");
}

/// "opening files fills their Date opened cells": a successful launch is
/// an open; never-opened files and folders stay blank; the coalesced save
/// reaches the shared document, in the WebView's format.
/// "a reload keeps it": a relaunch reading the saved history fills the
/// Date opened cell of the file opened before, and only that one. The
/// history is keyed by path.
#[gpui_kit::test]
fn the_date_opened_survives_a_relaunch(cx: &mut TestAppContext) {
    let fx = fixture(cx, Ok(()), |s| s.os_recent_sources = false);
    open(cx, &fx, "notes");
    await_cell(cx, &fx, "opened", "notes.txt", "now");
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx, &fx);
    let saved = fx.history.lock().unwrap().clone();
    let before = s(&fx.root);
    // The relaunch lists the same files in a fresh folder: the saved
    // document names them there.
    let again = fixture_saved(
        cx,
        Ok(()),
        |s| s.os_recent_sources = false,
        |_| {},
        |root| saved.replace(&before, &s(root)),
    );
    assert!(
        again.launched.lock().unwrap().is_empty(),
        "nothing opened this time"
    );
    await_cell(cx, &again, "opened", "notes.txt", "now");
    assert_eq!(cell(cx, &again, "opened", "report.pdf"), "");
}

#[gpui_kit::test]
fn opening_a_file_fills_its_date_opened_and_saves_the_history(cx: &mut TestAppContext) {
    let fx = fixture(cx, Ok(()), |s| s.os_recent_sources = false);
    assert_eq!(cell(cx, &fx, "opened", "notes.txt"), "");
    open(cx, &fx, "notes");
    assert_eq!(*fx.launched.lock().unwrap(), [fx.root.join("notes.txt")]);
    await_cell(cx, &fx, "opened", "notes.txt", "now");
    for blank in ["report.pdf", "song.mp3", "docs"] {
        assert_eq!(cell(cx, &fx, "opened", blank), "", "{blank}");
    }
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx, &fx);
    let doc: serde_json::Value = serde_json::from_str(&fx.history.lock().unwrap()).expect("saved");
    assert_eq!(doc["version"], 1);
    assert!(
        doc["entries"][s(&fx.root.join("notes.txt"))].is_i64(),
        "{doc}"
    );
}

/// Only a launch that succeeded is an open.
#[gpui_kit::test]
fn a_failed_launch_records_no_open(cx: &mut TestAppContext) {
    let fx = fixture(cx, Err("no handler".into()), |s| {
        s.os_recent_sources = false
    });
    open(cx, &fx, "notes");
    assert_eq!(fx.launched.lock().unwrap().len(), 1);
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx, &fx);
    assert_eq!(cell(cx, &fx, "opened", "notes.txt"), "");
    assert!(fx.history.lock().unwrap().is_empty(), "nothing to save");
}

/// `details-opened-os-sources.spec.ts`: a file opened only in another
/// application shows the OS time; a newer in-app open wins over it; with
/// the setting off, Date opened is the app history alone.
#[gpui_kit::test]
fn the_os_recent_files_record_fills_date_opened_unless_turned_off(cx: &mut TestAppContext) {
    let _xbel = XBEL.lock().unwrap_or_else(|e| e.into_inner());
    let record = |root: &Path| write_xbel(&[(&root.join("report.pdf"), OS_TIME_MS)]);
    // Turned off: the record exists but is not read.
    let off = fixture_prepared(cx, Ok(()), |s| s.os_recent_sources = false, record);
    settle(cx, &off);
    assert_eq!(cell(cx, &off, "opened", "report.pdf"), "");

    let fx = fixture_prepared(cx, Ok(()), |_| {}, record);
    let then =
        explorer_gpui::domain::format::compact_relative_time(AppState::now_ms() - OS_TIME_MS);
    assert!(then.ends_with('y'), "{then}");
    await_cell(cx, &fx, "opened", "report.pdf", &then);
    assert_eq!(cell(cx, &fx, "opened", "notes.txt"), "");

    open(cx, &fx, "report");
    await_cell(cx, &fx, "opened", "report.pdf", "now");
}

/// The listed names in display order.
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

fn click(cx: &mut TestAppContext, fx: &Fixture, id: &str) {
    let id = SharedString::from(id.to_string());
    cx.update_window(fx.handle, |_, w, cx| {
        use gpui_kit::test::TestWindowExt as _;
        w.click(id, cx)
    })
    .unwrap();
    settle(cx, fx);
}

/// `details-sort-by-length.spec.ts` "clicking Length orders rows by
/// duration; clicking again reverses": folders first, then 12:34 and
/// 1:02:05, then unknown lengths by name; descending reverses the files.
#[gpui_kit::test]
fn clicking_length_orders_rows_by_duration_and_again_reverses(cx: &mut TestAppContext) {
    let fx = fixture(cx, Ok(()), |_| {});
    click(cx, &fx, "col-Length");
    await_names(
        cx,
        &fx,
        &[
            "docs",
            "clip.mp4",
            "tutorial.mp4",
            "notes.txt",
            "report.pdf",
            "song.mp3",
        ],
    );
    click(cx, &fx, "col-Length");
    await_names(
        cx,
        &fx,
        &[
            "docs",
            "song.mp3",
            "report.pdf",
            "notes.txt",
            "tutorial.mp4",
            "clip.mp4",
        ],
    );
    click(cx, &fx, "col-Name");
    await_names(
        cx,
        &fx,
        &[
            "docs",
            "clip.mp4",
            "notes.txt",
            "report.pdf",
            "song.mp3",
            "tutorial.mp4",
        ],
    );
}

/// "sorting by Length loads lengths that no rendered row requested": with
/// the Length column hidden, the palette's Sort by Length still orders by
/// playback length.
#[gpui_kit::test]
fn sort_by_length_works_with_the_column_hidden(cx: &mut TestAppContext) {
    let fx = fixture(cx, Ok(()), |s| s.column_visibility.length = false);
    // Shorter than the clip: only a probe can put it first.
    fs::write(fx.root.join("a-long.mp4"), mp4(9_000_000)).unwrap();
    fs::write(fx.root.join("z-short.mp4"), mp4(1_000)).unwrap();
    keys(cx, &fx, "f5");
    cx.dispatch_action(
        fx.handle,
        explorer_gpui::ui::actions::Run::keys(
            explorer_gpui::domain::commands::CommandId::SortByLength,
        ),
    );
    await_names(
        cx,
        &fx,
        &[
            "docs",
            "z-short.mp4",
            "clip.mp4",
            "tutorial.mp4",
            "a-long.mp4",
            "notes.txt",
            "report.pdf",
            "song.mp3",
        ],
    );
}

/// `details-opened-column.spec.ts` "sorting puts them first": opened files
/// first (oldest first, then newest first when reversed), never-opened
/// files last both ways, folders first.
#[gpui_kit::test]
fn sorting_by_date_opened_keeps_never_opened_files_last(cx: &mut TestAppContext) {
    let fx = fixture(cx, Ok(()), |s| s.os_recent_sources = false);
    open(cx, &fx, "notes");
    std::thread::sleep(Duration::from_millis(5));
    open(cx, &fx, "report");
    click(cx, &fx, "col-Date opened");
    await_names(
        cx,
        &fx,
        &[
            "docs",
            "notes.txt",
            "report.pdf",
            "clip.mp4",
            "song.mp3",
            "tutorial.mp4",
        ],
    );
    click(cx, &fx, "col-Date opened");
    await_names(
        cx,
        &fx,
        &[
            "docs",
            "report.pdf",
            "notes.txt",
            "tutorial.mp4",
            "song.mp3",
            "clip.mp4",
        ],
    );
}

/// #2275: clicking Resolution orders images by their pixel count (not by
/// the text, where "900" sorts after "1000"), clicking again puts the
/// largest first, and entries without one stay last both ways.
#[gpui_kit::test]
fn clicking_resolution_orders_images_by_pixel_count(cx: &mut TestAppContext) {
    let png = |root: &Path, name: &str, w: u32, h: u32| {
        image::RgbImage::new(w, h).save(root.join(name)).unwrap();
    };
    let fx = fixture_prepared(
        cx,
        Ok(()),
        |s| s.column_visibility.resolution = true,
        |root| {
            for f in ["clip.mp4", "tutorial.mp4", "song.mp3"] {
                fs::remove_file(root.join(f)).unwrap();
            }
            png(root, "a.png", 1000, 40);
            png(root, "b.png", 900, 10);
            png(root, "c.png", 90, 900);
            fs::write(root.join("broken.png"), "not an image").unwrap();
        },
    );
    click(cx, &fx, "col-Resolution");
    let unknown = ["broken.png", "notes.txt", "report.pdf"];
    await_names(
        cx,
        &fx,
        &[&["docs", "b.png", "a.png", "c.png"], &unknown[..]].concat(),
    );
    click(cx, &fx, "col-Resolution");
    await_names(
        cx,
        &fx,
        &[
            "docs",
            "c.png",
            "a.png",
            "b.png",
            "report.pdf",
            "notes.txt",
            "broken.png",
        ],
    );
}

/// A rename keeps the entry's Date opened (`moveOpenHistory`, #1525), and a
/// delete forgets it, so a new file at the old path never inherits it.
#[gpui_kit::test]
fn date_opened_follows_a_rename_and_a_delete_forgets_it(cx: &mut TestAppContext) {
    let fx = fixture(cx, Ok(()), |s| s.os_recent_sources = false);
    open(cx, &fx, "notes");
    await_cell(cx, &fx, "opened", "notes.txt", "now");
    keys(cx, &fx, "f2");
    cx.update_window(fx.handle, |_, w, cx| {
        gpui_kit::test::TestWindowExt::input(w, "renamed", cx)
    })
    .unwrap();
    settle(cx, &fx);
    cx.update_window(fx.handle, |_, w, cx| {
        gpui_kit::test::TestWindowExt::press(w, "enter", cx)
    })
    .unwrap();
    settle(cx, &fx);
    assert!(fx.root.join("renamed.txt").is_file());
    await_cell(cx, &fx, "opened", "renamed.txt", "now");

    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let target = s(&fx.root.join("renamed.txt"));
    cx.update_window(fx.handle, |_, w, cx| {
        pane.update(cx, |p, cx| p.delete(vec![(target, false)], true, w, cx))
    })
    .unwrap();
    settle(cx, &fx);
    assert!(!fx.root.join("renamed.txt").exists());
    fs::write(fx.root.join("renamed.txt"), "brand new").unwrap();
    keys(cx, &fx, "f5");
    await_cell(cx, &fx, "opened", "renamed.txt", "");
}

/// Shows the Size column alone, and puts files in `docs` at two depths.
fn sized(cx: &mut TestAppContext, on: bool) -> Fixture {
    let fx = fixture_prepared(
        cx,
        Ok(()),
        |settings| {
            settings.column_visibility.size = true;
            settings.folder_sizes = on;
        },
        |root| {
            fs::create_dir_all(root.join("docs/deep/deeper")).unwrap();
            fs::create_dir(root.join("empty")).unwrap();
            fs::write(root.join("docs/a"), [0; 1024]).unwrap();
            fs::write(root.join("docs/deep/deeper/.b"), [0; 512]).unwrap();
            std::os::unix::fs::symlink(root.join("docs"), root.join("link")).unwrap();
        },
    );
    settle(cx, &fx);
    fx
}

/// #2635: the Size column says how much a folder holds, at every depth.
#[gpui_kit::test]
fn folders_show_how_much_they_hold(cx: &mut TestAppContext) {
    let fx = sized(cx, true);
    await_cell(cx, &fx, "size", "docs", "1.5 KB");
    await_cell(cx, &fx, "size", "empty", "0 bytes");
    assert_eq!(cell(cx, &fx, "size", "link"), "\u{2014}");
    assert_eq!(cell(cx, &fx, "size", "notes.txt"), "1 byte");
}

/// A change deep inside, which the folder's own modified time does not tell,
/// shows at F5; one made by this app shows at once.
#[gpui_kit::test]
fn a_changed_folder_shows_its_new_size(cx: &mut TestAppContext) {
    let fx = sized(cx, true);
    await_cell(cx, &fx, "size", "docs", "1.5 KB");
    fs::write(fx.root.join("docs/deep/deeper/c"), [0; 512]).unwrap();
    settle(cx, &fx);
    assert_eq!(cell(cx, &fx, "size", "docs"), "1.5 KB");
    keys(cx, &fx, "f5");
    await_cell(cx, &fx, "size", "docs", "2 KB");

    let deep = fx.root.join("docs/deep");
    fs::write(deep.join("d"), [0; 1024]).unwrap();
    cx.update(|cx| AppState::dirs_changed(cx, vec![s(&deep)]));
    await_cell(cx, &fx, "size", "docs", "3 KB");
}

#[gpui_kit::test]
fn folders_are_not_measured_when_turned_off(cx: &mut TestAppContext) {
    let fx = sized(cx, false);
    for folder in ["docs", "empty"] {
        assert_eq!(cell(cx, &fx, "size", folder), "\u{2014}", "{folder}");
    }
    fx.ws.update(cx, |_, cx| {
        AppState::update_settings(cx, |s| s.folder_sizes = true)
    });
    await_cell(cx, &fx, "size", "docs", "1.5 KB");
}
