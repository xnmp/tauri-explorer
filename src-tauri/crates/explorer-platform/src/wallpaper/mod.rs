//! Set desktop wallpaper across macOS, Linux desktop environments, and Windows.
//! Issue: tauri-explorer-mj32

// macOS: every display + every Space (#1441, #1731). Built on other hosts
// only for tests, so its pure planning and store logic is checked everywhere.
#[cfg(any(target_os = "macos", test))]
mod bounded;
#[cfg(any(target_os = "macos", test))]
mod macos;
#[cfg(any(target_os = "macos", test))]
mod macos_store;
#[cfg(any(target_os = "macos", test))]
mod plist_bounds;
#[cfg(any(windows, test))]
mod windows_picture;

use crate::error::AppError;
use std::path::PathBuf;
use std::process::Command;

/// Image extensions supported for wallpaper setting.
const WALLPAPER_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "gif", "bmp", "webp", "tiff", "tif"];

/// Check if a file is a supported wallpaper image.
fn is_wallpaper_image(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| WALLPAPER_EXTENSIONS.contains(&ext.to_lowercase().as_str()))
        .unwrap_or(false)
}

/// Detect the current desktop environment / wallpaper tool.
#[cfg(windows)]
fn detect_wallpaper_backend() -> WallpaperBackend {
    WallpaperBackend::Windows
}

/// Detect the current desktop environment / wallpaper tool.
#[cfg(not(windows))]
fn detect_wallpaper_backend() -> WallpaperBackend {
    if cfg!(target_os = "macos") {
        return WallpaperBackend::MacOs;
    }

    // Check for Hyprland first (hyprpaper)
    if std::env::var("HYPRLAND_INSTANCE_SIGNATURE").is_ok() {
        return WallpaperBackend::Hyprpaper;
    }

    // Check for Sway
    if std::env::var("SWAYSOCK").is_ok() {
        return WallpaperBackend::Swaybg;
    }

    // Check XDG_CURRENT_DESKTOP for common DEs
    if let Ok(desktop) = std::env::var("XDG_CURRENT_DESKTOP") {
        let desktop = desktop.to_lowercase();
        if desktop.contains("gnome") || desktop.contains("unity") || desktop.contains("cinnamon") {
            return WallpaperBackend::Gnome;
        }
        if desktop.contains("kde") || desktop.contains("plasma") {
            return WallpaperBackend::Kde;
        }
        if desktop.contains("xfce") {
            return WallpaperBackend::Xfce;
        }
    }

    // Fallback: try feh (common for X11 WMs like i3, bspwm)
    if Command::new("which")
        .arg("feh")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        return WallpaperBackend::Feh;
    }

    WallpaperBackend::Unknown
}

enum WallpaperBackend {
    #[cfg(not(windows))]
    MacOs,
    #[cfg(not(windows))]
    Hyprpaper,
    #[cfg(not(windows))]
    Swaybg,
    #[cfg(not(windows))]
    Gnome,
    #[cfg(not(windows))]
    Kde,
    #[cfg(not(windows))]
    Xfce,
    #[cfg(not(windows))]
    Feh,
    #[cfg(windows)]
    Windows,
    #[cfg(not(windows))]
    Unknown,
}

/// Set wallpaper on macOS: every display via NSWorkspace, and every Space
/// where the running macOS allows (`macos.rs`, #1441, #1731).
#[cfg(not(windows))]
fn set_macos(path: &str) -> Result<WallpaperOutcome, AppError> {
    #[cfg(target_os = "macos")]
    {
        macos_outcome(macos::set_wallpaper_system(path))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        Err(AppError::Other(
            "The macOS wallpaper backend is unavailable on this platform".to_string(),
        ))
    }
}

/// Log every macOS result, with the detail of a partial one, and give the
/// UI only the short notice.
#[cfg(any(target_os = "macos", test))]
fn macos_outcome(
    result: Result<Option<macos::Partial>, AppError>,
) -> Result<WallpaperOutcome, AppError> {
    match &result {
        Ok(None) => log::info!("macOS wallpaper set on every display and Space"),
        Ok(Some(partial)) => log::warn!(
            "macOS wallpaper only partly set ({}): {}",
            partial.user,
            partial.detail
        ),
        Err(e) => log::warn!("macOS wallpaper not set: {e}"),
    }
    result.map(|partial| WallpaperOutcome {
        notice: partial.map(|p| p.user.to_string()),
    })
}

/// Set wallpaper using hyprpaper.
///
/// Prefers `hyprctl hyprpaper` IPC, which doesn't touch the user's config or
/// restart hyprpaper (see `set_hyprpaper_via_ipc` for the protocol detection). Falls back to rewriting
/// hyprpaper.conf + restarting hyprpaper only if IPC fails (e.g. hyprpaper
/// not running, or the Tauri process lacks the Hyprland socket env).
#[cfg(not(windows))]
fn set_hyprpaper(path: &str) -> Result<(), AppError> {
    let abs_path = resolved_text(std::path::Path::new(path))?;

    match get_hyprland_monitors()
        .and_then(|monitors| set_hyprpaper_via_ipc(&mut hyprctl_hyprpaper, &abs_path, &monitors))
    {
        Ok(()) => return Ok(()),
        Err(e) => log::warn!(
            "hyprpaper IPC failed ({}), falling back to config rewrite",
            e
        ),
    }

    // Fallback: rewrite config and restart hyprpaper
    let monitors = get_hyprland_monitors()?;
    update_hyprpaper_conf(&abs_path, &monitors)?;

    // Restart hyprpaper to pick up the new config
    let _ = Command::new("pkill").arg("hyprpaper").output();
    // Small delay to let the process die
    std::thread::sleep(std::time::Duration::from_millis(200));
    spawn_reaped(
        Command::new("hyprpaper")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()),
    )
    .map(drop)
    .map_err(|e| AppError::Other(format!("Failed to start hyprpaper: {}", e)))
}

/// Spawn a long-lived wallpaper daemon and wait on it in the background.
/// The next attempt `pkill`s the previous daemon; without a waiter each one
/// stays a `<defunct>` child of the app until it exits (#2249).
#[cfg(not(windows))]
fn spawn_reaped(command: &mut Command) -> std::io::Result<u32> {
    let mut child = command.spawn()?;
    let pid = child.id();
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(pid)
}

/// Run a `hyprctl hyprpaper` subcommand and verify it succeeded.
/// hyprctl can exit 0 while printing an error, so also require "ok" in stdout.
#[cfg(not(windows))]
fn hyprctl_hyprpaper(args: &[&str]) -> Result<(), AppError> {
    let output = Command::new("hyprctl")
        .arg("hyprpaper")
        .args(args)
        .output()
        .map_err(|e| AppError::Other(format!("hyprctl failed to run: {}", e)))?;

    hyprctl_reply(
        output.status.success(),
        &String::from_utf8_lossy(&output.stdout),
        &String::from_utf8_lossy(&output.stderr),
    )
    .map_err(|reason| {
        AppError::Other(format!(
            "hyprctl hyprpaper {} failed: {reason}",
            args.join(" ")
        ))
    })
}

/// Judge a `hyprctl hyprpaper` reply. hyprpaper 0.8's client prints nothing on
/// success and exits non-zero with `error: ...` on failure; before 0.8 it
/// printed `ok` on success and could exit 0 with an error text. Requiring
/// `ok` made every 0.8 success look like a failure (#2249).
#[cfg(not(windows))]
fn hyprctl_reply(exited_ok: bool, stdout: &str, stderr: &str) -> Result<(), String> {
    let (stdout, stderr) = (stdout.trim(), stderr.trim());
    if exited_ok && (stdout.is_empty() || stdout.to_lowercase().contains("ok")) {
        return Ok(());
    }
    Err(format!("{stdout}{stderr}"))
}

/// Set the wallpaper on all monitors via hyprpaper IPC, through `hyprctl`
/// (`hyprctl_hyprpaper` in production, a recorder in tests).
///
/// hyprpaper 0.8 dropped `preload` (wallpapers load on demand) and rejects it
/// as an invalid request (#2088); before 0.8, `wallpaper` needs the image
/// preloaded first. The protocol is detected at runtime, never by machine:
/// send the 0.8 `wallpaper` request first, and only when hyprpaper rejects it
/// preload and retry, the pre-0.8 sequence. The 0.8 request names `stretch`
/// (matching `fit_mode = fill` in `hyprpaper.conf`): `hyprctl`'s IPC parser
/// maps `stretch` and `fit` to `HYPRPAPER_CORE_WALLPAPER_FIT_MODE_STRETCH` (0)
/// and silently falls back to `cover` (1) for unknown words including `fill`
/// (#2627). Before 0.8 a request has no such field, and no stretched fit.
#[cfg(not(windows))]
fn set_hyprpaper_via_ipc(
    hyprctl: &mut impl FnMut(&[&str]) -> Result<(), AppError>,
    abs_path: &str,
    monitors: &[String],
) -> Result<(), AppError> {
    let set_all = |hyprctl: &mut dyn FnMut(&[&str]) -> Result<(), AppError>, fit: &str| {
        monitors
            .iter()
            .try_for_each(|monitor| hyprctl(&["wallpaper", &format!("{monitor},{abs_path}{fit}")]))
    };
    let Err(current) = set_all(hyprctl, ",stretch") else {
        return Ok(());
    };
    hyprctl(&["preload", abs_path]).map_err(|legacy| {
        AppError::Other(format!("{current}; pre-0.8 preload also failed: {legacy}"))
    })?;
    set_all(hyprctl, "")
}

/// Get list of active monitor names from Hyprland.
#[cfg(not(windows))]
fn get_hyprland_monitors() -> Result<Vec<String>, AppError> {
    let output = Command::new("hyprctl")
        .args(["monitors", "-j"])
        .output()
        .map_err(|e| AppError::Other(format!("Failed to query monitors: {}", e)))?;

    if !output.status.success() {
        return Err(AppError::Other(format!(
            "hyprctl monitors failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }

    let json_str = String::from_utf8_lossy(&output.stdout);
    let monitors: Vec<serde_json::Value> = serde_json::from_str(&json_str)
        .map_err(|e| AppError::Other(format!("Failed to parse monitor info: {}", e)))?;

    let names: Vec<String> = monitors
        .iter()
        .filter_map(|m| m.get("name").and_then(|n| n.as_str()).map(String::from))
        .collect();

    if names.is_empty() {
        return Err(AppError::Other("No monitors found".to_string()));
    }

    Ok(names)
}

/// Update ~/.config/hypr/hyprpaper.conf with the new wallpaper.
/// Backs up any existing config to hyprpaper.conf.bak before overwriting,
/// since the rewrite discards comments and custom multi-monitor setups.
#[cfg(not(windows))]
fn update_hyprpaper_conf(image_path: &str, monitors: &[String]) -> Result<(), AppError> {
    let config_dir = dirs::config_dir()
        .ok_or_else(|| AppError::Other("Could not determine config directory".into()))?
        .join("hypr");
    std::fs::create_dir_all(&config_dir)
        .map_err(|e| AppError::Other(format!("Failed to create hypr config dir: {}", e)))?;
    let config_path = config_dir.join("hyprpaper.conf");

    if config_path.exists() {
        let backup_path = config_dir.join("hyprpaper.conf.bak");
        std::fs::copy(&config_path, &backup_path)
            .map_err(|e| AppError::Other(format!("Failed to back up hyprpaper.conf: {}", e)))?;
    }

    // hyprpaper 0.8 block syntax, which has no `preload` step (#2088).
    let mut content = String::new();

    for monitor in monitors {
        content.push_str(&format!(
            "wallpaper {{\nmonitor = {}\npath = {}\nfit_mode = fill\n}}\n\n",
            monitor, image_path
        ));
    }

    content.push_str("splash = false\n");

    std::fs::write(&config_path, content)
        .map_err(|e| AppError::Other(format!("Failed to update hyprpaper.conf: {}", e)))?;

    Ok(())
}

/// Set wallpaper using swaybg (kill existing, spawn new).
#[cfg(not(windows))]
fn set_swaybg(path: &str) -> Result<(), AppError> {
    let _ = Command::new("pkill").arg("swaybg").output();
    spawn_reaped(Command::new("swaybg").args(["-o", "*", "-i", path, "-m", "fill"]))
        .map_err(|e| AppError::Other(format!("Failed to start swaybg: {}", e)))?;
    Ok(())
}

/// Set wallpaper using gsettings (GNOME).
#[cfg(not(windows))]
fn set_gnome(path: &str) -> Result<(), AppError> {
    let uri = format!("file://{}", path);
    for key in &["picture-uri", "picture-uri-dark"] {
        let output = Command::new("gsettings")
            .args(["set", "org.gnome.desktop.background", key, &uri])
            .output()
            .map_err(|e| AppError::Other(format!("gsettings failed: {}", e)))?;
        if !output.status.success() {
            return Err(AppError::Other(format!(
                "gsettings set {} failed: {}",
                key,
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
    }
    Ok(())
}

/// Set wallpaper using plasma-apply-wallpaperimage (KDE).
#[cfg(not(windows))]
fn set_kde(path: &str) -> Result<(), AppError> {
    let output = Command::new("plasma-apply-wallpaperimage")
        .arg(path)
        .output()
        .map_err(|e| AppError::Other(format!("plasma-apply-wallpaperimage failed: {}", e)))?;

    if !output.status.success() {
        return Err(AppError::Other(format!(
            "KDE wallpaper failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(())
}

/// Set wallpaper using xfconf-query (XFCE).
#[cfg(not(windows))]
fn set_xfce(path: &str) -> Result<(), AppError> {
    // Discover monitor property paths
    let output = Command::new("xfconf-query")
        .args(["-c", "xfce4-desktop", "-l"])
        .output()
        .map_err(|e| AppError::Other(format!("xfconf-query failed: {}", e)))?;

    if !output.status.success() {
        return Err(AppError::Other(format!(
            "xfconf-query list failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }

    let props = String::from_utf8_lossy(&output.stdout);
    let mut applied = false;
    for line in props.lines() {
        if line.contains("last-image") {
            let set_output = Command::new("xfconf-query")
                .args(["-c", "xfce4-desktop", "-p", line.trim(), "-s", path])
                .output()
                .map_err(|e| AppError::Other(format!("xfconf-query failed: {}", e)))?;
            if !set_output.status.success() {
                return Err(AppError::Other(format!(
                    "xfconf-query set {} failed: {}",
                    line.trim(),
                    String::from_utf8_lossy(&set_output.stderr).trim()
                )));
            }
            applied = true;
        }
    }

    if !applied {
        return Err(AppError::Other(
            "No XFCE desktop last-image properties found".to_string(),
        ));
    }
    Ok(())
}

/// Set wallpaper using feh (generic X11 WMs).
#[cfg(not(windows))]
fn set_feh(path: &str) -> Result<(), AppError> {
    let output = Command::new("feh")
        .args(["--bg-fill", path])
        .output()
        .map_err(|e| AppError::Other(format!("feh failed: {}", e)))?;
    if !output.status.success() {
        return Err(AppError::Other(format!(
            "feh failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

/// Set wallpaper on Windows via `SystemParametersInfo(SPI_SETDESKWALLPAPER)`.
///
/// Shells out to PowerShell (always present as `powershell.exe`) rather than
/// linking user32 directly, so no unsafe FFI or extra crate is needed. The
/// path is passed in an env var, never interpolated into the script. It must
/// be a plain path, not the verbatim one `fs::canonicalize` yields: for a
/// share, a mapped drive or WSL that is `\\?\UNC\...`, which names no file
/// once its prefix is cut off (#2129).
#[cfg(windows)]
fn set_windows(path: &std::path::Path) -> Result<(), AppError> {
    let converted = dirs::data_local_dir()
        .ok_or_else(|| AppError::Other("Could not determine the app data folder".into()))?
        .join("tauri-explorer")
        .join("wallpaper.png");
    let picture = windows_picture::displayable(&std::path::absolute(path)?, &converted)?;

    const SPI_SETDESKWALLPAPER: i32 = 0x0014; // 20
    const SPIF_UPDATEINIFILE_SENDCHANGE: i32 = 0x03; // persist + broadcast
    let script = format!(
        r#"
Add-Type -Namespace Win32 -Name Wp -MemberDefinition '[DllImport("user32.dll", CharSet=CharSet.Unicode, SetLastError=true)] public static extern bool SystemParametersInfo(int uAction, int uParam, string lpvParam, int fuWinIni);'
$ok = [Win32.Wp]::SystemParametersInfo({}, 0, $env:WALLPAPER_PATH, {})
if (-not $ok) {{ exit 1 }}
"#,
        SPI_SETDESKWALLPAPER, SPIF_UPDATEINIFILE_SENDCHANGE
    );

    use crate::process_ext::NoConsole;
    let output = Command::new("powershell")
        .no_console()
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .env("WALLPAPER_PATH", &picture)
        .output()
        .map_err(|e| AppError::Other(format!("powershell failed: {}", e)))?;

    if !output.status.success() {
        return Err(AppError::Other(format!(
            "Failed to set wallpaper: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

/// What a successful wallpaper change could not do, for the UI to report.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WallpaperOutcome {
    /// A short notice when only part of the request was applied (macOS:
    /// "Could only change wallpaper on some displays" / "… on the current
    /// Space"); None when everything was changed. Details go to the log.
    pub notice: Option<String>,
}

/// The resolved path as the text every wallpaper backend takes.
#[cfg(not(windows))]
fn resolved_text(path: &std::path::Path) -> Result<String, AppError> {
    let resolved = std::fs::canonicalize(path)
        .map_err(|e| AppError::Other(format!("Failed to resolve path: {}", e)))?;
    crate::wire_path::text_path(&resolved).map(str::to_owned)
}

/// Set the given image as desktop wallpaper.
/// Auto-detects the desktop environment and uses the appropriate tool.
/// The app's `set_as_wallpaper` command is a thin wrapper over this.
pub async fn set_as_wallpaper(path: String) -> Result<WallpaperOutcome, AppError> {
    // Wallpaper backends take text arguments (ADR 0031).
    let path = crate::wire_path::native_text(&path)?.into_owned();
    tokio::task::spawn_blocking(move || set_as_wallpaper_sync(path)).await?
}

fn set_as_wallpaper_sync(path: String) -> Result<WallpaperOutcome, AppError> {
    let file_path = PathBuf::from(&path);

    if !file_path.exists() {
        return Err(AppError::NotFound(path));
    }

    if !is_wallpaper_image(&file_path) {
        return Err(AppError::Other(
            "File is not a supported image format".to_string(),
        ));
    }

    #[cfg(not(windows))]
    let abs_path = resolved_text(&file_path)?;

    let backend = detect_wallpaper_backend();
    log::info!("Setting wallpaper via {:?} backend", backend_name(&backend));
    let complete = |r: Result<(), AppError>| r.map(|()| WallpaperOutcome::default());
    match backend {
        #[cfg(not(windows))]
        WallpaperBackend::MacOs => set_macos(&abs_path),
        #[cfg(not(windows))]
        WallpaperBackend::Hyprpaper => complete(set_hyprpaper(&abs_path)),
        #[cfg(not(windows))]
        WallpaperBackend::Swaybg => complete(set_swaybg(&abs_path)),
        #[cfg(not(windows))]
        WallpaperBackend::Gnome => complete(set_gnome(&abs_path)),
        #[cfg(not(windows))]
        WallpaperBackend::Kde => complete(set_kde(&abs_path)),
        #[cfg(not(windows))]
        WallpaperBackend::Xfce => complete(set_xfce(&abs_path)),
        #[cfg(not(windows))]
        WallpaperBackend::Feh => complete(set_feh(&abs_path)),
        #[cfg(windows)]
        WallpaperBackend::Windows => complete(set_windows(&file_path)),
        #[cfg(not(windows))]
        WallpaperBackend::Unknown => Err(AppError::Other(
            "Could not detect desktop environment. Supported: macOS, Hyprland (hyprpaper), Sway, GNOME, KDE, XFCE, feh".to_string(),
        )),
    }
}

fn backend_name(b: &WallpaperBackend) -> &'static str {
    match b {
        #[cfg(not(windows))]
        WallpaperBackend::MacOs => "macos",
        #[cfg(not(windows))]
        WallpaperBackend::Hyprpaper => "hyprpaper",
        #[cfg(not(windows))]
        WallpaperBackend::Swaybg => "swaybg",
        #[cfg(not(windows))]
        WallpaperBackend::Gnome => "gnome",
        #[cfg(not(windows))]
        WallpaperBackend::Kde => "kde",
        #[cfg(not(windows))]
        WallpaperBackend::Xfce => "xfce",
        #[cfg(not(windows))]
        WallpaperBackend::Feh => "feh",
        #[cfg(windows)]
        WallpaperBackend::Windows => "windows",
        #[cfg(not(windows))]
        WallpaperBackend::Unknown => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_wallpaper_image() {
        let test_cases = vec![
            ("photo.jpg", true),
            ("photo.JPG", true),
            ("image.png", true),
            ("pic.webp", true),
            ("doc.pdf", false),
            ("script.sh", false),
            ("video.mp4", false),
        ];

        for (name, expected) in test_cases {
            let path = std::path::Path::new(name);
            assert_eq!(is_wallpaper_image(path), expected, "Failed for: {}", name);
        }
    }

    /// Runs the IPC sequence against a fake `hyprctl hyprpaper` that records
    /// each request and rejects the ones `reject` names (given the request and
    /// how many `preload`s came before it), as hyprpaper does.
    #[cfg(not(windows))]
    fn hyprpaper_ipc(reject: impl Fn(&str, usize) -> bool) -> (Result<(), AppError>, Vec<String>) {
        let mut calls: Vec<String> = Vec::new();
        let monitors = vec!["DP-1".to_string(), "HDMI-A-1".to_string()];
        let result = set_hyprpaper_via_ipc(
            &mut |args: &[&str]| {
                let request = args.join(" ");
                let preloaded = calls.iter().filter(|c| c.starts_with("preload ")).count();
                calls.push(request.clone());
                if reject(&request, preloaded) {
                    Err(AppError::Other(format!(
                        "hyprctl hyprpaper {request} failed: error: invalid hyprpaper request"
                    )))
                } else {
                    Ok(())
                }
            },
            "/w/a.png",
            &monitors,
        );
        (result, calls)
    }

    #[test]
    #[cfg(not(windows))]
    fn hyprpaper_0_8_gets_wallpaper_requests_without_preload() {
        // hyprpaper 0.8 rejects `preload` (#2088).
        let (result, calls) = hyprpaper_ipc(|r, _| r.starts_with("preload "));
        result.unwrap();
        assert_eq!(
            calls,
            [
                "wallpaper DP-1,/w/a.png,stretch",
                "wallpaper HDMI-A-1,/w/a.png,stretch"
            ]
        );
    }

    #[test]
    #[cfg(not(windows))]
    fn pre_0_8_hyprpaper_preloads_once_its_wallpaper_request_is_rejected() {
        // Before 0.8, `wallpaper` fails until the image is preloaded.
        let (result, calls) =
            hyprpaper_ipc(|r, preloaded| r.starts_with("wallpaper ") && preloaded == 0);
        result.unwrap();
        assert_eq!(
            calls,
            [
                "wallpaper DP-1,/w/a.png,stretch",
                "preload /w/a.png",
                "wallpaper DP-1,/w/a.png",
                "wallpaper HDMI-A-1,/w/a.png",
            ]
        );
    }

    #[test]
    #[cfg(not(windows))]
    fn hyprpaper_ipc_reports_both_protocols_when_neither_is_accepted() {
        let (result, calls) = hyprpaper_ipc(|_, _| true);
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains("wallpaper DP-1,/w/a.png,stretch failed"),
            "{error}"
        );
        assert!(error.contains("pre-0.8 preload also failed"), "{error}");
        assert_eq!(
            calls,
            ["wallpaper DP-1,/w/a.png,stretch", "preload /w/a.png"]
        );
    }

    #[test]
    #[cfg(not(windows))]
    fn hyprpaper_0_8_silent_success_is_a_success() {
        // 0.8's `hyprctl hyprpaper wallpaper ...` exits 0 and prints nothing.
        assert_eq!(hyprctl_reply(true, "", ""), Ok(()));
    }

    #[test]
    #[cfg(not(windows))]
    fn hyprpaper_replies_that_are_errors_are_failures() {
        // 0.8: non-zero exit, `error: ...` logged. Pre-0.8: exit 0 with text.
        assert!(hyprctl_reply(false, "", "error: invalid hyprpaper request").is_err());
        assert!(hyprctl_reply(true, "wallpaper failed: no such file", "").is_err());
        assert_eq!(hyprctl_reply(true, "ok\n", ""), Ok(()));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn spawned_wallpaper_daemons_do_not_linger_as_zombies() {
        let pid = spawn_reaped(&mut Command::new("true")).unwrap();
        let proc_stat = format!("/proc/{pid}/stat");
        let gone = (0..200).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            !std::path::Path::new(&proc_stat).exists()
        });
        assert!(gone, "child {pid} was never reaped");
    }

    #[test]
    fn a_partial_macos_result_reaches_the_ui_as_its_short_notice_only() {
        let partial = macos::Partial {
            user: macos::CURRENT_SPACE,
            detail: "other Spaces unchanged: macOS kept its per-Space wallpapers".into(),
        };
        assert_eq!(
            macos_outcome(Ok(Some(partial))).unwrap(),
            WallpaperOutcome {
                notice: Some("Could only change wallpaper on the current Space".into())
            }
        );
        assert_eq!(
            macos_outcome(Ok(None)).unwrap(),
            WallpaperOutcome::default()
        );
        assert!(macos_outcome(Err(AppError::Other("Failed to set wallpaper: x".into()))).is_err());
    }
}
