//! `tauri-explorer [--new-tab] [PATH]` — the app's native GPUI shell (ADR
//! 0032), built as `explorer-gpui` and shipped as `tauri-explorer`. `explorer-gpui --file-chooser-portal` serves the
//! FileChooser portal (Linux; `ui::portal`).

// A release build is a GUI app on Windows, so launching it opens no console
// (as the WebView app's `main.rs`).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    explorer_gpui::model::startup::begin();
    // The Wayland clipboard owner is this binary started with a marker
    // argument (#927): serve it before anything else initializes.
    if let Some(code) = explorer_platform::clipboard::run_owner_mode() {
        std::process::exit(code);
    }
    // So is the SVG rasteriser (`model::svg_raster`, #208).
    if let Some(code) = explorer_gpui::model::svg_raster::child_mode() {
        std::process::exit(code);
    }
    // Plugin backends' process groups are anchored by this binary too
    // (`process_supervisor`): unserved, each run would open the app instead.
    #[cfg(unix)]
    if let Some(code) = explorer_platform::process_supervisor::early_mode() {
        std::process::exit(code);
    }
    // The uninstallers' (`src-tauri/windows`).
    #[cfg(windows)]
    if let Some(code) = explorer_platform::open_dialog::unregister_if_requested() {
        std::process::exit(code);
    }
    if let Some(code) = explorer_platform::installed_plugins::cli::run_if_requested() {
        std::process::exit(code);
    }
    if let Some(code) =
        explorer_platform::diagnostics_cli::run_if_requested(explorer_gpui::ui::about::VERSION)
    {
        std::process::exit(code);
    }
    #[cfg(all(target_os = "linux", not(debug_assertions)))]
    detach_from_terminal();
    // Large listings' transient buffers must not pin glibc arenas (L:1416):
    // fixed thresholds before any large allocation, as the app sets them.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    explorer_platform::memory_release::configure_allocator();
    // The log file and Report Issue's ring, before anything logs (RD-R1).
    explorer_gpui::model::app_log::install();
    // The FileChooser portal backend (Linux, D-Bus activated): its bus name
    // is owned and served before GPUI starts, as the app owns it before GTK
    // (#1995): xdg-desktop-portal answers nobody until its backends' names
    // appear, and GPUI's start subscribes to the frontend's settings (off
    // the main thread today, so first is the safe order, not a known
    // deadlock). Nothing above writes the environment, and the platform
    // runtime that serves the name lives as long as the process. Without
    // the name this process can serve nothing.
    #[cfg(target_os = "linux")]
    if explorer_platform::portal_mode::is_portal_mode() {
        // A picker needs a display: GPUI without one starts headless, and its
        // pickers would wait unseen, holding the requester and this process
        // for good. Exit as the GTK backend does (`ZED_HEADLESS` asks for
        // headless on purpose).
        if ["WAYLAND_DISPLAY", "DISPLAY", "ZED_HEADLESS"]
            .iter()
            .all(|name| std::env::var_os(name).is_none())
        {
            eprintln!("explorer-gpui: no display to show a file picker on");
            std::process::exit(1);
        }
        let claim =
            explorer_gpui::model::platform::spawn(explorer_platform::portal::claim_bus_name());
        let claimed = futures::executor::block_on(claim).unwrap_or_else(|error| {
            eprintln!("explorer-gpui: could not own the FileChooser bus name: {error}");
            std::process::exit(1)
        });
        return explorer_gpui::ui::run(explorer_gpui::ui::Launch {
            start: None,
            owner: None,
            portal: Some(claimed),
        });
    }
    // Another program's Open dialog (`ui::file_dialog`).
    #[cfg(windows)]
    let dialog = match explorer_gpui::ui::file_dialog::requested() {
        Some(Ok(request)) => Some(request),
        Some(Err(error)) => {
            log::warn!("no file dialog request: {error}");
            std::process::exit(1)
        }
        None => None,
    };
    // Read before anything can change the working directory.
    let process = explorer_gpui::model::launch::Process::current();
    // Wire text (ADR 0031): a non-UTF-8 path argument names its folder.
    let args = explorer_gpui::model::launch::wire_args(std::env::args_os().skip(1));
    let start = explorer_gpui::model::launch::launch_dir(&args, &process);
    explorer_gpui::ui::run(explorer_gpui::ui::Launch {
        start,
        #[cfg(target_os = "linux")]
        owner: claim_profile(&args, &process),
        #[cfg(target_os = "linux")]
        portal: None,
        #[cfg(windows)]
        dialog,
    });
}

/// Frees the terminal that launched the app: the parent exits and the child
/// carries on in its own session. A launch from anywhere else keeps its
/// process, and so does portal mode, whose D-Bus activation tracks it.
/// Must run before anything starts a thread.
#[cfg(all(target_os = "linux", not(debug_assertions)))]
fn detach_from_terminal() {
    use std::io::IsTerminal as _;
    if !std::io::stdin().is_terminal() || explorer_platform::portal_mode::is_portal_mode() {
        return;
    }
    // SAFETY: this process has one thread, and the parent only exits.
    unsafe {
        match libc::fork() {
            0 => {
                libc::setsid();
            }
            pid if pid > 0 => libc::_exit(0),
            _ => {} // The fork failed: stay in the foreground.
        }
    }
}

/// Takes this profile's single instance, or hands the launch to the
/// process that has it and exits (W-R1, the Tauri shell's single-instance
/// routing). Without a runtime dir this process runs on its own. When the
/// instance holding the profile never takes the launch (its main thread is
/// stuck, or it keeps the lock through a long quit), this process exits
/// with an error rather than open a second instance on the same state.
#[cfg(target_os = "linux")]
fn claim_profile(
    args: &[String],
    process: &explorer_gpui::model::launch::Process,
) -> Option<explorer_gpui::model::single_instance::Owner> {
    use explorer_gpui::model::single_instance::{claim, Claim};
    let runtime = dirs::runtime_dir()?;
    let profile = explorer_gpui::model::store::Store::default_path()?
        .parent()?
        .to_path_buf();
    let _ = std::fs::create_dir_all(&profile);
    let request = explorer_gpui::model::launch::forwarded_request(args, process);
    match claim(&runtime, &profile, &request) {
        Ok(Claim::Owner(owner)) => Some(owner),
        Ok(Claim::Forwarded) => std::process::exit(0),
        Ok(Claim::Unanswered { owner }) => {
            let message = explorer_gpui::model::single_instance::unanswered_message(
                owner,
                explorer_gpui::model::single_instance::PATIENCE,
            );
            // stderr reaches the terminal or the session journal; the log
            // facade reaches whatever logger is installed by then.
            eprintln!("explorer-gpui: {message}");
            log::error!("{message}");
            std::process::exit(1)
        }
        Err(e) => {
            eprintln!("explorer-gpui: running without single-instance routing: {e}");
            None
        }
    }
}
