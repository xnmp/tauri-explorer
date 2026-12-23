//! L:497: navigation request and outcome, and failed previews, leave a
//! line in the app log with the path, the error and the elapsed time.

use crate::common;

use std::sync::Mutex;

use common::ai::{fixture, Scripted};
use explorer_gpui::model::preview::{self, PreviewContent, PreviewSubject};
use gpui_kit::TestAppContext;

static LINES: Mutex<Vec<(log::Level, String)>> = Mutex::new(Vec::new());

struct Capture;
impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        LINES
            .lock()
            .unwrap()
            .push((record.level(), record.args().to_string()));
    }
    fn flush(&self) {}
}

fn capture() {
    let _ = log::set_logger(&Capture);
    log::set_max_level(log::LevelFilter::Info);
}

fn lines_with(path: &str) -> Vec<(log::Level, String)> {
    // The log spells a path as `{:?}`, which escapes a Windows `\`.
    let spelled = format!("{path:?}");
    let path = spelled.trim_matches('"');
    LINES
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, l)| l.contains(path))
        .cloned()
        .collect()
}

#[gpui_kit::test]
fn a_navigation_logs_its_request_and_outcome_with_elapsed_time(cx: &mut TestAppContext) {
    capture();
    let fx = fixture(cx, Scripted::available(), &["a.txt"], &["project"], |_| {});
    let project = fx.path("project");
    let gone = fx.path("missing-folder");
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&project, cx));
    fx.settle(cx);
    fx.ws.update(cx, |ws, cx| ws.navigate_active(&gone, cx));
    fx.settle(cx);

    let ok = lines_with(&project);
    assert!(ok
        .iter()
        .any(|(l, m)| *l == log::Level::Info && m.contains("requested")));
    assert!(ok.iter().any(|(l, m)| *l == log::Level::Info
        && m.contains("completed")
        && m.contains("entries=0")
        && m.contains("elapsed=")));
    let bad = lines_with(&gone);
    assert!(bad.iter().any(|(l, m)| *l == log::Level::Warn
        && m.contains("failed")
        && m.contains("error=")
        && m.contains("elapsed=")));
}

#[test]
fn a_preview_that_cannot_be_read_logs_path_error_and_elapsed_time() {
    capture();
    let path = "/nonexistent-preview-dir/log-me.txt";
    let content = preview::load(&PreviewSubject {
        path: path.into(),
        name: "log-me.txt".into(),
        is_dir: false,
        size: 1,
        mtime_secs: None,
        mtime_nanos: 0,
    });
    assert!(matches!(content, PreviewContent::Error(_)));
    let logged = lines_with(path);
    assert!(
        logged.iter().any(|(l, m)| *l == log::Level::Warn
            && m.starts_with("preview ")
            && m.contains("failed")
            && m.contains("elapsed=")),
        "{logged:?}"
    );
}
