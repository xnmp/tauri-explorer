//! Removable volumes, UDisks mount/polkit error feedback, Google Drive
//! sidebar refresh, and Recycle Bin amber icon (#660, #677, #1660, #2056).
//! Mirrors `e2e/linux-removable-volumes.spec.ts`,
//! `e2e/linux-volume-review-evidence.spec.ts`,
//! `e2e/google-drive-sidebar.spec.ts`, and `e2e/recycle-bin-feedback.spec.ts`.

use crate::common;

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::toast::ToastKind;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::{AppState, BlockingPool};
use explorer_gpui::ui::workspace::WorkspaceView;
use explorer_platform::files::drives::{CloudProvider, Drive, DriveKind};
use futures::StreamExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Point, SharedString,
    TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    usb_mount: PathBuf,
    gdrive_mount: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    mount_calls: Rc<RefCell<Vec<String>>>,
    mount_error: Rc<RefCell<Option<String>>>,
}

fn fixture(
    cx: &mut TestAppContext,
    window_size: (f32, f32),
    initial_drives: Vec<Drive>,
) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let home = root.join("home");
    let docs = home.join("Documents");
    let usb_mount = root.join("mnt-usb");
    let gdrive_mount = root.join("mnt-gdrive");
    fs::create_dir_all(&docs).unwrap();
    fs::create_dir_all(&usb_mount).unwrap();
    fs::write(usb_mount.join("photo.jpg"), "jpg").unwrap();
    fs::create_dir_all(gdrive_mount.join("My Drive")).unwrap();

    let start = explorer_gpui::domain::wire::to_wire(&home);
    let usb_wire = explorer_gpui::domain::wire::to_wire(&usb_mount);
    let mount_calls: Rc<RefCell<Vec<String>>> = Rc::default();
    let mount_error: Rc<RefCell<Option<String>>> = Rc::default();

    cx.executor().allow_parking();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        state.drives = initial_drives;

        let calls = mount_calls.clone();
        let err = mount_error.clone();
        let target = usb_wire.clone();
        state.drive_mounter = Rc::new(move |device| {
            calls.borrow_mut().push(device);
            let err = err.borrow().clone();
            let target = target.clone();
            Box::pin(async move {
                match err {
                    Some(msg) => Err(msg),
                    None => Ok(target),
                }
            })
        });

        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(window_size.0), px(window_size.1)),
        };
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, move |w, cx| {
            cx.new(|cx| WorkspaceView::new(start, w, cx))
        })
        .expect("window")
    });

    let fx = Fixture {
        _dir: dir,
        root,
        usb_mount,
        gdrive_mount,
        handle,
        ws,
        mount_calls,
        mount_error,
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

fn click(cx: &mut TestAppContext, fx: &Fixture, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        w.click(id, cx)
    })
    .unwrap();
    settle(cx, fx);
}

/// The accessible name of the address bar's leading icon.
fn anchor_label(cx: &mut TestAppContext, fx: &Fixture) -> Option<String> {
    cx.update_window(fx.handle, |_, w, cx| {
        w.render_frame(cx);
        w.try_find("crumb-anchor")
            .and_then(|e| e.label().map(str::to_string))
    })
    .unwrap()
}

fn unmounted(name: &str, device_id: &str) -> Drive {
    Drive {
        name: name.into(),
        path: None,
        kind: DriveKind::Removable,
        provider: None,
        device_id: Some(device_id.into()),
        detail: None,
    }
}

fn cloud_gdrive(path: &str) -> Drive {
    Drive {
        name: "Google Drive".into(),
        path: Some(path.into()),
        kind: DriveKind::Cloud,
        provider: Some(CloudProvider::GoogleDrive),
        device_id: None,
        detail: None,
    }
}

/// Whether the first removable drive's row draws its "not mounted" icon.
fn unmounted_icon(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    cx.update_window(fx.handle, |_, w, _| {
        w.try_find("side-unmounted-Removable Drives-0").is_some()
    })
    .unwrap()
}

#[gpui_kit::test]
fn linux_volume_sidebar_discovers_mounts_reports_errors_and_removes_volumes(
    cx: &mut TestAppContext,
) {
    let fx = fixture(
        cx,
        (1200., 800.),
        vec![unmounted(
            "USB Backup",
            "/org/freedesktop/UDisks2/block_devices/sdb1",
        )],
    );
    let gdrive_wire = explorer_gpui::domain::wire::to_wire(&fx.gdrive_mount);
    cx.update(|cx| {
        cx.global_mut::<AppState>()
            .drives
            .push(cloud_gdrive(&gdrive_wire));
        cx.refresh_windows();
    });
    settle(cx, &fx);

    // The unmounted drive has its icon; hot-inserted SD Card appears.
    assert!(texts(cx, &fx).iter().any(|t| t == "USB Backup"));
    assert!(unmounted_icon(cx, &fx));

    cx.update(|cx| {
        cx.global_mut::<AppState>().drives.push(unmounted(
            "SD Card",
            "/org/freedesktop/UDisks2/block_devices/sdc1",
        ));
        cx.refresh_windows();
    });
    settle(cx, &fx);
    assert!(texts(cx, &fx).iter().any(|t| t == "SD Card"));

    // Mount error surfaces in a toast, keeps the icon and current directory.
    *fx.mount_error.borrow_mut() = Some("Not authorized to mount USB Backup".into());
    click(cx, &fx, SharedString::from("side-Removable Drives-0"));
    let toasts = fx.ws.read_with(cx, |ws, _| ws.toasts());
    assert!(
        toasts
            .iter()
            .any(|(k, m)| *k == ToastKind::Error && m.contains("Not authorized")),
        "expected mount error toast, got: {toasts:?}"
    );
    assert!(texts(cx, &fx).iter().any(|t| t == "Documents"));
    assert!(unmounted_icon(cx, &fx));
    assert_eq!(fx.mount_calls.borrow().len(), 1);

    // Successful mount navigates to the volume and clears the icon.
    *fx.mount_error.borrow_mut() = None;
    click(cx, &fx, SharedString::from("side-Removable Drives-0"));
    assert!(texts(cx, &fx).iter().any(|t| t == "photo.jpg"));
    assert!(!unmounted_icon(cx, &fx));
    assert_eq!(fx.mount_calls.borrow().len(), 2);

    // Clicking the now-mounted volume navigates directly without calling mount again.
    click(cx, &fx, SharedString::from("side-Removable Drives-0"));
    assert_eq!(
        fx.mount_calls.borrow().len(),
        2,
        "mounted volume must not call drive_mounter again"
    );

    // Removing the mounted volume shows the drive-gone state while keeping Google Drive.
    cx.update(|cx| {
        cx.global_mut::<AppState>()
            .drives
            .retain(|d| d.name != "USB Backup");
        cx.refresh_windows();
    });
    settle(cx, &fx);
    let visible = texts(cx, &fx);
    assert!(!visible.iter().any(|t| t == "USB Backup"));
    assert!(
        visible
            .iter()
            .any(|t| t.contains("This drive was removed or ejected")),
        "expected drive-gone state, got: {visible:?}"
    );
    assert!(visible.iter().any(|t| t == "Google Drive"));
}

/// #2206: the shared discovery drops an rclone remote named after the
/// service ("gdrive") from `Drive::detail`, and keeps one that tells accounts
/// apart ("work"). The sidebar draws exactly that detail beside the name, so
/// "gdrive" no longer repeats "Google Drive" and "work" still shows.
#[gpui_kit::test]
fn google_drive_row_shows_only_an_account_distinguishing_detail(cx: &mut TestAppContext) {
    let fx = fixture(cx, (1200., 800.), vec![]);
    let wire = explorer_gpui::domain::wire::to_wire(&fx.gdrive_mount);
    cx.update(|cx| {
        cx.global_mut::<AppState>().drives.push(cloud_gdrive(&wire));
        cx.refresh_windows();
    });
    settle(cx, &fx);
    let visible = texts(cx, &fx);
    assert!(visible.iter().any(|t| t == "Google Drive"));
    assert!(
        !visible.iter().any(|t| t == "gdrive"),
        "no detail repeats the name: {visible:?}"
    );

    cx.update(|cx| {
        cx.global_mut::<AppState>().drives[0].detail = Some("work".into());
        cx.refresh_windows();
    });
    settle(cx, &fx);
    assert!(
        texts(cx, &fx).iter().any(|t| t == "work"),
        "an account-distinguishing remote name stays"
    );
}

/// #2499: a non-Google rclone mount (e.g. `host:/home/user` mounted at
/// `/home/user/Host`) shows only its mount name under Cloud & Remote, never
/// the raw rclone source spec that crowds the name down to `…`.
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn non_google_rclone_mount_shows_only_its_name_in_sidebar(cx: &mut TestAppContext) {
    let empty = tempfile::tempdir().unwrap();
    let mountinfo = concat!(
        "63 69 0:51 / /home/user/GDrive rw,nosuid,nodev - fuse.rclone gdrive: rw,user_id=1000\n",
        "1364 69 0:70 / /home/user/Host rw,nosuid,nodev - fuse.rclone host:/home/user rw,user_id=1000\n",
    );
    let drives = explorer_platform::files::drives::linux_mount_table_drives(
        mountinfo,
        empty.path(),
        empty.path(),
    );
    let fx = fixture(cx, (1200., 800.), drives);
    settle(cx, &fx);
    let visible = texts(cx, &fx);
    assert!(visible.iter().any(|t| t == "CLOUD & REMOTE"), "{visible:?}");
    assert!(visible.iter().any(|t| t == "Google Drive"), "{visible:?}");
    assert!(visible.iter().any(|t| t == "Host"), "{visible:?}");
    assert!(
        !visible.iter().any(|t| t.contains("host:/home/user")),
        "rclone source spec must be hidden beside the name: {visible:?}"
    );
}

/// #1660 (`L:1660-udisks-auth-message`): the long polkit-missing error toast
/// wraps cleanly inside the viewport so the `udisksctl` remedy is never clipped.
#[gpui_kit::test]
fn mount_refused_without_polkit_agent_shows_full_remedy_inside_viewport(cx: &mut TestAppContext) {
    let fx = fixture(
        cx,
        (900., 640.),
        vec![unmounted(
            "USB Backup",
            "/org/freedesktop/UDisks2/block_devices/sdb1",
        )],
    );
    let message = "Mounting this drive needs authentication, but no authentication agent answered. \
        Start your desktop's polkit agent (for example polkit-gnome-authentication-agent-1, lxpolkit \
        or polkit-kde-authentication-agent-1) and try again, or run `udisksctl mount -b /dev/sdb1` in a terminal.";
    *fx.mount_error.borrow_mut() = Some(message.into());

    click(cx, &fx, SharedString::from("side-Removable Drives-0"));
    let visible = texts(cx, &fx);
    assert!(
        visible
            .iter()
            .any(|t| t.contains("no authentication agent answered")
                && t.contains("udisksctl mount -b /dev/sdb1")),
        "polkit remedy toast must carry full command: {visible:?}"
    );

    let bounds = cx
        .update_window(fx.handle, |_, w, _| {
            w.try_find("toasts").map(|el| el.bounds())
        })
        .unwrap()
        .expect("toasts container bounds");
    assert!(
        bounds.origin.x >= px(0.)
            && bounds.right() <= px(900.)
            && bounds.origin.y >= px(0.)
            && bounds.bottom() <= px(640.),
        "long polkit toast must wrap inside viewport 900x640, got {bounds:?}"
    );
}

/// `e2e/linux-volume-review-evidence.spec.ts`: literal escape labels stay
/// literal, and a UDisks outage refreshes away unmounted rows while keeping
/// mounted and cloud drives clickable without calling mount_drive.
#[gpui_kit::test]
fn literal_escape_labels_and_udisks_outage_keep_mounted_and_cloud_rows(cx: &mut TestAppContext) {
    let fx = fixture(
        cx,
        (1200., 800.),
        vec![
            unmounted("USB Backup", "/org/freedesktop/UDisks2/block_devices/sdb1"),
            unmounted("Raw\\x20", "/org/freedesktop/UDisks2/block_devices/sdd1"),
            unmounted("SD Card", "/org/freedesktop/UDisks2/block_devices/sdc1"),
        ],
    );
    let gdrive_wire = explorer_gpui::domain::wire::to_wire(&fx.gdrive_mount);
    let (tx, mut rx) = futures::channel::mpsc::unbounded::<()>();
    let udisks_gone = Rc::new(RefCell::new(false));
    let gone_for_task = udisks_gone.clone();
    cx.update(|cx| {
        let state = cx.global_mut::<AppState>();
        state.drives.push(cloud_gdrive(&gdrive_wire));
        state.drives_refresh = Some(tx);
        cx.spawn(async move |cx| {
            while rx.next().await.is_some() {
                if *gone_for_task.borrow() {
                    cx.update(|cx| {
                        cx.global_mut::<AppState>()
                            .drives
                            .retain(|d| d.path.is_some());
                        cx.refresh_windows();
                    });
                }
            }
        })
        .detach();
        cx.refresh_windows();
    });
    settle(cx, &fx);

    let visible = texts(cx, &fx);
    assert!(visible.iter().any(|t| t == "Raw\\x20"));
    assert_eq!(fx.mount_calls.borrow().len(), 0);

    // Mount USB Backup cleanly.
    click(cx, &fx, SharedString::from("side-Removable Drives-0"));
    assert!(texts(cx, &fx).iter().any(|t| t == "photo.jpg"));
    let mounts_after_usb = fx.mount_calls.borrow().len();

    // UDisks disappears when clicking SD Card -> error toast + refresh drops unmounted rows.
    *udisks_gone.borrow_mut() = true;
    *fx.mount_error.borrow_mut() = Some("Linux storage service (UDisks2) unavailable".into());
    click(cx, &fx, SharedString::from("side-Removable Drives-2"));

    let toasts = fx.ws.read_with(cx, |ws, _| ws.toasts());
    assert!(
        toasts
            .iter()
            .any(|(k, m)| *k == ToastKind::Error && m.contains("UDisks2")),
        "expected UDisks unavailable toast, got: {toasts:?}"
    );
    let visible = texts(cx, &fx);
    assert!(!visible.iter().any(|t| t == "SD Card"));
    assert!(visible.iter().any(|t| t == "USB Backup"));
    assert!(visible.iter().any(|t| t == "Google Drive"));

    let mounts_before_reclick = fx.mount_calls.borrow().len();
    assert!(mounts_before_reclick > mounts_after_usb);
    click(cx, &fx, SharedString::from("side-Removable Drives-0"));
    assert_eq!(
        fx.mount_calls.borrow().len(),
        mounts_before_reclick,
        "mounted USB Backup stays navigable during UDisks outage without mount_drive"
    );
}

/// `e2e/google-drive-sidebar.spec.ts` (#2056): Cloud & Remote lists Google
/// Drive, opens its mount root, survives discovery refreshes, and renders even
/// when Google Drive is the only cloud drive.
#[gpui_kit::test]
fn google_drive_sidebar_lists_opens_and_survives_refresh(cx: &mut TestAppContext) {
    let fx = fixture(cx, (1200., 800.), vec![]);
    let gdrive_wire = explorer_gpui::domain::wire::to_wire(&fx.gdrive_mount);
    let remote_dir = fx.root.join("remote-sftp");
    fs::create_dir_all(&remote_dir).unwrap();
    let remote_wire = explorer_gpui::domain::wire::to_wire(&remote_dir);
    let usb_wire = explorer_gpui::domain::wire::to_wire(&fx.usb_mount);

    cx.update(|cx| {
        cx.global_mut::<AppState>().drives = vec![
            cloud_gdrive(&gdrive_wire),
            Drive {
                name: "USB Backup".into(),
                path: Some(usb_wire.clone()),
                kind: DriveKind::Removable,
                provider: None,
                device_id: None,
                detail: None,
            },
            Drive {
                name: "Remote".into(),
                path: Some(remote_wire.clone()),
                kind: DriveKind::Cloud,
                provider: None,
                device_id: None,
                detail: None,
            },
        ];
        cx.refresh_windows();
    });
    settle(cx, &fx);

    let visible = texts(cx, &fx);
    assert!(visible.iter().any(|t| t == "CLOUD & REMOTE"));
    assert!(visible.iter().any(|t| t == "Google Drive"));
    assert!(visible.iter().any(|t| t == "USB Backup"));

    // Clicking Google Drive opens its root ("My Drive" visible).
    click(cx, &fx, SharedString::from("side-Cloud & Remote-0"));
    assert!(texts(cx, &fx).iter().any(|t| t == "My Drive"));

    // The address bar marks both kinds of mount with their own icon (#2277).
    assert_eq!(anchor_label(cx, &fx).as_deref(), Some("Google Drive"));
    click(cx, &fx, SharedString::from("side-Removable Drives-0"));
    assert_eq!(anchor_label(cx, &fx).as_deref(), Some("Removable drive"));

    // Discovery refresh keeps Google Drive alongside refreshed remote.
    cx.update(|cx| {
        cx.global_mut::<AppState>().drives = vec![
            cloud_gdrive(&gdrive_wire),
            Drive {
                name: "Remote refreshed".into(),
                path: Some(remote_wire.clone()),
                kind: DriveKind::Cloud,
                provider: None,
                device_id: None,
                detail: None,
            },
        ];
        cx.refresh_windows();
    });
    settle(cx, &fx);
    let visible = texts(cx, &fx);
    assert!(visible.iter().any(|t| t == "Remote refreshed"));
    assert!(visible.iter().any(|t| t == "Google Drive"));

    // Google Drive alone still gets the Cloud & Remote section.
    cx.update(|cx| {
        cx.global_mut::<AppState>().drives = vec![cloud_gdrive(&gdrive_wire)];
        cx.refresh_windows();
    });
    settle(cx, &fx);
    let visible = texts(cx, &fx);
    assert!(visible.iter().any(|t| t == "CLOUD & REMOTE"));
    assert!(visible.iter().any(|t| t == "Google Drive"));
}

/// `e2e/recycle-bin-feedback.spec.ts` (#660): Recycle Bin carries the distinct
/// amber `#d97706` (`rgb(217, 119, 6)`) icon colour in the sidebar.
#[gpui_kit::test]
fn recycle_bin_sidebar_row_uses_amber_icon(cx: &mut TestAppContext) {
    let _fx = fixture(cx, (1200., 800.), vec![]);
    let bin_color = cx.read(|cx| {
        let state = AppState::get(cx);
        let sections = explorer_gpui::ui::sidebar::sections(state, 0);
        sections
            .into_iter()
            .flat_map(|s| s.rows)
            .find(|r| r.label == "Recycle Bin")
            .and_then(|r| r.color)
    });
    assert_eq!(
        bin_color,
        Some(explorer_gpui::domain::theme::Rgba::hex(0xd97706)),
        "Recycle Bin must use #d97706 amber"
    );
}

/// #2232: while a drive mounts, its row says "Mounting…" with a spinner in
/// place of its unmounted icon, a progress notice stays up, and a second click
/// does not start a second mount. Both clear when the mount settles, by
/// success or failure.
#[gpui_kit::test]
fn a_drive_row_shows_a_spinner_while_it_mounts(cx: &mut TestAppContext) {
    let fx = fixture(
        cx,
        (1200., 800.),
        vec![unmounted(
            "USB Backup",
            "/org/freedesktop/UDisks2/block_devices/sdb1",
        )],
    );
    let (release, gate) = futures::channel::oneshot::channel::<Result<String, String>>();
    let gate = Rc::new(RefCell::new(Some(gate)));
    let starts = Rc::new(std::cell::Cell::new(0usize));
    let counted = starts.clone();
    cx.update(|cx| {
        cx.global_mut::<AppState>().drive_mounter = Rc::new(move |_| {
            counted.set(counted.get() + 1);
            let gate = gate.borrow_mut().take().expect("one mount at a time");
            Box::pin(async move { gate.await.unwrap_or_else(|_| Err("dropped".into())) })
        });
    });
    let row = SharedString::from("side-Removable Drives-0");
    assert!(unmounted_icon(cx, &fx));
    let spinner = |cx: &mut TestAppContext| {
        cx.update_window(fx.handle, |_, w, _| {
            w.try_find("side-mount-spinner-Removable Drives-0")
                .is_some()
        })
        .unwrap()
    };
    assert!(!spinner(cx), "no spinner before the click");

    click(cx, &fx, row.clone());
    let shown = texts(cx, &fx);
    assert!(shown.iter().any(|t| t == "Mounting\u{2026}"), "{shown:?}");
    assert!(!unmounted_icon(cx, &fx));
    assert!(spinner(cx), "the row draws its spinner");
    let toasts = fx.ws.read_with(cx, |ws, _| ws.toasts());
    assert!(
        toasts
            .iter()
            .any(|(k, m)| *k == ToastKind::Progress && m == "Mounting USB Backup\u{2026}"),
        "{toasts:?}"
    );
    click(cx, &fx, row);
    assert_eq!(starts.get(), 1, "a second click joins the running mount");

    release.send(Err("Not authorized".into())).unwrap();
    settle(cx, &fx);
    let shown = texts(cx, &fx);
    assert!(unmounted_icon(cx, &fx));
    assert!(!shown.iter().any(|t| t == "Mounting\u{2026}"), "{shown:?}");
    assert!(!spinner(cx));
    let toasts = fx.ws.read_with(cx, |ws, _| ws.toasts());
    assert!(
        !toasts.iter().any(|(k, _)| *k == ToastKind::Progress),
        "the progress notice is gone: {toasts:?}"
    );
    assert!(toasts.iter().any(|(k, _)| *k == ToastKind::Error));
}

fn removable(name: &str, path: &str, detail: Option<&str>) -> Drive {
    Drive {
        name: name.into(),
        path: Some(path.into()),
        kind: DriveKind::Removable,
        provider: None,
        device_id: None,
        detail: detail.map(Into::into),
    }
}

/// #2595: a tab, a split tab's panes, a pane's title and the window on the
/// root of a removable drive have the drive's name, as the sidebar does, and
/// follow it. A folder on the drive has its own.
#[gpui_kit::test]
fn a_tab_on_a_drives_root_has_the_drives_name(cx: &mut TestAppContext) {
    let fx = fixture(cx, (1200., 800.), Vec::new());
    let usb = explorer_gpui::domain::wire::to_wire(&fx.usb_mount);
    let names = |cx: &mut TestAppContext| fx.ws.read_with(cx, |ws, cx| ws.tab_pane_names(cx));
    let go = |cx: &mut TestAppContext, path: &str| {
        let path = path.to_string();
        cx.update_window(fx.handle, |_, w, cx| {
            fx.ws.update(cx, |ws, cx| ws.navigate_active(&path, cx));
            w.render_frame(cx);
        })
        .unwrap();
        settle(cx, &fx);
    };
    let plug = |cx: &mut TestAppContext, name: &str| {
        let drives = vec![removable(name, &usb, None)];
        cx.update(|cx| explorer_gpui::ui::drives::listed_now(drives, cx));
        settle(cx, &fx);
    };
    // What the title row, 38px high, reads.
    let tab_says = |cx: &mut TestAppContext, name: &str| {
        cx.update_window(fx.handle, |_, w, _| {
            (gpui_kit::base::test_support::texts(w).iter())
                .any(|t| t.text() == name && t.bounds().bottom() < px(40.))
        })
        .unwrap()
    };
    go(cx, &usb);
    cx.dispatch_action(fx.handle, Run::keys(CommandId::NewTab));
    settle(cx, &fx);
    assert!(tab_says(cx, "mnt-usb"), "no drive there");
    plug(cx, "TOURO");
    assert!(tab_says(cx, "TOURO") && !tab_says(cx, "mnt-usb"));
    plug(cx, "Backup");
    assert!(tab_says(cx, "Backup"), "it follows the drive");

    go(cx, &usb);
    cx.dispatch_action(fx.handle, Run::keys(CommandId::SplitRight));
    settle(cx, &fx);
    // The new pane is on the home screen.
    assert_eq!(names(cx)[0], "Backup");
    go(cx, &usb);
    assert_eq!(names(cx), ["Backup", "Backup"]);
    plug(cx, "Photos");
    assert_eq!(names(cx), ["Photos", "Photos"]);
    let title = gpui_kit::VisualTestContext::from_window(fx.handle, cx).window_title();
    let title = title.unwrap();
    assert!(
        title.starts_with("Photos"),
        "{title}: the window's follows too"
    );
    let home = explorer_gpui::domain::wire::to_wire(&fx.root.join("home"));
    go(cx, &home);
    assert_eq!(names(cx), ["Photos", "home"]);
}

/// #2597: in the narrow sidebar a Windows drive's icon has its letter, which
/// tells it from the next one; one under its own name does not repeat it, and
/// a drive without a letter has none.
#[gpui_kit::test]
fn a_narrow_sidebar_shows_drive_letters(cx: &mut TestAppContext) {
    let usb = |name: &str| format!("/run/media/me/{name}");
    let drives = vec![
        removable("TOURO", "E:\\", Some("E:")),
        removable("F:", "f:\\", None),
        removable("Stick", &usb("Stick"), None),
    ];
    let fx = fixture(cx, (1200., 800.), drives);
    let badges = |cx: &mut TestAppContext| -> Vec<Option<String>> {
        cx.update_window(fx.handle, |_, w, cx| {
            w.render_frame(cx);
            let texts = gpui_kit::base::test_support::texts(w);
            (0..3)
                .map(|i| {
                    let row = format!("side-Removable Drives-{i}");
                    let badge = w.try_find(SharedString::from(format!("{row}-badge")))?;
                    let at = badge.bounds();
                    let icon = w.find(SharedString::from(row)).bounds();
                    assert!(icon.contains(&at.origin) && icon.contains(&at.bottom_right()));
                    let inside = texts.iter().find(|t| at.contains(&t.bounds().center()));
                    Some(inside.expect("a letter").text().to_string())
                })
                .collect()
        })
        .unwrap()
    };
    let show = |cx: &mut TestAppContext, id: CommandId| {
        cx.dispatch_action(fx.handle, Run::keys(id));
        settle(cx, &fx);
    };
    let letter = |l: &str| Some(l.to_string());
    show(cx, CommandId::SidebarIcons);
    assert_eq!(badges(cx), [letter("E"), letter("F"), None]);
    show(cx, CommandId::SidebarNames);
    assert_eq!(badges(cx), [letter("E"), None, None]);
    show(cx, CommandId::SidebarFull);
    assert_eq!(badges(cx), [None, None, None]);
}
