//! Command-line launch arguments and launcher-artifact CWD detection (#408,
//! #1478, #1691, #2192), shared by the Tauri and GPUI shells so both read
//! `[--new-tab] [PATH]` and reject launcher-artifact working directories
//! identically.

use std::path::{Path, PathBuf};

/// Opens the launch path as a tab in the running instance's most recently
/// focused Explorer window instead of a new window. Without a running
/// instance the launch opens a window, exactly as without the flag.
pub const NEW_TAB_FLAG: &str = "--new-tab";

/// One parsed command line (program name excluded).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchArgs {
    /// The first positional argument: the directory to open.
    pub path: Option<String>,
    /// `--new-tab` appeared anywhere before a `--` terminator.
    pub new_tab: bool,
}

/// Parse arguments after the program name. Flags may precede or follow the
/// path; unrecognised `--flags` (such as `--file-chooser-portal`) are ignored
/// rather than mistaken for paths, and `--` makes every later argument
/// positional so a directory literally named `--new-tab` stays reachable.
/// Only the first positional argument is used: the CLI opens one location.
pub fn parse<I, S>(args: I) -> LaunchArgs
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut parsed = LaunchArgs::default();
    let mut options_ended = false;
    for arg in args {
        let arg = arg.as_ref();
        if !options_ended {
            if arg == "--" {
                options_ended = true;
                continue;
            }
            if arg == NEW_TAB_FLAG {
                parsed.new_tab = true;
                continue;
            }
            if arg.starts_with("--") {
                continue;
            }
        }
        if parsed.path.is_none() && !arg.is_empty() {
            parsed.path = Some(arg.to_owned());
        }
    }
    parsed
}

/// True when `cwd` is a launcher artifact rather than a place the user meant,
/// checked against an explicit `appdir` (`$APPDIR`): Start menu / Explorer on
/// Windows launch the app with cwd set to its own install directory (#408),
/// Finder/DMG on macOS uses `/`, and an AppImage's AppRun changes into
/// `$APPDIR/usr` before exec'ing the binary (#1691).
pub fn is_launcher_artifact_cwd_with_appdir(
    cwd: &Path,
    exe_dir: Option<&Path>,
    appdir: Option<&Path>,
) -> bool {
    if cwd == Path::new("/") {
        return true;
    }
    if is_inside_appimage_mount(cwd, appdir) {
        return true;
    }
    let Some(exe_dir) = exe_dir else { return false };
    match (cwd.canonicalize(), exe_dir.canonicalize()) {
        (Ok(c), Ok(e)) => c == e,
        _ => cwd == exe_dir,
    }
}

/// [`is_launcher_artifact_cwd_with_appdir`] reading `$APPDIR` from the
/// current process environment.
pub fn is_launcher_artifact_cwd(cwd: &Path, exe_dir: Option<&Path>) -> bool {
    let appdir = std::env::var_os("APPDIR").map(PathBuf::from);
    is_launcher_artifact_cwd_with_appdir(cwd, exe_dir, appdir.as_deref())
}

/// True when `cwd` lies inside an AppImage's mounted filesystem: this
/// process's `$APPDIR`, or (for a second instance handing over its cwd
/// through single-instance) any `.mount_*` runtime mount whose root holds
/// the image's `AppRun` entry point (#1691).
pub fn is_inside_appimage_mount(cwd: &Path, appdir: Option<&Path>) -> bool {
    let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    if let Some(appdir) = appdir.filter(|dir| dir.is_absolute()) {
        let appdir = appdir
            .canonicalize()
            .unwrap_or_else(|_| appdir.to_path_buf());
        if appdir != Path::new("/") && cwd.starts_with(&appdir) {
            return true;
        }
    }
    cwd.ancestors().any(|dir| {
        dir.file_name()
            .is_some_and(|name| name.as_encoded_bytes().starts_with(b".mount_"))
            && dir.join("AppRun").exists()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> LaunchArgs {
        parse(list.iter().copied())
    }

    #[test]
    fn plain_path_and_no_arguments_keep_window_launches() {
        assert_eq!(
            args(&["/work"]),
            LaunchArgs {
                path: Some("/work".into()),
                new_tab: false
            }
        );
        assert_eq!(args(&[]), LaunchArgs::default());
    }

    #[test]
    fn new_tab_flag_is_recognised_before_or_after_the_path() {
        let expected = LaunchArgs {
            path: Some("/work".into()),
            new_tab: true,
        };
        assert_eq!(args(&["--new-tab", "/work"]), expected);
        assert_eq!(args(&["/work", "--new-tab"]), expected);
        assert_eq!(
            args(&["--new-tab"]),
            LaunchArgs {
                path: None,
                new_tab: true
            }
        );
    }

    #[test]
    fn unknown_flags_are_not_paths_and_only_the_first_path_is_used() {
        assert_eq!(
            args(&["--file-chooser-portal"]),
            LaunchArgs::default(),
            "portal activation must not be read as a launch path"
        );
        assert_eq!(
            args(&["--other", "rel/dir", "/second"]).path.as_deref(),
            Some("rel/dir")
        );
        assert_eq!(
            args(&["", "/after-empty"]).path.as_deref(),
            Some("/after-empty")
        );
    }

    #[test]
    fn double_dash_ends_option_parsing() {
        assert_eq!(
            args(&["--new-tab", "--", "--new-tab"]),
            LaunchArgs {
                path: Some("--new-tab".into()),
                new_tab: true
            }
        );
        assert_eq!(
            args(&["--", "/work", "--new-tab"]),
            LaunchArgs {
                path: Some("/work".into()),
                new_tab: false
            }
        );
    }

    #[test]
    fn launcher_artifact_cwds_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let exe_dir = dir.path().join("Program Files").join("tauri-explorer");
        std::fs::create_dir_all(&exe_dir).unwrap();

        assert!(is_launcher_artifact_cwd_with_appdir(
            &exe_dir,
            Some(&exe_dir),
            None
        ));
        assert!(is_launcher_artifact_cwd_with_appdir(
            Path::new("/"),
            Some(&exe_dir),
            None
        ));
        assert!(is_launcher_artifact_cwd_with_appdir(
            Path::new("/"),
            None,
            None
        ));

        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        assert!(!is_launcher_artifact_cwd_with_appdir(
            &home,
            Some(&exe_dir),
            None
        ));
        assert!(!is_launcher_artifact_cwd_with_appdir(&home, None, None));
    }

    #[test]
    fn appimage_mount_cwds_are_launcher_artifacts() {
        let dir = tempfile::tempdir().unwrap();
        let appdir = dir.path().join(".mount_tauri-AbCdEf");
        let usr = appdir.join("usr");
        let exe_dir = usr.join("bin");
        std::fs::create_dir_all(&exe_dir).unwrap();
        std::fs::write(appdir.join("AppRun"), b"").unwrap();

        assert!(is_inside_appimage_mount(&usr, Some(&appdir)));
        assert!(is_inside_appimage_mount(&appdir, Some(&appdir)));
        let other = dir.path().join(".mount_tauri-ZyXwVu");
        std::fs::create_dir_all(other.join("usr")).unwrap();
        std::fs::write(other.join("AppRun"), b"").unwrap();
        assert!(is_inside_appimage_mount(&other.join("usr"), Some(&appdir)));
        assert!(is_inside_appimage_mount(&other.join("usr"), None));
        assert!(is_launcher_artifact_cwd_with_appdir(
            &other.join("usr"),
            Some(&exe_dir),
            None
        ));

        let home = dir.path().join("home");
        let lookalike = dir.path().join(".mount_notes");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&lookalike).unwrap();
        assert!(!is_inside_appimage_mount(&home, Some(&appdir)));
        assert!(!is_inside_appimage_mount(&lookalike, None));
        assert!(!is_launcher_artifact_cwd_with_appdir(
            &home,
            Some(&exe_dir),
            Some(&appdir)
        ));
        assert!(!is_inside_appimage_mount(&home, Some(Path::new("/"))));
        assert!(!is_inside_appimage_mount(&home, Some(Path::new("usr"))));
    }
}
