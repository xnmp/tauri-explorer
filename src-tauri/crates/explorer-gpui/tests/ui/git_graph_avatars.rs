//! Commit-graph author avatars (ADR 0027, #514) against REAL temp
//! repositories and a scripted avatar source: resolved images replace the
//! initials, failures (including undecodable bytes) keep them, one lookup
//! per author and consent, at most four at once, Gravatar consent apart
//! from display, and no lookups while avatars are off. Ports
//! `e2e/git-graph-author-avatars.spec.ts`,
//! `e2e/git-graph-avatar-narrow-layout.spec.ts` and
//! `e2e-tauri/specs/git-author-avatar.spec.ts` (whose real download is the
//! platform's `git_avatar`, tested there).

use crate::common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use common::graph::*;
use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::git_avatar::GRAVATAR_NOTE;
use explorer_gpui::model::avatars::AvatarSource;
use explorer_gpui::model::github::Reply;
use explorer_gpui::ui::app_state::AppState;
use futures::channel::oneshot;
use gpui_kit::{px, TestAppContext};

const OCTOCAT: &str = "583231+octocat@users.noreply.github.com";
const BOB: &str = "bob@example.com";

fn png_uri(side: u32) -> String {
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(side, side, image::Rgba([200, 40, 40, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&png)
    )
}

/// A header-valid PNG whose pixel data is cut short (#514).
fn truncated_png_uri() -> String {
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(32, 32, image::Rgba([1, 2, 3, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    png.truncate(png.len() - 24);
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&png)
    )
}

#[derive(Default)]
struct State {
    /// What each (email, Gravatar consent) resolves to; anything else fails.
    answers: HashMap<(String, bool), String>,
    calls: Vec<(String, bool)>,
    hold: bool,
    held: Vec<oneshot::Sender<()>>,
    running: usize,
    max_running: usize,
}

/// A scripted avatar source: nothing reaches GitHub or Gravatar.
#[derive(Clone, Default)]
struct FakeAvatars(Arc<Mutex<State>>);

impl FakeAvatars {
    fn resolve(self, email: &str, gravatar: bool, uri: String) -> Self {
        self.0
            .lock()
            .unwrap()
            .answers
            .insert((email.to_string(), gravatar), uri);
        self
    }

    fn calls(&self) -> Vec<(String, bool)> {
        self.0.lock().unwrap().calls.clone()
    }

    fn hold(&self) {
        self.0.lock().unwrap().hold = true;
    }

    fn release(&self) {
        let mut s = self.0.lock().unwrap();
        s.hold = false;
        for tx in s.held.drain(..) {
            let _ = tx.send(());
        }
    }

    fn max_running(&self) -> usize {
        self.0.lock().unwrap().max_running
    }

    fn running(&self) -> usize {
        self.0.lock().unwrap().running
    }
}

impl AvatarSource for FakeAvatars {
    fn lookup(&self, email: String, gravatar: bool) -> Reply<Option<String>> {
        let state = self.0.clone();
        let (answer, gate) = {
            let mut s = state.lock().unwrap();
            s.calls.push((email.clone(), gravatar));
            s.running += 1;
            s.max_running = s.max_running.max(s.running);
            let gate = s.hold.then(|| {
                let (tx, rx) = oneshot::channel();
                s.held.push(tx);
                rx
            });
            (s.answers.get(&(email, gravatar)).cloned(), gate)
        };
        Box::pin(async move {
            if let Some(gate) = gate {
                let _ = gate.await;
            }
            state.lock().unwrap().running -= 1;
            answer
        })
    }
}

fn commit_as(
    root: &std::path::Path,
    who: &str,
    email: &str,
    file: &str,
    msg: &str,
    t: i64,
) -> String {
    std::fs::write(root.join(file), msg).unwrap();
    git(root, &["add", "-A"]);
    let name = format!("user.name={who}");
    let mail = format!("user.email={email}");
    git_env(
        root,
        &["-c", &name, "-c", &mail, "commit", "-q", "-m", msg],
        Some(t),
    );
    rev(root, "HEAD")
}

struct Repo {
    dir: tempfile::TempDir,
    root: std::path::PathBuf,
    octocat: String,
    bob: String,
}

/// Two commits by The Octocat (a GitHub noreply address) and one by Bob.
fn repo() -> Repo {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path())
        .unwrap()
        .join("work");
    std::fs::create_dir(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    commit_as(&root, "The Octocat", OCTOCAT, "a.txt", "first octocat", T0);
    let bob = commit_as(&root, "Bob", BOB, "b.txt", "Merge experiment", T0 + 100);
    let octocat = commit_as(
        &root,
        "The Octocat",
        OCTOCAT,
        "c.txt",
        "native GitHub avatar resolution",
        T0 + 200,
    );
    Repo {
        dir,
        root,
        octocat,
        bob,
    }
}

fn open_repo(
    cx: &mut TestAppContext,
    r: Repo,
    avatars: FakeAvatars,
    size: (f32, f32),
) -> (Fixture, String, String) {
    let source = avatars.clone();
    let fx = open_sized_with(cx, r.dir, r.root, size, move |s| {
        s.avatars = Arc::new(source)
    });
    show_graph(cx, &fx);
    (fx, r.octocat, r.bob)
}

fn image_id(oid: &str) -> String {
    format!("graph-avatar-image-{oid}")
}

fn avatar_id(oid: &str) -> String {
    format!("graph-avatar-{oid}")
}

#[gpui_kit::test]
fn resolved_avatars_replace_the_initials_and_failures_keep_them(cx: &mut TestAppContext) {
    let fake = FakeAvatars::default().resolve(OCTOCAT, false, png_uri(64));
    let (fx, octocat, bob) = open_repo(cx, repo(), fake.clone(), (1400., 900.));

    assert!(exists(cx, &fx, &image_id(&octocat)), "The Octocat's image");
    assert!(
        texts_in(cx, &fx, &avatar_id(&octocat)).is_empty(),
        "no initial under it"
    );
    let image = bounds(cx, &fx, &image_id(&octocat));
    assert!((image.size.width - px(20.)).abs() < px(0.5), "{image:?}");
    assert!((image.size.height - px(20.)).abs() < px(0.5), "{image:?}");
    let row = bounds(cx, &fx, &row(&octocat));
    assert!(
        (row.size.height - px(28.)).abs() < px(0.5),
        "rows stay 28px: {row:?}"
    );

    assert!(!exists(cx, &fx, &image_id(&bob)), "Bob's lookup failed");
    assert_eq!(
        texts_in(cx, &fx, &avatar_id(&bob)),
        ["B"],
        "his fallback stays"
    );

    // One lookup per author, without Gravatar (off by default).
    let mut calls = fake.calls();
    calls.sort();
    assert_eq!(
        calls,
        vec![(OCTOCAT.to_string(), false), (BOB.to_string(), false)]
    );
    // A failed lookup is not repeated on every frame.
    for _ in 0..3 {
        keys(cx, &fx, "f5");
    }
    assert_eq!(fake.calls().len(), 2, "{:?}", fake.calls());
    // Remounting reuses the app-wide cache.
    run(cx, &fx, CommandId::GitShowGraph);
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(exists(cx, &fx, &image_id(&octocat)));
    assert_eq!(fake.calls().len(), 2);
}

#[gpui_kit::test]
fn undecodable_avatar_bytes_keep_the_fallback(cx: &mut TestAppContext) {
    let fake = FakeAvatars::default()
        .resolve(OCTOCAT, false, truncated_png_uri())
        .resolve(BOB, false, "data:image/png;base64,not-base64!".into());
    let (fx, octocat, bob) = open_repo(cx, repo(), fake, (1400., 900.));
    assert!(!exists(cx, &fx, &image_id(&octocat)));
    assert_eq!(texts_in(cx, &fx, &avatar_id(&octocat)), ["T"]);
    assert_eq!(texts_in(cx, &fx, &avatar_id(&bob)), ["B"]);
    assert!(exists(cx, &fx, &row(&bob)), "the graph stays usable");
}

#[gpui_kit::test]
fn gravatar_consent_is_separate_and_hidden_avatars_look_nothing_up(cx: &mut TestAppContext) {
    let fake = FakeAvatars::default()
        .resolve(OCTOCAT, false, png_uri(32))
        .resolve(OCTOCAT, true, png_uri(32))
        .resolve(BOB, true, png_uri(32));
    let (fx, octocat, bob) = open_repo(cx, repo(), fake.clone(), (1400., 900.));
    assert!(
        exists(cx, &fx, &image_id(&octocat)),
        "noreply resolves without consent"
    );
    assert!(!exists(cx, &fx, &image_id(&bob)));

    right_click(cx, &fx, "graph-header");
    assert_eq!(
        texts_in(cx, &fx, "graph-toggle-avatars"),
        ["\u{2713}", "Avatars"]
    );
    // `.gravatar-option`: the caption is part of the button.
    assert_eq!(
        texts_in(cx, &fx, "graph-toggle-gravatar"),
        ["", "Use Gravatar", GRAVATAR_NOTE]
    );
    assert!(GRAVATAR_NOTE.contains("hashed author emails, including private repositories"));

    click(cx, &fx, "graph-toggle-gravatar");
    assert!(cx.read(|cx| AppState::get(cx).store.git_graph.gravatar_enabled));
    assert!(
        cx.read(|cx| AppState::get(cx).store.git_graph.show_avatars),
        "display unchanged"
    );
    keys(cx, &fx, "escape");
    assert!(
        exists(cx, &fx, &image_id(&bob)),
        "Bob resolves through Gravatar now"
    );
    assert!(fake.calls().contains(&(BOB.to_string(), true)));

    // Avatars off: no avatar elements and no lookups, across a remount.
    let before = fake.calls().len();
    right_click(cx, &fx, "graph-header");
    click(cx, &fx, "graph-toggle-avatars");
    keys(cx, &fx, "escape");
    assert!(!exists(cx, &fx, &avatar_id(&octocat)));
    assert!(!exists(cx, &fx, &avatar_id(&bob)));
    run(cx, &fx, CommandId::GitShowGraph);
    run(cx, &fx, CommandId::GitShowGraph);
    assert!(!exists(cx, &fx, &avatar_id(&octocat)));
    assert_eq!(
        fake.calls().len(),
        before,
        "hidden avatars start no lookups"
    );
    right_click(cx, &fx, "graph-header");
    assert_eq!(texts_in(cx, &fx, "graph-toggle-avatars"), ["", "Avatars"]);
    assert_eq!(
        texts_in(cx, &fx, "graph-toggle-gravatar"),
        ["\u{2713}", "Use Gravatar", GRAVATAR_NOTE],
        "consent persists independently"
    );
}

/// Avatars off from the start: rows draw no avatar and no lookup is made,
/// even with an empty cache and Gravatar consent on.
#[gpui_kit::test]
fn hidden_avatars_from_the_start_look_nothing_up(cx: &mut TestAppContext) {
    let fake = FakeAvatars::default()
        .resolve(OCTOCAT, true, png_uri(32))
        .resolve(BOB, true, png_uri(32));
    let r = repo();
    let source = fake.clone();
    let fx = open_sized_with(cx, r.dir, r.root, (1400., 900.), move |s| {
        s.avatars = Arc::new(source);
        s.store.git_graph.show_avatars = false;
        s.store.git_graph.gravatar_enabled = true;
    });
    show_graph(cx, &fx);
    keys(cx, &fx, "f5");
    assert!(exists(cx, &fx, &row(&r.bob)), "the graph is drawn");
    assert!(!exists(cx, &fx, &avatar_id(&r.bob)));
    assert!(!exists(cx, &fx, &avatar_id(&r.octocat)));
    assert_eq!(fake.calls(), Vec::<(String, bool)>::new(), "no lookups");
    assert_eq!(cx.read(explorer_gpui::ui::avatars::pending), (0, 0));
}

/// Many authors: at most four lookups run at once, and closing the graph
/// cancels the lookups still waiting.
#[gpui_kit::test]
fn lookups_are_bounded_and_cancelled_with_their_view(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path())
        .unwrap()
        .join("work");
    std::fs::create_dir(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    for n in 0..40 {
        commit_as(
            &root,
            &format!("Author {n}"),
            &format!("author{n}@example.com"),
            "f.txt",
            &format!("change {n}"),
            T0 + n,
        );
    }
    let fake = FakeAvatars::default();
    fake.hold();
    let source = fake.clone();
    let fx = open_sized_with(cx, dir, root, (1400., 900.), move |s| {
        s.avatars = Arc::new(source)
    });
    cx.dispatch_action(
        fx.handle,
        explorer_gpui::ui::actions::Run::keys(CommandId::GitShowGraph),
    );
    pump_until(cx, &fx, "four lookups running", |_| fake.running() == 4);
    pump(cx, &fx);
    assert_eq!(fake.calls().len(), 4, "the rest wait");
    let (queued, loading) = cx.read(explorer_gpui::ui::avatars::pending);
    assert_eq!(loading, 4);
    assert!(queued > 0, "visible rows wait for a slot");

    // Close the graph while they wait.
    cx.dispatch_action(
        fx.handle,
        explorer_gpui::ui::actions::Run::keys(CommandId::GitShowGraph),
    );
    pump(cx, &fx);
    assert!(!exists(cx, &fx, "git-graph"));
    let (queued, _) = cx.read(explorer_gpui::ui::avatars::pending);
    assert_eq!(queued, 0, "nobody wants the waiting lookups");
    fake.release();
    settle(cx, &fx);
    assert_eq!(
        fake.calls().len(),
        4,
        "no lookup starts after the view went away"
    );
    assert_eq!(fake.max_running(), 4);
}

/// `git-graph-avatar-narrow-layout`: resolved avatars borrow from the
/// message cell, so at a narrow window the table and the inline commit
/// details are as wide as with avatars hidden.
#[gpui_kit::test]
fn resolved_avatars_do_not_widen_a_narrow_graph(cx: &mut TestAppContext) {
    let fake = FakeAvatars::default()
        .resolve(OCTOCAT, false, png_uri(64))
        .resolve(BOB, false, png_uri(64));
    let (fx, octocat, bob) = open_repo(cx, repo(), fake, (700., 800.));
    assert!(exists(cx, &fx, &image_id(&octocat)) && exists(cx, &fx, &image_id(&bob)));
    click(cx, &fx, &row(&bob));
    assert!(exists(cx, &fx, "graph-detail"));
    let header_on = bounds(cx, &fx, "graph-header");
    let detail_on = bounds(cx, &fx, "graph-detail");
    let author_on = bounds(cx, &fx, &format!("graph-author-{bob}"));
    let avatar = bounds(cx, &fx, &avatar_id(&bob));
    assert!(
        avatar.right() <= author_on.left(),
        "{avatar:?} {author_on:?}"
    );

    right_click(cx, &fx, "graph-header");
    click(cx, &fx, "graph-toggle-avatars");
    keys(cx, &fx, "escape");
    let header_off = bounds(cx, &fx, "graph-header");
    let detail_off = bounds(cx, &fx, "graph-detail");
    assert_eq!(
        header_on.size.width, header_off.size.width,
        "the table keeps its width"
    );
    assert_eq!(
        detail_on.size.width, detail_off.size.width,
        "details keep theirs"
    );
    assert_eq!(
        author_on.left(),
        bounds(cx, &fx, &format!("graph-author-{bob}")).left(),
        "Author stays put"
    );
}
