//! Installed packages' Details columns (`contributes.detailColumns`, #2279).
//! The Details view asks for the cells of the rows it draws; those not known
//! yet are asked of the package's backend, a batch at a time, and the view
//! draws again with the answers. An answer holds for a file as it was: its
//! path, size and time. Nothing is asked for rows nobody looks at, so leaving
//! a folder ends its questions after the batch under way. A folder sorted by a
//! column, or by the length it knows, needs all its files' answers.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::*;

use crate::domain::ai_column::{value_key, Entry};
use crate::domain::contributions::{plain_text, BackendCells, Cells, Kind};
use crate::domain::meta_sort::SortValue;
use crate::ui::app_state::AppState;
use explorer_platform::installed_plugins::ui_protocol::{
    DetailCell, DetailCellsParams, DetailCellsReply,
};

/// Files asked about in one call.
const BATCH: usize = 64;
/// Calls under way for one column, over every pane.
const CALLS: usize = 2;
/// A column's answers kept; past it, it starts afresh.
const KEPT: usize = 50_000;
/// Files a sort asks about, so that no folder is asked about for ever: fewer
/// than are kept, with room for other panes'. The rest sort as unknown.
const SORTED: usize = 20_000;
/// Of a sort key's text, like a cell's.
const TEXT: usize = 512;

/// What a package says of one file.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub text: String,
    sort: Option<SortValue>,
    pub length: Option<f64>,
}

impl Answer {
    /// `cell`, if it says anything.
    fn of(cell: DetailCell) -> Option<Self> {
        let text = plain_text(&cell.text, TEXT);
        let sort = cell.sort_key.and_then(|key| match key {
            SortValue::Number(v) => v.is_finite().then_some(SortValue::Number(v)),
            SortValue::Text(t) => Some(SortValue::Text(plain_text(&t, TEXT))),
        });
        let length = cell.length_seconds.filter(|s| s.is_finite() && *s >= 0.0);
        (!text.is_empty() || sort.is_some() || length.is_some()).then_some(Self {
            text,
            sort,
            length,
        })
    }

    /// What the file sorts by.
    pub fn sort_value(&self) -> Option<SortValue> {
        let by_text = || (!self.text.is_empty()).then(|| SortValue::Text(self.text.clone()));
        self.sort.clone().or_else(by_text)
    }
}

#[derive(Default)]
struct Column {
    /// By [`value_key`]; `None` where the package had nothing to say.
    known: HashMap<String, Option<Rc<Answer>>>,
    /// Asked for and not answered yet.
    asked: HashSet<String>,
    calls: usize,
    failed: bool,
}

/// By package, version and column: an update asks again.
#[derive(Default)]
struct Columns(HashMap<String, Column>);

impl Global for Columns {}

/// The files of `rows` that a sort goes by.
pub fn sorted(rows: Vec<Entry>, applies: impl Fn(&str) -> bool) -> Vec<Entry> {
    let rows = rows.into_iter().filter(|row| applies(&row.name));
    rows.take(SORTED).collect()
}

/// How long each of `rows` plays, as far as packages' columns say
/// (`lengthSeconds`): the fixed ones first, then those that supply it.
pub fn lengths(rows: &[Entry], folder: &str, cx: &mut App) -> Vec<Option<f64>> {
    let registry = &AppState::get(cx).plugins.registry;
    let mut out: Vec<Option<f64>> = (rows.iter())
        .map(|row| registry.plugin_length(&row.name))
        .collect();
    let supplying: Vec<BackendCells> = (registry.columns().into_iter())
        .filter_map(|c| match &c.kind {
            Kind::Column {
                cells: Cells::Backend(b),
                ..
            } => b.supplies_length.then(|| b.clone()),
            _ => None,
        })
        .collect();
    for column in supplying.iter().filter(|_| !folder.contains("://")) {
        for (length, answer) in out.iter_mut().zip(answers(column, rows, folder, cx)) {
            *length = length.or(answer.and_then(|a| a.length));
        }
    }
    out
}

/// What `column` says of each of `rows`, where that is known. Asks for the
/// others.
pub fn answers(
    column: &BackendCells,
    rows: &[Entry],
    folder: &str,
    cx: &mut App,
) -> Vec<Option<Rc<Answer>>> {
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
                let answer = cells.remove(&path).and_then(Answer::of).map(Rc::new);
                state.asked.remove(&key);
                state.known.insert(key, answer);
            }
            cx.refresh_windows();
        });
    })
    .detach();
    out
}
