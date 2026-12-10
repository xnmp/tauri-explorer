//! What the integrated terminal writes to its shell and reads back from it,
//! in the spawned shell's dialect (`domain/terminal-shell.ts`,
//! `terminal-command.ts`, `terminal-cwd-sync.ts`; #149, #265, #409, #1597).
//! Quoting bugs here execute in the user's real shell, so every rule is
//! unit tested.

use std::collections::VecDeque;

use crate::domain::wire;

/// The spawned shell's dialect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShellKind {
    #[default]
    Posix,
    Cmd,
    PowerShell,
}

/// What the platform reported it spawned (`TerminalSpawnInfo`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShellProfile {
    pub kind: ShellKind,
    /// Set when the shell is `wsl.exe` into this distro (#378).
    pub wsl_distro: Option<String>,
}

impl ShellProfile {
    /// From the platform's `TerminalSpawnInfo` wire form (`shellKind`,
    /// `wslDistro`).
    pub fn from_spawn_info(info: &serde_json::Value) -> Self {
        let kind = match info.get("shellKind").and_then(|v| v.as_str()) {
            Some("cmd") => ShellKind::Cmd,
            Some("powershell") => ShellKind::PowerShell,
            _ => ShellKind::Posix,
        };
        let wsl_distro = info
            .get("wslDistro")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        Self { kind, wsl_distro }
    }
}

/// POSIX single quote: `'` closes, escapes and reopens.
pub fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// PowerShell verbatim quote: nothing expands; every single-quote character
/// PowerShell honours (U+0027 and U+2018–U+201B) is doubled (#1597).
pub fn powershell_single_quote(value: &str) -> String {
    let mut out = String::from("'");
    for c in value.chars() {
        out.push(c);
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

fn forward_slashes(s: &str) -> String {
    s.replace('\\', "/")
}

/// An explorer path as the shell understands it: only WSL shells need
/// translation (`\\wsl.localhost\<distro>\p` → `/p`, `C:\x` → `/mnt/c/x`).
pub fn to_shell_path(path: &str, profile: &ShellProfile) -> String {
    if profile.wsl_distro.is_none() {
        return path.to_string();
    }
    let unc = path
        .strip_prefix("\\\\")
        .or_else(|| path.strip_prefix("//"))
        .and_then(|rest| {
            let lower = rest.to_ascii_lowercase();
            ["wsl$", "wsl.localhost"]
                .iter()
                .find(|p| {
                    lower.starts_with(*p)
                        && matches!(rest.as_bytes().get(p.len()), Some(b'\\' | b'/'))
                })
                .map(|p| &rest[p.len() + 1..])
        });
    if let Some(after_host) = unc {
        let tail = after_host
            .find(['\\', '/'])
            .map(|i| forward_slashes(&after_host[i..]))
            .unwrap_or_else(|| "/".into());
        return tail;
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        let tail = forward_slashes(path[2..].trim_start_matches(['\\', '/']));
        return if tail.is_empty() {
            format!("/mnt/{drive}")
        } else {
            format!("/mnt/{drive}/{tail}")
        };
    }
    path.to_string()
}

/// A cwd the shell reported (OSC 7) as an explorer path: for WSL shells
/// `/mnt/c/x` → `C:\x` and `/home/u` → `\\wsl.localhost\<distro>\home\u`.
pub fn from_shell_cwd(cwd: &str, profile: &ShellProfile) -> String {
    let Some(distro) = &profile.wsl_distro else {
        return cwd.to_string();
    };
    if !cwd.starts_with('/') {
        return cwd.to_string();
    }
    if let Some(rest) = cwd.strip_prefix("/mnt/") {
        let mut parts = rest.splitn(2, '/');
        let drive = parts.next().unwrap_or("");
        if drive.len() == 1 && drive.as_bytes()[0].is_ascii_alphabetic() {
            let tail = parts.next().unwrap_or("").replace('/', "\\");
            return format!("{}:\\{tail}", drive.to_ascii_uppercase());
        }
    }
    format!("\\\\wsl.localhost\\{distro}{}", cwd.replace('/', "\\"))
}

/// Paths typed at the prompt for Alt+T (#265): shell-quoted, space
/// separated, with a trailing space and no Enter (nothing runs until the
/// user presses it).
pub fn paths_insertion(paths: &[String], profile: &ShellProfile) -> String {
    let quoted: Vec<String> = paths
        .iter()
        .map(|p| {
            let text = wire::display(p);
            match profile.kind {
                ShellKind::Posix => shell_single_quote(&to_shell_path(&text, profile)),
                ShellKind::PowerShell => powershell_single_quote(&text),
                ShellKind::Cmd => format!("\"{text}\""),
            }
        })
        .collect();
    format!("{} ", quoted.join(" "))
}

/// The line that changes the shell's directory to `path`, Enter included.
fn cd_command(text: &str, profile: &ShellProfile) -> String {
    match profile.kind {
        ShellKind::Cmd => format!("cd /d \"{text}\"\r"),
        ShellKind::PowerShell => format!("cd -LiteralPath {}\r", powershell_single_quote(text)),
        ShellKind::Posix => format!("cd {}\r", shell_single_quote(&to_shell_path(text, profile))),
    }
}

/// The PTY write for an automatic cd: the dialect's clear-line byte (Ctrl+U
/// for POSIX shells, ESC for Windows shells, #150, #409), then the cd. `None`
/// for a folder whose name is not valid text: a cd to its lossy look-alike
/// would go somewhere else (ADR 0031).
pub fn cd_sync_sequence(path: &str, profile: &ShellProfile) -> Option<String> {
    let text = wire::display(path);
    if text != path && text.contains('\u{FFFD}') {
        return None;
    }
    let clear = if profile.kind == ShellKind::Posix {
        "\x15"
    } else {
        "\x1b"
    };
    Some(format!("{clear}{}", cd_command(&text, profile)))
}

/// `directoryKey`: one spelling per folder, so a reported cwd matches the
/// path we injected (trailing separators, Windows separators and case).
pub fn directory_key(path: &str) -> String {
    let windows = path.contains('\\') || path.as_bytes().get(1) == Some(&b':');
    let mut key = if windows {
        path.replace('/', "\\").to_lowercase()
    } else {
        path.to_string()
    };
    while key.len() > 1 && (key.ends_with('/') || key.ends_with('\\')) && !key.ends_with(":\\") {
        key.pop();
    }
    key
}

pub fn same_directory(a: &str, b: &str) -> bool {
    directory_key(a) == directory_key(b)
}

/// What "terminal follows explorer" does for a navigation (`decideCdSync`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CdSync {
    /// The shell is already there (or the location is not a real folder).
    Skip,
    /// A foreground command is running: cd once it ends.
    Queue,
    Write,
}

pub fn decide_cd_sync(target: &str, shell_cwd: Option<&str>, busy: bool) -> CdSync {
    if target.contains("://") {
        return CdSync::Skip; // trash:// and other virtual locations (#152)
    }
    if shell_cwd.is_some_and(|cwd| same_directory(target, cwd)) {
        return CdSync::Skip;
    }
    if busy {
        CdSync::Queue
    } else {
        CdSync::Write
    }
}

/// cds we injected whose OSC 7 echo has not arrived yet (#266, #364): a
/// counted multiset, so an A→B→A tab switch expects two echoes of A, and
/// bounded, so a shell that never echoes cannot grow it.
#[derive(Debug, Default)]
pub struct InjectedCds {
    pending: VecDeque<String>,
}

const INJECTED_CAP: usize = 8;

impl InjectedCds {
    pub fn add(&mut self, path: &str) {
        self.pending.push_back(directory_key(path));
        while self.pending.len() > INJECTED_CAP {
            self.pending.pop_front();
        }
    }

    /// Whether `cwd` is the echo of one of our cds (consumed); an echo must
    /// not navigate the explorer.
    pub fn consume(&mut self, cwd: &str) -> bool {
        let key = directory_key(cwd);
        match self.pending.iter().position(|k| *k == key) {
            Some(i) => {
                self.pending.remove(i);
                true
            }
            None => false,
        }
    }

    pub fn clear(&mut self) {
        self.pending.clear();
    }
}

/// "Terminal follows explorer" (#149, #1580): the latest followed path,
/// and a cd deferred behind a busy foreground command.
#[derive(Debug, Default)]
pub struct CwdFollow {
    /// The path last followed and the shell it was synced to.
    last: Option<(String, u64)>,
    queued: Option<String>,
}

impl CwdFollow {
    /// The explorer moved to `path` with shell `session` running (or none):
    /// whether to ask the shell's status and sync. Repeated reports of one
    /// path sync once per shell.
    pub fn follow(&mut self, path: &str, session: Option<u64>) -> bool {
        if path.is_empty() {
            return false;
        }
        if let Some((last, s)) = &self.last {
            if last == path && (session.is_none() || Some(*s) == session) {
                return false;
            }
        }
        match session {
            Some(s) => {
                self.last = Some((path.to_string(), s));
                true
            }
            None => {
                // No shell yet: remember the path; `started` reconciles.
                self.last = None;
                false
            }
        }
    }

    /// A shell `session` started in `spawn_cwd` while the explorer shows
    /// `active`: whether a sync is still needed (#1580).
    pub fn started(&mut self, session: u64, spawn_cwd: &str, active: &str) -> bool {
        self.queued = None;
        self.last = Some((active.to_string(), session));
        !same_directory(spawn_cwd, active)
    }

    /// The status answer for a sync to `target`, with the explorer now at
    /// `active`. Returns what to write now; queues behind a busy command.
    pub fn decide(
        &mut self,
        target: &str,
        active: &str,
        shell_cwd: Option<&str>,
        busy: bool,
    ) -> Option<String> {
        if active != target {
            return None; // navigated again meanwhile; that sync wins
        }
        match decide_cd_sync(target, shell_cwd, busy) {
            CdSync::Skip => None,
            CdSync::Write => Some(target.to_string()),
            CdSync::Queue => {
                self.queued = Some(target.to_string());
                None
            }
        }
    }

    pub fn queued(&self) -> Option<&str> {
        self.queued.as_deref()
    }

    /// A poll of a queued cd: when the shell is idle, write it if the
    /// explorer is still there and the shell is not (`shouldFlushQueuedCd`).
    pub fn poll(&mut self, active: &str, shell_cwd: Option<&str>, busy: bool) -> Option<String> {
        if busy {
            return None;
        }
        let target = self.queued.take()?;
        (active == target && decide_cd_sync(&target, shell_cwd, false) == CdSync::Write)
            .then_some(target)
    }

    /// The shell exited or is being replaced.
    pub fn reset(&mut self) {
        self.queued = None;
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn posix() -> ShellProfile {
        ShellProfile::default()
    }

    fn kind(kind: ShellKind) -> ShellProfile {
        ShellProfile {
            kind,
            wsl_distro: None,
        }
    }

    fn wsl() -> ShellProfile {
        ShellProfile {
            kind: ShellKind::Posix,
            wsl_distro: Some("Ubuntu".into()),
        }
    }

    #[test]
    fn posix_quoting_survives_quotes_spaces_and_globs() {
        assert_eq!(shell_single_quote("a b"), "'a b'");
        assert_eq!(shell_single_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_single_quote("$HOME *"), "'$HOME *'");
    }

    #[test]
    fn powershell_quotes_verbatim_and_doubles_every_single_quote() {
        assert_eq!(powershell_single_quote("$Recycle.Bin"), "'$Recycle.Bin'");
        assert_eq!(powershell_single_quote("it's"), "'it''s'");
        assert_eq!(
            powershell_single_quote("a\u{2019}b"),
            "'a\u{2019}\u{2019}b'"
        );
    }

    #[test]
    fn insertions_are_quoted_space_separated_and_never_run() {
        let paths = vec!["/tmp/a b".to_string(), "/tmp/it's".to_string()];
        assert_eq!(
            paths_insertion(&paths, &posix()),
            "'/tmp/a b' '/tmp/it'\\''s' "
        );
        assert_eq!(
            paths_insertion(&["C:\\x y".into()], &kind(ShellKind::Cmd)),
            "\"C:\\x y\" "
        );
        assert_eq!(
            paths_insertion(&["C:\\$x".into()], &kind(ShellKind::PowerShell)),
            "'C:\\$x' "
        );
        assert!(!paths_insertion(&paths, &posix()).contains('\r'));
    }

    /// `044673a8f` (#154) characterization: interactive cmd.exe has no
    /// escape for `%` inside double quotes, so a folder named after a defined
    /// variable is the one known gap; the path is still sent verbatim and
    /// quoted, never expanded or mangled here.
    #[test]
    fn cmd_paths_go_verbatim_in_double_quotes() {
        assert_eq!(
            cd_sync_sequence("C:\\100% & co", &kind(ShellKind::Cmd)).as_deref(),
            Some("\x1bcd /d \"C:\\100% & co\"\r")
        );
        assert_eq!(
            paths_insertion(&["C:\\%PATH%".into()], &kind(ShellKind::Cmd)),
            "\"C:\\%PATH%\" "
        );
    }

    #[test]
    fn cd_sync_clears_the_line_in_the_shells_dialect() {
        assert_eq!(
            cd_sync_sequence("/tmp/a b", &posix()).as_deref(),
            Some("\x15cd '/tmp/a b'\r")
        );
        assert_eq!(
            cd_sync_sequence("D:\\w", &kind(ShellKind::Cmd)).as_deref(),
            Some("\x1bcd /d \"D:\\w\"\r")
        );
        assert_eq!(
            cd_sync_sequence("C:\\[x]", &kind(ShellKind::PowerShell)).as_deref(),
            Some("\x1bcd -LiteralPath 'C:\\[x]'\r")
        );
    }

    #[test]
    fn wsl_shells_speak_linux_paths_both_ways() {
        assert_eq!(
            to_shell_path("\\\\wsl.localhost\\Ubuntu\\home\\u", &wsl()),
            "/home/u"
        );
        assert_eq!(to_shell_path("C:\\Users\\x", &wsl()), "/mnt/c/Users/x");
        assert_eq!(to_shell_path("/home/u", &posix()), "/home/u");
        assert_eq!(from_shell_cwd("/mnt/c/Users", &wsl()), "C:\\Users");
        assert_eq!(
            from_shell_cwd("/home/u", &wsl()),
            "\\\\wsl.localhost\\Ubuntu\\home\\u"
        );
        assert_eq!(from_shell_cwd("/home/u", &posix()), "/home/u");
    }

    #[test]
    fn spawn_info_names_the_dialect() {
        let info = serde_json::json!({"id": 1, "shellKind": "powershell", "wslDistro": null});
        assert_eq!(
            ShellProfile::from_spawn_info(&info).kind,
            ShellKind::PowerShell
        );
        let info = serde_json::json!({"shellKind": "posix", "wslDistro": "Debian"});
        assert_eq!(
            ShellProfile::from_spawn_info(&info).wsl_distro.as_deref(),
            Some("Debian")
        );
        assert_eq!(
            ShellProfile::from_spawn_info(&serde_json::json!(null)),
            posix()
        );
    }

    #[test]
    fn cd_decisions_skip_redundant_and_virtual_targets() {
        assert_eq!(decide_cd_sync("/a", Some("/a/"), true), CdSync::Skip);
        assert_eq!(decide_cd_sync("trash://", None, false), CdSync::Skip);
        assert_eq!(decide_cd_sync("/a", Some("/b"), true), CdSync::Queue);
        assert_eq!(decide_cd_sync("/a", None, false), CdSync::Write);
        assert!(same_directory("C:\\Users\\", "c:/users"));
    }

    #[test]
    fn injected_echoes_are_counted_and_bounded() {
        let mut t = InjectedCds::default();
        t.add("/a");
        t.add("/b");
        t.add("/a");
        assert!(t.consume("/a/"));
        assert!(t.consume("/a"), "the second echo of A is ours too");
        assert!(!t.consume("/a"), "a third is the user's");
        for i in 0..20 {
            t.add(&format!("/x{i}"));
        }
        assert!(!t.consume("/b"), "the oldest were evicted");
        assert!(t.consume("/x19"));
    }

    #[test]
    fn following_syncs_once_per_path_and_shell_and_reconciles_at_start() {
        let mut f = CwdFollow::default();
        assert!(!f.follow("/a", None), "no shell yet");
        // The shell started in /a but the explorer moved to /b meanwhile.
        assert!(f.started(1, "/a", "/b"));
        assert!(!f.follow("/b", Some(1)), "already synced to this shell");
        assert!(f.follow("/c", Some(1)));
        assert!(!f.follow("/c", Some(1)), "a repeated report");
        assert!(f.follow("/c", Some(2)), "a new shell");
        assert!(!f.started(3, "/d/", "/d"), "already there");
    }

    #[test]
    fn a_cd_queued_behind_a_busy_command_flushes_only_where_still_wanted() {
        let mut f = CwdFollow::default();
        assert_eq!(f.decide("/a", "/a", Some("/x"), true), None);
        assert_eq!(f.queued(), Some("/a"));
        assert_eq!(f.poll("/a", Some("/x"), true), None, "still busy");
        assert_eq!(f.poll("/a", Some("/x"), false).as_deref(), Some("/a"));
        assert_eq!(f.queued(), None);
        f.decide("/a", "/a", None, true);
        assert_eq!(f.poll("/elsewhere", None, false), None, "the tab moved on");
        f.decide("/a", "/a", None, true);
        assert_eq!(
            f.poll("/a", Some("/a"), false),
            None,
            "the shell went there"
        );
        assert_eq!(f.decide("/a", "/b", None, false), None, "superseded");
        assert_eq!(f.decide("/a", "/a", None, false).as_deref(), Some("/a"));
    }
}
