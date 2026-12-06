//! Tauri Explorer app entry point.
//! Issue: tauri-explorer-nv2y, tauri-explorer-hgt6, tauri-explorer-im3m, tauri-explorer-bo8l, tauri-explorer-yclf

// Test fixtures spell UTF-8 temp paths as strings; the lossy-path ban
// (clippy.toml, #1592) is enforced on production code by the non-test build.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub(crate) mod ai;
mod ai_organize;
mod ai_rename;
mod archive;
pub(crate) use explorer_platform::child_env;
mod clipboard;
mod config;
pub mod config_watch;
mod content_search;
mod crash_report;
pub(crate) use explorer_platform::diagnostics;
pub(crate) use explorer_platform::diagnostics_cli;
pub(crate) use explorer_platform::environment;
pub use explorer_platform::error;
mod fal;
mod file_history;
mod file_mutation;
mod file_picker;
mod open_history;
mod os_recent;
mod recent_actions;
mod recent_errors;
mod session_marker;
mod shared_history;
mod tab_transfer;
// pub: criterion benches (src-tauri/benches/) call into
// files::dir_listing::{scan_directory_parallel, sort_entries} directly.
pub mod files;
pub(crate) use explorer_platform::gemini;
pub mod git;
pub mod git_actions;
mod git_avatar;
pub mod git_branch_status;
pub(crate) use explorer_platform::git_common;
pub(crate) use explorer_platform::git_discard;
#[cfg(test)]
#[path = "../test_support/git_discard.rs"]
mod git_discard_tests;
// Only the git tests reach the index-lock leftovers oracle now that
// `git_discard` lives in explorer-platform.
#[cfg(test)]
pub(crate) use explorer_platform::git_index_lock;
pub(crate) use explorer_platform::git_index_reset;
pub mod git_log;
#[cfg(all(target_os = "linux", feature = "e2e-renderer-recovery"))]
#[path = "../test_support/git_observation_probe.rs"]
mod git_observation_probe;
mod git_watch;
mod github;
mod http_timeouts;
pub(crate) use explorer_platform::image_crop;
mod image_operation;
mod installed_plugins;
#[cfg(target_os = "linux")]
mod jsc_workaround;
pub mod launch_args;
mod native_file_drag;
#[cfg(unix)]
pub(crate) use explorer_platform::process_supervisor;
#[cfg(unix)]
mod termination_signals;

/// `tauri-explorer --diagnostics` (#1687): print the environment, log folder,
/// newest crash and WARN/ERROR tail, then exit before any window, webview or
/// single-instance lock exists.
pub fn run_diagnostics_cli() -> Option<i32> {
    environment::set_webview_version_probe(webview_version);
    diagnostics_cli::run_if_requested(env!("CARGO_PKG_VERSION"))
}

/// The webview engine's version for the environment summary (#1683), probed
/// lazily by `environment::summary` off the startup path.
fn webview_version() -> Option<String> {
    tauri::webview_version().ok()
}

/// Install one local plugin package without starting the app.
pub fn run_plugin_install_cli() -> Option<i32> {
    explorer_platform::installed_plugins::cli::run_if_requested()
}

/// Dispatch the private Wayland clipboard owner (#927) before initializing the
/// application.
pub fn run_clipboard_owner() -> Option<i32> {
    clipboard::run_owner_mode()
}

/// Dispatch the private process anchor before initializing the application.
pub fn run_process_supervisor() -> Option<i32> {
    #[cfg(unix)]
    {
        process_supervisor::early_mode()
    }
    #[cfg(not(unix))]
    {
        None
    }
}
mod load_diagnostics;
mod media_duration;
mod memory_release;
mod nano_banana;
mod palette;
pub(crate) use explorer_platform::platform;
mod plugin_job;
#[cfg(target_os = "linux")]
mod portal;
pub(crate) use explorer_platform::process_ext;
mod progress;
mod renderer_owner;
#[cfg(all(target_os = "linux", feature = "e2e-renderer-recovery"))]
#[path = "../test_support/renderer_recovery.rs"]
mod renderer_recovery;
mod update_check;
mod upscale;
mod user_report;
mod user_report_github;
mod user_theme_protocol;
#[cfg(target_os = "linux")]
mod webkit_renderer;
mod window_launch;
/// Non-Linux stub so the command registry stays platform-independent.
#[cfg(not(target_os = "linux"))]
mod portal {
    pub use explorer_platform::portal_mode::is_portal_mode;
}
mod search;
// Only the watcher's change tests reach the search cache directly now that
// Quick Open lives in explorer-platform.
#[cfg(test)]
pub(crate) use explorer_platform::search_cache;
pub mod system;
pub use explorer_platform::task_registry;
mod terminal;
mod thumbnails;
mod wallpaper;
mod warm_pool;
pub(crate) use explorer_platform::wire_path;

#[cfg(all(target_os = "windows", feature = "e2e-webview2-attach"))]
fn e2e_webview2_browser_args() -> String {
    let port = std::env::var("TAURI_E2E_WEBVIEW2_DEBUG_PORT")
        .expect("TAURI_E2E_WEBVIEW2_DEBUG_PORT must be set for e2e-webview2-attach");
    let port = port
        .parse::<u16>()
        .expect("TAURI_E2E_WEBVIEW2_DEBUG_PORT must be a valid TCP port");
    assert_ne!(port, 0, "TAURI_E2E_WEBVIEW2_DEBUG_PORT must not be zero");

    // Calling additional_browser_args replaces WRY's defaults, so preserve
    // them before adding the E2E-only CDP endpoint.
    format!(
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
         --remote-debugging-port={port}"
    )
}
pub mod translucency;
pub(crate) use explorer_platform::wsl;

use system::{
    get_log_dir, log_startup_progress, log_startup_timing, open_recycle_bin, set_window_theme,
};
use tauri_plugin_log::{RotationStrategy, Target, TargetKind, TimezoneStrategy};

// Keep this pre-webview seed aligned with the domain source of truth:
// src/lib/domain/tab-title.ts::formatWindowTitle.
fn window_title(path: &std::path::Path, home: &std::path::Path) -> String {
    if path.as_os_str().is_empty() {
        return "Tauri Explorer".to_string();
    }
    // `path` is a wire path (#1592): its display text replaces escaped bytes.
    let shown =
        |text: &std::ffi::OsStr| wire_path::lossy(text.to_str().unwrap_or_default()).into_owned();
    let display = if path == home {
        "~".to_string()
    } else if path.parent().is_none() || path == std::path::Path::new("/") {
        shown(path.as_os_str())
    } else {
        path.file_name()
            .map(shown)
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| shown(path.as_os_str()))
    };
    format!("{display} - Tauri Explorer")
}

/// Minimal stdout logger for `#[ignore]`d diagnostic tests (git_status.rs,
/// git.rs) run manually against a live WSL distro: `cargo test` normally has
/// no `log` sink installed, so `gitstat:` lines would otherwise be silently
/// dropped. Shared here so both test modules can install it.
#[cfg(test)]
pub(crate) fn init_test_logger() {
    struct StdoutLog;
    impl log::Log for StdoutLog {
        fn enabled(&self, _metadata: &log::Metadata) -> bool {
            true
        }
        fn log(&self, record: &log::Record) {
            println!("[{}] {}", record.level(), record.args());
        }
        fn flush(&self) {}
    }
    // Multiple diagnostic tests may call this; a second install attempt is
    // expected to fail and is intentionally ignored.
    let _ = log::set_boxed_logger(Box::new(StdoutLog));
    log::set_max_level(log::LevelFilter::Debug);
}

/// Process-exit cleanup: cancel AI CLI children and settle installed-plugin
/// mutations. Runs on `RunEvent::Exit`, and from the updater's Windows
/// install path, which exits the process without that event (#1679).
pub(crate) fn release_process_resources() {
    // First: every orderly exit, including update relaunches (#1686).
    session_marker::disarm();
    ai::cancel_all();
    installed_plugins::shutdown();
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// Wire text (ADR 0031) for a native path handed to the frontend before any
/// command runs, such as the launch working directory (#1592).
pub fn wire_text(path: &std::path::Path) -> String {
    wire_path::encode_path(path).into_owned()
}

pub fn run(launch_dir: Option<String>) {
    run_with_process_entry(launch_dir, std::time::Instant::now());
}

/// `run`, told when the process entered `main`. Startup qualification needs the
/// pre-`run` interval (argument parsing, the Linux detach fork) as its own phase
/// rather than as time no recorded clock covers.
pub fn run_with_process_entry(launch_dir: Option<String>, t_process_entry: std::time::Instant) {
    let t_start = std::time::Instant::now();
    // Platform workers share Tauri's global runtime, resolved lazily on their
    // first job, so this starts no runtime threads before the environment
    // writes below (explorer_platform::executor).
    explorer_platform::executor::install(|| tauri::async_runtime::handle().inner().clone());
    // Before anything can probe the environment summary or trace a listing
    // (#2044).
    environment::set_webview_version_probe(webview_version);
    load_diagnostics::set_app_version(env!("CARGO_PKG_VERSION"));
    let t_start_epoch_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs_f64() * 1000.0)
        .unwrap_or(f64::NAN);

    // Keep large transient listing buffers from pinning glibc arenas (#1416).
    memory_release::configure_allocator();
    // Avoid WebKitGTK's DMABuf Wayland protocol errors without giving up
    // composited painting (#1057); see webkit_renderer.
    #[cfg(target_os = "linux")]
    let renderer_plan = webkit_renderer::apply();
    // WebKitGTK 2.52's WebContent process aborts in JSC's collector with the
    // DFG tier enabled (#1026); see jsc_workaround.
    #[cfg(target_os = "linux")]
    let jsc_plan = jsc_workaround::apply(webkit_renderer::runtime_version());
    // The portal backend owns its bus name before Tauri registers the
    // GtkApplication, which would otherwise wait on xdg-desktop-portal while
    // xdg-desktop-portal waits on this name (#1995). After the environment
    // writes above: serving starts the async runtime's threads. Logging is not
    // initialised yet, so the failure goes to stderr (the activation unit's
    // journal). Without the name this process can never serve a request.
    #[cfg(target_os = "linux")]
    let portal_claim = portal::is_portal_mode().then(|| {
        portal::claim_bus_name().unwrap_or_else(|error| {
            eprintln!("portal: could not own the FileChooser bus name: {error}");
            std::process::exit(1);
        })
    });

    let home_dir =
        wire_path::encode_path(&dirs::home_dir().unwrap_or_else(|| std::path::PathBuf::from("/")))
            .into_owned();
    let launch_cwd = launch_dir.unwrap_or_else(|| home_dir.clone());
    let initial_window_title = window_title(
        std::path::Path::new(&launch_cwd),
        std::path::Path::new(&home_dir),
    );

    // Inject launch data into the webview as a synchronous JS global,
    // so the frontend can read it immediately without IPC roundtrips.
    //
    // The saved theme is applied to <html data-theme> in app.html's head
    // script (runs in every window before the bundle parses), not here — that
    // covers child windows too, which don't receive this initialization_script.
    let init_script = format!(
        "window.__LAUNCH_DATA__ = {{ cwd: {}, home: {} }};",
        serde_json::to_string(&launch_cwd).unwrap(),
        serde_json::to_string(&home_dir).unwrap(),
    );

    let t_plugins = std::time::Instant::now();

    // Parse RUST_LOG env var for log level override (default: warn, app crate: info).
    let app_log_level = std::env::var("RUST_LOG")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(log::LevelFilter::Info);

    let builder = tauri::Builder::default()
        .register_uri_scheme_protocol("plugin", |_context, request| {
            let decoded = percent_encoding::percent_decode_str(request.uri().path()).decode_utf8();
            let response = decoded
                .map_err(|_| error::AppError::Other("Invalid asset path".into()))
                .and_then(|path| installed_plugins::serve_asset(&path));
            match response {
                Ok((body, mime)) => tauri::http::Response::builder()
                    .header("Content-Type", mime)
                    .header("Access-Control-Allow-Origin", "*")
                    .header("X-Content-Type-Options", "nosniff")
                    .body(body),
                Err(_) => tauri::http::Response::builder()
                    .status(404)
                    .body(Vec::new()),
            }
            .expect("valid plugin asset response")
        })
        // User colour themes as ordinary stylesheets (#1996). Reads files, so
        // it answers from a blocking task rather than the main thread.
        .register_asynchronous_uri_scheme_protocol(
            user_theme_protocol::SCHEME,
            |_context, request, responder| {
                tauri::async_runtime::spawn_blocking(move || {
                    responder.respond(user_theme_protocol::respond(&request));
                });
            },
        );
    // Route secondary processes before recovery can touch shared plugin state.
    #[cfg(target_os = "linux")]
    let builder = if portal::is_portal_mode() {
        builder
    } else {
        match window_launch::routing_plugin() {
            Ok(plugin) => builder.plugin(plugin),
            Err(cause) => {
                // Without routing this process simply is not single-instance;
                // starting is better than a startup panic (#1597).
                eprintln!("Could not initialize profile launch routing: {cause}");
                builder
            }
        }
    };
    #[cfg(target_os = "macos")]
    let builder = builder.on_web_content_process_terminate(|webview| {
        renderer_owner::on_web_content_terminated(webview);
    });
    #[cfg(target_os = "linux")]
    let builder = builder.plugin(renderer_owner::termination_recovery());
    #[cfg(target_os = "linux")]
    let builder = builder.plugin(native_file_drag::html5_source_lifecycle());
    // Every page learns the platform's window material before its scripts
    // run (#1757), so fresh and warm windows build and style alike.
    let builder = builder.plugin(
        tauri::plugin::Builder::<_, ()>::new("translucency")
            .js_init_script(translucency::init_script(translucency::platform_material()))
            // A JS-created window names its material in its URL; keep a
            // Windows backdrop drawn while it is inactive (#1903). The
            // Rust-built main window does the same after it is built. Not
            // `on_webview_ready`: WebView2 still reports `about:blank` then
            // (tauri#9027), while a started page load carries the real URL.
            // Reloads install again, which replaces the same subclass.
            .on_page_load(|_webview, _payload| {
                #[cfg(target_os = "windows")]
                if _payload.event() == tauri::webview::PageLoadEvent::Started
                    && translucency::url_material(_payload.url())
                        .is_some_and(translucency::Material::is_windows_backdrop)
                {
                    translucency::keep_backdrop_while_inactive(&_webview.window());
                }
            })
            .build(),
    );
    // Every WebView sharing Windows' data directory must use the exact same
    // environment options. Inject the main window's attach-build arguments
    // into every spawning page so fresh and warm descendants preserve them.
    #[cfg(all(target_os = "windows", feature = "e2e-webview2-attach"))]
    let builder = builder.plugin(
        tauri::plugin::Builder::<_, ()>::new("e2e-webview-environment")
            .js_init_script(format!(
                "Object.defineProperty(window, '__E2E_WEBVIEW_BROWSER_ARGS__', {{ value: {} }});",
                serde_json::to_string(&e2e_webview2_browser_args()).unwrap()
            ))
            .build(),
    );

    builder
        .manage(window_launch::Requests::default())
        .manage(window_launch::FocusHistory::default())
        .manage(native_file_drag::Sessions::default())
        .manage(update_check::SelfUpdateJob::default())
        .manage(system::StartupClock {
            started: t_start,
            epoch_ms: t_start_epoch_ms,
        })
        .plugin({
            let mut targets = vec![
                Target::new(TargetKind::LogDir { file_name: None }),
                Target::new(TargetKind::Webview),
                // In-memory WARN/ERROR ring for the report dialog (#1685).
                Target::new(TargetKind::Dispatch(
                    tauri_plugin_log::fern::Dispatch::new()
                        .chain(Box::new(recent_errors::RingLog) as Box<dyn log::Log>),
                )),
            ];
            // Opt-in stream capture lets the qualification runner measure the
            // shipping release profile using the same native readiness logs.
            if cfg!(debug_assertions)
                || std::env::var("TAURI_EXPLORER_LOG_STDOUT").as_deref() == Ok("1")
            {
                targets.push(Target::new(TargetKind::Stdout));
            }
            tauri_plugin_log::Builder::new()
                .level(log::LevelFilter::Warn) // third-party crates: warn only
                .level_for("tauri_explorer", app_log_level)
                .level_for("tauri_explorer_lib", app_log_level)
                // Services moved into the platform crate log under its target.
                .level_for("explorer_platform", app_log_level)
                .rotation_strategy(RotationStrategy::KeepSome(7))
                .max_file_size(10 * 1024 * 1024) // 10 MB
                .timezone_strategy(TimezoneStrategy::UseLocal)
                .targets(targets)
                .build()
        })
        // Load-bearing without any explicit invoke: its init script opens
        // `target="_blank"` and Ctrl/Shift-clicked http(s)/mailto/tel links (Markdown
        // preview, plugin UIs) in the system browser. Wry drops them otherwise.
        .plugin(tauri_plugin_opener::init())
        // Signed self-update (#1679). Driven only from Rust (`update_check`),
        // so no `updater:*` capability is granted to the webviews.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .on_window_event(|window, event| {
            native_file_drag::on_window_event(window, event);
            window_launch::on_window_event(window, event);
            if matches!(event, tauri::WindowEvent::Focused(true)) {
                installed_plugins::notify_pending_install_notices(window);
            }
            if matches!(event, tauri::WindowEvent::Destroyed) {
                ai::cancel_caller(&format!("settings:{}", window.label()));
                renderer_owner::on_window_destroyed(window);
            }
        })
        .on_page_load(|webview, payload| {
            if payload.event() == tauri::webview::PageLoadEvent::Started {
                renderer_owner::on_page_started(&webview.window());
                #[cfg(any(target_os = "macos", target_os = "linux"))]
                renderer_owner::on_document_committed(&webview.window(), payload.url());
            }
        })
        .invoke_handler(tauri::generate_handler![
            ai::ai_connections_read,
            ai::ai_connections_save,
            ai::ai_connection_set_credential,
            ai::ai_connection_clear_credential,
            ai::ai_connection_check,
            ai::ai_connection_test,
            ai::ai_connection_cancel_test,
            ai::ai_text_describe,
            ai::ai_text_generate,
            ai::ai_text_cancel,
            ai::ai_agent_describe,
            ai::ai_agent_run,
            ai::ai_agent_cancel,
            // Launch info
            native_file_drag::start_file_drag,
            native_file_drag::end_html5_file_drag,
            native_file_drag::native_file_drag_clock,
            get_log_dir,
            system::get_app_info,
            user_report::submit_user_report,
            user_report_github::user_report_token_state,
            user_report_github::save_user_report_token,
            user_report_github::clear_user_report_token,
            load_diagnostics::record_slow_load,
            load_diagnostics::recent_slow_loads,
            crash_report::take_crash_report,
            crash_report::log_frontend_error,
            crash_report::record_frontend_crash,
            crash_report::open_external_url,
            recent_errors::recent_errors,
            recent_actions::record_action,
            recent_actions::recent_actions,
            palette::extract_palette,
            config::write_theme_file,
            update_check::prepare_update,
            update_check::install_update,
            log_startup_timing,
            log_startup_progress,
            // Trash operations
            file_mutation::delete_entries,
            file_mutation::restore_trash_items,
            file_mutation::restore_trash_items_to,
            file_mutation::delete_trash_items,
            files::trash_inventory::list_trash,
            files::recovery::commands::file_recovery_list,
            files::recovery::commands::file_recovery_retire_eligible,
            files::recovery::commands::file_recovery_subscribe,
            files::recovery::commands::file_recovery_unsubscribe,
            files::recovery::commands::file_recovery_inspect,
            files::recovery::commands::file_recovery_resolve,
            open_recycle_bin,
            // File operations — directory listing
            files::dir_listing::list_directory,
            files::dir_listing::is_directory_empty,
            files::dir_listing::list_directory_fresh,
            files::dir_listing::start_observed_directory,
            files::pane_sessions::pane_open_session,
            files::pane_sessions::pane_close_session,
            files::pane_sessions::pane_update_view,
            files::pane_sessions::pane_read_range,
            files::pane_sessions::pane_query_paths,
            // Atomic cross-window tab transfer registry (#2007)
            tab_transfer::tab_transfer_begin,
            tab_transfer::tab_transfer_claim,
            tab_transfer::tab_transfer_confirm,
            tab_transfer::tab_transfer_release_claim,
            tab_transfer::tab_transfer_cancel,
            // File operations — CRUD
            files::file_ops::get_home_directory,
            file_mutation::create_directory,
            file_mutation::create_empty_file,
            file_mutation::rename_entry,
            file_mutation::copy_entries,
            file_mutation::move_entries,
            file_mutation::resolve_copy_conflict,
            file_mutation::cancel_copy_session,
            files::file_ops::read_text_file,
            files::file_ops::read_image_data_url,
            files::image_resolution::get_image_resolution,
            files::image_crop::capture_image_crop,
            file_mutation::save_image_crop,
            files::pdf_preview::read_pdf_bytes,
            files::pdf_preview::open_pdf_link,
            #[cfg(feature = "e2e-hooks")]
            files::media_preview::e2e_video_preview_stats,
            files::media_preview::begin_video_preview,
            files::media_preview::prepare_video_preview,
            files::media_preview::prepare_video_audio_preview,
            files::media_preview::release_video_preview,
            files::video_info::probe_video_codec,
            files::video_info::save_file_copy,
            file_mutation::write_text_file,
            file_mutation::create_symlink,
            files::file_ops::estimate_size,
            files::file_ops::check_paths_exist,
            // Filesystem watcher
            files::fs_watcher::watch_directory,
            files::fs_watcher::unwatch_directory,
            // File operations — external apps
            files::external_apps::open_file,
            files::external_apps::open_file_at_line,
            files::external_apps::open_file_with,
            files::open_with::list_open_with_applications,
            files::open_with::open_file_with_application,
            files::external_apps::open_image_with_siblings,
            files::external_apps::open_in_terminal,
            files::external_apps::list_installed_terminals,
            files::shortcuts::resolve_shortcut,
            // Search
            search::fuzzy_search,
            search::start_streaming_search,
            search::cancel_search,
            // Content search (ripgrep)
            content_search::start_content_search,
            content_search::cancel_content_search,
            // Clipboard (Linux native)
            clipboard::clipboard_read_text,
            clipboard::clipboard_publish,
            clipboard::clipboard_snapshot,
            clipboard::clipboard_compare_and_clear,
            clipboard::clipboard_rekey,
            clipboard::clipboard_claim_cut,
            clipboard::clipboard_release_cut,
            clipboard::clipboard_has_image,
            clipboard::clipboard_has_report_attachment,
            clipboard::clipboard_read_report_attachment,
            clipboard::clipboard_paste_image,
            // Thumbnails
            thumbnails::get_thumbnail_data,
            thumbnails::get_micro_thumbnail,
            thumbnails::get_video_thumbnail_data,
            media_duration::get_media_durations,
            thumbnails::get_folder_preview,
            thumbnails::set_ffmpeg_path,
            thumbnails::preview_rendition::get_preview_image,
            // Archive operations
            archive::compress_to_zip,
            archive::cancel_compress,
            archive::cancel_extract,
            archive::extract_archive,
            archive::list_archive_contents,
            // Config file persistence
            config::read_config_file,
            shared_history::shared_history_read,
            shared_history::shared_history_mutate,
            open_history::read_open_history,
            open_history::write_open_history,
            os_recent::os_opened_times,
            config::write_config_file,
            config::list_user_layouts,
            config::ensure_layouts_dir,
            // Git status (legacy: per-file indicators for file list)
            files::git_status::get_git_status,
            files::git_status::cancel_get_git_status,
            // Git source-control backend (#53, #54)
            git::git_init,
            git::git_repo_root,
            git::git_directory_scope,
            git::git_add_to_gitignore,
            git::git_archive_untracked,
            git::git_trash_untracked,
            git::git_status,
            git::cancel_git_status,
            git::git_stage,
            git::git_unstage,
            git::git_apply_patch,
            git::git_discard,
            git::git_diff,
            git::git_commit,
            renderer_owner::native_resource_session,
            file_history::file_history_push,
            file_history::file_history_clear,
            file_history::file_history_execute,
            git_watch::git_watch_repo,
            git_watch::git_unwatch_repo,
            git_avatar::git_author_avatar,
            git_log::git_log,
            git_log::git_refs,
            git_log::git_merge_base,
            git_log::git_commit_files,
            git_log::git_commit_file_diff,
            git_actions::git_checkout,
            git_actions::git_create_branch,
            git_actions::git_create_tag,
            git_actions::git_cherry_pick,
            git_actions::git_revert,
            git_actions::git_merge,
            git_actions::git_rebase,
            git_actions::git_stash_apply,
            git_actions::git_stash_pop,
            git_actions::git_reset,
            git_actions::git_merge_abort,
            git_actions::git_rebase_abort,
            git_actions::git_rebase_continue,
            git_actions::git_cherry_pick_abort,
            git_actions::git_revert_abort,
            git_actions::git_fetch,
            git_actions::cancel_git_network_operation,
            git_actions::git_pull,
            git_actions::git_branch_behind_upstream,
            git_log::git_branch_authors,
            git_branch_status::git_branch_statuses,
            github::git_open_prs,
            github::git_issues_url,
            github::git_pr_action,
            github::git_pr_context,
            github::git_failed_ci_checks,
            github::git_failed_ci_check_log,
            git_actions::git_delete_branch,
            git_actions::git_delete_tag,
            git_actions::git_rename_branch,
            git_actions::git_delete_remote_branch,
            git_actions::git_undo,
            git_actions::git_checkout_tracking,
            git_actions::git_sync_local_branches,
            // Drives / volumes
            files::drives::list_drives,
            files::drives::mount_drive,
            files::drives::drive_updates_live,
            // Wallpaper
            wallpaper::set_as_wallpaper,
            // Nano Banana (AI image editing)
            nano_banana::start_nano_banana_job,
            upscale::start_upscale_job,
            // AI rename suggestions
            ai_rename::ai_suggest_filenames,
            ai_organize::ai_suggest_destination,
            // File-picker portal (xdg-desktop-portal FileChooser backend)
            file_picker::picker_respond,
            file_picker::pick_file,
            installed_plugins::list_installed_plugins,
            installed_plugins::install_plugin,
            installed_plugins::take_pending_plugin_install_notices,
            window_launch::take_window_launch_requests,
            installed_plugins::uninstall_plugin,
            installed_plugins::set_plugin_package_enabled,
            installed_plugins::plugin_backend_invoke,
            installed_plugins::plugin_jobs_snapshot,
            installed_plugins::plugin_job_reveal,
            installed_plugins::plugin_job_cancel,
            installed_plugins::plugin_job_resume,
            installed_plugins::plugin_job_dismiss,
            installed_plugins::ai_operations_snapshot,
            installed_plugins::ai_operation_resolve,
            // Window appearance
            set_window_theme,
            // Pre-warmed window pool
            warm_pool::warm_pool_begin_spawn,
            warm_pool::warm_pool_cancel_spawn,
            warm_pool::warm_pool_register,
            warm_pool::warm_pool_claim,
            warm_pool::warm_pool_activate,
            warm_pool::warm_pool_discard,
            warm_pool::warm_pool_shutdown,
            // Embedded terminal
            terminal::terminal_reserve_id,
            terminal::terminal_spawn,
            terminal::terminal_write,
            terminal::terminal_resize,
            terminal::terminal_kill,
            terminal::terminal_status,
        ])
        .setup(move |app| {
            // Before anything this session logs: earlier lines are the previous session's (#1685).
            if let Ok(log_dir) = tauri::Manager::path(app).app_log_dir() {
                recent_errors::capture_previous_session(log_dir);
            }
            native_file_drag::install_snapshots(app.handle().clone());
            let t_setup = std::time::Instant::now();
            // First in setup: portal mode returns early below, and a renderer
            // crash after window creation is exactly when this line matters.
            #[cfg(target_os = "linux")]
            log::info!(
                "Renderer(webkit): mode={:?} set={:?} unset={:?} reason={}",
                renderer_plan.mode,
                renderer_plan.set,
                renderer_plan.unset,
                renderer_plan.reason,
            );
            #[cfg(target_os = "linux")]
            environment::record_renderer(format!("{:?}", renderer_plan.mode));
            // Off the startup path: one self-describing `Environment:` log
            // line, and the cached summary reports and crash files use (#1683).
            environment::spawn_startup_probe();
            #[cfg(target_os = "linux")]
            log::info!("Renderer(jsc): {jsc_plan:?}");
            // Before any window: the asset scope must serve Preview renditions
            // from the cache (its `$HOME/**/*` glob skips dot-dirs, #1054).
            thumbnails::preview_rendition::allow_rendition_assets(app);
            installed_plugins::initialize(app.handle().clone())?;

            // Before any window exists, so every mutation command can admit.
            // Without a data directory, mutations fail rather than run unadmitted.
            #[cfg(target_os = "linux")]
            match tauri::Manager::path(app).app_local_data_dir() {
                Ok(data) => {
                    tauri::Manager::manage(app, files::recovery::Runtime::new(data.join("file-recovery")));
                }
                Err(error) => log::error!("File recovery storage is unavailable: {error}"),
            }
            #[cfg(all(target_os = "linux", feature = "e2e-renderer-recovery"))]
            files::recovery::native_probe::seed(app.handle())?;

            // Persist panics locally so the next launch can offer a
            // pre-filled GitHub issue (#184). Local files only — no telemetry.
            if let Ok(log_dir) = tauri::Manager::path(app).app_log_dir() {
                let crashes = log_dir.join("crashes");
                crash_report::prune_consumed_reports(&crashes, std::time::SystemTime::now());
                crash_report::install_panic_hook(crashes);
            }

            // Initialize filesystem watcher for auto-refresh
            files::fs_watcher::init_watcher(app.handle());

            // Removable-volume discovery: one UDisks2 subscription per process,
            // connected lazily on the first `list_drives` (#888).
            #[cfg(target_os = "linux")]
            files::linux_volumes::init_monitor(app.handle());

            // Portal-backend mode: no main window — serve the FileChooser
            // D-Bus interface and open picker windows on demand.
            if portal::is_portal_mode() {
                #[cfg(target_os = "linux")]
                if let Some(claimed) = portal_claim {
                    portal::start_portal_service(app.handle(), claimed);
                }
                return Ok(());
            }

            // Apply external edits to settings.json / user themes live (#599).
            // After the portal branch: picker windows never start the frontend
            // listener, so a watcher there would be a thread with no audience.
            config_watch::init_config_watcher(app.handle());

            // Unclean-exit detection (#1686): main process only, so after the
            // portal branch; single-instance hand-offs never reach setup.
            // Release builds only, unless opted in (`session_marker::enabled`).
            // Signals first: an armed marker must never meet a stop request
            // under the default action, which skips every cleanup.
            if session_marker::enabled() {
                #[cfg(unix)]
                {
                    let handle = app.handle().clone();
                    if let Err(error) = termination_signals::install(move || handle.exit(0)) {
                        log::warn!("Termination signal handling is unavailable: {error}");
                    }
                }
                if let Ok(log_dir) = tauri::Manager::path(app).app_log_dir() {
                    session_marker::start(log_dir, env!("CARGO_PKG_VERSION"));
                }
            }

            // Create window programmatically so we can inject initialization_script.
            // This replaces the static window definition in tauri.conf.json.
            let mut builder = tauri::WebviewWindowBuilder::new(
                app,
                "main",
                tauri::WebviewUrl::App("index.html".into()),
            )
            .title(initial_window_title)
            .inner_size(1200.0, 800.0)
            .decorations(cfg!(target_os = "macos"))
            .accept_first_mouse(true)
            .initialization_script(&init_script);

            #[cfg(target_os = "macos")]
            {
                let settings_json = config::config_dir()
                    .ok()
                    .and_then(|dir| std::fs::read_to_string(dir.join("settings.json")).ok())
                    .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());

                let integrated = settings_json
                    .as_ref()
                    .and_then(|v| v.get("integratedTitleBar")?.as_bool())
                    .unwrap_or(false);
                if integrated {
                    builder = builder
                        .title_bar_style(tauri::TitleBarStyle::Overlay)
                        .hidden_title(true);
                }

            }

            // Windows: E2E WebView2 attach arguments.
            #[cfg(target_os = "windows")]
            {
                // GitHub's Windows runner starts the host elevated. WebView2
                // deliberately ignores WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS
                // in elevated processes, so the E2E harness must configure
                // its CDP port through CoreWebView2EnvironmentOptions instead.
                // The Cargo feature keeps this unreachable in shipped builds.
                #[cfg(feature = "e2e-webview2-attach")]
                {
                    builder = builder.additional_browser_args(&e2e_webview2_browser_args());
                }
            }

            // Translucency (#1757): the platform's window material (macOS
            // vibrancy, Windows acrylic or Mica). Window transparency is fixed
            // at creation, so the setting reaches this window on the next
            // launch. A system backdrop keeps Windows' rounded corners. The
            // page learns which material this window got from its own
            // initialization script rather than inferring it from settings,
            // which may have changed (or failed to load) since.
            let window_material = translucency::platform_material().filter(|_| {
                let settings_json = config::config_dir()
                    .ok()
                    .and_then(|dir| std::fs::read_to_string(dir.join("settings.json")).ok())
                    .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
                translucency::translucency_enabled(settings_json.as_ref())
            });
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            if let Some(material) = window_material {
                builder = builder
                    .transparent(true)
                    .effects(translucency::effects(material));
            }
            builder =
                builder.initialization_script(translucency::window_init_script(window_material));

            let _main_window = builder.build()?;
            #[cfg(target_os = "windows")]
            if window_material.is_some_and(translucency::Material::is_windows_backdrop) {
                translucency::keep_backdrop_while_inactive(&_main_window.as_ref().window());
            }
            let t_window_built = std::time::Instant::now();
            #[cfg(all(target_os = "linux", feature = "e2e-renderer-recovery"))]
            renderer_recovery::start(app.handle())?;

            // WARM_MEASURE=1: also spawn a hidden measure-mode warm window
            // (see runWarmWindow in warm-window.ts). It boots, self-fires one
            // activation, and logs `Startup(warm-activate): show=Xms` — a
            // keypress-free latency probe for platforms with no WebDriver
            // (macOS CI): launch with the env var, wait, grep the app log.
            if std::env::var("WARM_MEASURE").is_ok() {
                let measure = tauri::WebviewWindowBuilder::new(
                    app,
                    "explorer-warm-measure",
                    tauri::WebviewUrl::App("index.html".into()),
                )
                .initialization_script("window.__WARM_MEASURE__ = true;")
                .visible(false)
                .skip_taskbar(true)
                .inner_size(1200.0, 800.0);
                #[cfg(all(target_os = "windows", feature = "e2e-webview2-attach"))]
                let measure = measure.additional_browser_args(&e2e_webview2_browser_args());
                measure.build()?;
            }

            log::info!(
                "Startup: pre-builder={:?} builder→setup={:?} setup→window-built={:?} total={:?}",
                t_plugins - t_start,
                t_setup - t_plugins,
                t_window_built - t_setup,
                t_window_built - t_start,
            );
            log::info!(
                "Startup(native-window): window=main app-run-epoch-ms={:.3} process-entry-to-run={:.1}ms window-built={:.1}ms",
                t_start_epoch_ms,
                (t_start - t_process_entry).as_secs_f64() * 1000.0,
                (t_window_built - t_start).as_secs_f64() * 1000.0,
            );
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|app, event| {
            if matches!(&event, tauri::RunEvent::Exit) {
                release_process_resources();
            }
            // Portal mode has no persistent window: closing the last picker
            // must not exit the service. Only its idle policy exits it, through
            // an explicit `exit(code)` (#1427).
            if portal::is_portal_mode() {
                if let tauri::RunEvent::ExitRequested { code: None, api, .. } = &event {
                    api.prevent_exit();
                }
            } else if matches!(&event, tauri::RunEvent::ExitRequested { .. }) {
                // Nothing prevents a main-process exit: the stop is orderly
                // from here, even if teardown (WebKitGTK) then hangs and the
                // user kills the process (#1686).
                session_marker::disarm();
            }
            if let tauri::RunEvent::WindowEvent {
                label,
                event: tauri::WindowEvent::Destroyed,
                ..
            } = &event
            {
                warm_pool::on_window_destroyed(app, label);
                terminal::on_window_destroyed(label);
            }
            // WebView2 quirk (#415): activating the window (Alt+Tab, taskbar)
            // focuses the native window but NOT the webview's keyboard focus —
            // shortcuts are dead until the user clicks inside. Re-asserting
            // focus moves keyboard focus into the webview. Windows-only: the
            // other platforms hand focus over correctly, and re-entrant
            // set_focus is pointless there.
            #[cfg(windows)]
            if let tauri::RunEvent::WindowEvent {
                label,
                event: tauri::WindowEvent::Focused(true),
                ..
            } = &event
            {
                use tauri::Manager;
                if let Some(w) = app.get_webview_window(label) {
                    let _ = w.set_focus();
                }
            }
        });
    git_watch::shutdown();
}

#[cfg(test)]
mod window_title_tests {
    use super::window_title;
    use std::path::Path;

    #[test]
    fn window_title_formats_initial_cwd_without_a_generic_flash() {
        let home = Path::new("/home/alice");
        assert_eq!(
            window_title(Path::new("/work/tauri-explorer"), home),
            "tauri-explorer - Tauri Explorer"
        );
        assert_eq!(window_title(home, home), "~ - Tauri Explorer");
        assert_eq!(window_title(Path::new("/"), home), "/ - Tauri Explorer");
        assert_eq!(window_title(Path::new(""), home), "Tauri Explorer");
    }
}
