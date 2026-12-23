//! One SQLite transaction owns read-modify-write across independent app processes.
use super::model::{CommandAccesses, CommandHistory, Document, Mutation, Seed, Snapshot};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde::{de::DeserializeOwned, Serialize};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// `<data dir>/tauri-explorer/history.sqlite`, creating the folder. Every shell
/// (the WebView's commands, the native GPUI shell) opens this one file, so
/// their recent files, folder frecency and palette command history are the
/// same rows.
pub fn path_in(data_dir: Option<PathBuf>) -> Result<PathBuf, String> {
    let directory = data_dir
        .ok_or_else(|| "No history data directory".to_owned())?
        .join("tauri-explorer");
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    Ok(directory.join("history.sqlite"))
}

/// The shared database under the platform's local data directory.
pub fn default_path() -> Result<PathBuf, String> {
    path_in(dirs::data_local_dir())
}

/// [`access`] on [`default_path`]: blocking, so callers run it off the UI thread.
pub fn access_default(seed: Option<Seed>, mutation: Option<Mutation>) -> Result<Snapshot, String> {
    access(&default_path()?, seed, mutation)
}

pub fn access(
    path: &Path,
    seed: Option<Seed>,
    mutation: Option<Mutation>,
) -> Result<Snapshot, String> {
    transact(
        path,
        "shared_history",
        || Document::from_seed(seed.unwrap_or_default()),
        |document| {
            if let Some(mutation) = mutation {
                document.apply(mutation)?;
            }
            Ok(document.snapshot())
        },
    )
}

/// The palette's command history (#2178), after importing `seed` (a shell's
/// legacy history) if the store holds no command yet.
pub fn list_command_history(
    path: &Path,
    seed: Vec<CommandAccesses>,
) -> Result<Vec<CommandAccesses>, String> {
    transact(
        path,
        "command_history",
        CommandHistory::default,
        |history| {
            history.import(seed);
            Ok(history.list())
        },
    )
}

/// Records that command `id` ran at `timestamp` (Unix ms) and returns the history.
pub fn record_command_access(
    path: &Path,
    id: String,
    timestamp: f64,
) -> Result<Vec<CommandAccesses>, String> {
    transact(
        path,
        "command_history",
        CommandHistory::default,
        |history| {
            history.record(id, timestamp)?;
            Ok(history.list())
        },
    )
}

/// Read-modify-write of one table's JSON document in an IMMEDIATE transaction,
/// so concurrent processes serialize. Each collection family has its own table:
/// a binary that predates a family rewrites only the tables it knows.
fn transact<D: Serialize + DeserializeOwned, T>(
    path: &Path,
    table: &'static str,
    initial: impl FnOnce() -> D,
    change: impl FnOnce(&mut D) -> Result<T, &'static str>,
) -> Result<T, String> {
    let mut connection = Connection::open(path).map_err(|error| error.to_string())?;
    connection
        // SQLite's waiters are not queued: on a slow disk a process writing
        // in a row can keep another out for seconds (#2329).
        .busy_timeout(Duration::from_secs(5))
        .map_err(|error| error.to_string())?;
    connection
        .execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS {table} (id INTEGER PRIMARY KEY CHECK(id=1), payload TEXT NOT NULL)"
        ))
        .map_err(|error| error.to_string())?;
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|error| error.to_string())?;
    let payload: Option<String> = transaction
        .query_row(
            &format!("SELECT payload FROM {table} WHERE id=1"),
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| error.to_string())?;
    let mut document = match payload {
        Some(payload) => serde_json::from_str::<D>(&payload).map_err(|error| error.to_string())?,
        None => initial(),
    };
    let result = change(&mut document).map_err(str::to_owned)?;
    let payload = serde_json::to_string(&document).map_err(|error| error.to_string())?;
    transaction
        .execute(
            &format!("INSERT INTO {table}(id,payload) VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET payload=excluded.payload"),
            [payload],
        )
        .map_err(|error| error.to_string())?;
    transaction.commit().map_err(|error| error.to_string())?;
    Ok(result)
}
