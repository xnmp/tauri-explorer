//! Installed packages' Details columns and file icons (#2279), through the
//! real workspace: a scripted backend stands in for the package.

use crate::common;

use std::sync::{Arc, Mutex};

use common::ai::{fixture, Fixture, Scripted};
use explorer_gpui::domain::contributions::Cells;
use explorer_gpui::model::plugins::{Memory, Package};
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::menus::TogglePluginColumn;
use explorer_gpui::ui::plugins;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::TestAppContext;
use serde_json::{json, Value};

type Calls = Arc<Mutex<Vec<Value>>>;

fn package(version: &str) -> Package {
    let column = |id: &str, label: &str, method: &str| json!({"id": id, "label": label, "width": 90.0, "extensions": ["rep"], "method": method});
    let icon = json!({
        "id": "rep", "extensions": ["rep"], "typeName": "Replay",
        "svg": "<svg viewBox=\"0 0 1 1\"><path d=\"M0 0h1v1z\"/></svg>"
    });
    Package {
        id: "test.replays".into(),
        name: "Replays".into(),
        description: String::new(),
        version: version.into(),
        enabled: true,
        sdk_version: 4,
        ui_protocol: Some(6),
        contributes: Some(
            serde_json::from_value(json!({
                "detailColumns": [column("map", "Map", "cells"), column("bad", "Broken", "fail")],
                "fileIcons": [icon],
            }))
            .unwrap(),
        ),
    }
}

/// A folder of `files`, with the package answering `Map of <name>` for each
/// path but `b.rep`, which it leaves out.
fn open(cx: &mut TestAppContext, files: &[&str]) -> (Fixture, Calls, Memory) {
    let calls = Calls::default();
    let packages = Memory::default();
    let mut inner = packages.0.lock().unwrap();
    inner.packages = vec![package("1.0.0")];
    let seen = calls.clone();
    inner.invoker = Some(Arc::new(move |_, method, params| {
        if method == "fail" {
            return Err("no such replay".into());
        }
        let paths: Vec<String> = serde_json::from_value(params["paths"].clone()).unwrap();
        seen.lock().unwrap().push(params);
        let cells: serde_json::Map<String, Value> = (paths.into_iter())
            .filter(|p| !p.ends_with("b.rep"))
            .map(|p| {
                let name = p.rsplit(['/', '\\']).next().unwrap().to_string();
                (p, json!({"text": format!("Map of\u{202e} {name}")}))
            })
            .collect();
        Ok(json!({ "cells": cells }))
    }));
    drop(inner);
    let host = packages.clone();
    let fx = fixture(cx, Scripted::available(), files, &["sub"], move |s| {
        s.packages = Arc::new(host);
        s.settings.view_mode = "details".into();
    });
    cx.update(plugins::refresh_installed_packages);
    fx.settle(cx);
    (fx, calls, packages)
}

fn labels(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    pane.read_with(cx, |p, _| {
        let columns = p.plugin_columns().iter();
        let backend = columns.filter(|c| matches!(c.cells, Cells::Backend(_)));
        backend.map(|c| c.label.clone()).collect()
    })
}

fn drawn(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    fx.with_window(cx, |w, _| {
        let texts = gpui_kit::base::test_support::texts(w);
        texts.iter().map(|t| t.text().to_string()).collect()
    })
}

/// The column shows its files' values, asked for once, as plain text; a file
/// the package leaves out and a column whose method fails stay empty. The
/// file icon's Type text is the package's too.
#[gpui_kit::test]
fn a_package_column_fills_in_the_files_it_is_for(cx: &mut TestAppContext) {
    let (fx, calls, _) = open(cx, &["a.rep", "b.rep", "C.REP", "notes.txt"]);
    assert_eq!(labels(cx, &fx), ["Map", "Broken"]);
    let texts = drawn(cx, &fx);
    for wanted in ["MAP", "Map of a.rep", "Map of C.REP", "Replay"] {
        assert!(texts.iter().any(|t| t == wanted), "{wanted}: {texts:?}");
    }
    assert!(!texts
        .iter()
        .any(|t| t.contains("b.rep") && t.starts_with("Map")));
    for _ in 0..3 {
        cx.update(|cx| cx.refresh_windows());
        fx.settle(cx);
    }
    let asked = calls.lock().unwrap().clone();
    assert_eq!(asked.len(), 1, "one call, not one a frame: {asked:?}");
    assert_eq!(asked[0]["column"], "map");
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let folder = pane.read_with(cx, |p, _| p.state.path().to_string());
    assert_eq!(asked[0]["directory"], folder);
    let mut paths: Vec<&str> = (asked[0]["paths"].as_array().unwrap().iter())
        .map(|p| p.as_str().unwrap())
        .collect();
    paths.sort();
    let mut want = [fx.path("C.REP"), fx.path("a.rep"), fx.path("b.rep")];
    want.sort();
    assert_eq!(paths, want, "only its own files");
}

/// Without a file it is for, the column is not offered and its package is
/// never called; nor is it while hidden from the column menu.
#[gpui_kit::test]
fn a_package_column_asks_nothing_where_it_shows_nothing(cx: &mut TestAppContext) {
    let (fx, calls, _) = open(cx, &["notes.txt"]);
    assert!(labels(cx, &fx).is_empty());
    assert!(calls.lock().unwrap().is_empty());

    let (fx, calls, packages) = open(cx, &["a.rep"]);
    let hide = TogglePluginColumn("test.replays:map".into());
    cx.dispatch_action(fx.handle, hide.clone());
    fx.settle(cx);
    assert!(!drawn(cx, &fx).iter().any(|t| t == "MAP"), "hidden");
    // An update asks again, but not for a hidden column.
    let before = calls.lock().unwrap().len();
    packages.0.lock().unwrap().packages = vec![package("2.0.0")];
    cx.update(plugins::refresh_installed_packages);
    fx.settle(cx);
    assert_eq!(calls.lock().unwrap().len(), before);
    cx.dispatch_action(fx.handle, hide);
    fx.settle(cx);
    assert_eq!(calls.lock().unwrap().len(), before + 1, "shown again");
    assert!(drawn(cx, &fx).iter().any(|t| t == "Map of a.rep"));
}

/// More files than one call takes are all asked about as they are drawn.
#[gpui_kit::test]
fn a_package_column_asks_in_batches(cx: &mut TestAppContext) {
    let names: Vec<String> = (0..90).map(|i| format!("f{i:02}.rep")).collect();
    let files: Vec<&str> = names.iter().map(String::as_str).collect();
    let (_fx, calls, _) = open(cx, &files);
    let asked = calls.lock().unwrap();
    let paths = |p: &Value| p["paths"].as_array().unwrap().len();
    assert!(asked.iter().all(|p| paths(p) <= 64));
    let mut all: Vec<&Value> = asked
        .iter()
        .flat_map(|p| p["paths"].as_array().unwrap())
        .collect();
    let total = all.len();
    all.sort_by_key(|p| p.to_string());
    all.dedup();
    assert_eq!(all.len(), total, "none twice");
    assert!(total > 10 && total < 90, "the rows on screen: {total}");
}

/// Replays whose package sorts them by its own key and knows how long they
/// play: `(file, cell)`.
fn sorted(
    cx: &mut TestAppContext,
    files: &'static [(&'static str, &'static str)],
) -> (Fixture, Calls) {
    let calls = Calls::default();
    let packages = Memory::default();
    let mut inner = packages.0.lock().unwrap();
    let mut package = package("1.0.0");
    package.contributes = Some(
        serde_json::from_value(json!({"detailColumns": [{
            "id": "map", "label": "Map", "extensions": ["rep"], "method": "cells",
            "sortable": true, "suppliesLength": true
        }]}))
        .unwrap(),
    );
    inner.packages = vec![package];
    let seen = calls.clone();
    inner.invoker = Some(Arc::new(move |_, _, params| {
        let paths: Vec<String> = serde_json::from_value(params["paths"].clone()).unwrap();
        seen.lock().unwrap().push(params);
        let cell = |path: &String| {
            let name = path.rsplit(['/', '\\']).next().unwrap();
            let (_, cell) = files.iter().find(|(file, _)| *file == name)?;
            (!cell.is_empty()).then(|| serde_json::from_str::<Value>(cell).unwrap())
        };
        let cells: serde_json::Map<String, Value> = (paths.iter())
            .filter_map(|path| Some((path.clone(), cell(path)?)))
            .collect();
        Ok(json!({ "cells": cells }))
    }));
    drop(inner);
    let names: Vec<&str> = files.iter().map(|(name, _)| *name).collect();
    let fx = fixture(cx, Scripted::available(), &names, &["sub"], move |s| {
        s.packages = Arc::new(packages);
        s.settings.view_mode = "details".into();
        // Room for the column without scrolling.
        let shown = &mut s.settings.column_visibility;
        shown.length = true;
        shown.date = false;
        shown.kind = false;
        shown.resolution = false;
    });
    cx.update(plugins::refresh_installed_packages);
    fx.settle(cx);
    (fx, calls)
}

fn order(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    pane.read_with(cx, |p, _| {
        (0..p.state.len())
            .map(|i| p.state.path_at(i))
            .map(|path| path.rsplit(['/', '\\']).next().unwrap().to_string())
            .collect()
    })
}

fn press_header(cx: &mut TestAppContext, fx: &Fixture, id: &'static str) {
    fx.with_window(cx, |w, cx| w.click(id, cx));
    fx.settle(cx);
}

const REPLAYS: &[(&str, &str)] = &[
    (
        "a.rep",
        r#"{"text": "Lost Temple", "sortKey": 2, "lengthSeconds": 754}"#,
    ),
    (
        "b.rep",
        r#"{"text": "Fighting Spirit", "sortKey": 10, "lengthSeconds": 62}"#,
    ),
    (
        "c.rep",
        r#"{"text": "Arcadia", "sortKey": 1, "lengthSeconds": -5}"#,
    ),
    ("d.rep", ""),
    ("notes.txt", ""),
];

/// A sortable column's header sorts by the package's key (not by the text
/// drawn), then the other way; files it says nothing of stay last. The folder
/// keeps the sort.
#[gpui_kit::test]
fn a_package_column_sorts_its_folder(cx: &mut TestAppContext) {
    let (fx, _) = sorted(cx, REPLAYS);
    press_header(cx, &fx, "col-Map");
    let up = ["sub", "c.rep", "a.rep", "b.rep", "d.rep", "notes.txt"];
    assert_eq!(order(cx, &fx), up);
    press_header(cx, &fx, "col-Map");
    let down = order(cx, &fx);
    assert_eq!(down[..4], ["sub", "b.rep", "a.rep", "c.rep"]);
    let saved = cx.read(|cx| {
        let pane = fx.ws.read(cx).active_pane();
        let store = &AppState::get(cx).store;
        store.sort_prefs.get(pane.read(cx).state.path())
    });
    assert_eq!(saved.unwrap().key.wire(), "plugin:test.replays:map");

    // Hidden, it asks nothing more and the folder is by name.
    cx.dispatch_action(fx.handle, TogglePluginColumn("test.replays:map".into()));
    fx.settle(cx);
    assert_eq!(order(cx, &fx).len(), 6);
}

/// Its lengths fill in the Length column and its sort, where the app cannot
/// measure the file itself; a senseless one is left out.
#[gpui_kit::test]
fn a_package_fills_in_lengths_and_their_sort(cx: &mut TestAppContext) {
    let (fx, _) = sorted(cx, REPLAYS);
    let texts = drawn(cx, &fx);
    for wanted in ["12:34", "1:02"] {
        assert!(texts.iter().any(|t| t == wanted), "{wanted}: {texts:?}");
    }
    press_header(cx, &fx, "col-Length");
    let by_length = order(cx, &fx);
    assert_eq!(by_length[..3], ["sub", "b.rep", "a.rep"]);
}

/// A sort needs every file's value, also of those off screen, once each.
#[gpui_kit::test]
fn a_sort_asks_about_the_whole_folder_once(cx: &mut TestAppContext) {
    let names: Vec<String> = (0..200).map(|i| format!("f{i:03}.rep")).collect();
    let files: Vec<(&str, &str)> = (names.iter())
        .map(|name| (&*name.clone().leak(), r#"{"text": "x"}"#))
        .collect();
    let (fx, calls) = sorted(cx, files.leak());
    press_header(cx, &fx, "col-Map");
    for _ in 0..4 {
        cx.update(|cx| cx.refresh_windows());
        fx.settle(cx);
    }
    let asked = calls.lock().unwrap();
    let mut paths: Vec<String> = (asked.iter())
        .flat_map(|p| p["paths"].as_array().unwrap().clone())
        .map(|p| p.to_string())
        .collect();
    assert_eq!(paths.len(), 200, "each once");
    paths.sort();
    paths.dedup();
    assert_eq!(paths.len(), 200);
}
