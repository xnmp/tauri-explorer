//! Installed packages' Details columns (`contributes.detailColumns`, #2279).
//! The Details view asks for the cells of the rows it draws; those not known
//! yet are asked of the package's backend, a batch at a time, and the view
//! draws again with the answers. An answer holds for a file as it was: its
//! path, size and time. Nothing is asked for rows nobody looks at, so leaving
//! a folder ends its questions after the batch under way.

use std::collections::{HashMap, HashSet};

use gpui_kit::*;

use crate::domain::ai_column::{value_key, Entry};
use crate::domain::contributions::{plain_text, BackendCells};
use crate::ui::app_state::AppState;
use explorer_platform::installed_plugins::ui_protocol::{DetailCellsParams, DetailCellsReply};

/// Files asked about in one call.
const BATCH: usize = 64;
/// Calls under way for one column, over every pane.
const CALLS: usize = 2;
/// A column's answers kept; past it, it starts afresh.
const KEPT: usize = 50_000;

#[derive(Default)]
struct Column {
    /// By [`value_key`]; `None` where the package had nothing to say.
    known: HashMap<String, Option<String>>,
    /// Asked for and not answered yet.
    asked: HashSet<String>,
    calls: usize,
    failed: bool,
}

/// By package, version and column: an update asks again.
#[derive(Default)]
struct Columns(HashMap<String, Column>);

impl Global for Columns {}

/// The text of each of `rows` in `column`, where it is known. Asks for the
/// others.
pub fn cells(
    column: &BackendCells,
    rows: &[Entry],
    folder: &str,
    cx: &mut App,
) -> Vec<Option<String>> {
    let id = format!("{}@{}:{}", column.package, column.version, column.id);
    let state = cx.default_global::<Columns>().0.entry(id.clone());
    let state = state.or_default();
    let mut out = Vec::with_capacity(rows.len());
    let mut wanted: Vec<(String, String)> = Vec::new();
    for row in rows {
        let key = value_key(row);
        let known = state.known.get(&key);
        if known.is_none() && !state.asked.contains(&key) && column.applies(&row.name) {
            wanted.push((key, row.path.clone()));
        }
        out.push(known.cloned().flatten());
    }
    wanted.truncate(BATCH);
    if wanted.is_empty() || state.calls >= CALLS {
        return out;
    }
    state.calls += 1;
    state
        .asked
        .extend(wanted.iter().map(|(key, _)| key.clone()));
    let params = DetailCellsParams {
        column: column.id.clone(),
        directory: folder.to_string(),
        paths: wanted.iter().map(|(_, path)| path.clone()).collect(),
    };
    let reply = AppState::get(cx).packages.invoke(
        "details".into(),
        column.package.clone(),
        column.method.clone(),
        serde_json::json!(params),
    );
    cx.spawn(async move |cx| {
        let reply = reply.await.and_then(|value| {
            serde_json::from_value::<DetailCellsReply>(value).map_err(|e| e.to_string())
        });
        cx.update(|cx| {
            let state = cx.default_global::<Columns>().0.entry(id.clone());
            let state = state.or_default();
            state.calls -= 1;
            if let (Err(e), false) = (&reply, state.failed) {
                state.failed = true;
                log::warn!("plugin column {id}: {e}");
            }
            if state.known.len() > KEPT {
                state.known.clear();
            }
            let mut cells = reply.map(|r| r.cells).unwrap_or_default();
            // A file the package left out, or could not read, stays empty
            // rather than being asked about on every frame.
            for (key, path) in wanted {
                let text = cells.remove(&path).map(|c| plain_text(&c.text, 512));
                state.asked.remove(&key);
                state.known.insert(key, text.filter(|t| !t.is_empty()));
            }
            cx.refresh_windows();
        });
    })
    .detach();
    out
}
