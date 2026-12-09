//! The folder `explorer-gpui [--new-tab] [PATH]` opens: the Tauri shell's
//! rules (#1478, [`super::launch_args`]): flags in any position, unknown
//! `--flags` ignored, `--` ends options, the first positional wins.
//!
//! Without a path the launch folder is the working directory, as the Tauri
//! shell's `main.rs` takes it, unless that is a launcher artifact: `/`
//! (Finder, a DMG), the executable's own folder (the Windows Start menu,
//! #408) or anywhere inside an AppImage mount, whose AppRun changes into
//! `$APPDIR/usr` before starting the binary (#1691).
//!
//! [`is_launcher_artifact_cwd`] ports `src-tauri/src/system.rs`'s predicate
//! of the same name. Retire-when: it moves into `explorer-platform` (#2023)
//! and this module calls that one.

use std::path::{Path, PathBuf};

use crate::domain::launch_routing::LaunchRequest;

/// The process facts a launch is resolved against.
#[derive(Debug, Clone, Default)]
pub struct Process {
    /// The working directory at start, if it could be read.
    pub cwd: Option<PathBuf>,
    /// The executable's folder.
    pub exe_dir: Option<PathBuf>,
    /// `$APPDIR`, set inside an AppImage.
    pub appdir: Option<PathBuf>,
    /// `$OWD`, the folder an AppImage was started from: AppRun changes
    /// into `$APPDIR/usr` first, so a relative path argument is this
    /// folder's. Read when `$APPIMAGE` is set too, and trusted only when
    /// this executable is inside `$APPDIR` ([`Self::relative_base`]).
    pub owd: Option<PathBuf>,
    pub home: Option<PathBuf>,
}

impl Process {
    /// This process's facts.
    pub fn current() -> Self {
        Self {
            cwd: std::env::current_dir().ok(),
            exe_dir: std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Path::to_path_buf)),
            appdir: std::env::var_os("APPDIR").map(PathBuf::from),
            owd: std::env::var_os("APPIMAGE")
                .and(std::env::var_os("OWD"))
                .map(PathBuf::from)
                .filter(|owd| owd.is_absolute()),
            home: dirs::home_dir(),
        }
    }

    /// The folder a relative path argument is relative to: where the user
    /// started the AppImage, else the working directory. Children inherit
    /// `$APPIMAGE`, `$APPDIR` and `$OWD`, so a shell started from the
    /// AppImage instance's terminal sees them too: `$OWD` counts only for
    /// the executable the AppImage itself runs, inside `$APPDIR`.
    fn relative_base(&self) -> Option<&Path> {
        self.owd
            .as_deref()
            .filter(|_| self.runs_inside_appdir())
            .or(self.cwd.as_deref())
    }

    /// Whether the executable lives inside `$APPDIR` (the mounted image).
    fn runs_inside_appdir(&self) -> bool {
        let canonical = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        match (self.exe_dir.as_deref(), self.appdir.as_deref()) {
            (Some(exe_dir), Some(appdir)) if appdir.is_absolute() && appdir != Path::new("/") => {
                canonical(exe_dir).starts_with(canonical(appdir))
            }
            _ => false,
        }
    }

    /// A path argument (wire text) made absolute against
    /// [`Self::relative_base`].
    fn absolute(&self, arg: &str) -> PathBuf {
        let path = crate::domain::wire::native(arg);
        match self.relative_base() {
            Some(base) if path.is_relative() => base.join(path),
            _ => path,
        }
    }

    /// The working directory, unless it is a launcher artifact.
    fn meaningful_cwd(&self) -> Option<&Path> {
        self.cwd.as_deref().filter(|cwd| {
            !is_launcher_artifact_cwd(cwd, self.exe_dir.as_deref(), self.appdir.as_deref())
        })
    }
}

/// The command line after the program name as wire text (ADR 0031): a
/// non-UTF-8 argument names the same file instead of panicking
/// `std::env::args`.
pub fn wire_args<I>(args: I) -> Vec<String>
where
    I: IntoIterator<Item = std::ffi::OsString>,
{
    args.into_iter()
        .map(|arg| crate::domain::wire::name_to_wire(&arg))
        .collect()
}

/// The launch folder for the arguments after the program name, as wire
/// text (the Tauri shell's `launch_dir`): the path argument, canonicalised
/// when it exists, else the working directory unless it is a launcher
/// artifact. `None` leaves the choice to the session (or home).
pub fn launch_dir<I, S>(args: I, process: &Process) -> Option<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    match super::launch_args::parse(args).path {
        Some(path) => Some(canonical(&process.absolute(&path))),
        None => process.meaningful_cwd().map(canonical),
    }
}

/// `path` canonicalised when it exists, as plain wire text: never a
/// Windows `\\?\` path, which the session and home would not match.
fn canonical(path: &Path) -> String {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    crate::domain::wire::without_verbatim_prefix(&crate::domain::wire::to_wire(&resolved))
        .into_owned()
}

/// What this launch asks of a running instance (`resolve_request`): the
/// path argument made absolute (see [`launch_dir`]), else the working
/// directory, else (a launcher artifact) home.
pub fn forwarded_request<I, S>(args: I, process: &Process) -> LaunchRequest
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let parsed = super::launch_args::parse(args);
    let cwd = process.cwd.clone().unwrap_or_else(|| PathBuf::from("/"));
    let path = match parsed.path {
        Some(path) => process.absolute(&path),
        None if process.meaningful_cwd().is_none() => process.home.clone().unwrap_or(cwd),
        None => cwd,
    };
    LaunchRequest {
        path: crate::domain::wire::to_wire(&path),
        new_tab: parsed.new_tab,
    }
}

/// The folder `explorer-gpui [--new-tab] [PATH]` was given, canonicalised
/// when it exists; `None` without one.
pub fn start_path<I, S>(args: I) -> Option<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let path = super::launch_args::parse(args).path?;
    Some(canonical(&crate::domain::wire::native(&path)))
}

/// Whether the launch cwd is a launcher artifact rather than a place the
/// user meant (`system::is_launcher_artifact_cwd`): the root, the
/// executable's own folder, or inside an AppImage mount.
pub fn is_launcher_artifact_cwd(cwd: &Path, exe_dir: Option<&Path>, appdir: Option<&Path>) -> bool {
    if cwd == Path::new("/") {
        return true;
    }
    if is_inside_appimage_mount(cwd, appdir) {
        return true;
    }
    let Some(exe_dir) = exe_dir else {
        return false;
    };
    match (cwd.canonicalize(), exe_dir.canonicalize()) {
        (Ok(c), Ok(e)) => c == e,
        _ => cwd == exe_dir,
    }
}

/// Inside this process's `$APPDIR`, or (for a second instance handing over
/// its cwd) any `.mount_*` folder whose root holds an `AppRun` (#1691).
fn is_inside_appimage_mount(cwd: &Path, appdir: Option<&Path>) -> bool {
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
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(".mount_"))
            && dir.join("AppRun").exists()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wire(p: &Path) -> String {
        crate::domain::wire::to_wire(&std::fs::canonicalize(p).unwrap())
    }

    #[test]
    fn a_leading_flag_does_not_replace_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let canonical = wire(dir.path());
        let path = dir.path().to_str().unwrap();
        assert_eq!(start_path(["--new-tab", path]), Some(canonical.clone()));
        assert_eq!(start_path([path, "--new-tab"]), Some(canonical.clone()));
        assert_eq!(
            start_path(["--file-chooser-portal", path, "/elsewhere"]),
            Some(canonical),
            "unknown flags are skipped and the first path wins"
        );
        assert_eq!(start_path(["--", "--new-tab"]), Some("--new-tab".into()));
        assert_eq!(start_path(Vec::<String>::new()), None);
    }

    /// The scenario of #1691: AppRun starts the binary inside
    /// `/tmp/.mount_X/usr`; without a path the first window must not open
    /// the image's own files.
    fn appimage() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let mount = dir.path().join(".mount_tauri-AbC123");
        std::fs::create_dir_all(mount.join("usr/bin")).unwrap();
        std::fs::write(mount.join("AppRun"), "#!/bin/sh\n").unwrap();
        (dir, mount)
    }

    #[test]
    fn an_appimage_mount_is_never_the_launch_folder() {
        let (_dir, mount) = appimage();
        let usr = mount.join("usr");
        // This process's own image ($APPDIR) and another's (a handed-over
        // cwd: only the `.mount_*` + AppRun shape identifies it).
        assert!(is_launcher_artifact_cwd(&usr, None, Some(&mount)));
        assert!(is_launcher_artifact_cwd(&usr, None, None));
        let process = Process {
            cwd: Some(usr.clone()),
            exe_dir: Some(usr.join("bin")),
            appdir: Some(mount.clone()),
            owd: None,
            home: Some(PathBuf::from("/home/u")),
        };
        assert_eq!(
            launch_dir(Vec::<String>::new(), &process),
            None,
            "home or the session"
        );
        assert_eq!(
            forwarded_request(Vec::<String>::new(), &process).path,
            "/home/u",
            "a second launch from the image opens home"
        );
    }

    #[test]
    fn ordinary_folders_are_launch_folders() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir(&work).unwrap();
        // A `.mount_*` folder without AppRun, and a root or relative
        // $APPDIR, change nothing.
        let lookalike = dir.path().join(".mount_notes");
        std::fs::create_dir(&lookalike).unwrap();
        assert!(!is_launcher_artifact_cwd(&lookalike, None, None));
        assert!(!is_launcher_artifact_cwd(&work, None, Some(Path::new("/"))));
        assert!(!is_launcher_artifact_cwd(
            &work,
            None,
            Some(Path::new("usr"))
        ));
        assert!(is_launcher_artifact_cwd(Path::new("/"), None, None));
        assert!(
            is_launcher_artifact_cwd(&work, Some(&work), None),
            "the exe's folder"
        );
        let process = Process {
            cwd: Some(work.clone()),
            home: Some(PathBuf::from("/home/u")),
            ..Default::default()
        };
        assert_eq!(
            launch_dir(Vec::<String>::new(), &process),
            Some(wire(&work))
        );
        // A relative path argument is the cwd's, as is a forwarded one.
        std::fs::create_dir(work.join("sub")).unwrap();
        assert_eq!(launch_dir(["sub"], &process), Some(wire(&work.join("sub"))));
        let forwarded = forwarded_request(["--new-tab", "sub"], &process);
        assert_eq!(
            forwarded.path,
            crate::domain::wire::to_wire(&work.join("sub"))
        );
        assert!(forwarded.new_tab);
        assert_eq!(
            forwarded_request(Vec::<String>::new(), &process).path,
            crate::domain::wire::to_wire(&work)
        );
    }

    /// AppRun starts the binary in `$APPDIR/usr`, so `./App.AppImage sub`
    /// means the `sub` beside the user, in `$OWD`, not one in the image.
    #[test]
    fn an_appimages_relative_path_argument_is_the_starting_folders() {
        let (_dir, mount) = appimage();
        let work = tempfile::tempdir().unwrap();
        std::fs::create_dir(work.path().join("sub")).unwrap();
        std::fs::create_dir(mount.join("usr/sub")).unwrap();
        let process = Process {
            cwd: Some(mount.join("usr")),
            exe_dir: Some(mount.join("usr/bin")),
            appdir: Some(mount.clone()),
            owd: Some(work.path().to_path_buf()),
            ..Default::default()
        };
        assert_eq!(
            launch_dir(["sub"], &process),
            Some(wire(&work.path().join("sub")))
        );
        assert_eq!(
            forwarded_request(["sub"], &process).path,
            crate::domain::wire::to_wire(&work.path().join("sub"))
        );
    }

    /// A shell started from the AppImage instance's terminal inherits
    /// `$APPIMAGE`, `$APPDIR` and `$OWD`, but is not the image's: its
    /// relative argument is its own working directory's, not the folder
    /// the AppImage was once started from.
    #[test]
    fn an_inherited_owd_does_not_move_another_executables_argument() {
        let (_dir, mount) = appimage();
        let stale = tempfile::tempdir().unwrap();
        let here = tempfile::tempdir().unwrap();
        let installed = tempfile::tempdir().unwrap();
        for dir in [stale.path(), here.path()] {
            std::fs::create_dir(dir.join("sub")).unwrap();
        }
        let process = Process {
            cwd: Some(here.path().to_path_buf()),
            exe_dir: Some(installed.path().to_path_buf()),
            appdir: Some(mount.clone()),
            owd: Some(stale.path().to_path_buf()),
            ..Default::default()
        };
        assert_eq!(
            launch_dir(["sub"], &process),
            Some(wire(&here.path().join("sub")))
        );
        assert_eq!(
            forwarded_request(["sub"], &process).path,
            crate::domain::wire::to_wire(&here.path().join("sub"))
        );
        let unknown_exe = Process {
            exe_dir: None,
            ..process
        };
        assert_eq!(
            launch_dir(["sub"], &unknown_exe),
            Some(wire(&here.path().join("sub"))),
            "an executable of unknown place is not the image's"
        );
    }

    /// A path that does not exist (yet) is still the working directory's:
    /// the window opens it and reports it missing, as the WebView does.
    #[test]
    fn a_missing_relative_path_stays_absolute() {
        let dir = tempfile::tempdir().unwrap();
        let work = std::fs::canonicalize(dir.path()).unwrap();
        let process = Process {
            cwd: Some(work.clone()),
            ..Default::default()
        };
        assert_eq!(
            launch_dir(["missing/deeper"], &process),
            Some(crate::domain::wire::to_wire(&work.join("missing/deeper")))
        );
    }

    /// `std::env::args` panics on a non-UTF-8 argument; the wire form
    /// (ADR 0031) still names the folder.
    #[cfg(unix)]
    #[test]
    fn a_non_utf8_path_argument_opens_that_folder() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        let dir = tempfile::tempdir().unwrap();
        let work = std::fs::canonicalize(dir.path()).unwrap();
        let name = OsString::from_vec(b"bad\xffname".to_vec());
        let folder = work.join(&name);
        std::fs::create_dir(&folder).unwrap();
        let process = Process {
            cwd: Some(work.clone()),
            ..Default::default()
        };
        let args = wire_args([OsString::from("--new-tab"), name.clone()]);
        assert_eq!(launch_dir(&args, &process), Some(wire(&folder)));
        let forwarded = forwarded_request(&args, &process);
        assert_eq!(crate::domain::wire::native(&forwarded.path), folder);
        assert!(forwarded.new_tab);
        let absolute = wire_args([folder.clone().into_os_string()]);
        assert_eq!(start_path(&absolute), Some(wire(&folder)));
    }
}
