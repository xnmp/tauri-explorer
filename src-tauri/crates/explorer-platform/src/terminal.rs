//! Embedded terminal backend (issue #139).
//!
//! Spawns the user's shell in a PTY (`portable-pty`: Unix PTY / Windows
//! ConPTY) and streams output to the shell through callbacks. One registry
//! entry per live terminal; each entry remembers its owning window label so
//! terminals die with their window (see `on_window_destroyed`, which the shell
//! calls from its run loop). Shared by the Tauri app and the native shell
//! (#2040); the Tauri commands in `src-tauri/src/terminal.rs` pass the calling
//! window's label and emit closures.
//!
//! Callbacks (the Tauri app emits each to the owning window, named per
//! terminal):
//!   `on_output` → `terminal-output-{id}` — chunk of shell output (String)
//!   `on_exit`   → `terminal-exit-{id}`   — shell exited (exit code if known)
//!   `on_cwd`    → `terminal-cwd-{id}`    — new cwd via OSC 7 (String path)
//!
//! cwd sync (issue #149): the reader thread scans output for OSC 7 escape
//! sequences (`ESC ] 7 ; file://host/path ST`) — the de-facto way shells report
//! their working directory — and both remembers the path on the registry entry
//! and reports it so the explorer can follow the shell. The reverse direction
//! (terminal follows explorer) needs to know whether a foreground command is
//! running before injecting a `cd`; `terminal_status` answers that.

mod input;
mod shell;

use crate::error::AppError;
pub use input::InputReceipt;
use input::{run_input_writer, TerminalInput};
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
#[cfg(unix)]
use shell::{wait_pty_readable, Woken};
use shell::{SharedMaster, Shell};
use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

struct TerminalHandle {
    master: SharedMaster,
    shell: Arc<Shell>,
    /// Last cwd the shell reported via OSC 7 (updated from the reader thread).
    shell_cwd: Option<String>,
    /// Closes with this entry, which wakes the reader thread.
    #[cfg(unix)]
    _open: std::io::PipeWriter,
}

/// Reservation, startup, and the running PTY share one window-owned identity.
/// A cancelled startup can finish preparing a PTY, but cannot publish it.
struct TerminalSlot {
    window_label: String,
    token: Arc<AtomicBool>,
    phase: TerminalPhase,
    /// The terminal's one input stream (#882). It exists from reservation, so
    /// typeahead written while the shell starts is held and delivered first.
    input: TerminalInput,
}

enum TerminalPhase {
    Reserved,
    Starting,
    Running(TerminalHandle),
}

impl TerminalSlot {
    fn reserved(window_label: String) -> Self {
        Self {
            window_label,
            token: Arc::new(AtomicBool::new(false)),
            phase: TerminalPhase::Reserved,
            input: TerminalInput::new(),
        }
    }

    fn check_owner(&self, label: &str) -> Result<(), AppError> {
        if self.window_label != label {
            return Err(AppError::Other("Terminal belongs to another window".into()));
        }
        Ok(())
    }

    fn begin(&mut self, label: &str) -> Result<Arc<AtomicBool>, AppError> {
        self.check_owner(label)?;
        if !matches!(self.phase, TerminalPhase::Reserved) {
            return Err(AppError::Other("Terminal has already been started".into()));
        }
        self.phase = TerminalPhase::Starting;
        Ok(self.token.clone())
    }

    fn is_current(&self, token: &Arc<AtomicBool>) -> bool {
        Arc::ptr_eq(&self.token, token) && !token.load(Ordering::Relaxed)
    }
}

/// What `terminal_spawn` actually started (#409): the frontend must speak the
/// spawned shell's dialect — cd syntax, clear-line byte, and path style all
/// differ between cmd/PowerShell and a (possibly WSL) POSIX shell.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalSpawnInfo {
    pub id: u64,
    /// "posix" | "cmd" | "powershell"
    pub shell_kind: String,
    /// Set when the shell is `wsl.exe` into this distro (#378): the shell
    /// speaks Linux paths that map to `\\wsl.localhost\<distro>\…`.
    pub wsl_distro: Option<String>,
}

/// Classify a shell executable path into the dialect family the frontend
/// needs ("cmd" | "powershell" | "posix").
fn classify_shell(shell: &str) -> &'static str {
    // Split on both separators by hand: std::path::Path only understands the
    // host platform's separator, and this must classify Windows paths in
    // platform-independent unit tests too.
    let file = shell.rsplit(['/', '\\']).next().unwrap_or(shell);
    let base = file
        .strip_suffix(".exe")
        .or_else(|| file.strip_suffix(".EXE"))
        .unwrap_or(file)
        .to_lowercase();
    match base.as_str() {
        "cmd" => "cmd",
        "powershell" | "pwsh" => "powershell",
        _ => "posix",
    }
}

/// A cwd-sync status snapshot for one terminal (issue #149).
#[derive(serde::Serialize)]
pub struct TerminalStatus {
    /// True when a foreground command is running (so injecting `cd` would
    /// clobber it). Always false on Windows (optimistic — see `is_busy`).
    pub busy: bool,
    /// Last cwd the shell reported via OSC 7, if any.
    pub cwd: Option<String>,
}

// ─── OSC 7 cwd parsing ───────────────────────────────────────────────────────

const OSC7_PREFIX: &str = "\x1b]7;";
/// Cap on the carried-over unterminated OSC 7 fragment, so a stream that opens
/// an OSC 7 and never closes it can't grow the carry buffer without bound.
const OSC7_MAX_CARRY: usize = 4096;

/// Stateful scanner that extracts cwd paths from OSC 7 sequences
/// (`ESC ] 7 ; file://<host><path>` terminated by BEL or ST) across arbitrary
/// chunk boundaries. Output is never consumed or altered — the scanner only
/// observes it; xterm ignores OSC 7 natively. Pure and unit-tested.
struct Osc7Scanner {
    /// Tail of the previous chunk that may be the start of, or an in-progress,
    /// OSC 7 sequence. Bounded by `OSC7_MAX_CARRY`.
    carry: String,
}

impl Osc7Scanner {
    fn new() -> Self {
        Self {
            carry: String::new(),
        }
    }

    /// Feed a decoded text chunk; returns any complete cwd paths found.
    fn push(&mut self, chunk: &str) -> Vec<String> {
        let mut buf = std::mem::take(&mut self.carry);
        buf.push_str(chunk);
        let mut out = Vec::new();

        loop {
            let Some(start) = buf.find(OSC7_PREFIX) else {
                // No complete prefix. Keep only a trailing partial prefix
                // ("\x1b", "\x1b]", "\x1b]7") so a prefix split across the
                // boundary still matches next time; drop everything else.
                let keep = partial_prefix_len(&buf);
                self.carry = buf.split_off(buf.len() - keep);
                return out;
            };
            let after = start + OSC7_PREFIX.len();
            match find_osc_terminator(&buf[after..]) {
                OscTerm::Terminated { end, len } => {
                    let payload = &buf[after..after + end];
                    if let Some(path) = parse_osc7_payload(payload) {
                        out.push(path);
                    }
                    buf = buf.split_off(after + end + len);
                    // continue scanning the remainder
                }
                OscTerm::Restart { at } => {
                    // A fresh `ESC ]` (new OSC introducer) arrived before this
                    // sequence terminated. Treat it as an implicit terminator:
                    // discard the abandoned fragment and resume scanning at the
                    // new introducer, so a later complete OSC 7 still wins.
                    buf = buf.split_off(after + at);
                    // continue scanning from the new introducer
                }
                OscTerm::Incomplete => {
                    // Unterminated sequence: carry from its start, bounded
                    // per-sequence so one runaway OSC 7 can't grow memory.
                    let tail = &buf[start..];
                    if tail.len() > OSC7_MAX_CARRY {
                        log::warn!(
                            "OSC 7: dropping unterminated sequence exceeding {OSC7_MAX_CARRY}-byte carry cap"
                        );
                        self.carry = String::new();
                    } else {
                        self.carry = tail.to_string();
                    }
                    return out;
                }
            }
        }
    }
}

/// Length of the longest suffix of `buf` that is a proper (non-empty) prefix of
/// the OSC 7 introducer, i.e. a prefix that got cut by a chunk boundary.
fn partial_prefix_len(buf: &str) -> usize {
    for k in (1..OSC7_PREFIX.len()).rev() {
        if buf.ends_with(&OSC7_PREFIX[..k]) {
            return k;
        }
    }
    0
}

/// Outcome of scanning an OSC 7 payload region for its end.
enum OscTerm {
    /// A real string terminator (BEL or ST) ends the payload at byte `end`,
    /// occupying `len` bytes (1 for BEL, 2 for ST).
    Terminated { end: usize, len: usize },
    /// A fresh OSC introducer (`ESC ]`) began at byte `at` before any
    /// terminator — the current sequence is abandoned; resume scanning there.
    Restart { at: usize },
    /// No terminator (or restart) present yet; carry for the next chunk.
    Incomplete,
}

/// Find where the OSC 7 payload in `rest` ends: a BEL (`\x07`, len 1) or ST
/// (`ESC \`, len 2) terminator, or a fresh OSC introducer (`ESC ]`) that
/// implicitly abandons this sequence. `Incomplete` if none is present yet
/// (including a trailing lone ESC that may become an ST next chunk). BEL/ESC
/// are ASCII, so byte indices land on char boundaries.
fn find_osc_terminator(rest: &str) -> OscTerm {
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            0x07 => return OscTerm::Terminated { end: i, len: 1 },
            0x1b => {
                return match bytes.get(i + 1) {
                    Some(b'\\') => OscTerm::Terminated { end: i, len: 2 },
                    // A new OSC starts here (`ESC ]`): implicit terminator.
                    Some(b']') => OscTerm::Restart { at: i },
                    // Lone trailing ESC — could still become ST next chunk.
                    None => OscTerm::Incomplete,
                    // ESC followed by anything else isn't a valid ST; skip it.
                    Some(_) => {
                        i += 1;
                        continue;
                    }
                };
            }
            _ => {}
        }
        i += 1;
    }
    OscTerm::Incomplete
}

/// Parse an OSC 7 payload (`file://<host><path>`) into a decoded path. The host
/// part is ignored; the path is percent-decoded.
fn parse_osc7_payload(payload: &str) -> Option<String> {
    let rest = payload.strip_prefix("file://")?;
    // The path begins at the first '/' after the (possibly empty) host.
    let slash = rest.find('/')?;
    Some(percent_decode(&rest[slash..]))
}

/// Percent-decode a URI path into its wire spelling, so a non-UTF-8 cwd the
/// shell percent-encoded keeps its exact bytes (#1592).
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    crate::wire_path::encode_bytes(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

static TERMINALS: OnceLock<Mutex<HashMap<u64, TerminalSlot>>> = OnceLock::new();
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn terminals() -> &'static Mutex<HashMap<u64, TerminalSlot>> {
    TERMINALS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn reserve_terminal(window_label: &str) -> Result<u64, AppError> {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    terminals()
        .lock()
        .map_err(|error| AppError::Other(format!("terminals registry lock poisoned: {error}")))?
        .insert(id, TerminalSlot::reserved(window_label.to_owned()));
    Ok(id)
}

fn begin_terminal(id: u64, window_label: &str) -> Result<Arc<AtomicBool>, AppError> {
    terminals()
        .lock()
        .map_err(|error| AppError::Other(format!("terminals registry lock poisoned: {error}")))?
        .get_mut(&id)
        .ok_or_else(|| AppError::NotFound(format!("terminal {id}")))?
        .begin(window_label)
}

fn remove_if_token(id: u64, token: &Arc<AtomicBool>) {
    let mut map = terminals()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if map
        .get(&id)
        .is_some_and(|slot| Arc::ptr_eq(&slot.token, token))
    {
        map.remove(&id);
    }
}

/// The user's shell: $SHELL on Unix; COMSPEC (fallback powershell) on Windows.
fn default_shell() -> String {
    #[cfg(windows)]
    {
        std::env::var("COMSPEC").unwrap_or_else(|_| "powershell.exe".into())
    }
    #[cfg(not(windows))]
    {
        std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into())
    }
}

/// Which shell a PTY runs, and where its Unix startup shims are cached. Tests
/// pass their own so they never read the developer's `$SHELL` or write the
/// real cache directory (#883).
struct ShellLaunch {
    program: String,
    #[cfg(unix)]
    cache_root: Option<std::path::PathBuf>,
}

impl ShellLaunch {
    fn user() -> Self {
        Self {
            program: default_shell(),
            #[cfg(unix)]
            cache_root: dirs::cache_dir(),
        }
    }
}

/// Drain the longest valid UTF-8 prefix from `pending`, leaving any
/// incomplete trailing multibyte sequence for the next read (so chunk
/// boundaries never corrupt characters). Genuinely invalid bytes are
/// replaced with U+FFFD and skipped rather than kept forever.
fn take_valid_utf8(pending: &mut Vec<u8>) -> String {
    let mut out = String::new();
    let mut start = 0;
    loop {
        match std::str::from_utf8(&pending[start..]) {
            Ok(s) => {
                out.push_str(s);
                pending.clear();
                return out;
            }
            Err(e) => {
                let valid_up_to = start + e.valid_up_to();
                out.push_str(std::str::from_utf8(&pending[start..valid_up_to]).unwrap());
                match e.error_len() {
                    Some(len) => {
                        // Invalid bytes — replace and continue past them.
                        out.push('\u{FFFD}');
                        start = valid_up_to + len;
                    }
                    None => {
                        // Incomplete trailing sequence — keep it for later.
                        pending.drain(..valid_up_to);
                        return out;
                    }
                }
            }
        }
    }
}

/// The four zsh startup-file shims (issue #149). zsh loads `.zshenv`,
/// `.zprofile`, `.zshrc`, `.zlogin` from `$ZDOTDIR`; pointing `ZDOTDIR` at a
/// shim dir lets us inject an OSC 7 cwd-reporting hook while still sourcing the
/// user's real startup files. Mirrors VS Code's zsh shell-integration layout:
/// each shim temporarily restores the user's `ZDOTDIR`, sources the matching
/// user file, then restores the shim dir so the remaining shims still run.
/// Pure (no paths baked in — the dirs come from env vars) so it is unit-tested.
#[cfg(unix)]
fn zsh_shim_files() -> [(&'static str, String); 4] {
    // Shared preamble: source the user's equivalent startup file (if any) with
    // ZDOTDIR pointed at their real dir, then restore the shim dir.
    let source = |user_file: &str, reset_history: bool| -> String {
        // macOS /etc/zshrc sets HISTFILE from the temporary ZDOTDIR before
        // our .zshrc runs. Reset it before sourcing the user's .zshrc, which
        // may itself choose another location (#784).
        let history = if reset_history {
            "HISTFILE=\"${_TE_USER_HISTFILE-$USER_ZDOTDIR/.zsh_history}\"\n"
        } else {
            ""
        };
        format!(
            "# tauri-explorer zsh shell integration (issue #149) — do not edit.\n\
             USER_ZDOTDIR=\"${{_TE_ORIG_ZDOTDIR:-$HOME}}\"\n\
             {history}if [[ -f \"$USER_ZDOTDIR/{user_file}\" ]]; then\n\
             \x20 _TE_HISTFILE_BEFORE=\"${{HISTFILE-}}\"\n\
             \x20 ZDOTDIR=\"$USER_ZDOTDIR\"\n\
             \x20 source \"$USER_ZDOTDIR/{user_file}\"\n\
             \x20 if [[ \"${{HISTFILE-}}\" != \"$_TE_HISTFILE_BEFORE\" ]]; then\n\
             \x20\x20 _TE_USER_HISTFILE=\"${{HISTFILE-}}\"\n\
             \x20 fi\n\
             \x20 unset _TE_HISTFILE_BEFORE\n\
             fi\n\
             ZDOTDIR=\"${{_TE_SHIM_ZDOTDIR:-$ZDOTDIR}}\"\n"
        )
    };
    let mut zshrc = source(".zshrc", true);
    zshrc.push_str(
        "\n# Report cwd via OSC 7 so the file explorer can follow the shell.\n\
         _tauri_explorer_osc7() { printf '\\033]7;file://%s%s\\033\\\\' \"${HOST}\" \"${PWD}\" }\n\
         autoload -Uz add-zsh-hook 2>/dev/null && { add-zsh-hook chpwd _tauri_explorer_osc7; _tauri_explorer_osc7 }\n",
    );
    [
        (".zshenv", source(".zshenv", false)),
        (".zprofile", source(".zprofile", false)),
        (".zshrc", zshrc),
        (".zlogin", source(".zlogin", false)),
    ]
}

/// Installs the zsh shim under `cache_root` and returns its directory.
///
/// Spawns overlap, and a zsh can be reading these files while another spawn
/// installs them, so the directory is never removed (#779). Its name carries
/// a digest of the contents, so builds with different shims never share one.
/// A missing or edited file is replaced by renaming a complete staged file
/// over it: a reader sees the old file or the new one, never a partial one.
#[cfg(unix)]
fn ensure_zsh_shim(cache_root: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    use sha2::{Digest, Sha256};
    use std::io::Write;

    let files = zsh_shim_files();
    let mut hasher = Sha256::new();
    for (name, body) in &files {
        hasher.update(name.as_bytes());
        hasher.update([0]);
        hasher.update(body.as_bytes());
        hasher.update([0]);
    }
    let digest = hex::encode(hasher.finalize());
    let shim = cache_root
        .join("tauri-explorer")
        .join(format!("zsh-shim-{}", &digest[..16]));
    std::fs::create_dir_all(&shim)?;
    for (name, body) in files {
        let target = shim.join(name);
        if std::fs::read(&target).is_ok_and(|current| current == body.as_bytes()) {
            continue;
        }
        // tempfile creates 0600 files; startup files stay world-readable like
        // the ones they replace, for a shell that inherits ZDOTDIR via `su`.
        let mut staged = tempfile::Builder::new()
            .prefix(".staged-")
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o644))
            .tempfile_in(&shim)?;
        staged.write_all(body.as_bytes())?;
        staged.persist(&target).map_err(|error| error.error)?;
    }
    prune_stale_zsh_shims(&shim, ZSH_SHIM_RETENTION);
    Ok(shim)
}

/// Superseded shims stay long enough for shells an older build started to
/// finish with them; after that each release's shim would otherwise remain in
/// the cache forever (#883).
#[cfg(unix)]
const ZSH_SHIM_RETENTION: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 60 * 60);

/// Best-effort removal of sibling `zsh-shim-*` directories that have not been
/// modified within `retention`. The current shim is never removed.
#[cfg(unix)]
fn prune_stale_zsh_shims(current: &std::path::Path, retention: std::time::Duration) {
    let (Some(parent), Some(current_name)) = (current.parent(), current.file_name()) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name == current_name || !name.as_encoded_bytes().starts_with(b"zsh-shim-") {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > retention);
        if stale {
            if let Err(error) = std::fs::remove_dir_all(entry.path()) {
                log::debug!("zsh OSC 7 shim: could not prune {name:?}: {error}");
            }
        }
    }
}

/// Best-effort: install the zsh OSC 7 shim and point the shell at it. Any
/// failure degrades gracefully to spawning without cwd reporting.
#[cfg(unix)]
fn install_zsh_shim(cmd: &mut CommandBuilder, cache_root: Option<&std::path::Path>) {
    let Some(cache) = cache_root else {
        return;
    };
    let shim = match ensure_zsh_shim(cache) {
        Ok(shim) => shim,
        Err(e) => {
            log::warn!("zsh OSC 7 shim: install failed: {e}");
            return;
        }
    };
    if let Ok(orig) = std::env::var("ZDOTDIR") {
        cmd.env("_TE_ORIG_ZDOTDIR", orig);
    }
    let shim = shim.into_os_string();
    cmd.env("_TE_SHIM_ZDOTDIR", &shim);
    cmd.env("ZDOTDIR", &shim);
}

/// Whether a foreground command is running: on Unix, the PTY's foreground
/// process group differs from the shell's own pid. Windows has no equivalent
/// tty semantics, so we optimistically report idle (an injected `cd` there
/// runs after the current line at worst).
#[allow(unused_variables)]
fn is_busy(master: &dyn MasterPty, pid: Option<u32>) -> bool {
    #[cfg(unix)]
    {
        let (Some(fd), Some(pid)) = (master.as_raw_fd(), pid) else {
            return false;
        };
        let fg = unsafe { libc::tcgetpgrp(fd) };
        // fg < 0 ⇒ no controlling terminal / error; treat as idle.
        fg >= 0 && fg as u32 != pid
    }
    #[cfg(windows)]
    {
        false
    }
}

use crate::wsl::parse_wsl_unc;

#[allow(clippy::too_many_arguments)] // three of these are the event callbacks
fn spawn_shell(
    id: u64,
    window_label: String,
    token: Arc<AtomicBool>,
    cwd: Option<String>,
    cols: u16,
    rows: u16,
    on_output: impl Fn(String) + Send + 'static,
    on_exit: impl FnOnce(Option<u32>) + Send + 'static,
    on_cwd: impl Fn(String) + Send + 'static,
) -> Result<TerminalSpawnInfo, AppError> {
    spawn_shell_with(
        &ShellLaunch::user(),
        id,
        window_label,
        token,
        cwd,
        cols,
        rows,
        on_output,
        on_exit,
        on_cwd,
    )
}

#[allow(clippy::too_many_arguments)]
fn spawn_shell_with(
    launch: &ShellLaunch,
    id: u64,
    window_label: String,
    token: Arc<AtomicBool>,
    cwd: Option<String>,
    cols: u16,
    rows: u16,
    on_output: impl Fn(String) + Send + 'static,
    on_exit: impl FnOnce(Option<u32>) + Send + 'static,
    on_cwd: impl Fn(String) + Send + 'static,
) -> Result<TerminalSpawnInfo, AppError> {
    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| AppError::Other(format!("openpty failed: {e}")))?;

    let shell = launch.program.clone();
    #[cfg(unix)]
    let shell_basename = std::path::Path::new(&shell)
        .file_name()
        .map(|s| crate::wire_path::lossy(&crate::wire_path::encode(s)).into_owned())
        .unwrap_or_default();
    // Windows + WSL folder (#378): cmd.exe refuses a UNC working directory
    // (falls back to C:\Windows) and PowerShell lands in ~, so a pane inside
    // \\wsl$\… gets a wsl.exe shell started in the equivalent Linux path
    // instead of the default shell.
    let wsl_target = if cfg!(windows) {
        cwd.as_deref().and_then(parse_wsl_unc)
    } else {
        None
    };
    let mut cmd = if let Some((distro, linux_path)) = &wsl_target {
        let mut c = CommandBuilder::new("wsl.exe");
        c.args(["-d", distro, "--cd", linux_path]);
        c
    } else {
        CommandBuilder::new(&shell)
    };
    cmd.env("TERM", "xterm-256color");
    // The shell must not inherit renderer variables the app set for itself (#1079).
    crate::child_env::scrub_pty(&mut cmd);
    if wsl_target.is_none() {
        // The cwd is a wire spelling; a non-canonical one starts at the
        // shell's default directory instead.
        if let Some(dir) = cwd
            .as_deref()
            .and_then(|dir| crate::wire_path::decode(dir).ok())
            .filter(|dir| dir.is_dir())
        {
            cmd.cwd(dir.as_os_str());
        }
    }
    // zsh doesn't emit OSC 7 by default — install a shim that does. bash's
    // PROMPT_COMMAND fallback is unreliable (a user bashrc routinely overwrites
    // it), so it's skipped for now; fish emits OSC 7 natively.
    #[cfg(unix)]
    if shell_basename == "zsh" {
        install_zsh_shim(&mut cmd, launch.cache_root.as_deref());
    }

    let child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| AppError::Other(format!("shell spawn failed: {e}")))?;
    // The slave fd stays open in the child; drop our copy so EOF propagates.
    drop(pair.slave);

    let shell_process = Arc::new(Shell::of(child.as_ref()));
    let mut reader = match pair.master.try_clone_reader() {
        Ok(reader) => reader,
        Err(error) => {
            shell_process.abandon(child);
            remove_if_token(id, &token);
            return Err(AppError::Other(format!("pty reader failed: {error}")));
        }
    };
    let writer = match pair.master.take_writer() {
        Ok(writer) => writer,
        Err(error) => {
            shell_process.abandon(child);
            remove_if_token(id, &token);
            return Err(AppError::Other(format!("pty writer failed: {error}")));
        }
    };
    let (input_sender, input_receiver) = std::sync::mpsc::channel();
    #[cfg(unix)]
    let (reader_open, open) = match std::io::pipe() {
        Ok(ends) => ends,
        Err(error) => {
            shell_process.abandon(child);
            remove_if_token(id, &token);
            return Err(AppError::Other(format!("pty wake pipe failed: {error}")));
        }
    };

    let _reader_master = {
        let mut map = terminals()
            .lock()
            .map_err(|e| AppError::Other(format!("terminals registry lock poisoned: {e}")))?;
        let publish = map.get_mut(&id).filter(|slot| {
            slot.window_label == window_label
                && slot.is_current(&token)
                && matches!(slot.phase, TerminalPhase::Starting)
        });
        if publish.is_none() {
            drop(map);
            shell_process.abandon(child);
            return Err(AppError::Other(format!(
                "terminal {id} startup was cancelled"
            )));
        }
        let master = Arc::new(Mutex::new(pair.master));
        let slot = publish.expect("checked above");
        // Attach under the registry lock: held typeahead enters the channel
        // before any write admitted after publication can.
        slot.input.attach(input_sender);
        slot.phase = TerminalPhase::Running(TerminalHandle {
            master: master.clone(),
            shell: shell_process.clone(),
            shell_cwd: None,
            #[cfg(unix)]
            _open: open,
        });
        master
    };

    let writer_token = token.clone();
    std::thread::spawn(move || run_input_writer(writer, input_receiver, &writer_token));

    // The threads' names tell whose they are: 15 bytes of them show.
    let thread = |name: &str| std::thread::Builder::new().name(format!("term-{name}-{id}"));
    let reader_token = token.clone();
    let read_output = move || {
        #[cfg(unix)]
        let mut open = Some(reader_open);
        let mut buf = [0u8; 8192];
        let mut pending: Vec<u8> = Vec::new();
        let mut scanner = Osc7Scanner::new();
        loop {
            #[cfg(unix)]
            {
                if reader_token.load(Ordering::Relaxed) {
                    break;
                }
                match wait_pty_readable(&_reader_master, open.as_ref()) {
                    Ok(Woken::Output) => {}
                    // Cancelled, or the shell ended by itself: then what it
                    // left running may still write, and only that ends it.
                    Ok(Woken::Closed) => {
                        open = None;
                        continue;
                    }
                    Err(_) => break,
                }
            }
            match reader.read(&mut buf) {
                Ok(0) => break,
                Err(_) => break,
                Ok(n) => {
                    pending.extend_from_slice(&buf[..n]);
                    let text = take_valid_utf8(&mut pending);
                    if !text.is_empty() {
                        // Observe OSC 7 cwd reports before forwarding output;
                        // output itself is passed through unchanged.
                        for cwd in scanner.push(&text) {
                            // Reader thread (returns ()): recover the registry
                            // rather than panic if another holder poisoned it.
                            let should_emit = {
                                let mut map = terminals().lock().unwrap_or_else(|e| e.into_inner());
                                if let Some(TerminalSlot {
                                    token: current_token,
                                    phase: TerminalPhase::Running(handle),
                                    ..
                                }) = map.get_mut(&id)
                                {
                                    if Arc::ptr_eq(current_token, &reader_token)
                                        && !reader_token.load(Ordering::Relaxed)
                                    {
                                        handle.shell_cwd = Some(cwd.clone());
                                        true
                                    } else {
                                        false
                                    }
                                } else {
                                    false
                                }
                            };
                            if should_emit {
                                on_cwd(cwd);
                            }
                        }
                        if !reader_token.load(Ordering::Relaxed) {
                            on_output(text);
                        }
                    }
                }
            }
        }
    };
    let wait_for_exit = move || {
        let code = shell_process.wait(child).map(|status| status.exit_code());
        remove_if_token(id, &token);
        if !token.load(Ordering::Relaxed) {
            on_exit(code);
        }
    };
    thread("out").spawn(read_output).expect("a thread");
    thread("exit").spawn(wait_for_exit).expect("a thread");

    Ok(TerminalSpawnInfo {
        id,
        shell_kind: if wsl_target.is_some() {
            "posix".to_string()
        } else {
            classify_shell(&shell).to_string()
        },
        wsl_distro: wsl_target.map(|(distro, _)| distro),
    })
}

/// Kill every terminal owned by `label`. Reader threads observe EOF and
/// remove the registry entries themselves.
pub fn on_window_destroyed(label: &str) {
    // Returns (): recover the registry rather than panic on a poisoned lock.
    let mut map = terminals().lock().unwrap_or_else(|e| e.into_inner());
    let mut shells = Vec::new();
    map.retain(|_, slot| {
        if slot.window_label != label {
            return true;
        }
        slot.token.store(true, Ordering::Relaxed);
        if let TerminalPhase::Running(handle) = &slot.phase {
            shells.push(handle.shell.clone());
            return true;
        }
        false
    });
    drop(map);
    for shell in shells {
        let _ = shell.kill();
    }
}

// ─── Shell entry points ─────────────────────────────────────────────────────
//
// The shell's commands are thin wrappers over these: they pass the calling
// window's label as the owner and deliver events through the closures.

/// Reserve a terminal id BEFORE spawning, so the frontend can register its
/// output/exit/cwd listeners first. Without this, a fast shell emits its
/// prompt into the listener-registration gap and the terminal opens blank
/// (#201 — reproduced repeatedly by the Linux CI smoke suite).
pub fn terminal_reserve_id(window_label: &str) -> Result<u64, AppError> {
    reserve_terminal(window_label)
}

/// Spawn the user's shell in a PTY at `cwd` for the RESERVED id (see
/// `terminal_reserve_id`), owned by `window_label`. Output, exit and OSC 7 cwd
/// reports go to the three callbacks, from the PTY's own threads.
#[allow(clippy::too_many_arguments)] // three of these are the event callbacks
pub async fn terminal_spawn(
    window_label: String,
    id: u64,
    cwd: Option<String>,
    cols: u16,
    rows: u16,
    on_output: impl Fn(String) + Send + 'static,
    on_exit: impl FnOnce(Option<u32>) + Send + 'static,
    on_cwd: impl Fn(String) + Send + 'static,
) -> Result<TerminalSpawnInfo, AppError> {
    let label = window_label;
    let token = begin_terminal(id, &label)?;
    let cleanup_token = token.clone();
    let task = crate::executor::spawn_blocking(move || {
        let result = spawn_shell(
            id,
            label,
            token.clone(),
            cwd,
            cols.max(2),
            rows.max(2),
            on_output,
            on_exit,
            on_cwd,
        );
        if result.is_err() {
            remove_if_token(id, &token);
        }
        result
    });
    match task.await {
        Ok(result) => result,
        Err(error) => {
            cleanup_token.store(true, Ordering::Relaxed);
            remove_if_token(id, &cleanup_token);
            Err(AppError::Other(format!("Task join error: {error}")))
        }
    }
}

/// Clone what one command needs from a running terminal owned by
/// `window_label`. The registry lock is released before the caller touches the
/// PTY, so a blocked writer or resize never stalls unrelated terminals.
fn running<T>(
    id: u64,
    window_label: &str,
    pick: impl FnOnce(&TerminalHandle) -> T,
) -> Result<T, AppError> {
    let map = terminals()
        .lock()
        .map_err(|e| AppError::Other(format!("terminals registry lock poisoned: {e}")))?;
    let slot = map
        .get(&id)
        .ok_or_else(|| AppError::NotFound(format!("terminal {id}")))?;
    slot.check_owner(window_label)?;
    let TerminalPhase::Running(handle) = &slot.phase else {
        return Err(AppError::Other(format!("terminal {id} is not running")));
    };
    Ok(pick(handle))
}

/// `terminal_write`'s body: admit write `seq` to the terminal's ordered input
/// stream. Only enqueues, so it never waits on the PTY; a reserved or starting
/// terminal holds the input as typeahead (#882).
fn write_terminal(
    id: u64,
    window_label: &str,
    seq: u64,
    data: Vec<u8>,
) -> Result<InputReceipt, AppError> {
    let mut map = terminals()
        .lock()
        .map_err(|e| AppError::Other(format!("terminals registry lock poisoned: {e}")))?;
    let slot = map
        .get_mut(&id)
        .ok_or_else(|| AppError::NotFound(format!("terminal {id}")))?;
    slot.check_owner(window_label)?;
    if slot.token.load(Ordering::Relaxed) {
        return Err(AppError::Other(format!("terminal {id} is closing")));
    }
    Ok(slot.input.submit(seq, data))
}

/// `terminal_resize`'s blocking half. The kernel signals the new size to the
/// PTY's foreground job, which reads it back from the PTY.
fn resize_terminal(id: u64, window_label: &str, cols: u16, rows: u16) -> Result<(), AppError> {
    let master = running(id, window_label, |handle| handle.master.clone())?;
    let master = master.lock().unwrap_or_else(|error| error.into_inner());
    master
        .resize(PtySize {
            rows: rows.max(2),
            cols: cols.max(2),
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| AppError::Other(format!("pty resize failed: {e}")))
}

/// Write user input to the terminal as write number `seq` of its input
/// stream (0, 1, 2, … per terminal). Bytes reach the shell in `seq` order
/// whatever order the invocations run in, and a repeated `seq` is ignored.
/// Input written before the shell starts is held (bounded) and delivered once
/// it does; the receipt reports any typeahead that had to be discarded.
pub fn terminal_write(
    window_label: &str,
    id: u64,
    seq: u64,
    data: String,
) -> Result<InputReceipt, AppError> {
    // Enqueue-only under a briefly held registry lock: no blocking-pool hop.
    write_terminal(id, window_label, seq, data.into_bytes())
}

/// Resize the PTY to match the xterm.js grid.
pub async fn terminal_resize(
    window_label: String,
    id: u64,
    cols: u16,
    rows: u16,
) -> Result<(), AppError> {
    crate::executor::spawn_blocking(move || resize_terminal(id, &window_label, cols, rows)).await?
}

/// Kill the terminal's shell. Registry cleanup and the exit event happen in
/// the reader thread when the PTY reaches EOF.
pub async fn terminal_kill(window_label: String, id: u64) -> Result<(), AppError> {
    crate::executor::spawn_blocking(move || {
        let mut map = terminals()
            .lock()
            .map_err(|e| AppError::Other(format!("terminals registry lock poisoned: {e}")))?;
        let slot = map
            .get(&id)
            .ok_or_else(|| AppError::NotFound(format!("terminal {id}")))?;
        slot.check_owner(&window_label)?;
        let slot = map
            .remove(&id)
            .expect("terminal existed while registry locked");
        slot.token.store(true, Ordering::Relaxed);
        drop(map);
        match slot.phase {
            TerminalPhase::Running(handle) => {
                (handle.shell.kill()).map_err(|e| AppError::Other(format!("pty kill failed: {e}")))
            }
            TerminalPhase::Reserved | TerminalPhase::Starting => Ok(()),
        }
    })
    .await?
}

/// Report whether a foreground command is running and the shell's last-known
/// cwd (issue #149). The frontend uses `busy` to decide between injecting a
/// `cd` now or queuing it, and `cwd` to skip redundant cd's (loop guard).
pub async fn terminal_status(window_label: String, id: u64) -> Result<TerminalStatus, AppError> {
    crate::executor::spawn_blocking(move || {
        let (master, pid, cwd) = running(id, &window_label, |handle| {
            (
                handle.master.clone(),
                handle.shell.pid,
                handle.shell_cwd.clone(),
            )
        })?;
        let master = master.lock().unwrap_or_else(|error| error.into_inner());
        Ok(TerminalStatus {
            busy: is_busy(master.as_ref(), pid),
            cwd,
        })
    })
    .await?
}

#[cfg(test)]
mod tests {
    /// A shell that reads no user startup files and caches nothing (#883).
    #[cfg(unix)]
    fn hermetic_shell() -> super::ShellLaunch {
        super::ShellLaunch {
            program: "/bin/sh".into(),
            cache_root: None,
        }
    }
    use super::*;
    #[cfg(unix)]
    use std::sync::mpsc;
    #[cfg(unix)]
    use std::time::Duration;

    fn reserve_started(label: &str) -> (u64, Arc<AtomicBool>) {
        let id = reserve_terminal(label).unwrap();
        let token = begin_terminal(id, label).unwrap();
        (id, token)
    }

    #[cfg(unix)]
    fn running_shell(id: u64) -> Arc<Shell> {
        let map = terminals()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let slot = map.get(&id).expect("terminal registered");
        let TerminalPhase::Running(handle) = &slot.phase else {
            panic!("terminal not running")
        };
        handle.shell.clone()
    }

    #[cfg(unix)]
    fn kill_test_terminal(id: u64) {
        let _ = running_shell(id).kill();
    }

    #[test]
    fn reservation_claim_is_atomic_and_window_owned() {
        let id = reserve_terminal("owner").unwrap();
        assert!(begin_terminal(id, "other-window").is_err());
        let token = begin_terminal(id, "owner").unwrap();
        assert!(begin_terminal(id, "owner").is_err());
        on_window_destroyed("owner");
        assert!(token.load(Ordering::Relaxed));
    }

    #[test]
    #[cfg(unix)]
    fn cancelled_startup_cannot_publish_a_late_pty() {
        let (id, token) = reserve_started("owner");
        token.store(true, Ordering::Relaxed);
        terminals()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&id);

        let result = spawn_shell_with(
            &hermetic_shell(),
            id,
            "owner".into(),
            token,
            None,
            80,
            24,
            |_| panic!("cancelled startup published output"),
            |_| panic!("cancelled startup published exit"),
            |_| panic!("cancelled startup published cwd"),
        );

        assert!(result.is_err());
        assert!(!terminals()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .contains_key(&id));
    }

    #[test]
    fn window_destruction_cancels_reserved_and_starting_slots_only_for_owner() {
        let reserved = reserve_terminal("closing").unwrap();
        let (starting, starting_token) = reserve_started("closing");
        let survivor = reserve_terminal("survivor").unwrap();

        on_window_destroyed("closing");

        let map = terminals()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        assert!(!map.contains_key(&reserved));
        assert!(!map.contains_key(&starting));
        assert!(starting_token.load(Ordering::Relaxed));
        assert!(map.contains_key(&survivor));
        drop(map);
        on_window_destroyed("survivor");
    }

    #[test]
    #[cfg(unix)]
    fn actual_child_kill_escalates_when_shell_ignores_hangup() {
        use std::io::BufRead;
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};

        let mut command = Command::new("/bin/sh");
        command
            .args([
                "-c",
                "trap '' HUP; (trap '' HUP; while :; do sleep 1; done) & echo ready; wait",
            ])
            .stdout(Stdio::piped());
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = command.spawn().unwrap();
        let mut ready = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut ready)
            .unwrap();
        assert_eq!(ready.trim(), "ready");

        let shell = Arc::new(Shell::of(&child));
        let waiting = shell.clone();
        let waiter = std::thread::spawn(move || waiting.wait(Box::new(child)));
        shell.kill().unwrap();
        let status = waiter.join().unwrap().unwrap();
        assert_ne!(status.exit_code(), 0);
    }

    #[test]
    #[cfg(unix)]
    fn a_shell_can_be_killed_while_a_thread_waits_for_it() {
        use std::io::BufRead;
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};

        let mut command = Command::new("/bin/sh");
        command
            .args([
                "-c",
                "echo ready; exec >/dev/null 2>&1; trap '' HUP; while :; do sleep 1; done",
            ])
            .stdout(Stdio::piped());
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = command.spawn().unwrap();
        let mut ready = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut ready)
            .unwrap();
        assert_eq!(ready.trim(), "ready");

        let shell = Arc::new(Shell::of(&child));
        let waiting = shell.clone();
        let (done_tx, done_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = waiting.wait(Box::new(child));
            let _ = done_tx.send(());
        });
        std::thread::sleep(Duration::from_millis(50));
        shell.kill().unwrap();
        assert!(done_rx.recv_timeout(Duration::from_secs(3)).is_ok());
    }

    /// How often the threads of terminal `id` have gone to sleep; `None` once
    /// one of them has ended.
    #[cfg(target_os = "linux")]
    fn sleeps(id: u64) -> Option<u64> {
        let names = [format!("term-out-{id}"), format!("term-exit-{id}")];
        let mut found = Vec::new();
        for task in std::fs::read_dir("/proc/self/task").unwrap().flatten() {
            let read = |file: &str| std::fs::read_to_string(task.path().join(file));
            let (Ok(name), Ok(status)) = (read("comm"), read("status")) else {
                continue;
            };
            if names.iter().any(|own| *own == name.trim_end()) {
                let line = status.lines().find_map(|line| {
                    line.strip_prefix("voluntary_ctxt_switches:")?
                        .trim()
                        .parse::<u64>()
                        .ok()
                });
                found.push(line.unwrap());
            }
        }
        (found.len() == names.len()).then(|| found.iter().sum())
    }

    /// #2605: a terminal nobody uses wakes nothing. Its threads used to look
    /// for output and the shell's end 70 times a second.
    #[test]
    #[cfg(target_os = "linux")]
    fn an_idle_terminal_sleeps() {
        const OWNER: &str = "idle-owner";
        let (output, heard) = mpsc::channel::<String>();
        let (id, token) = reserve_started(OWNER);
        let output = move |text| {
            let _ = output.send(text);
        };
        let shell = hermetic_shell();
        spawn_shell_with(
            &shell,
            id,
            OWNER.into(),
            token,
            None,
            80,
            24,
            output,
            |_| {},
            |_| {},
        )
        .unwrap();
        // Until the prompt is out and the shell waits for a line.
        while heard.recv_timeout(Duration::from_millis(500)).is_ok() {}
        let before = sleeps(id).expect("both threads run");
        std::thread::sleep(Duration::from_millis(1500));
        let woken = sleeps(id).expect("both threads run") - before;
        assert!(woken <= 2, "{woken} times in 1.5 s");
        on_window_destroyed(OWNER);
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while sleeps(id).is_some() {
            assert!(std::time::Instant::now() < deadline, "its threads end");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// #2605: closing a terminal ends its reader though a program that left
    /// the shell's group still holds the terminal open.
    #[test]
    #[cfg(target_os = "linux")]
    fn closing_a_terminal_ends_its_reader_while_a_program_holds_it() {
        const OWNER: &str = "held-owner";
        let (output, heard) = mpsc::channel::<String>();
        let (id, token) = reserve_started(OWNER);
        let output = move |text| {
            let _ = output.send(text);
        };
        let shell = hermetic_shell();
        spawn_shell_with(
            &shell,
            id,
            OWNER.into(),
            token,
            None,
            80,
            24,
            output,
            |_| {},
            |_| {},
        )
        .unwrap();
        let line = b"setsid sh -c 'trap \"\" HUP; echo he''ld; sleep 20' &\n";
        write_terminal(id, OWNER, 0, line.to_vec()).unwrap();
        let mut said = String::new();
        while !said.contains("held\r") {
            said += &heard.recv_timeout(Duration::from_secs(10)).expect(&said);
        }
        on_window_destroyed(OWNER);
        // The reader owns the sender, so its end closes the channel.
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            match heard.recv_timeout(Duration::from_millis(50)) {
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                _ => assert!(std::time::Instant::now() < deadline, "the reader ends"),
            }
        }
    }

    #[test]
    #[cfg(unix)]
    fn window_teardown_releases_pty_while_foreground_job_ignores_hangup() {
        let (id, token) = reserve_started("job-control-owner");
        spawn_shell_with(
            &hermetic_shell(),
            id,
            "job-control-owner".into(),
            token,
            None,
            80,
            24,
            |_| {},
            |_| {},
            |_| {},
        )
        .unwrap();
        let (master, shell_pid) = running(id, "job-control-owner", |handle| {
            (handle.master.clone(), handle.shell.pid.unwrap())
        })
        .unwrap();
        write_terminal(
            id,
            "job-control-owner",
            0,
            b"sh -c 'trap \"\" HUP; while :; do sleep 1; done'\n".to_vec(),
        )
        .unwrap();

        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let foreground_group = loop {
            let master = master.lock().unwrap();
            let foreground = unsafe { libc::tcgetpgrp(master.as_raw_fd().unwrap()) };
            drop(master);
            if foreground > 0 && foreground as u32 != shell_pid {
                break foreground;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "foreground job never started"
            );
            std::thread::sleep(Duration::from_millis(20));
        };

        on_window_destroyed("job-control-owner");
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while terminals().lock().unwrap().contains_key(&id) {
            assert!(
                std::time::Instant::now() < deadline,
                "owned shell was not reaped"
            );
            std::thread::sleep(Duration::from_millis(20));
        }

        // Descendant process-tree policy is intentionally separate from PTY
        // ownership. Clean the hostile fixture's distinct job-control group.
        unsafe { libc::kill(-foreground_group, libc::SIGKILL) };
    }

    /// Collects one hermetic shell's output until a marker appears.
    #[cfg(unix)]
    struct Transcript {
        output: mpsc::Receiver<String>,
        text: String,
    }

    #[cfg(unix)]
    impl Transcript {
        fn expect(&mut self, marker: &str) {
            let deadline = std::time::Instant::now() + Duration::from_secs(15);
            while !self.text.contains(marker) {
                let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                assert!(
                    !remaining.is_zero(),
                    "the shell never printed {marker:?}; output so far: {:?}",
                    self.text
                );
                if let Ok(chunk) = self
                    .output
                    .recv_timeout(remaining.min(Duration::from_millis(100)))
                {
                    self.text.push_str(&chunk);
                }
            }
        }
    }

    /// Spawn the hermetic shell for an already-begun terminal.
    #[cfg(unix)]
    fn spawn_hermetic(id: u64, owner: &str, token: Arc<AtomicBool>) -> Transcript {
        let (output_tx, output) = mpsc::channel::<String>();
        spawn_shell_with(
            &hermetic_shell(),
            id,
            owner.into(),
            token,
            None,
            200,
            24,
            move |chunk| {
                let _ = output_tx.send(chunk);
            },
            |_| {},
            |_| {},
        )
        .expect("spawn the hermetic shell");
        Transcript {
            output,
            text: String::new(),
        }
    }

    #[cfg(unix)]
    struct DestroyOnDrop(&'static str);

    #[cfg(unix)]
    impl Drop for DestroyOnDrop {
        fn drop(&mut self) {
            on_window_destroyed(self.0);
        }
    }

    /// #882: keystrokes typed while the shell is still starting are queued,
    /// then run by the shell ahead of anything written after it started.
    /// Each marker is printed only when the shell evaluates the command, never
    /// by the terminal echoing the typed line.
    #[test]
    #[cfg(unix)]
    fn typeahead_before_the_shell_starts_runs_first_once_it_does() {
        const OWNER: &str = "typeahead";
        let _cleanup = DestroyOnDrop(OWNER);
        let id = reserve_terminal(OWNER).unwrap();
        // Reserved: the frontend has an id but has not asked for a shell yet.
        write_terminal(id, OWNER, 0, b"printf 'TA:%s:' ".to_vec()).unwrap();
        let token = begin_terminal(id, OWNER).unwrap();
        // Starting: the PTY is being prepared.
        write_terminal(id, OWNER, 1, b"ahead; printf 'first\\n'\n".to_vec()).unwrap();
        let mut transcript = spawn_hermetic(id, OWNER, token);
        write_terminal(id, OWNER, 2, b"printf 'AFTER:%s\\n' start\n".to_vec()).unwrap();
        transcript.expect("AFTER:start");
        let typeahead = transcript
            .text
            .find("TA:ahead:first")
            .expect("the typeahead ran");
        assert!(typeahead < transcript.text.find("AFTER:start").unwrap());
    }

    /// #882: typeahead that overflows the bound is discarded whole, so the
    /// user's first Enter after the start cannot run a partial command that
    /// was held before the overflow.
    #[test]
    #[cfg(unix)]
    fn overflowed_typeahead_leaves_nothing_for_the_first_enter_to_run() {
        const OWNER: &str = "typeahead-overflow";
        let _cleanup = DestroyOnDrop(OWNER);
        let (id, token) = reserve_started(OWNER);
        write_terminal(id, OWNER, 0, b"printf 'HELD:%s' ran".to_vec()).unwrap();
        let receipt = write_terminal(id, OWNER, 1, vec![b'x'; input::TYPEAHEAD_LIMIT]).unwrap();
        assert!(receipt.dropped_bytes() > input::TYPEAHEAD_LIMIT);
        let mut transcript = spawn_hermetic(id, OWNER, token);
        write_terminal(id, OWNER, 2, b"\n".to_vec()).unwrap();
        write_terminal(id, OWNER, 3, b"printf 'END:%s\\n' marker\n".to_vec()).unwrap();
        transcript.expect("END:marker");
        assert!(
            !transcript.text.contains("HELD"),
            "pre-start input reached the shell: {:?}",
            transcript.text
        );
    }

    /// #882: ordering is the backend's guarantee, not the caller's. Every
    /// character is its own write from its own thread, released together, and
    /// the shell still receives the sequence-number order.
    #[test]
    #[cfg(unix)]
    fn concurrent_writes_reach_the_shell_in_sequence_order() {
        const OWNER: &str = "concurrent-writes";
        let _cleanup = DestroyOnDrop(OWNER);
        let (id, token) = reserve_started(OWNER);
        let mut transcript = spawn_hermetic(id, OWNER, token);
        let alphabet = "abcdefghijklmnopqrstuvwxyz0123456789";
        let mut chunks = vec!["printf 'ORD:%s\\n' ".to_string()];
        chunks.extend(alphabet.chars().map(String::from));
        chunks.push("\n".into());
        let barrier = Arc::new(std::sync::Barrier::new(chunks.len()));
        let writers: Vec<_> = chunks
            .into_iter()
            .enumerate()
            .rev()
            .map(|(seq, chunk)| {
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    write_terminal(id, OWNER, seq as u64, chunk.into_bytes()).unwrap();
                })
            })
            .collect();
        for writer in writers {
            writer.join().unwrap();
        }
        transcript.expect(&format!("ORD:{alphabet}"));
    }

    /// #882: a caller may retry a write whose reply it lost; the shell runs
    /// it once.
    #[test]
    #[cfg(unix)]
    fn a_retried_write_runs_once() {
        const OWNER: &str = "retried-write";
        let _cleanup = DestroyOnDrop(OWNER);
        let (id, token) = reserve_started(OWNER);
        let mut transcript = spawn_hermetic(id, OWNER, token);
        let command = b"printf 'DUP:%s\\n' once\n".to_vec();
        write_terminal(id, OWNER, 0, command.clone()).unwrap();
        assert!(write_terminal(id, OWNER, 0, command).unwrap().duplicate());
        write_terminal(id, OWNER, 1, b"printf 'END:%s\\n' marker\n".to_vec()).unwrap();
        transcript.expect("END:marker");
        assert_eq!(transcript.text.matches("DUP:once").count(), 1);
    }

    /// #882: closing a terminal ends its input stream. Input addressed to it
    /// is refused rather than delivered to whatever shell replaces it, and a
    /// replacement starts its own stream at write 0.
    #[test]
    #[cfg(unix)]
    fn a_closed_terminal_refuses_input_and_its_successor_starts_clean() {
        const OWNER: &str = "restart";
        let _cleanup = DestroyOnDrop(OWNER);
        let (first, token) = reserve_started(OWNER);
        let mut transcript = spawn_hermetic(first, OWNER, token);
        write_terminal(first, OWNER, 0, b"printf 'ONE:%s\\n' up\n".to_vec()).unwrap();
        transcript.expect("ONE:up");
        // A still-pending reservation holding typeahead dies with it too.
        let pending = reserve_terminal(OWNER).unwrap();
        write_terminal(pending, OWNER, 0, b"printf 'STALE\\n'\n".to_vec()).unwrap();

        on_window_destroyed(OWNER);
        assert!(
            write_terminal(first, OWNER, 1, b"printf 'LATE\\n'\n".to_vec()).is_err(),
            "a closing terminal refuses input"
        );
        assert!(write_terminal(pending, OWNER, 1, b"x".to_vec()).is_err());

        let (second, token) = reserve_started(OWNER);
        let mut successor = spawn_hermetic(second, OWNER, token);
        write_terminal(second, OWNER, 0, b"printf 'TWO:%s\\n' fresh\n".to_vec()).unwrap();
        successor.expect("TWO:fresh");
    }

    #[test]
    fn shells_classify_into_dialect_families() {
        assert_eq!(classify_shell(r"C:\Windows\system32\cmd.exe"), "cmd");
        assert_eq!(
            classify_shell(r"C:\...\WindowsPowerShell\v1.0\powershell.exe"),
            "powershell"
        );
        assert_eq!(classify_shell("pwsh.exe"), "powershell");
        assert_eq!(classify_shell("/bin/zsh"), "posix");
        assert_eq!(classify_shell("/usr/bin/fish"), "posix");
        assert_eq!(classify_shell(""), "posix");
    }

    // parse_wsl_unc's tests live with it in crate::wsl.

    #[test]
    fn utf8_splitter_passes_complete_text_through() {
        let mut pending = "hello".as_bytes().to_vec();
        assert_eq!(take_valid_utf8(&mut pending), "hello");
        assert!(pending.is_empty());
    }

    #[test]
    fn utf8_splitter_holds_back_incomplete_multibyte_suffix() {
        // "héllo" cut mid-'é' (0xC3 0xA9): first chunk ends after 0xC3.
        let bytes = "héllo".as_bytes();
        let mut pending = bytes[..2].to_vec(); // "h" + first byte of é
        assert_eq!(take_valid_utf8(&mut pending), "h");
        assert_eq!(pending, vec![bytes[1]]); // é's first byte retained

        pending.extend_from_slice(&bytes[2..]);
        assert_eq!(take_valid_utf8(&mut pending), "éllo");
        assert!(pending.is_empty());
    }

    #[test]
    fn utf8_splitter_replaces_invalid_bytes_instead_of_stalling() {
        let mut pending = vec![b'a', 0xFF, b'b'];
        assert_eq!(take_valid_utf8(&mut pending), "a\u{FFFD}b");
        assert!(pending.is_empty());
    }

    #[test]
    fn utf8_splitter_handles_empty_input() {
        let mut pending = Vec::new();
        assert_eq!(take_valid_utf8(&mut pending), "");
    }

    /// End-to-end PTY behavior: a real shell spawns in the requested cwd,
    /// echoes what we write, and exits — exercising spawn/write/kill and the
    /// reader thread's registry cleanup. Unix-only in CI terms (Windows CI
    /// covers this path via the e2e-tauri suite).
    #[test]
    #[cfg(unix)]
    fn pty_shell_runs_in_cwd_and_emits_output() {
        // Hang guards only: a loaded CI host can starve the shell and reader
        // threads well past 10s, and a guard that fires early reports a miss.
        const HANG_GUARD: Duration = Duration::from_secs(30);
        let _cleanup = DestroyOnDrop("test-window");
        let dir = tempfile::tempdir().unwrap();
        let canonical = dir.path().canonicalize().unwrap();
        let (tx, rx) = mpsc::channel::<String>();
        let (exit_tx, exit_rx) = mpsc::channel::<Option<u32>>();
        let (pty_tx, pty_rx) = mpsc::channel::<String>();
        let (ready_tx, ready_rx) = mpsc::channel::<()>();
        // Delay only test-side delivery until exit. Blocking the production
        // reader itself can fill the PTY buffer and prevent the shell exiting.
        let (release_output, output_gate) = mpsc::channel::<()>();
        let forwarder = std::thread::spawn(move || {
            if output_gate.recv().is_ok() {
                for chunk in pty_rx {
                    if tx.send(chunk).is_err() {
                        break;
                    }
                }
            }
        });

        let (id, token) = reserve_started("test-window");
        let id = spawn_shell_with(
            &hermetic_shell(),
            id,
            "test-window".into(),
            token,
            Some(canonical.to_string_lossy().into_owned()),
            80,
            24,
            move |chunk| {
                let _ = ready_tx.send(());
                let _ = pty_tx.send(chunk);
            },
            move |code| {
                let _ = exit_tx.send(code);
            },
            |_| {},
        )
        .expect("spawn failed")
        .id;

        // This test covers cwd/output/exit, not startup typeahead. Wait for the
        // shell's initial output before sending input to its interactive prompt.
        ready_rx
            .recv_timeout(HANG_GUARD)
            .expect("shell never produced initial output");
        drop(ready_rx);

        // Exceed a PTY buffer so a blocked output reader prevents shell exit
        // even on platforms that can exit with a short final output pending.
        write_terminal(
            id,
            "test-window",
            0,
            b"printf '%65536s\\n' ''; pwd && exit\n".to_vec(),
        )
        .unwrap();

        let exited = exit_rx
            .recv_timeout(HANG_GUARD)
            .expect("shell never exited");
        release_output.send(()).unwrap();

        // Reaping the child does not join its independent output reader.
        // Wait for that reader's channel to close, rather than draining only
        // the chunks that happened to arrive before the exit notification.
        let mut output = String::new();
        let deadline = std::time::Instant::now() + HANG_GUARD;
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            match rx.recv_timeout(remaining) {
                Ok(chunk) => output.push_str(&chunk),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    panic!("PTY output never finished; output: {output}");
                }
            }
        }
        forwarder.join().expect("output forwarder panicked");

        assert!(
            output.contains(&" ".repeat(65536)),
            "the large output payload should be delivered completely"
        );
        assert!(
            output.contains(&*canonical.to_string_lossy()),
            "pwd output should contain the spawn cwd; got: {output}"
        );
        assert_eq!(exited, Some(0), "pwd and shell exit should succeed");
        assert!(
            !terminals()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(&id),
            "registry entry should be removed after exit"
        );
    }

    /// W5.1 (#798): one complete lifecycle of the production PTY backend on
    /// every Unix, macOS included. Input goes through `terminal_write`'s path
    /// and the resize through `terminal_resize`'s; the shell itself reports
    /// both. Each marker is printed only when the shell evaluates the command,
    /// never by the terminal echoing the typed line.
    #[test]
    #[cfg(unix)]
    fn pty_round_trips_input_resizes_and_reaps_the_shell() {
        const OWNER: &str = "pty-lifecycle";
        struct Cleanup;
        impl Drop for Cleanup {
            fn drop(&mut self) {
                on_window_destroyed(OWNER);
            }
        }
        let _cleanup = Cleanup;
        let (output_tx, output_rx) = mpsc::channel::<String>();
        let (exit_tx, exit_rx) = mpsc::channel::<Option<u32>>();
        let (id, token) = reserve_started(OWNER);
        spawn_shell_with(
            &hermetic_shell(),
            id,
            OWNER.into(),
            token,
            None,
            80,
            24,
            move |chunk| {
                let _ = output_tx.send(chunk);
            },
            move |code| {
                let _ = exit_tx.send(code);
            },
            |_| {},
        )
        .expect("spawn the user's shell in a PTY");
        let pid = running(id, OWNER, |handle| handle.shell.pid)
            .unwrap()
            .expect("the PTY reports its shell's pid") as libc::pid_t;

        let mut transcript = String::new();
        // Markers match in order: each search starts after the previous match.
        let mut seen = 0;
        let mut expect_output = |marker: &str| {
            let deadline = std::time::Instant::now() + Duration::from_secs(15);
            loop {
                if let Some(at) = transcript[seen..].find(marker) {
                    seen += at + marker.len();
                    break;
                }
                let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                assert!(
                    !remaining.is_zero(),
                    "the shell never printed {marker:?}; output so far: {transcript:?}"
                );
                if let Ok(chunk) = output_rx.recv_timeout(remaining.min(Duration::from_millis(100)))
                {
                    transcript.push_str(&chunk);
                }
            }
        };

        let command = b"PS1='READY> '; printf 'RT:%s:%s\\n' round trip\n";
        write_terminal(id, OWNER, 0, command.to_vec()).unwrap();
        expect_output("RT:round:trip");

        // Each write prints its own marker, so a repeated or lost write cannot
        // pass for a stale size (#929).
        write_terminal(id, OWNER, 1, b"stty size | sed 's/^/SIZE1=/'\n".to_vec()).unwrap();
        expect_output("SIZE1=24 80");
        // Resize at the next prompt. Readline writes back the size it read
        // while preparing each line (TIOCGWINSZ, then TIOCSWINSZ), so a resize
        // between the two is lost to the stale size, in any terminal (#929).
        expect_output("READY> ");
        assert!(
            resize_terminal(id, "another-window", 100, 30).is_err(),
            "only the owning window may resize its terminal"
        );
        resize_terminal(id, OWNER, 132, 40).unwrap();
        write_terminal(id, OWNER, 2, b"stty size | sed 's/^/SIZE2=/'\n".to_vec()).unwrap();
        expect_output("SIZE2=40 132");

        write_terminal(id, OWNER, 3, b"exit 7\n".to_vec()).unwrap();
        let status = exit_rx
            .recv_timeout(Duration::from_secs(15))
            .expect("the shell's exit is observed");
        assert_eq!(status, Some(7), "the reaped child's own exit status");
        assert!(
            !terminals()
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .contains_key(&id),
            "a reaped terminal leaves the registry"
        );
        // A zombie still accepts signal 0; only a waited-for child is gone.
        let probe = unsafe { libc::kill(pid, 0) };
        assert_eq!(
            (probe, std::io::Error::last_os_error().raw_os_error()),
            (-1, Some(libc::ESRCH)),
            "the shell {pid} was not reaped"
        );
    }

    #[test]
    #[cfg(unix)]
    fn on_window_destroyed_kills_only_that_windows_terminals() {
        let (exit_tx_a, _exit_rx_a) = mpsc::channel::<Option<u32>>();
        let (exit_tx_b, exit_rx_b) = mpsc::channel::<Option<u32>>();

        let (a_id, a_token) = reserve_started("win-a");
        let _a = spawn_shell_with(
            &hermetic_shell(),
            a_id,
            "win-a".into(),
            a_token,
            None,
            80,
            24,
            |_| {},
            move |c| {
                let _ = exit_tx_a.send(c);
            },
            |_| {},
        )
        .unwrap();
        let (b_id, b_token) = reserve_started("win-b");
        let b = spawn_shell_with(
            &hermetic_shell(),
            b_id,
            "win-b".into(),
            b_token,
            None,
            80,
            24,
            |_| {},
            move |c| {
                let _ = exit_tx_b.send(c);
            },
            |_| {},
        )
        .unwrap();

        on_window_destroyed("win-a");

        // win-a's shell is retained until its reader reaps it, then removed.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while terminals()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .contains_key(&_a.id)
        {
            assert!(
                std::time::Instant::now() < deadline,
                "window-a terminal was not reaped after on_window_destroyed"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        // …while win-b's stays alive (no exit within a grace window).
        assert!(
            exit_rx_b.recv_timeout(Duration::from_millis(500)).is_err(),
            "window-b terminal must survive"
        );

        // Cleanup.
        kill_test_terminal(b.id);
        let _ = exit_rx_b.recv_timeout(Duration::from_secs(10));
    }

    // ─── OSC 7 scanner ───────────────────────────────────────────────────────

    /// Build an OSC 7 sequence for `path` with the given terminator.
    fn osc7(path: &str, term: &str) -> String {
        format!("\x1b]7;file://host{path}{term}")
    }

    #[test]
    fn osc7_parses_complete_sequence_with_bel() {
        let mut s = Osc7Scanner::new();
        assert_eq!(s.push(&osc7("/home/user", "\x07")), vec!["/home/user"]);
        assert!(s.carry.is_empty());
    }

    #[test]
    fn osc7_parses_complete_sequence_with_st() {
        let mut s = Osc7Scanner::new();
        assert_eq!(s.push(&osc7("/var/log", "\x1b\\")), vec!["/var/log"]);
    }

    #[test]
    fn osc7_percent_decodes_path() {
        let mut s = Osc7Scanner::new();
        // "/my dir/café" → spaces and UTF-8 percent-encoded.
        let seq = osc7("/my%20dir/caf%C3%A9", "\x07");
        assert_eq!(s.push(&seq), vec!["/my dir/café"]);
    }

    #[test]
    fn osc7_ignores_host_part() {
        let mut s = Osc7Scanner::new();
        // Empty host (file:///path) and named host both yield the same path.
        assert_eq!(s.push("\x1b]7;file:///tmp\x07"), vec!["/tmp"]);
        assert_eq!(s.push("\x1b]7;file://myhost/tmp\x07"), vec!["/tmp"]);
    }

    #[test]
    fn osc7_handles_split_at_every_internal_boundary() {
        let seq = osc7("/home/user/project", "\x1b\\");
        for cut in 1..seq.len() {
            // Only split on char boundaries (the sequence is ASCII here).
            if !seq.is_char_boundary(cut) {
                continue;
            }
            let mut s = Osc7Scanner::new();
            let mut got = s.push(&seq[..cut]);
            got.extend(s.push(&seq[cut..]));
            assert_eq!(got, vec!["/home/user/project"], "split at byte {cut}");
        }
    }

    #[test]
    fn osc7_extracts_multiple_sequences_in_one_chunk() {
        let mut s = Osc7Scanner::new();
        let chunk = format!("{}{}", osc7("/a", "\x07"), osc7("/b", "\x1b\\"));
        assert_eq!(s.push(&chunk), vec!["/a", "/b"]);
    }

    #[test]
    fn osc7_preserves_interleaved_normal_output() {
        let mut s = Osc7Scanner::new();
        // Normal text around and between sequences must not corrupt parsing,
        // and text-only chunks yield nothing.
        assert_eq!(s.push("hello world\n"), Vec::<String>::new());
        let chunk = format!("prompt$ {}output line\n", osc7("/work", "\x07"));
        assert_eq!(s.push(&chunk), vec!["/work"]);
    }

    #[test]
    fn osc7_oversized_unterminated_carry_does_not_stall() {
        let mut s = Osc7Scanner::new();
        // An OSC 7 that opens but never terminates, longer than the carry cap:
        // the carry must be dropped rather than grow forever.
        let garbage = format!("\x1b]7;file://host/{}", "x".repeat(OSC7_MAX_CARRY + 100));
        assert_eq!(s.push(&garbage), Vec::<String>::new());
        assert!(s.carry.is_empty(), "oversized carry should be discarded");
        // The scanner still works afterwards.
        assert_eq!(s.push(&osc7("/recovered", "\x07")), vec!["/recovered"]);
    }

    #[test]
    fn osc7_unterminated_within_cap_is_carried_and_completed_later() {
        let mut s = Osc7Scanner::new();
        assert_eq!(s.push("\x1b]7;file://host/partial"), Vec::<String>::new());
        assert!(!s.carry.is_empty());
        assert_eq!(s.push("/more\x07"), vec!["/partial/more"]);
    }

    #[test]
    fn osc7_fresh_introducer_implicitly_terminates_previous_in_one_chunk() {
        let mut s = Osc7Scanner::new();
        // An unterminated OSC 7 followed immediately by a complete one: the
        // fresh `ESC ]` implicitly ends the first (discarding it), so only the
        // second sequence's cwd is parsed — it must win.
        let chunk = format!("\x1b]7;file://host/first{}", osc7("/second", "\x07"));
        assert_eq!(s.push(&chunk), vec!["/second"]);
        assert!(s.carry.is_empty());
    }

    #[test]
    fn osc7_fresh_introducer_across_chunks_discards_stale_and_parses_new() {
        let mut s = Osc7Scanner::new();
        // First chunk opens an OSC 7 that never terminates (carried over).
        assert_eq!(s.push("\x1b]7;file://host/stale"), Vec::<String>::new());
        assert!(!s.carry.is_empty());
        // A brand-new OSC 7 arrives next chunk; the stale carried fragment must
        // be discarded and the new one parsed.
        assert_eq!(s.push(&osc7("/fresh", "\x07")), vec!["/fresh"]);
        assert!(s.carry.is_empty());
    }

    #[test]
    fn osc7_oversized_sequence_followed_by_fresh_one_recovers() {
        let mut s = Osc7Scanner::new();
        // A very long unterminated OSC 7 followed by a complete one in the same
        // chunk: the fresh introducer implicitly terminates the oversized one,
        // so `/after` is parsed and nothing is carried.
        let big = "y".repeat(OSC7_MAX_CARRY + 10);
        let chunk = format!("\x1b]7;file://host/{big}{}", osc7("/after", "\x07"));
        assert_eq!(s.push(&chunk), vec!["/after"]);
        assert!(s.carry.is_empty());
    }

    /// Terminal spawns overlap (several panels, restored sessions, a second
    /// window, or this test suite beside the installed app). A zsh starting
    /// during another spawn's install must still find every startup file
    /// whole (#779). An editor keeps replacing `.zshrc` so the installers
    /// also repair it concurrently.
    #[test]
    #[cfg(unix)]
    fn stale_zsh_shims_are_pruned_but_current_and_recent_ones_stay() {
        use std::time::SystemTime;
        let root = tempfile::tempdir().unwrap();
        let parent = root.path().join("tauri-explorer");
        let stale = parent.join("zsh-shim-0000000000000000");
        let recent = parent.join("zsh-shim-1111111111111111");
        let unrelated = parent.join("thumbnails");
        for dir in [&stale, &recent, &unrelated] {
            std::fs::create_dir_all(dir.join("child")).unwrap();
        }
        let age = |dir: &std::path::Path, by: Duration| {
            std::fs::File::open(dir)
                .unwrap()
                .set_modified(SystemTime::now() - by)
                .unwrap();
        };
        age(&stale, ZSH_SHIM_RETENTION + Duration::from_secs(60));
        age(&unrelated, ZSH_SHIM_RETENTION * 2);

        let current = ensure_zsh_shim(root.path()).unwrap();

        assert!(
            current.join(".zshrc").is_file(),
            "the current shim is installed"
        );
        assert!(
            !stale.exists(),
            "a superseded shim past retention is removed"
        );
        assert!(
            recent.exists(),
            "a recently used shim may still serve a running shell"
        );
        assert!(unrelated.exists(), "only zsh-shim-* siblings are pruned");

        // An old current shim is never pruned by its own installation.
        age(&current, ZSH_SHIM_RETENTION * 2);
        assert_eq!(ensure_zsh_shim(root.path()).unwrap(), current);
        assert!(current.join(".zshrc").is_file());
    }

    #[test]
    #[cfg(unix)]
    fn concurrent_shim_installs_never_hide_a_startup_file() {
        const EDITED: &str = "# edited outside the app\n";
        let root = tempfile::tempdir().unwrap();
        let shim = ensure_zsh_shim(root.path()).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let installers: Vec<_> = (0..4)
            .map(|_| {
                let root = root.path().to_path_buf();
                let stop = Arc::clone(&stop);
                let expected = shim.clone();
                std::thread::spawn(move || {
                    let mut errors = Vec::new();
                    while !stop.load(Ordering::Relaxed) {
                        match ensure_zsh_shim(&root) {
                            Ok(installed) if installed == expected => {}
                            Ok(other) => errors.push(format!("installed at {other:?}")),
                            Err(error) => errors.push(error.to_string()),
                        }
                    }
                    errors
                })
            })
            .collect();
        let editor = {
            let shim = shim.clone();
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                let staged = shim.parent().unwrap().join("edited-zshrc");
                while !stop.load(Ordering::Relaxed) {
                    std::fs::write(&staged, EDITED).unwrap();
                    std::fs::rename(&staged, shim.join(".zshrc")).unwrap();
                }
            })
        };

        // Read until this reader has overlapped many repairs of the edited
        // file, not for a fixed count: with few CPUs a fixed pass count can
        // finish before any installer has repaired anything.
        const REPAIRS: usize = 100;
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        let mut unreadable = Vec::new();
        let (mut repairs, mut saw_edit) = (0, false);
        while repairs < REPAIRS && std::time::Instant::now() < deadline {
            for (name, body) in zsh_shim_files() {
                match std::fs::read_to_string(shim.join(name)) {
                    Ok(read) if read == body => {
                        if name == ".zshrc" && std::mem::take(&mut saw_edit) {
                            repairs += 1;
                        }
                    }
                    Ok(read) if name == ".zshrc" && read == EDITED => saw_edit = true,
                    Ok(read) => {
                        unreadable.push(format!("{name}: {} of {} bytes", read.len(), body.len()))
                    }
                    Err(error) => unreadable.push(format!("{name}: {error}")),
                }
            }
        }
        stop.store(true, Ordering::Relaxed);
        editor.join().unwrap();
        let install_errors: Vec<String> = installers
            .into_iter()
            .flat_map(|installer| installer.join().unwrap())
            .collect();

        assert!(
            repairs >= REPAIRS,
            "the reader overlapped only {repairs} repairs"
        );
        assert!(
            unreadable.is_empty(),
            "{} startup-file reads failed, e.g. {:?}",
            unreadable.len(),
            &unreadable[..unreadable.len().min(5)]
        );
        assert!(
            install_errors.is_empty(),
            "{} installs failed, e.g. {:?}",
            install_errors.len(),
            &install_errors[..install_errors.len().min(5)]
        );
        assert_eq!(ensure_zsh_shim(root.path()).unwrap(), shim);
        let mode = |path: &std::path::Path| {
            std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(path).unwrap().permissions())
        };
        let plain = root.path().join("plain");
        std::fs::write(&plain, "").unwrap();
        let reference = mode(&plain);
        for (name, body) in zsh_shim_files() {
            assert_eq!(
                std::fs::read_to_string(shim.join(name)).unwrap(),
                body,
                "{name}"
            );
            // Readable by group and others exactly as a plain `fs::write`
            // file is under this umask.
            assert_eq!(
                mode(&shim.join(name)) & 0o044,
                reference & 0o044,
                "{name} mode"
            );
        }
        let mut names: Vec<_> = std::fs::read_dir(&shim)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [".zlogin", ".zprofile", ".zshenv", ".zshrc"],
            "the shim holds only its startup files"
        );
    }

    // ─── zsh shim contents ───────────────────────────────────────────────────

    #[test]
    #[cfg(unix)]
    fn zsh_shim_files_cover_all_startup_files_and_emit_osc7() {
        let files = zsh_shim_files();
        let names: Vec<&str> = files.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, [".zshenv", ".zprofile", ".zshrc", ".zlogin"]);

        for (name, body) in &files {
            // Each shim sources the user's equivalent and restores the shim dir.
            assert!(
                body.contains(&format!("$USER_ZDOTDIR/{name}")),
                "{name} sources user file"
            );
            assert!(
                body.contains("_TE_SHIM_ZDOTDIR"),
                "{name} restores shim dir"
            );
        }

        let zshrc = &files[2].1;
        assert!(
            zshrc.contains("_tauri_explorer_osc7"),
            "zshrc adds the OSC 7 hook"
        );
        assert!(
            zshrc.contains("add-zsh-hook chpwd"),
            "zshrc registers a chpwd hook"
        );
        assert!(
            zshrc.contains("file://"),
            "zshrc emits an OSC 7 file:// sequence"
        );
    }

    #[test]
    #[cfg(unix)]
    fn zsh_shim_restores_user_history_path_before_user_zshrc() {
        if std::process::Command::new("zsh")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let user = root.path().join("user");
        std::fs::create_dir(&user).unwrap();
        let shim = ensure_zsh_shim(root.path()).unwrap();
        let run = |user_env: &str, user_profile: &str, user_rc: &str, login: bool| {
            std::fs::write(user.join(".zshenv"), user_env).unwrap();
            std::fs::write(user.join(".zprofile"), user_profile).unwrap();
            std::fs::write(user.join(".zshrc"), user_rc).unwrap();
            let mut command = std::process::Command::new("zsh");
            if login {
                command.arg("-l");
            }
            let output = command
                .args(["-i", "-c", "HISTSIZE=100; SAVEHIST=100; print -s -- alpha-history-proof; fc -W; print -r -- HISTFILE=$HISTFILE"])
                .env("HOME", &user)
                .env("ZDOTDIR", &shim)
                .env("_TE_ORIG_ZDOTDIR", &user)
                .env("_TE_SHIM_ZDOTDIR", &shim)
                // macOS /etc/zshrc derives this from the temporary ZDOTDIR.
                .env("HISTFILE", shim.join(".zsh_history"))
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        assert!(run("", "", "", false)
            .contains(&format!("HISTFILE={}", user.join(".zsh_history").display())));
        assert!(
            run("", "", "HISTFILE=$HOME/custom-history\n", false).contains(&format!(
                "HISTFILE={}",
                user.join("custom-history").display()
            ))
        );
        assert!(run("HISTFILE=$HOME/from-zshenv\n", "", "", false)
            .contains(&format!("HISTFILE={}", user.join("from-zshenv").display())));
        assert!(
            run("", "HISTFILE=$HOME/from-zprofile\n", "", true).contains(&format!(
                "HISTFILE={}",
                user.join("from-zprofile").display()
            ))
        );
        for name in [
            ".zsh_history",
            "custom-history",
            "from-zshenv",
            "from-zprofile",
        ] {
            let saved = std::fs::read_to_string(user.join(name)).unwrap();
            assert!(
                saved.contains("alpha-history-proof"),
                "{name} did not save history"
            );
        }
    }

    // ─── busy detection ──────────────────────────────────────────────────────

    /// A real shell reports idle at its prompt, busy while a foreground command
    /// runs, then idle again once it finishes — the signal `terminal_status`
    /// exposes for queued-cd logic.
    #[test]
    #[cfg(unix)]
    fn busy_detection_tracks_foreground_command() {
        let (exit_tx, _exit_rx) = mpsc::channel::<Option<u32>>();
        let (id, token) = reserve_started("busy-test");
        let id = spawn_shell_with(
            &hermetic_shell(),
            id,
            "busy-test".into(),
            token,
            None,
            80,
            24,
            |_| {},
            move |c| {
                let _ = exit_tx.send(c);
            },
            |_| {},
        )
        .expect("spawn failed")
        .id;

        let busy_now = || {
            let map = terminals().lock().unwrap_or_else(|e| e.into_inner());
            let slot = map.get(&id).expect("registered");
            let TerminalPhase::Running(handle) = &slot.phase else {
                panic!("not running")
            };
            let master = handle.master.lock().unwrap();
            is_busy(master.as_ref(), handle.shell.pid)
        };

        // Let the shell reach its prompt.
        let idle_deadline = std::time::Instant::now() + Duration::from_secs(5);
        while busy_now() {
            assert!(
                std::time::Instant::now() < idle_deadline,
                "shell never became idle"
            );
            std::thread::sleep(Duration::from_millis(50));
        }

        // Start a foreground command.
        write_terminal(id, "busy-test", 0, b"sleep 2\n".to_vec()).unwrap();

        // Poll until busy is observed.
        let busy_deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if busy_now() {
                break;
            }
            assert!(
                std::time::Instant::now() < busy_deadline,
                "sleep never registered as busy"
            );
            std::thread::sleep(Duration::from_millis(20));
        }

        // …and idle again after it finishes.
        let done_deadline = std::time::Instant::now() + Duration::from_secs(6);
        while busy_now() {
            assert!(
                std::time::Instant::now() < done_deadline,
                "shell stayed busy after sleep"
            );
            std::thread::sleep(Duration::from_millis(50));
        }

        kill_test_terminal(id);
    }

    /// If `zsh` is installed, spawning through `spawn_shell` should produce an
    /// OSC 7 sequence in output within a short window (the shim's startup hook).
    #[test]
    #[cfg(unix)]
    fn zsh_shim_emits_osc7_on_startup() {
        // Skip when zsh isn't available on the test machine.
        let has_zsh = std::process::Command::new("which")
            .arg("zsh")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !has_zsh {
            eprintln!("skipping zsh_shim_emits_osc7_on_startup: zsh not installed");
            return;
        }

        // Spawn zsh explicitly with a private shim cache: no process-wide
        // $SHELL mutation and no writes to the developer's cache (#883).
        let cache = tempfile::tempdir().unwrap();

        let dir = tempfile::tempdir().unwrap();
        let canonical = dir.path().canonicalize().unwrap();
        let (tx, rx) = mpsc::channel::<String>();
        let (cwd_tx, cwd_rx) = mpsc::channel::<String>();
        let (id, token) = reserve_started("zsh-osc7");
        let info = spawn_shell_with(
            &ShellLaunch {
                program: "zsh".into(),
                cache_root: Some(cache.path().to_path_buf()),
            },
            id,
            "zsh-osc7".into(),
            token,
            Some(canonical.to_string_lossy().into_owned()),
            80,
            24,
            move |chunk| {
                let _ = tx.send(chunk);
            },
            |_| {},
            move |path| {
                let _ = cwd_tx.send(path);
            },
        )
        .expect("spawn failed");

        let got_cwd = cwd_rx.recv_timeout(Duration::from_secs(8));
        // Drain any output for diagnostics.
        let mut output = String::new();
        while let Ok(chunk) = rx.try_recv() {
            output.push_str(&chunk);
        }
        kill_test_terminal(info.id);

        assert!(
            got_cwd.is_ok(),
            "expected an OSC 7 cwd event from zsh startup; output: {output}"
        );
    }
}
