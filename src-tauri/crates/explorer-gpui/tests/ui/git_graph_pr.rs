//! GitHub PRs in the commit graph against REAL temp repositories and a
//! scripted GitHub service (`common::github`): badges, the inline PR dropdown
//! (body, comments, review threads, failed checks and logs), the
//! create/merge/approve confirmations, their per-repository outcome across a
//! graph remount, uncertain outcomes, and base-update merge muting fed by
//! the open PRs. Ports `e2e/git-graph-pr-actions.spec.ts`,
//! `git-graph-pr-conversation.spec.ts` and `git-graph-pr-mutation-repair.spec.ts`.

use crate::common;

use std::rc::Rc;
use std::sync::Arc;

use common::github::*;
use common::graph::*;
use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::model::github::{MergeMethod, PrRequest};
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::git_pr;
use gpui_kit::{AppContext as _, Focusable as _, TestAppContext};

struct Prs {
    fx: Fixture,
    fake: FakeGitHub,
    /// The `hotfix` tip (PR #15) and the `feature` tip (PR #7).
    hotfix: String,
    feature: String,
    head: String,
}

/// `main` (checked out) with `release` beside it, `hotfix` (PR #15) and
/// `feature` (PR #7) off `init`; GitHub is `fake`.
fn prs(cx: &mut TestAppContext, fake: FakeGitHub) -> Prs {
    prs_sized(cx, fake, (1400., 900.))
}

/// [`prs`] in a `size` window.
fn prs_sized(cx: &mut TestAppContext, fake: FakeGitHub, size: (f32, f32)) -> Prs {
    let (dir, root, _other) = repo_with_origin();
    git(&root, &["branch", "-q", "release"]);
    git(&root, &["switch", "-q", "-c", "hotfix", "HEAD~1"]);
    let hotfix = commit(
        &root,
        "h.txt",
        "h\n",
        "Hotfix: crash on empty input",
        T0 + 300,
    );
    git(&root, &["switch", "-q", "-c", "feature", "main~1"]);
    let feature = commit(&root, "f.txt", "f\n", "Add tests for feature X", T0 + 350);
    git(&root, &["switch", "-q", "main"]);
    let head = rev(&root, "HEAD");
    let github = fake.clone();
    let fx = open_sized_with(cx, dir, root, size, move |s| s.github = Arc::new(github));
    show_graph(cx, &fx);
    Prs {
        fx,
        fake,
        hotfix,
        feature,
        head,
    }
}

fn default_prs() -> Vec<explorer_gpui::model::github::PrInfo> {
    vec![
        pr(15, "hotfix", "Hotfix login redirect"),
        pr(7, "feature", "Feature X"),
    ]
}

fn badge(oid: &str, n: u64) -> String {
    format!("graph-pr-{oid}-{n}")
}

fn type_into(cx: &mut TestAppContext, fx: &Fixture, which: usize, text: &str) {
    let g = graph(cx, fx);
    let (inputs, body) = g.read_with(cx, |g, _| g.pr_dialog_inputs().expect("dialog open"));
    let text = text.to_string();
    cx.update_window(fx.handle, |_, w, cx| match inputs.get(which) {
        Some(input) => input.update(cx, |s, cx| s.set_value(text, w, cx)),
        None => body.update(cx, |s, cx| s.set_value(text, w, cx)),
    })
    .unwrap();
    settle(cx, fx);
}

fn status(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    texts_in(cx, fx, "graph-pr-status")
}

fn create_from_chip(cx: &mut TestAppContext, fx: &Fixture, branch: &str) {
    right_click(cx, fx, &format!("graph-ref-branch-{branch}"));
    pick_menu(cx, fx, "Create pull request\u{2026}");
    assert!(exists(cx, fx, "graph-pr-dialog"), "create dialog open");
}

#[gpui_kit::test]
fn create_pr_from_a_branch_chip_reports_its_url_and_badges_it(cx: &mut TestAppContext) {
    let t = prs(cx, FakeGitHub::with_prs(default_prs()));
    let fx = &t.fx;
    assert!(!exists(cx, fx, "graph-pr-status"), "no strip while idle");

    create_from_chip(cx, fx, "release");
    let dialog = texts_in(cx, fx, "graph-pr-dialog");
    for want in [
        "Create pull request",
        "Repository: mock/project",
        "Branch: release",
        "Title",
        "Base branch",
        "Description",
    ] {
        assert!(dialog.contains(&want.to_string()), "{want} in {dialog:?}");
    }

    // Title and base are required.
    click(cx, fx, "graph-pr-submit");
    assert!(t.fake.acts().is_empty());

    type_into(cx, fx, 0, "Create graph PR actions");
    type_into(cx, fx, 1, "dev");
    type_into(cx, fx, 2, "Created from the graph pane.");
    let mut created = default_prs();
    created.push(pr(99, "release", "Create graph PR actions"));
    t.fake
        .answer(Answer::ok("https://github.com/mock/project/pull/99").then(created));
    click(cx, fx, "graph-pr-submit");

    assert_eq!(
        t.fake.acts(),
        vec![(
            common::slashed(&fx.root),
            PrRequest::Create {
                repo_slug: "mock/project".into(),
                head_branch: "release".into(),
                title: "Create graph PR actions".into(),
                body: "Created from the graph pane.".into(),
                base: "dev".into(),
            }
        )]
    );
    assert!(!exists(cx, fx, "graph-pr-dialog"), "closed on success");
    assert_eq!(
        status(cx, fx),
        ["PR created: https://github.com/mock/project/pull/99"]
    );
    assert!(exists(cx, fx, &badge(&t.head, 99)), "the new PR is badged");
    assert_eq!(texts_in(cx, fx, &badge(&t.head, 99)), ["\u{21c4} #99"]);
}

/// `KIT-4`: the description is a four-row `<textarea>` inside a `<form>`
/// (`GitGraphDialogs.svelte:181-191`). Enter there adds a line and sends
/// nothing; the text wraps inside the box. Enter in Title or Base branch
/// submits the form, refused while either is empty, as the disabled submit
/// button refuses implicit submission.
/// KIT-A-R1: the description is `resize: vertical`
/// (`GitGraphDialogs.svelte:234`): its corner grip drags its bottom edge
/// with the pointer, never under its four rows (WebKit's
/// `minimumSizeForResizing`).
#[gpui_kit::test]
fn the_pr_description_grip_drags_its_height(cx: &mut TestAppContext) {
    let t = prs(cx, FakeGitHub::with_prs(default_prs()));
    let fx = &t.fx;
    create_from_chip(cx, fx, "release");
    let rows = bounds(cx, fx, "graph-pr-description");
    let grip = bounds(cx, fx, "area-grip");
    assert!(
        grip.right() <= rows.right() && grip.bottom() <= rows.bottom(),
        "the grip is in the corner: {grip:?} in {rows:?}"
    );
    let from = grip.center();
    common::drag(
        cx,
        fx.handle,
        from,
        gpui_kit::point(from.x, from.y + gpui_kit::px(30.)),
    );
    settle(cx, fx);
    let grown = bounds(cx, fx, "graph-pr-description");
    assert!(
        (f32::from(grown.size.height - rows.size.height) - 30.).abs() <= 1.,
        "the edge follows the pointer: {rows:?} then {grown:?}"
    );
    let from = bounds(cx, fx, "area-grip").center();
    common::drag(
        cx,
        fx.handle,
        from,
        gpui_kit::point(from.x, from.y - gpui_kit::px(200.)),
    );
    settle(cx, fx);
    let back = bounds(cx, fx, "graph-pr-description");
    match explorer_gpui::ui::field::Engine::HOST {
        explorer_gpui::ui::field::Engine::WebKit => assert!(
            (back.size.height - rows.size.height).abs() <= gpui_kit::px(0.5),
            "never under its four rows: {back:?}"
        ),
        // Chromium (Windows) lets the grip shrink the box below its rows.
        explorer_gpui::ui::field::Engine::Chromium => assert!(
            back.size.height < rows.size.height && back.size.height > gpui_kit::px(0.),
            "shrinks below its four rows: {back:?}"
        ),
    }
}

/// TXT-R6: the PR description is a `<textarea rows="4">`, so the spaces
/// that end its rows hang (`white-space: pre-wrap`).
#[gpui_kit::test]
fn the_pr_descriptions_spaces_hang_as_a_textareas(cx: &mut TestAppContext) {
    let t = prs(cx, FakeGitHub::with_prs(default_prs()));
    let fx = &t.fx;
    create_from_chip(cx, fx, "release");
    let g = graph(cx, fx);
    let (_, body) = g.read_with(cx, |g, _| g.pr_dialog_inputs().expect("dialog open"));
    common::textarea::assert_spaces_hang(cx, fx.handle, &body, "the PR description");
}

#[gpui_kit::test]
fn the_pr_description_takes_lines_and_enter_in_a_field_submits(cx: &mut TestAppContext) {
    let t = prs(cx, FakeGitHub::with_prs(default_prs()));
    let fx = &t.fx;
    create_from_chip(cx, fx, "release");

    // Enter in the empty title: nothing is sent, the dialog stays.
    keys(cx, fx, "enter");
    assert!(
        t.fake.acts().is_empty(),
        "empty title and base refuse Enter"
    );
    assert!(exists(cx, fx, "graph-pr-dialog"));

    type_into(cx, fx, 0, "Multi-line PR");
    type_into(cx, fx, 1, "dev");
    click(cx, fx, "graph-pr-description");
    keys(cx, fx, "f i r s t enter s e c o n d");
    let g = graph(cx, fx);
    let (_, body) = g.read_with(cx, |g, _| g.pr_dialog_inputs().expect("dialog open"));
    let typed = body.read_with(cx, |b, _| b.value().to_string());
    assert_eq!(
        typed, "first\nsecond",
        "Enter in the description adds a line"
    );
    assert!(t.fake.acts().is_empty(), "and sends nothing");

    // Four rows tall: 4 x 14px lines at CSS `normal` plus 8px padding and
    // the 1px edge, as wide as the title field above it.
    let area = bounds(cx, fx, "graph-pr-description");
    let title = bounds(cx, fx, "graph-pr-title");
    let rows = (f32::from(area.size.height) - 18.) / (14. * 1.2109375);
    assert!((rows - 4.).abs() < 0.1, "four rows: {area:?}");
    assert_eq!(
        area.size.width, title.size.width,
        "spans the form like the title"
    );

    // Enter in the title submits the whole form, the description's lines
    // included.
    click(cx, fx, "graph-pr-title");
    t.fake
        .answer(Answer::ok("https://github.com/mock/project/pull/99").then(default_prs()));
    keys(cx, fx, "enter");
    assert_eq!(
        t.fake.acts(),
        vec![(
            common::slashed(&fx.root),
            PrRequest::Create {
                repo_slug: "mock/project".into(),
                head_branch: "release".into(),
                title: "Multi-line PR".into(),
                body: "first\nsecond".into(),
                base: "dev".into(),
            }
        )]
    );
}

#[gpui_kit::test]
fn create_pr_is_refused_for_a_branch_with_an_open_pr_and_absent_on_remote_and_tag_chips(
    cx: &mut TestAppContext,
) {
    let t = prs(cx, FakeGitHub::with_prs(default_prs()));
    let fx = &t.fx;
    git(&fx.root, &["tag", "v1.0", &t.head]);
    git(&fx.root, &["push", "-q", "origin", "feature:legacy-import"]);
    git(&fx.root, &["fetch", "-q", "origin"]);
    keys(cx, fx, "f5");

    right_click(cx, fx, "graph-ref-branch-feature");
    let labels = menu_labels(cx, fx);
    assert!(labels.contains(&"Create pull request\u{2026}".to_string()));
    assert!(
        labels.contains(&"PR #7 is already open".to_string()),
        "{labels:?}"
    );
    pick_menu(cx, fx, "Create pull request\u{2026}");
    assert!(
        !exists(cx, fx, "graph-pr-dialog"),
        "a disabled item does nothing"
    );
    keys(cx, fx, "escape");

    right_click(cx, fx, "graph-ref-remote-origin/legacy-import");
    let labels = menu_labels(cx, fx);
    assert!(labels
        .iter()
        .any(|l| l.starts_with("Checkout legacy-import")));
    assert!(!labels.contains(&"Create pull request\u{2026}".to_string()));
    keys(cx, fx, "escape");

    right_click(cx, fx, "graph-ref-tag-v1.0");
    let labels = menu_labels(cx, fx);
    assert!(labels.iter().any(|l| l.starts_with("Delete Tag 'v1.0'")));
    assert!(!labels.contains(&"Create pull request\u{2026}".to_string()));
}

#[gpui_kit::test]
fn merge_needs_confirmation_sends_its_method_and_drops_the_merged_badge(cx: &mut TestAppContext) {
    let t = prs(cx, FakeGitHub::with_prs(default_prs()));
    let fx = &t.fx;
    click(cx, fx, &badge(&t.hotfix, 15));
    assert!(exists(cx, fx, "graph-pr-detail"));
    click(cx, fx, "graph-pr-merge");
    let dialog = texts_in(cx, fx, "graph-pr-dialog");
    assert!(dialog.contains(&"Merge pull request".to_string()));
    assert!(dialog.contains(&"Repository: mock/project".to_string()));
    assert!(dialog.contains(&format!("PR #15 \u{b7} {}", common::slashed(&fx.root))));
    assert!(t.fake.acts().is_empty(), "nothing before confirmation");

    click(cx, fx, "graph-pr-method-rebase");
    t.fake
        .answer(Answer::ok("").then(vec![pr(7, "feature", "Feature X")]));
    click(cx, fx, "graph-pr-submit");
    assert_eq!(
        t.fake.acts()[0].1,
        PrRequest::Merge {
            repo_slug: "mock/project".into(),
            pr_number: 15,
            method: MergeMethod::Rebase
        }
    );
    assert_eq!(
        status(cx, fx),
        ["Merge requested for PR #15; GitHub may queue it."]
    );
    assert!(!exists(cx, fx, &badge(&t.hotfix, 15)));
    assert!(
        !exists(cx, fx, "graph-pr-detail"),
        "the merged PR's dropdown closes"
    );
    assert!(exists(cx, fx, &badge(&t.feature, 7)));
}

#[gpui_kit::test]
fn approve_needs_confirmation_and_the_dropdown_shows_the_approval(cx: &mut TestAppContext) {
    let t = prs(cx, FakeGitHub::with_prs(default_prs()));
    let fx = &t.fx;
    click(cx, fx, &badge(&t.hotfix, 15));
    click(cx, fx, "graph-pr-approve");
    assert!(texts_in(cx, fx, "graph-pr-dialog").contains(&"Approve pull request".to_string()));
    assert!(texts_in(cx, fx, "graph-pr-dialog")
        .contains(&"Submit an approving review for this PR on GitHub?".to_string()));
    let mut approved = default_prs();
    approved[0].review_decision = Some("approved".into());
    t.fake.answer(Answer::ok("").then(approved));
    click(cx, fx, "graph-pr-submit");
    assert_eq!(status(cx, fx), ["PR #15 approved"]);
    let detail = texts_in(cx, fx, "graph-pr-detail");
    assert!(detail.contains(&"Approved".to_string()), "{detail:?}");
    assert_eq!(
        texts_in(cx, fx, &badge(&t.hotfix, 15)),
        ["\u{21c4} #15", "\u{2713}"]
    );
}

#[gpui_kit::test]
fn cancel_sends_no_mutation_and_a_cli_error_keeps_the_dialog_retryable(cx: &mut TestAppContext) {
    let t = prs(cx, FakeGitHub::with_prs(default_prs()));
    let fx = &t.fx;
    create_from_chip(cx, fx, "release");
    click(cx, fx, "graph-pr-cancel");
    assert!(!exists(cx, fx, "graph-pr-dialog"));
    assert!(t.fake.acts().is_empty());

    create_from_chip(cx, fx, "release");
    type_into(cx, fx, 0, "Retryable PR");
    type_into(cx, fx, 1, "dev");
    t.fake
        .answer(Answer::fail("GitHub CLI (`gh`) is not installed", false));
    click(cx, fx, "graph-pr-submit");
    assert_eq!(
        texts_in(cx, fx, "graph-pr-error"),
        ["GitHub CLI (`gh`) is not installed"]
    );
    assert_eq!(texts_in(cx, fx, "graph-pr-submit"), ["Create PR"]);
    assert!(
        !exists(cx, fx, "graph-pr-status"),
        "the dialog shows the error"
    );

    t.fake
        .answer(Answer::ok("https://github.com/mock/project/pull/99"));
    click(cx, fx, "graph-pr-submit");
    assert_eq!(t.fake.acts().len(), 2);
    assert!(status(cx, fx)[0].starts_with("PR created"));
}

#[gpui_kit::test]
fn a_queued_merge_remains_an_open_pr_and_never_claims_it_merged(cx: &mut TestAppContext) {
    let t = prs(cx, FakeGitHub::with_prs(default_prs()));
    let fx = &t.fx;
    click(cx, fx, &badge(&t.hotfix, 15));
    click(cx, fx, "graph-pr-merge");
    t.fake.answer(Answer::ok("queued"));
    click(cx, fx, "graph-pr-submit");
    let strip = status(cx, fx).join(" ");
    assert!(strip.contains("Merge requested for PR #15"));
    assert!(!strip.contains("merged"));
    assert!(exists(cx, fx, &badge(&t.hotfix, 15)));
}

/// A repository's PR state is kept while a graph shows it, whatever the
/// spelling of its root, and becomes evictable once the graph closes.
#[gpui_kit::test]
fn a_shown_graph_keeps_its_repositorys_pr_state(cx: &mut TestAppContext) {
    let t = prs(cx, FakeGitHub::with_prs(default_prs()));
    let fx = &t.fx;
    let spelled = format!("{}/", wire(&fx.root));
    assert!(cx.update(|cx| git_pr::shown(&spelled, cx)));
    run(cx, fx, CommandId::GitShowGraph);
    assert!(!exists(cx, fx, "git-graph"));
    assert!(!cx.update(|cx| git_pr::shown(&spelled, cx)));
}

#[gpui_kit::test]
fn a_pending_approval_survives_a_remount_and_reports_its_outcome(cx: &mut TestAppContext) {
    let t = prs(cx, FakeGitHub::with_prs(default_prs()));
    let fx = &t.fx;
    click(cx, fx, &badge(&t.hotfix, 15));
    click(cx, fx, "graph-pr-approve");
    let mut approved = default_prs();
    approved[0].review_decision = Some("approved".into());
    let (answer, release) = Answer::ok("").then(approved).held();
    t.fake.answer(answer);
    click_now(cx, fx, "graph-pr-submit");
    pump(cx, fx);
    assert_eq!(texts_in(cx, fx, "graph-pr-submit"), ["Working\u{2026}"]);

    // Hide and show the graph while `gh` runs.
    cx.dispatch_action(fx.handle, Run::keys(CommandId::GitShowGraph));
    pump(cx, fx);
    assert!(!exists(cx, fx, "git-graph"));
    cx.dispatch_action(fx.handle, Run::keys(CommandId::GitShowGraph));
    pump(cx, fx);
    assert_eq!(status(cx, fx), ["GitHub PR action in progress\u{2026}"]);

    right_click_now(cx, fx, "graph-ref-branch-release");
    pump(cx, fx);
    assert!(menu_labels(cx, fx).contains(&"A GitHub PR action is in progress".to_string()));
    pick_menu_now(cx, fx, "Create pull request\u{2026}");
    pump(cx, fx);
    assert!(!exists(cx, fx, "graph-pr-dialog"));
    cx.simulate_keystrokes(fx.handle, "escape");
    pump(cx, fx);

    click_now(cx, fx, &badge(&t.hotfix, 15));
    pump(cx, fx);
    click_now(cx, fx, "graph-pr-approve");
    pump(cx, fx);
    assert!(
        !exists(cx, fx, "graph-pr-dialog"),
        "Approve PR is disabled while busy"
    );

    release.send(()).unwrap();
    settle(cx, fx);
    assert_eq!(status(cx, fx), ["PR #15 approved"]);
    assert!(texts_in(cx, fx, "graph-pr-detail").contains(&"Approved".to_string()));
    assert_eq!(t.fake.acts().len(), 1);
}

/// The badges are re-read before the repository stops being busy (#1082):
/// while that read runs the action still shows as running, and its outcome
/// is reported together with the PRs it changed.
#[gpui_kit::test]
fn the_outcome_waits_for_the_badge_re_read(cx: &mut TestAppContext) {
    let t = prs(cx, FakeGitHub::with_prs(default_prs()));
    let fx = &t.fx;
    click(cx, fx, &badge(&t.hotfix, 15));
    click(cx, fx, "graph-pr-approve");
    let mut approved = default_prs();
    approved[0].review_decision = Some("approved".into());
    t.fake.answer(Answer::ok("").then(approved));
    let release = t.fake.hold_next_read();
    let reads = t.fake.reads();
    click_now(cx, fx, "graph-pr-submit");
    pump_until(cx, fx, "the re-read to start", |_| t.fake.reads() > reads);
    pump(cx, fx);
    assert_eq!(t.fake.acts().len(), 1, "the approval ran");
    assert_eq!(texts_in(cx, fx, "graph-pr-submit"), ["Working\u{2026}"]);
    assert_eq!(status(cx, fx), ["GitHub PR action in progress\u{2026}"]);
    assert_eq!(texts_in(cx, fx, &badge(&t.hotfix, 15)), ["\u{21c4} #15"]);

    release.send(()).unwrap();
    settle(cx, fx);
    assert_eq!(status(cx, fx), ["PR #15 approved"]);
    assert_eq!(
        texts_in(cx, fx, &badge(&t.hotfix, 15)),
        ["\u{21c4} #15", "\u{2713}"]
    );
}

#[gpui_kit::test]
fn an_uncertain_approval_cannot_retry_until_github_is_checked(cx: &mut TestAppContext) {
    let t = prs(cx, FakeGitHub::with_prs(default_prs()));
    let fx = &t.fx;
    click(cx, fx, &badge(&t.hotfix, 15));
    click(cx, fx, "graph-pr-approve");
    t.fake.answer(Answer::fail(
        "GitHub may have applied this PR action; check GitHub before retrying.",
        true,
    ));
    click(cx, fx, "graph-pr-submit");
    assert!(texts_in(cx, fx, "graph-pr-error")[0].starts_with("GitHub may have applied"));
    assert!(exists(cx, fx, "graph-pr-dialog"));

    click(cx, fx, "graph-pr-submit");
    assert_eq!(t.fake.acts().len(), 1, "no retry before the check");
    // Reopening the dialog keeps the uncertainty.
    click(cx, fx, "graph-pr-cancel");
    click(cx, fx, "graph-pr-approve");
    assert!(texts_in(cx, fx, "graph-pr-error")[0].starts_with("GitHub may have applied"));
    click(cx, fx, "graph-pr-submit");
    assert_eq!(t.fake.acts().len(), 1);

    click(cx, fx, "graph-pr-retry-ack");
    t.fake.answer(Answer::ok(""));
    click(cx, fx, "graph-pr-submit");
    assert_eq!(t.fake.acts().len(), 2);
    assert_eq!(status(cx, fx), ["PR #15 approved"]);
}

#[gpui_kit::test]
fn the_dropdown_shows_the_conversation_and_the_tokenless_fallback(cx: &mut TestAppContext) {
    let mut feature = pr(7, "feature", "Feature X");
    feature.body = Some("Implements feature X end to end.\n".into());
    feature.comments = vec![
        comment(
            Some("ana"),
            "2026-01-01T00:00:00Z",
            "Nice work! Left a couple of small notes on the diff.",
        ),
        comment(None, "garbage", "   "),
    ];
    feature.review_threads = Some(vec![
        thread(
            true,
            "src/lib/parser.ts",
            42,
            "Please use the shared parser here.",
        ),
        thread(
            false,
            "src/lib/parser.ts",
            87,
            "Could this retain the previous error context?",
        ),
    ]);
    let mut hotfix = pr(15, "hotfix", "Hotfix login redirect");
    hotfix.review_threads = None;
    hotfix.comment_count = Some(4);
    let t = prs(cx, FakeGitHub::with_prs(vec![hotfix, feature]));
    let fx = &t.fx;

    click(cx, fx, &badge(&t.feature, 7));
    let detail = texts_in(cx, fx, "graph-pr-detail");
    for want in [
        "#7",
        "Feature X",
        "Open on GitHub \u{2197}",
        "Implements feature X end to end.",
        "ana",
        "Nice work! Left a couple of small notes on the diff.",
        "Review threads",
    ] {
        assert!(detail.contains(&want.to_string()), "{want} in {detail:?}");
    }
    let resolved = texts_in(cx, fx, "graph-pr-thread-0");
    assert_eq!(
        resolved,
        [
            "Resolved",
            "reviewer",
            "src/lib/parser.ts:42",
            "Please use the shared parser here."
        ]
    );
    let open = texts_in(cx, fx, "graph-pr-thread-1");
    assert_eq!(open[0], "Open");
    assert!(open.contains(&"src/lib/parser.ts:87".to_string()));

    // The same badge closes it; another opens in its place.
    click(cx, fx, &badge(&t.feature, 7));
    assert!(!exists(cx, fx, "graph-pr-detail"));
    click(cx, fx, &badge(&t.hotfix, 15));
    let detail = texts_in(cx, fx, "graph-pr-detail");
    assert!(detail.contains(&"Hotfix login redirect".to_string()));
    assert!(detail.contains(&"Sign in to GitHub to view review threads.".to_string()));
    assert!(detail.contains(&"Comments:".to_string()) && detail.contains(&"4".to_string()));
    assert_eq!(
        texts_in(cx, fx, &badge(&t.hotfix, 15)),
        ["\u{21c4} #15", "\u{1f5e8} 4"]
    );
}

#[gpui_kit::test]
fn open_on_github_opens_the_pr_page_and_no_branch_row_is_shown(cx: &mut TestAppContext) {
    let opened: Rc<std::cell::RefCell<Vec<String>>> = Rc::default();
    let (dir, root, _other) = repo_with_origin();
    git(&root, &["branch", "-q", "topic", "HEAD~1"]);
    let topic = rev(&root, "topic");
    let fake = FakeGitHub::with_prs(vec![pr(3, "topic", "Topic")]);
    let sink = opened.clone();
    let fx = open_with(cx, dir, root, move |s| {
        s.github = Arc::new(fake);
        s.url_opener = Rc::new(move |url, _| {
            sink.borrow_mut().push(url.to_string());
            Ok(())
        });
    });
    show_graph(cx, &fx);
    click(cx, &fx, &badge(&topic, 3));
    let detail = texts_in(cx, &fx, "graph-pr-detail");
    assert!(
        !detail.iter().any(|t| t.starts_with("Branch")),
        "{detail:?}"
    );
    // The link sits on the title row, right of the title.
    let title = bounds(cx, &fx, "graph-pr-open");
    let merge = bounds(cx, &fx, "graph-pr-merge");
    assert!((title.origin.y - merge.origin.y).abs() < gpui_kit::px(4.));
    click(cx, &fx, "graph-pr-open");
    assert_eq!(
        *opened.borrow(),
        ["https://github.com/mock/project/pull/3".to_string()]
    );
}

#[gpui_kit::test]
fn failed_checks_list_under_a_failing_pr_and_open_their_logs(cx: &mut TestAppContext) {
    let mut hotfix = pr(15, "hotfix", "Hotfix login redirect");
    hotfix.ci_status = Some("failure".into());
    let mut feature = pr(7, "feature", "Feature X");
    feature.ci_status = Some("failure".into());
    let fake = FakeGitHub::with_prs(vec![hotfix, feature]);
    fake.failed_checks(15, Ok(vec![check("lint", 21), check("test", 22)]));
    fake.failed_checks(7, Err("gh: not authenticated".into()));
    fake.log(21, Ok("error: unused import".into()));
    let t = prs(cx, fake);
    let fx = &t.fx;

    click(cx, fx, &badge(&t.hotfix, 15));
    let detail = texts_in(cx, fx, "graph-pr-detail");
    assert!(detail.contains(&"CI:".to_string()) && detail.contains(&"Checks failing".to_string()));
    assert_eq!(texts_in(cx, fx, "graph-pr-check-21"), ["lint"]);
    assert_eq!(texts_in(cx, fx, "graph-pr-check-22"), ["test"]);
    click(cx, fx, "graph-pr-check-21");
    assert_eq!(
        texts_in(cx, fx, "graph-pr-log-text"),
        ["error: unused import"]
    );
    click(cx, fx, "graph-pr-check-22");
    assert!(texts_in(cx, fx, "graph-pr-log")
        .contains(&"Could not load CI check log: no log".to_string()));
    click(cx, fx, "graph-pr-log-close");
    assert!(!exists(cx, fx, "graph-pr-log"));

    click(cx, fx, &badge(&t.feature, 7));
    assert!(texts_in(cx, fx, "graph-pr-detail")
        .contains(&"Could not load failed checks: gh: not authenticated".to_string()));
}

#[gpui_kit::test]
fn opening_a_commit_closes_the_pr_dropdown_and_vice_versa(cx: &mut TestAppContext) {
    let t = prs(cx, FakeGitHub::with_prs(default_prs()));
    let fx = &t.fx;
    click(cx, fx, &badge(&t.hotfix, 15));
    assert!(exists(cx, fx, "graph-pr-detail"));
    click(cx, fx, &row(&t.feature));
    assert!(!exists(cx, fx, "graph-pr-detail"));
    assert!(exists(cx, fx, "graph-detail"), "commit details open");
    click(cx, fx, &badge(&t.hotfix, 15));
    assert!(exists(cx, fx, "graph-pr-detail"));
    assert!(!exists(cx, fx, "graph-detail"));
    // The dropdown spans the row width right of the lanes.
    let d = bounds(cx, fx, "graph-pr-detail");
    let r = bounds(cx, fx, &row(&t.hotfix));
    assert!(d.origin.y >= r.origin.y + r.size.height);
    assert!(d.origin.x > r.origin.x);
    assert!(d.origin.x + d.size.width <= r.origin.x + r.size.width + gpui_kit::px(1.));
}

/// `git-graph-detail-layout.spec.ts`: the PR dropdown in a narrow 150%
/// window sits flush under its row like the commit details, the next row
/// 6px below it, every vertex on its row (RN-5).
#[gpui_kit::test]
fn the_pr_dropdown_keeps_rows_and_vertices_aligned_in_a_narrow_zoomed_graph(
    cx: &mut TestAppContext,
) {
    let t = prs_sized(cx, FakeGitHub::with_prs(default_prs()), (900., 720.));
    let fx = &t.fx;
    cx.update(|cx| {
        explorer_gpui::ui::app_state::AppState::update_settings(cx, |s| s.zoom_level = 150.)
    });
    settle(cx, fx);
    click(cx, fx, &badge(&t.feature, 7));
    assert!(exists(cx, fx, "graph-pr-detail"));
    let init = rev(&t.fx.root, "main~1");
    let oids = [
        t.head.as_str(),
        t.hotfix.as_str(),
        t.feature.as_str(),
        init.as_str(),
    ];
    let off = expansion_misalignment(cx, fx.handle, &t.feature, "graph-pr-detail", &oids, 1.5);
    assert!(off <= 1., "PR dropdown misaligned by {off}px");
}

#[gpui_kit::test]
fn badges_sit_in_their_branch_row_beside_the_chip(cx: &mut TestAppContext) {
    let t = prs(cx, FakeGitHub::with_prs(default_prs()));
    let fx = &t.fx;
    let chip = bounds(cx, fx, "graph-ref-branch-hotfix");
    let b = bounds(cx, fx, &badge(&t.hotfix, 15));
    let r = bounds(cx, fx, &row(&t.hotfix));
    assert!(b.origin.x >= chip.origin.x + chip.size.width);
    assert!(b.origin.y >= r.origin.y && b.origin.y + b.size.height <= r.origin.y + r.size.height);
    assert!(
        !exists(cx, fx, &badge(&t.head, 15)),
        "only on its branch's row"
    );
}

#[gpui_kit::test]
fn base_update_merges_are_muted_from_the_open_prs(cx: &mut TestAppContext) {
    let (dir, root, _other) = repo_with_origin();
    git(&root, &["switch", "-q", "-c", "feature", "HEAD~1"]);
    commit(&root, "f.txt", "f\n", "feature work", T0 + 300);
    git(
        &root,
        &[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "Merge main into feature",
            "main",
        ],
    );
    let base_update = rev(&root, "HEAD");
    git(&root, &["switch", "-q", "main"]);
    let fake = FakeGitHub::with_prs(vec![pr(1, "feature", "Feature")]);
    let github = fake.clone();
    let fx = open_with(cx, dir, root, move |s| s.github = Arc::new(github));
    show_graph(cx, &fx);
    let g = graph(cx, &fx);
    assert_eq!(
        g.read_with(cx, |g, cx| g.row_text_opacity(&base_update, cx)),
        Some(0.32),
        "muted as a base update of PR #1"
    );
    // Once the PR is gone, the merge is an ordinary one.
    fake.set_prs(Vec::new());
    keys(cx, &fx, "f5");
    assert_eq!(
        g.read_with(cx, |g, cx| g.row_text_opacity(&base_update, cx)),
        Some(0.5)
    );
}

/// RN-9: the create dialog opens once the repository's identity is read.
/// A tab left meanwhile keeps the keyboard, as the dialog belongs to its
/// pane's tab (`Modal`'s `available()`); when that tab is back, the dialog
/// takes the keyboard on its Title (`focusOwnedSurface`).
#[gpui_kit::test]
fn a_create_dialog_loaded_while_its_tab_is_hidden_leaves_the_keyboard_alone(
    cx: &mut TestAppContext,
) {
    let t = prs(cx, FakeGitHub::with_prs(default_prs()));
    let fx = &t.fx;
    let g = graph(cx, fx);
    right_click(cx, fx, "graph-ref-branch-release");
    pick_menu_now(cx, fx, "Create pull request\u{2026}");
    // A new tab before the read ends.
    keys(cx, fx, "ctrl-t");
    let title = g
        .read_with(cx, |g, _| g.pr_dialog_inputs())
        .expect("the dialog opened in its own tab")
        .0[0]
        .clone();
    let other = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    let (in_other, on_title) = cx
        .update_window(fx.handle, |_, w, cx| {
            (
                other.read(cx).holds_focus(w, cx),
                title.read(cx).focus_handle(cx).is_focused(w),
            )
        })
        .unwrap();
    assert!(!on_title, "the hidden dialog took no keyboard");
    assert!(in_other, "the shown tab's pane keeps it");
    run(cx, fx, CommandId::PrevTab);
    assert!(exists(cx, fx, "graph-pr-dialog"), "back with its tab");
    let on_title = cx
        .update_window(fx.handle, |_, w, cx| {
            title.read(cx).focus_handle(cx).is_focused(w)
        })
        .unwrap();
    assert!(on_title, "the dialog takes the keyboard with its tab");
}
