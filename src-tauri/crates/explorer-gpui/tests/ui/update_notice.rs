//! Update notice & automatic-update contract (#185, #650, #1679, #1901).
//! Mirrors `e2e/update-notice.spec.ts`, `e2e/update-notice-theme.spec.ts`,
//! and `e2e/auto-update.spec.ts` against injected `update_checker`,
//! `update_installer`, and `url_opener` doubles (nothing touches the network
//! or launches a browser).

use crate::common;

use std::cell::RefCell;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::settings::SettingKey;
use explorer_gpui::domain::toast::ToastKind;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::app_state::{AfterInstall, AppState, BlockingPool};
use explorer_gpui::ui::workspace::WorkspaceView;
use explorer_platform::update_check::{system_updater::SystemUpdater, UpdateOffer};
use futures::FutureExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext,
    WindowBounds, WindowOptions,
};
use tempfile::TempDir;

const PAST_STARTUP_DELAY: Duration = Duration::from_secs(6);

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

const NEW_IMAGE: &str = "/opt/Tauri_Explorer.AppImage";

#[derive(Clone)]
enum CheckReply {
    Offer {
        version: String,
        url: String,
        self_updatable: bool,
        system_updater: Option<SystemUpdater>,
    },
    UpToDate,
    Fail(String),
}

struct Options {
    theme: &'static str,
    auto_update: bool,
    last_checked_ms: Option<u64>,
    reply: CheckReply,
    install_error: Option<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            theme: "dark",
            auto_update: true,
            last_checked_ms: None,
            reply: CheckReply::Offer {
                version: "9.9.9".into(),
                url: "https://github.com/xnmp/tauri-explorer/releases/tag/v9.9.9".into(),
                self_updatable: false,
                system_updater: None,
            },
            install_error: None,
        }
    }
}

struct Fixture {
    _dir: TempDir,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    check_calls: Rc<RefCell<Vec<bool>>>,
    install_calls: Rc<RefCell<usize>>,
    opened_urls: Rc<RefCell<Vec<String>>>,
}

fn fixture(cx: &mut TestAppContext, opts: Options) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::write(root.join("notes.txt"), "notes").unwrap();
    let start = explorer_gpui::domain::wire::to_wire(&root);

    let check_calls: Rc<RefCell<Vec<bool>>> = Rc::default();
    let install_calls: Rc<RefCell<usize>> = Rc::default();
    let opened_urls: Rc<RefCell<Vec<String>>> = Rc::default();

    cx.executor().allow_parking();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        state.settings.theme = opts.theme.into();
        state.settings.auto_update = opts.auto_update;
        state.store.last_update_check_ms = opts.last_checked_ms;

        let calls = check_calls.clone();
        let reply = opts.reply.clone();
        state.update_checker = Rc::new(move |auto_install| {
            calls.borrow_mut().push(auto_install);
            let reply = reply.clone();
            Box::pin(async move {
                match reply {
                    CheckReply::Offer {
                        version,
                        url,
                        self_updatable,
                        system_updater,
                    } => Ok(Some(UpdateOffer {
                        version,
                        url,
                        ready: auto_install && self_updatable,
                        system_updater,
                    })),
                    CheckReply::UpToDate => Ok(None),
                    CheckReply::Fail(msg) => Err(msg),
                }
            })
        });

        let installs = install_calls.clone();
        let install_error = opts.install_error.clone();
        state.update_installer = Rc::new(move || {
            *installs.borrow_mut() += 1;
            let err = install_error.clone();
            Box::pin(async move {
                match err {
                    Some(msg) => Err(msg),
                    None => Ok(AfterInstall::Relaunch(NEW_IMAGE.into())),
                }
            })
        });

        let urls = opened_urls.clone();
        state.url_opener = Rc::new(move |url, _| {
            urls.borrow_mut().push(url.to_string());
            Ok(())
        });

        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1200.), px(800.)),
        };
        let window_opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        gpui_kit::open_window(window_opts, cx, move |w, cx| {
            cx.new(|cx| WorkspaceView::new(start, w, cx))
        })
        .expect("window")
    });

    let fx = Fixture {
        _dir: dir,
        handle,
        ws,
        check_calls,
        install_calls,
        opened_urls,
    };
    settle(cx, &fx);
    fx
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

fn texts(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    cx.update_window(fx.handle, |_, w, _| {
        gpui_kit::base::test_support::texts(w)
            .into_iter()
            .map(|t| t.text().to_string())
            .collect()
    })
    .unwrap()
}

fn shown(cx: &mut TestAppContext, fx: &Fixture, id: &'static str) -> bool {
    cx.update_window(fx.handle, |_, w, _| w.try_find(id).is_some())
        .unwrap()
}

fn click(cx: &mut TestAppContext, fx: &Fixture, id: &'static str) {
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        w.click(id, cx)
    })
    .unwrap();
    settle(cx, fx);
}

fn run_command(cx: &mut TestAppContext, fx: &Fixture, cmd: CommandId) {
    cx.update_window(fx.handle, |_, w, cx| {
        fx.ws.update(cx, |ws, cx| ws.run(cmd, w, cx));
    })
    .unwrap();
    settle(cx, fx);
}

#[gpui_kit::test]
fn update_notice_appears_after_5s_and_dismisses(cx: &mut TestAppContext) {
    let fx = fixture(cx, Options::default());
    assert!(
        !shown(cx, &fx, "update-notice"),
        "notice waits for startup delay"
    );

    cx.executor().advance_clock(PAST_STARTUP_DELAY);
    settle(cx, &fx);
    assert!(shown(cx, &fx, "update-notice"));
    assert!(texts(cx, &fx)
        .iter()
        .any(|t| t.contains("9.9.9 is available")));

    click(cx, &fx, "update-notice-dismiss");
    assert!(!shown(cx, &fx, "update-notice"));
}

#[gpui_kit::test]
fn update_check_is_throttled_after_a_recent_check(cx: &mut TestAppContext) {
    let stamped = now_epoch_ms();
    let fx = fixture(
        cx,
        Options {
            last_checked_ms: Some(stamped),
            ..Default::default()
        },
    );

    cx.executor().advance_clock(PAST_STARTUP_DELAY);
    settle(cx, &fx);
    assert!(!shown(cx, &fx, "update-notice"));
    assert!(fx.check_calls.borrow().is_empty());
    assert_eq!(
        cx.read(|cx| AppState::get(cx).store.last_update_check_ms),
        Some(stamped)
    );
}

#[gpui_kit::test]
fn check_for_updates_command_bypasses_throttle_and_reoffers_after_dismiss(cx: &mut TestAppContext) {
    let fx = fixture(
        cx,
        Options {
            last_checked_ms: Some(now_epoch_ms()),
            ..Default::default()
        },
    );

    run_command(cx, &fx, CommandId::CheckForUpdates);
    assert!(shown(cx, &fx, "update-notice"));
    assert!(texts(cx, &fx)
        .iter()
        .any(|t| t.contains("9.9.9 is available")));

    click(cx, &fx, "update-notice-dismiss");
    assert!(!shown(cx, &fx, "update-notice"));

    run_command(cx, &fx, CommandId::CheckForUpdates);
    assert!(shown(cx, &fx, "update-notice"));
    assert_eq!(fx.check_calls.borrow().len(), 2);
}

#[gpui_kit::test]
fn check_for_updates_reports_up_to_date_and_errors(cx: &mut TestAppContext) {
    let fx = fixture(
        cx,
        Options {
            last_checked_ms: Some(now_epoch_ms()),
            reply: CheckReply::UpToDate,
            ..Default::default()
        },
    );

    run_command(cx, &fx, CommandId::CheckForUpdates);
    assert!(!shown(cx, &fx, "update-notice"));
    let toasts = fx.ws.read_with(cx, |ws, _| ws.toasts());
    assert!(
        toasts
            .iter()
            .any(|(k, m)| *k == ToastKind::Success && m == "Tauri Explorer is up to date"),
        "expected up-to-date toast, got: {toasts:?}"
    );

    let fx_err = fixture(
        cx,
        Options {
            last_checked_ms: Some(now_epoch_ms()),
            reply: CheckReply::Fail("offline".into()),
            ..Default::default()
        },
    );
    run_command(cx, &fx_err, CommandId::CheckForUpdates);
    assert!(!shown(cx, &fx_err, "update-notice"));
    let toasts = fx_err.ws.read_with(cx, |ws, _| ws.toasts());
    assert!(
        toasts
            .iter()
            .any(|(k, m)| *k == ToastKind::Error && m.contains("Could not check for updates")),
        "expected error toast, got: {toasts:?}"
    );
}

#[gpui_kit::test]
fn view_release_opens_github_url_and_dismisses_in_dark_and_light_themes(cx: &mut TestAppContext) {
    let release_url = "https://github.com/xnmp/tauri-explorer/releases/tag/v1.8.0";
    for theme in ["dark", "light"] {
        let fx = fixture(
            cx,
            Options {
                theme,
                reply: CheckReply::Offer {
                    version: "1.8.0".into(),
                    url: release_url.into(),
                    self_updatable: false,
                    system_updater: None,
                },
                ..Default::default()
            },
        );
        cx.executor().advance_clock(PAST_STARTUP_DELAY);
        settle(cx, &fx);
        assert!(shown(cx, &fx, "update-notice"));
        assert!(shown(cx, &fx, "update-notice-view"));
        assert!(shown(cx, &fx, "update-notice-dismiss"));
        let stamped = cx.read(|cx| AppState::get(cx).store.last_update_check_ms);
        assert!(stamped.is_some());

        if theme == "dark" {
            click(cx, &fx, "update-notice-view");
            assert_eq!(fx.opened_urls.borrow().as_slice(), &[release_url]);
            assert!(!shown(cx, &fx, "update-notice"));
        } else {
            click(cx, &fx, "update-notice-dismiss");
            assert!(fx.opened_urls.borrow().is_empty());
            assert!(!shown(cx, &fx, "update-notice"));
            assert_eq!(
                cx.read(|cx| AppState::get(cx).store.last_update_check_ms),
                stamped,
                "dismissing preserves lastCheckedAt"
            );
        }
    }
}

#[gpui_kit::test]
fn auto_update_offers_restart_installs_and_handles_later_and_failure(cx: &mut TestAppContext) {
    // 1. Self-updatable offer -> Restart now installs and disables action.
    let fx = fixture(
        cx,
        Options {
            reply: CheckReply::Offer {
                version: "9.9.9".into(),
                url: "https://github.com/xnmp/tauri-explorer/releases/tag/v9.9.9".into(),
                self_updatable: true,
                system_updater: None,
            },
            ..Default::default()
        },
    );
    cx.executor().advance_clock(PAST_STARTUP_DELAY);
    settle(cx, &fx);
    assert_eq!(fx.check_calls.borrow().as_slice(), &[true]);
    assert!(texts(cx, &fx)
        .iter()
        .any(|t| t.contains("9.9.9 is ready to install")));
    assert!(shown(cx, &fx, "update-notice-restart"));
    assert!(shown(cx, &fx, "update-notice-later"));

    let restart = cx.expect_restart();
    click(cx, &fx, "update-notice-restart");
    assert_eq!(*fx.install_calls.borrow(), 1);
    let (path, _) = restart.now_or_never().expect("restarts").unwrap();
    assert_eq!(path, Some(NEW_IMAGE.into()), "into the installed version");
    assert!(texts(cx, &fx)
        .iter()
        .any(|t| t == "Restarting\u{2026} (disabled)"));

    // 2. Later dismisses without installing.
    let fx_later = fixture(
        cx,
        Options {
            reply: CheckReply::Offer {
                version: "9.9.9".into(),
                url: "https://github.com/xnmp/tauri-explorer/releases/tag/v9.9.9".into(),
                self_updatable: true,
                system_updater: None,
            },
            ..Default::default()
        },
    );
    cx.executor().advance_clock(PAST_STARTUP_DELAY);
    settle(cx, &fx_later);
    click(cx, &fx_later, "update-notice-later");
    assert!(!shown(cx, &fx_later, "update-notice"));
    assert_eq!(*fx_later.install_calls.borrow(), 0);

    // 3. Failed install toasts the error and re-enables Restart now.
    let fx_fail = fixture(
        cx,
        Options {
            reply: CheckReply::Offer {
                version: "9.9.9".into(),
                url: "https://github.com/xnmp/tauri-explorer/releases/tag/v9.9.9".into(),
                self_updatable: true,
                system_updater: None,
            },
            install_error: Some("authentication was cancelled".into()),
            ..Default::default()
        },
    );
    cx.executor().advance_clock(PAST_STARTUP_DELAY);
    settle(cx, &fx_fail);
    click(cx, &fx_fail, "update-notice-restart");
    assert_eq!(*fx_fail.install_calls.borrow(), 1);
    let toasts = fx_fail.ws.read_with(cx, |ws, _| ws.toasts());
    assert!(
        toasts
            .iter()
            .any(|(k, m)| *k == ToastKind::Error && m.contains("authentication was cancelled")),
        "expected install failure toast, got: {toasts:?}"
    );
    assert!(texts(cx, &fx_fail).iter().any(|t| t == "Restart now"));
}

#[gpui_kit::test]
fn turning_auto_update_off_keeps_updates_notify_only(cx: &mut TestAppContext) {
    let fx = fixture(
        cx,
        Options {
            reply: CheckReply::Offer {
                version: "9.9.9".into(),
                url: "https://github.com/xnmp/tauri-explorer/releases/tag/v9.9.9".into(),
                self_updatable: true,
                system_updater: None,
            },
            ..Default::default()
        },
    );
    // Toggle autoUpdate off before the 5 s startup timer fires.
    cx.update(|cx| {
        AppState::update_settings(cx, |s| {
            *s = s.toggled(SettingKey::AutoUpdate);
        });
    });
    cx.executor().advance_clock(PAST_STARTUP_DELAY);
    settle(cx, &fx);

    assert_eq!(fx.check_calls.borrow().as_slice(), &[false]);
    assert!(texts(cx, &fx)
        .iter()
        .any(|t| t.contains("9.9.9 is available")));
    assert!(shown(cx, &fx, "update-notice-view"));
    assert!(!shown(cx, &fx, "update-notice-restart"));
}

/// `e2e/update-notice.spec.ts` (#2001): when a system package manager owns
/// the install, the notify-only notice names apt, dnf, arch_install.sh or Nix (#2126).
#[gpui_kit::test]
fn package_managed_update_notice_names_system_updater(cx: &mut TestAppContext) {
    for (updater, expected) in [
        (
            SystemUpdater::Apt,
            "Tauri Explorer 9.9.9 is available. It installs with your system updates (apt).",
        ),
        (
            SystemUpdater::Dnf,
            "Tauri Explorer 9.9.9 is available. It installs with your system updates (dnf).",
        ),
        (
            SystemUpdater::Arch,
            "Tauri Explorer 9.9.9 is available. Run arch_install.sh again to update.",
        ),
        (
            SystemUpdater::Nix,
            "Tauri Explorer 9.9.9 is available. Update it with Nix (nix profile upgrade, or your flake's inputs).",
        ),
    ] {
        let fx = fixture(
            cx,
            Options {
                reply: CheckReply::Offer {
                    version: "9.9.9".into(),
                    url: "https://github.com/xnmp/tauri-explorer/releases/tag/v9.9.9".into(),
                    self_updatable: false,
                    system_updater: Some(updater),
                },
                ..Default::default()
            },
        );
        cx.executor().advance_clock(PAST_STARTUP_DELAY);
        settle(cx, &fx);
        let shown_texts = texts(cx, &fx);
        assert!(
            shown_texts.iter().any(|t| t == expected),
            "{updater:?}: expected {expected:?}, got {shown_texts:?}"
        );
    }
}
