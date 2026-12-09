//! `explorer-gpui [--new-tab] [PATH]` — the native GPUI shell (ADR 0032,
//! user testing only).

fn main() {
    // The Wayland clipboard owner is this binary started with a marker
    // argument (#927): serve it before anything else initializes.
    if let Some(code) = explorer_platform::clipboard::run_owner_mode() {
        std::process::exit(code);
    }
    // So is the SVG rasteriser (`model::svg_raster`, #208).
    if let Some(code) = explorer_gpui::model::svg_raster::child_mode() {
        std::process::exit(code);
    }
    // Read before anything can change the working directory.
    let process = explorer_gpui::model::launch::Process::current();
    // Wire text (ADR 0031): a non-UTF-8 path argument names its folder.
    let args = explorer_gpui::model::launch::wire_args(std::env::args_os().skip(1));
    let start = explorer_gpui::model::launch::launch_dir(&args, &process);
    explorer_gpui::ui::run(explorer_gpui::ui::Launch {
        start,
        #[cfg(target_os = "linux")]
        owner: claim_profile(&args, &process),
    });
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
