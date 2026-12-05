//! Embedded terminal commands (issue #139). The PTY core, its window-owned
//! registry and `on_window_destroyed` live in the platform crate
//! (`explorer_platform::terminal`, #2040); these commands pass the calling
//! window's label as the owner and emit the terminal's events to that window:
//!   `terminal-output-{id}` — chunk of shell output (String)
//!   `terminal-exit-{id}`   — shell exited (payload: exit code if known)
//!   `terminal-cwd-{id}`    — shell reported a new cwd via OSC 7 (String path)

use crate::error::AppError;
use explorer_platform::terminal as platform;
pub use platform::on_window_destroyed;
use platform::{InputReceipt, TerminalSpawnInfo, TerminalStatus};
use tauri::Emitter;

/// Reserve a terminal id BEFORE spawning, so the frontend can register its
/// output/exit/cwd listeners first (#201).
#[tauri::command]
pub async fn terminal_reserve_id(window: tauri::Window) -> Result<u64, AppError> {
    platform::terminal_reserve_id(window.label())
}

/// Spawn the user's shell in a PTY at `cwd`, emitting on the
/// `terminal-output-{id}` / `terminal-exit-{id}` / `terminal-cwd-{id}`
/// events for the RESERVED id (see `terminal_reserve_id`).
#[tauri::command]
pub async fn terminal_spawn(
    window: tauri::Window,
    id: u64,
    cwd: Option<String>,
    cols: u16,
    rows: u16,
) -> Result<TerminalSpawnInfo, AppError> {
    let label = window.label().to_string();
    let output_window = window.clone();
    let cwd_window = window.clone();
    platform::terminal_spawn(
        label,
        id,
        cwd,
        cols,
        rows,
        move |chunk| {
            let _ = output_window.emit(&format!("terminal-output-{id}"), chunk);
        },
        move |code| {
            let _ = window.emit(&format!("terminal-exit-{id}"), code);
        },
        move |path| {
            let _ = cwd_window.emit(&format!("terminal-cwd-{id}"), path);
        },
    )
    .await
}

/// Write user input to the terminal as write number `seq` of its input
/// stream (0, 1, 2, … per terminal); see `platform::terminal_write`.
#[tauri::command]
pub async fn terminal_write(
    window: tauri::Window,
    id: u64,
    seq: u64,
    data: String,
) -> Result<InputReceipt, AppError> {
    platform::terminal_write(window.label(), id, seq, data)
}

/// Resize the PTY to match the xterm.js grid.
#[tauri::command]
pub async fn terminal_resize(
    window: tauri::Window,
    id: u64,
    cols: u16,
    rows: u16,
) -> Result<(), AppError> {
    platform::terminal_resize(window.label().to_string(), id, cols, rows).await
}

/// Kill the terminal's shell. Registry cleanup and the exit event happen in
/// the reader thread when the PTY reaches EOF.
#[tauri::command]
pub async fn terminal_kill(window: tauri::Window, id: u64) -> Result<(), AppError> {
    platform::terminal_kill(window.label().to_string(), id).await
}

/// Report whether a foreground command is running and the shell's last-known
/// cwd (issue #149).
#[tauri::command]
pub async fn terminal_status(window: tauri::Window, id: u64) -> Result<TerminalStatus, AppError> {
    platform::terminal_status(window.label().to_string(), id).await
}
