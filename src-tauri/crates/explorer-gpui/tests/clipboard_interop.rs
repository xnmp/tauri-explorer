//! The shell's clipboard adapter (`model::clipboard::Platform`) against the
//! real platform worker and a real X11 clipboard, with `xclip` as "another
//! program". It replaces the clipboard of the display it runs on, so it is
//! ignored by default and refuses to run outside a private X server:
//!
//! ```sh
//! env -u WAYLAND_DISPLAY PRIVATE_X11_CLIPBOARD=1 xvfb-run -a \
//!   cargo test -p explorer-gpui --test clipboard_interop -- --ignored
//! ```

use std::io::Write as _;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use explorer_gpui::domain::clipboard::Op;
use explorer_gpui::model::clipboard::{OsClipboard as _, Platform};
use futures::executor::block_on;

fn xclip_read_uris() -> String {
    let out = Command::new("xclip")
        .args(["-selection", "clipboard", "-t", "text/uri-list", "-o"])
        .output()
        .expect("xclip");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Another program takes the clipboard with a file list. `xclip` keeps
/// serving it in the background until the private display goes away.
fn xclip_write_uris(uris: &str) {
    let mut child = Command::new("xclip")
        .args(["-selection", "clipboard", "-t", "text/uri-list", "-i"])
        .stdin(Stdio::piped())
        .spawn()
        .expect("xclip");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(uris.as_bytes())
        .unwrap();
    child.wait().unwrap();
}

fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[ignore = "replaces the X11 clipboard; run under a private X server (see the module comment)"]
fn files_cross_the_real_clipboard_both_ways_and_a_cut_is_leased_once() {
    assert!(
        std::env::var_os("PRIVATE_X11_CLIPBOARD").is_some(),
        "refusing to replace a desktop clipboard: see the module comment"
    );
    assert!(
        std::env::var_os("WAYLAND_DISPLAY").is_none(),
        "unset WAYLAND_DISPLAY so the private X server's clipboard is used"
    );
    assert!(std::env::var_os("DISPLAY").is_some(), "run under xvfb-run");

    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let ours = root.join("ours one.txt");
    let theirs = root.join("theirs.txt");
    std::fs::write(&ours, "o").unwrap();
    std::fs::write(&theirs, "t").unwrap();
    let wire = |p: &std::path::Path| explorer_gpui::domain::wire::to_wire(p);
    let os = Platform;

    // Our Copy is what another program pastes: a file URI, percent-encoded.
    let copied = block_on(os.publish(vec![wire(&ours)], Op::Copy)).expect("copy");
    assert_eq!(copied.operation, Some(Op::Copy));
    assert!(copied.mirror_error.is_none(), "{:?}", copied.mirror_error);
    eventually("another program sees our files", || {
        xclip_read_uris().contains("ours%20one.txt")
    });

    // Another program's files arrive as an external list.
    let uri = format!("file://{}\n", theirs.display());
    xclip_write_uris(&uri);
    let mut external = None;
    eventually("the worker adopts the other program's list", || {
        let s = block_on(os.snapshot()).expect("snapshot");
        let adopted = s.paths == [wire(&theirs)];
        external = Some(s);
        adopted
    });
    let external = external.unwrap();
    assert_eq!((external.entries, external.operation), (None, None));
    assert!(external.revision > copied.revision);

    // A Cut proves ownership, is leased to one paste, and is lost the
    // moment another program replaces the clipboard (#835, #871).
    let cut = block_on(os.publish(vec![wire(&ours)], Op::Cut)).expect("cut");
    assert_eq!(cut.operation, Some(Op::Cut));
    assert!(block_on(os.claim_cut(cut.revision)).unwrap());
    assert!(!block_on(os.claim_cut(cut.revision)).unwrap(), "held");
    assert!(block_on(os.release_cut(cut.revision)).unwrap());
    xclip_write_uris(&uri);
    eventually("the replaced Cut cannot be claimed", || {
        let s = block_on(os.snapshot()).unwrap();
        s.revision != cut.revision && !block_on(os.claim_cut(cut.revision)).unwrap()
    });
}
