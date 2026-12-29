//! The graph's Git network operations (#370, #371, #377, #528, ADR 0006):
//! F5 fetch, the post-checkout pull, remote-branch delete and "Delete +
//! remote", each shown in a banner whose Cancel sends a real platform
//! cancel. Remotes are local bare repositories; a [`Gate`] holds an
//! operation at the remote until the test opens it or cancels.
//! Ports `e2e/git-network-cancellation.spec.ts` and
//! `e2e-tauri/specs/git-graph-pull.spec.ts`.

use crate::common;

use std::cell::RefCell;
use std::rc::Rc;

use common::graph::*;
use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::git_network::NetworkOperation;
use explorer_gpui::ui::git_network::{self, GitNetwork};
use explorer_gpui::ui::pane::ToastKind;
use futures::channel::oneshot;
use gpui_kit::{AppContext as _, TestAppContext};

const BANNER: &str = "graph-network-banner";
const CANCEL: &str = "graph-network-cancel";

fn banner(cx: &mut TestAppContext, fx: &Fixture) -> Vec<String> {
    texts_in(cx, fx, BANNER)
}

/// `topic` exists locally (tracking `origin/topic`, free: not checked out)
/// and on the remote; the peer then advances both `main` and `topic`.
/// Returns the remote's new tips (main, topic).
fn advance_remote(root: &std::path::Path, other: &std::path::Path) -> (String, String) {
    git(root, &["branch", "-q", "topic", "main"]);
    git(root, &["push", "-q", "origin", "topic"]);
    git(root, &["branch", "-q", "-u", "origin/topic", "topic"]);
    let main = commit(other, "u.txt", "u\n", "upstream main", T0 + 400);
    git(other, &["push", "-q", "origin", "main"]);
    git(other, &["fetch", "-q", "origin"]);
    git(
        other,
        &["switch", "-q", "-c", "topic", "--track", "origin/topic"],
    );
    let topic = commit(other, "t.txt", "t\n", "upstream topic", T0 + 500);
    git(other, &["push", "-q", "origin", "topic"]);
    (main, topic)
}

#[gpui_kit::test]
fn a_cancelled_f5_fetch_skips_local_sync_and_the_next_fetch_runs(cx: &mut TestAppContext) {
    let (dir, root, other) = repo_with_origin();
    let (_, fetched_topic) = advance_remote(&root, &other);
    // `topic` already lags its fetched tracking ref, so a sync would move
    // it even without a fetch; the remote moves on once more.
    git(&root, &["fetch", "-q", "origin"]);
    assert_eq!(rev(&root, "origin/topic"), fetched_topic);
    let remote_topic = commit(&other, "v.txt", "v\n", "upstream again", T0 + 600);
    git(&other, &["push", "-q", "origin", "topic"]);
    let tracking_before = rev(&root, "origin/topic");
    let topic_before = rev(&root, "topic");
    assert_ne!(topic_before, fetched_topic);
    let gate = Gate::fetches(&root, "origin");
    let fx = open_with(cx, dir, root, |s| s.settings.f5_syncs_local_branches = true);
    show_graph(cx, &fx);
    let toasts = record_toasts(cx, &fx);

    cx.simulate_keystrokes(fx.handle, "f5");
    pump_until(cx, &fx, "the fetch to reach the remote", |_| {
        gate.started.exists()
    });
    pump(cx, &fx);
    assert_eq!(
        banner(cx, &fx),
        vec!["Git fetch in progress\u{2026}".to_string(), "Cancel".into()]
    );
    // TEXT-O1: the banner's Cancel is a `<button>`: the UA stylesheet's
    // `letter-spacing: normal`, not the body's -0.01em.
    let (painted, webkit) = common::form_control_text_widths(cx, fx.handle, |t| t == "Cancel");
    assert!(
        (painted - webkit).abs() < 0.01,
        "TEXT-O1 graph banner Cancel: {painted} vs WebKit's {webkit}"
    );

    click_now(cx, &fx, CANCEL);
    settle(cx, &fx);
    assert!(has_toast(&toasts, ToastKind::Info, "Git fetch cancelled"));
    assert!(!exists(cx, &fx, BANNER), "the banner ends with the fetch");
    assert_eq!(
        rev(&fx.root, "origin/topic"),
        tracking_before,
        "nothing fetched"
    );
    assert_eq!(
        rev(&fx.root, "topic"),
        topic_before,
        "no local sync after a cancel"
    );
    assert!(
        !toasts
            .borrow()
            .iter()
            .any(|(_, m)| m.starts_with("Fast-forwarded") || m == "Fetched from remotes"),
        "{:?}",
        toasts.borrow()
    );
    assert!(
        exists(cx, &fx, &row(&topic_before)),
        "the graph stays usable"
    );

    // A fresh id: the cancel does not carry over to the next fetch.
    gate.open();
    keys(cx, &fx, "f5");
    assert!(
        toasts
            .borrow()
            .iter()
            .any(|(k, m)| *k == ToastKind::Success && m.starts_with("Fast-forwarded")),
        "{:?}",
        toasts.borrow()
    );
    assert_eq!(rev(&fx.root, "origin/topic"), remote_topic);
    assert_eq!(
        rev(&fx.root, "topic"),
        remote_topic,
        "F5 synced the free branch"
    );
    assert!(exists(cx, &fx, &row(&remote_topic)), "the graph reloaded");
}

#[gpui_kit::test]
fn a_second_network_operation_is_refused_while_one_runs(cx: &mut TestAppContext) {
    let (dir, root, other) = repo_with_origin();
    advance_remote(&root, &other);
    git(&root, &["fetch", "-q", "origin"]);
    let gate = Gate::fetches(&root, "origin");
    let fx = open(cx, dir, root);
    show_graph(cx, &fx);
    let toasts = record_toasts(cx, &fx);

    cx.simulate_keystrokes(fx.handle, "f5");
    pump_until(cx, &fx, "the fetch to reach the remote", |_| {
        gate.started.exists()
    });
    right_click_now(cx, &fx, "graph-ref-remote-origin/topic");
    pump(cx, &fx);
    pick_menu_now(cx, &fx, "Delete Remote Branch 'origin/topic'");
    pump(cx, &fx);
    assert!(has_toast(
        &toasts,
        ToastKind::Error,
        "Git fetch is already running"
    ));
    assert_eq!(banner(cx, &fx)[0], "Git fetch in progress\u{2026}");

    gate.open();
    settle(cx, &fx);
    assert!(ref_exists(
        &fx.root.parent().unwrap().join("origin.git"),
        "topic"
    ));
}

/// The checkout of `main` (behind its upstream by one commit) from its chip.
fn checkout_main_behind(cx: &mut TestAppContext) -> (Fixture, String, String, Toasts) {
    let (dir, root, other) = repo_with_origin();
    let up = commit(&other, "u.txt", "u\n", "upstream", T0 + 400);
    git(&other, &["push", "-q", "origin", "main"]);
    git(&root, &["fetch", "-q", "origin"]);
    git(&root, &["switch", "-q", "-c", "side"]);
    let before = rev(&root, "main");
    let fx = open(cx, dir, root);
    show_graph(cx, &fx);
    let toasts = record_toasts(cx, &fx);
    right_click(cx, &fx, "graph-ref-branch-main");
    pick_menu(cx, &fx, "Checkout main");
    assert!(has_toast(&toasts, ToastKind::Success, "Checkout done"));
    (fx, before, up, toasts)
}

#[gpui_kit::test]
fn checkout_offers_a_pull_whose_undo_restores_the_branch(cx: &mut TestAppContext) {
    let (fx, before, up, toasts) = checkout_main_behind(cx);
    assert_eq!(
        texts_in(cx, &fx, "graph-modal")[0],
        "The remote is ahead of 'main' by 1 commit. Pull now?"
    );
    assert!(texts_in(cx, &fx, "graph-modal").contains(&"Not now".to_string()));

    click(cx, &fx, "graph-pull-confirm");
    assert!(has_toast(&toasts, ToastKind::Success, "Pull done"));
    assert_eq!(rev(&fx.root, "main"), up);
    assert!(
        exists(cx, &fx, &row(&up)),
        "the graph shows the pulled commit"
    );
    assert!(!exists(cx, &fx, BANNER));

    run(cx, &fx, CommandId::GitGraphUndo);
    let title = texts_in(cx, &fx, "graph-modal")[0].clone();
    assert!(title.starts_with("Undo pull into 'main'"), "{title}");
    click(cx, &fx, "graph-undo-confirm");
    assert_eq!(
        rev(&fx.root, "main"),
        before,
        "undo restores the pre-pull tip"
    );
}

#[gpui_kit::test]
fn not_now_dismisses_the_pull_offer_without_pulling(cx: &mut TestAppContext) {
    let (fx, before, _up, _toasts) = checkout_main_behind(cx);
    click(cx, &fx, "graph-modal-cancel");
    assert!(!exists(cx, &fx, "graph-modal"));
    assert_eq!(rev(&fx.root, "main"), before);
}

#[gpui_kit::test]
fn an_up_to_date_checkout_offers_no_pull(cx: &mut TestAppContext) {
    let (dir, root, _other) = repo_with_origin();
    git(&root, &["switch", "-q", "-c", "side"]);
    let fx = open(cx, dir, root);
    show_graph(cx, &fx);
    right_click(cx, &fx, "graph-ref-branch-main");
    pick_menu(cx, &fx, "Checkout main");
    assert!(!exists(cx, &fx, "graph-modal"));
}

#[gpui_kit::test]
fn a_cancelled_pull_leaves_the_branch_and_no_undo(cx: &mut TestAppContext) {
    let (fx, before, _up, toasts) = checkout_main_behind(cx);
    let gate = Gate::fetches(&fx.root, "origin");
    click_now(cx, &fx, "graph-pull-confirm");
    pump_until(cx, &fx, "the pull to reach the remote", |_| {
        gate.started.exists()
    });
    pump(cx, &fx);
    assert_eq!(banner(cx, &fx)[0], "Git pull in progress\u{2026}");

    click_now(cx, &fx, CANCEL);
    settle(cx, &fx);
    assert!(
        toasts.borrow().iter().any(|(k, m)| *k == ToastKind::Info
            && m.to_lowercase().contains("git network operation cancelled")),
        "{:?}",
        toasts.borrow()
    );
    assert!(!toasts.borrow().iter().any(|(_, m)| m == "Pull done"));
    assert!(!exists(cx, &fx, BANNER));
    assert_eq!(rev(&fx.root, "main"), before);
    run(cx, &fx, CommandId::GitGraphUndo);
    assert!(has_toast(
        &toasts,
        ToastKind::Info,
        "Nothing to undo in this git graph"
    ));
}

/// The WebView's toasts belong to the window: a pull still running when
/// the graph is hidden still reports "Pull done" there.
#[gpui_kit::test]
fn a_pull_outliving_its_graph_still_toasts_in_the_window(cx: &mut TestAppContext) {
    let (fx, _before, up, _toasts) = checkout_main_behind(cx);
    let gate = Gate::fetches(&fx.root, "origin");
    click_now(cx, &fx, "graph-pull-confirm");
    pump_until(cx, &fx, "the pull to reach the remote", |_| {
        gate.started.exists()
    });
    let pane = fx.ws.read_with(cx, |ws, _| ws.active_pane());
    cx.update_window(fx.handle, |_, w, cx| {
        pane.update(cx, |p, cx| p.toggle_graph(w, cx))
    })
    .unwrap();
    pump(cx, &fx);
    assert!(!exists(cx, &fx, "git-graph"));
    assert!(!texts_in(cx, &fx, "toasts").contains(&"Pull done".to_string()));

    gate.open();
    settle(cx, &fx);
    assert_eq!(rev(&fx.root, "main"), up, "the pull landed");
    let shown = texts_in(cx, &fx, "toasts");
    assert!(shown.contains(&"Pull done".to_string()), "{shown:?}");
}

#[gpui_kit::test]
fn a_pull_cancelled_after_its_fast_forward_began_still_lands_with_its_undo(
    cx: &mut TestAppContext,
) {
    let (fx, _before, up, toasts) = checkout_main_behind(cx);
    // Every state the banner went through, and a cancel sent the moment
    // the pull left its cancellable phase (too late to stop it).
    let states: Rc<RefCell<Vec<NetworkOperation>>> = Rc::default();
    let seen = states.clone();
    let _observe = cx.update(|cx| {
        cx.observe_global::<GitNetwork>(move |cx| {
            let Some(op) = git_network::active(cx) else {
                return;
            };
            if !op.cancellable && seen.borrow().last().is_some_and(|o| o.cancellable) {
                futures::executor::block_on(explorer_gpui::model::git_network::cancel(op.task_id));
            }
            if seen.borrow().last() != Some(&op) {
                seen.borrow_mut().push(op);
            }
        })
    });
    click(cx, &fx, "graph-pull-confirm");
    let banners: Vec<String> = states.borrow().iter().map(|o| o.banner()).collect();
    assert_eq!(
        banners,
        vec![
            "Git pull in progress\u{2026}".to_string(),
            "Finishing Git pull\u{2026}".to_string()
        ]
    );
    assert!(
        !states.borrow()[1].shows_cancel(),
        "no Cancel while finishing"
    );
    assert!(has_toast(&toasts, ToastKind::Success, "Pull done"));
    assert_eq!(rev(&fx.root, "main"), up);
    run(cx, &fx, CommandId::GitGraphUndo);
    assert!(texts_in(cx, &fx, "graph-modal")[0].starts_with("Undo pull into 'main'"));
}

#[gpui_kit::test]
fn the_banner_follows_its_operation_through_cancelling_and_finishing(cx: &mut TestAppContext) {
    let (dir, root, _other) = repo_with_origin();
    let fx = open(cx, dir, root);
    show_graph(cx, &fx);
    let repo = common::slashed(&fx.root);
    let (phase_tx, phase_rx) = oneshot::channel::<()>();
    let (done_tx, done_rx) = oneshot::channel::<()>();
    let task = cx.update(|cx| {
        git_network::run(
            &repo,
            "pull",
            move |task_id, on_phase| async move {
                let _ = phase_rx.await;
                on_phase(explorer_gpui::model::git_network::GitNetworkPhaseEvent {
                    task_id,
                    cancellable: false,
                })?;
                let _ = done_rx.await;
                Ok(())
            },
            cx,
        )
        .expect("admitted")
    });
    pump(cx, &fx);
    assert_eq!(
        banner(cx, &fx),
        vec!["Git pull in progress\u{2026}".to_string(), "Cancel".into()]
    );
    // The banner spans the graph and sits above its header.
    let b = bounds(cx, &fx, BANNER);
    let g = bounds(cx, &fx, "git-graph");
    assert_eq!(b.size.width, g.size.width);
    assert_eq!(b.origin.y, g.origin.y);
    assert!(f32::from(b.size.height) >= 40.0);

    click_now(cx, &fx, CANCEL);
    pump(cx, &fx);
    assert_eq!(banner(cx, &fx)[1], "Cancelling\u{2026}");

    phase_tx.send(()).unwrap();
    pump(cx, &fx);
    assert_eq!(
        banner(cx, &fx),
        vec!["Finishing Git pull\u{2026}".to_string()]
    );
    assert!(!exists(cx, &fx, CANCEL));

    done_tx.send(()).unwrap();
    pump(cx, &fx);
    assert!(!exists(cx, &fx, BANNER));
    assert!(cx.update(|cx| git_network::active(cx)).is_none());
    drop(task);
}

#[gpui_kit::test]
fn deleting_a_remote_branch_pushes_the_delete_and_its_cancel_keeps_the_chip(
    cx: &mut TestAppContext,
) {
    let (dir, root, other) = repo_with_origin();
    advance_remote(&root, &other);
    git(&root, &["fetch", "-q", "origin"]);
    let origin = root.parent().unwrap().join("origin.git");
    let gate = Gate::pushes(&root, "origin");
    let fx = open(cx, dir, root);
    show_graph(cx, &fx);
    let toasts = record_toasts(cx, &fx);
    let chip = "graph-ref-remote-origin/topic";

    right_click(cx, &fx, chip);
    pick_menu_now(cx, &fx, "Delete Remote Branch 'origin/topic'");
    pump_until(cx, &fx, "the push to reach the remote", |_| {
        gate.started.exists()
    });
    pump(cx, &fx);
    assert_eq!(banner(cx, &fx)[0], "Git push to origin in progress\u{2026}");
    click_now(cx, &fx, CANCEL);
    settle(cx, &fx);
    assert!(
        toasts.borrow().iter().any(|(k, m)| *k == ToastKind::Info
            && m.contains("remote branch may already have been deleted")),
        "{:?}",
        toasts.borrow()
    );
    assert!(ref_exists(&origin, "topic"));
    assert!(exists(cx, &fx, chip), "the chip stays");

    gate.open();
    right_click(cx, &fx, chip);
    pick_menu(cx, &fx, "Delete Remote Branch 'origin/topic'");
    assert!(has_toast(
        &toasts,
        ToastKind::Success,
        "Delete origin/topic done"
    ));
    assert!(!ref_exists(&origin, "topic"));
    assert!(!exists(cx, &fx, chip), "the graph reloaded without it");
}

#[gpui_kit::test]
fn delete_plus_remote_deletes_both_and_undo_restores_the_local_branch(cx: &mut TestAppContext) {
    let (dir, root, _other) = repo_with_origin();
    git(&root, &["branch", "-q", "topic", "main"]);
    git(&root, &["push", "-q", "-u", "origin", "topic"]);
    let tip = rev(&root, "topic");
    let origin = root.parent().unwrap().join("origin.git");
    let fx = open(cx, dir, root);
    show_graph(cx, &fx);
    let toasts = record_toasts(cx, &fx);

    right_click(cx, &fx, "graph-ref-branch-topic");
    pick_menu(cx, &fx, "Delete Branch 'topic'\u{2026}");
    let modal = texts_in(cx, &fx, "graph-modal");
    assert!(modal.contains(&"Delete + remote".to_string()), "{modal:?}");
    assert!(modal.contains(&"origin".to_string()), "{modal:?}");
    click(cx, &fx, "graph-delete-branch-and-remote");

    assert!(has_toast(
        &toasts,
        ToastKind::Success,
        "Delete branch 'topic' done"
    ));
    assert!(!ref_exists(&fx.root, "refs/heads/topic"));
    assert!(!ref_exists(&origin, "topic"));
    assert!(!exists(cx, &fx, BANNER));

    run(cx, &fx, CommandId::GitGraphUndo);
    assert!(texts_in(cx, &fx, "graph-modal")[0].starts_with("Undo delete branch 'topic'"));
    click(cx, &fx, "graph-undo-confirm");
    assert_eq!(rev(&fx.root, "refs/heads/topic"), tip);
}

/// `git-network-cancellation.spec.ts`, "delete plus remote exposes Cancel
/// for its push": cancelling the push keeps the local delete, and its undo
/// is recorded before the push starts.
#[gpui_kit::test]
fn a_cancelled_delete_plus_remote_keeps_the_local_delete_and_its_undo(cx: &mut TestAppContext) {
    let (dir, root, _other) = repo_with_origin();
    git(&root, &["branch", "-q", "topic", "main"]);
    git(&root, &["push", "-q", "-u", "origin", "topic"]);
    let tip = rev(&root, "topic");
    let origin = root.parent().unwrap().join("origin.git");
    let gate = Gate::pushes(&root, "origin");
    let fx = open(cx, dir, root);
    show_graph(cx, &fx);

    right_click(cx, &fx, "graph-ref-branch-topic");
    pick_menu(cx, &fx, "Delete Branch 'topic'\u{2026}");
    click_now(cx, &fx, "graph-delete-branch-and-remote");
    pump_until(cx, &fx, "the push to reach the remote", |_| {
        gate.started.exists()
    });
    pump(cx, &fx);
    assert_eq!(banner(cx, &fx)[0], "Git push to origin in progress\u{2026}");
    click_now(cx, &fx, CANCEL);
    settle(cx, &fx);
    assert!(!exists(cx, &fx, BANNER));
    assert!(
        !ref_exists(&fx.root, "refs/heads/topic"),
        "the local delete stays"
    );
    assert!(
        ref_exists(&origin, "topic"),
        "the cancelled push did not land"
    );
    assert!(!exists(cx, &fx, "graph-ref-branch-topic"));

    run(cx, &fx, CommandId::GitGraphUndo);
    assert!(texts_in(cx, &fx, "graph-modal")[0].starts_with("Undo delete branch 'topic'"));
    click(cx, &fx, "graph-undo-confirm");
    assert_eq!(rev(&fx.root, "refs/heads/topic"), tip);
}

#[gpui_kit::test]
fn a_branch_without_a_remote_counterpart_offers_no_delete_plus_remote(cx: &mut TestAppContext) {
    let (dir, root, _other) = repo_with_origin();
    git(&root, &["branch", "-q", "local-only", "main"]);
    let fx = open(cx, dir, root);
    show_graph(cx, &fx);
    right_click(cx, &fx, "graph-ref-branch-local-only");
    pick_menu(cx, &fx, "Delete Branch 'local-only'\u{2026}");
    assert!(!exists(cx, &fx, "graph-delete-branch-and-remote"));
}

#[gpui_kit::test]
fn git_fetch_without_the_graph_runs_as_the_cancellable_operation(cx: &mut TestAppContext) {
    let (dir, root, other) = repo_with_origin();
    let (remote_main, _) = advance_remote(&root, &other);
    let fx = open(cx, dir, root);
    let toasts = record_toasts(cx, &fx);
    run(cx, &fx, CommandId::GitFetch);
    assert!(has_toast(
        &toasts,
        ToastKind::Success,
        "Fetched from remotes"
    ));
    assert_eq!(rev(&fx.root, "origin/main"), remote_main);
    assert!(cx.update(|cx| git_network::active(cx)).is_none());
}

/// #2547: what git says of a failure can hold any words, here the remote's
/// path. It is still a failure, with the graph and without.
#[gpui_kit::test]
fn a_failed_fetch_that_names_a_cancellation_is_an_error(cx: &mut TestAppContext) {
    let (dir, root, _other) = repo_with_origin();
    let missing = "../git network operation cancelled.git";
    git(&root, &["remote", "set-url", "origin", missing]);
    let fx = open(cx, dir, root);
    let toasts = record_toasts(cx, &fx);
    run(cx, &fx, CommandId::GitFetch);
    let failures = |toasts: &Toasts| {
        let told = toasts.borrow();
        let named = |(kind, text): &&(ToastKind, String)| {
            *kind == ToastKind::Error && text.contains("git network operation cancelled.git")
        };
        told.iter().filter(named).count()
    };
    assert_eq!(failures(&toasts), 1, "{:?}", toasts.borrow());
    show_graph(cx, &fx);
    run(cx, &fx, CommandId::GitGraphRefresh);
    assert_eq!(failures(&toasts), 2, "{:?}", toasts.borrow());
    assert!(!has_toast(&toasts, ToastKind::Info, "Git fetch cancelled"));
}

/// `e2e-tauri/specs/git-graph-pull.spec.ts`: an out-of-band push, then two
/// F5 presses back to back (the second while the first fetch runs), still
/// converge on the fetched commit.
#[gpui_kit::test]
fn a_rapid_double_f5_converges_on_the_fetched_commit(cx: &mut TestAppContext) {
    let (dir, root, other) = repo_with_origin();
    let fx = open(cx, dir, root);
    show_graph(cx, &fx);
    let pushed = commit(&other, "r.txt", "r\n", "remote burst", T0 + 400);
    git(&other, &["push", "-q", "origin", "main"]);
    assert!(!exists(cx, &fx, &row(&pushed)), "not fetched yet");
    cx.simulate_keystrokes(fx.handle, "f5 f5");
    settle(cx, &fx);
    assert!(exists(cx, &fx, &row(&pushed)));
    assert!(!exists(cx, &fx, "graph-network-banner"));
    assert!(cx.update(|cx| git_network::active(cx)).is_none());
}

/// A painted text's size and weight, by its label, from the window's last frame.
fn painted(
    cx: &mut TestAppContext,
    fx: &Fixture,
    label: &str,
) -> (gpui_kit::Pixels, gpui_kit::FontWeight) {
    cx.update_window(fx.handle, |_, w, _| {
        let t = gpui_kit::base::test_support::texts(w)
            .into_iter()
            .find(|t| t.text() == label)
            .unwrap_or_else(|| panic!("{label} is painted"));
        (t.font_size(), t.font_weight())
    })
    .unwrap()
}

/// `.network-operation-banner { font-size: var(--font-size-caption) }`
/// (11px, and its `font: inherit` Cancel with it), not the 12px of the
/// first port (parity run 2026-12-19-084345, git-lab-fetch-banner).
#[gpui_kit::test]
fn the_fetch_banner_and_its_cancel_are_caption_sized(cx: &mut TestAppContext) {
    let (dir, root, _other) = repo_with_origin();
    let gate = Gate::fetches(&root, "origin");
    let fx = open(cx, dir, root);
    show_graph(cx, &fx);
    cx.simulate_keystrokes(fx.handle, "f5");
    pump_until(cx, &fx, "the fetch to reach the remote", |_| {
        gate.started.exists()
    });
    pump(cx, &fx);
    let (size, _) = painted(cx, &fx, "Git fetch in progress\u{2026}");
    assert_eq!(f32::from(size), 11.);
    let (size, weight) = painted(cx, &fx, "Cancel");
    assert_eq!(f32::from(size), 11.);
    assert_eq!(weight, gpui_kit::FontWeight::SEMIBOLD);
    click_now(cx, &fx, CANCEL);
    settle(cx, &fx);
}

/// `.ref-remote` leads with a cloud glyph before the name
/// (`GitGraphCommitRow.svelte`); `.ref-remote-sub` inherits the chip's
/// semibold; `.ref-active`'s outline rings the checked-out branch's chip
/// one pixel outside its border, and no other chip.
#[gpui_kit::test]
fn ref_chips_carry_the_cloud_the_sub_pill_weight_and_the_active_ring(cx: &mut TestAppContext) {
    let (dir, root, _other) = repo_with_origin();
    // A branch only the remote has, at main's commit (which origin/main shares).
    git(
        &root,
        &["push", "-q", "origin", "main:refs/heads/remote-only"],
    );
    git(&root, &["fetch", "-q", "origin"]);
    let fx = open(cx, dir, root);
    show_graph(cx, &fx);

    let chip = bounds(cx, &fx, "graph-ref-remote-origin/remote-only");
    let cloud = bounds(cx, &fx, "graph-ref-cloud-origin/remote-only");
    let name = cx
        .update_window(fx.handle, |_, w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .find(|t| t.text() == "origin/remote-only")
                .expect("the name")
                .bounds()
        })
        .unwrap();
    assert!(
        cloud.left() >= chip.left() && cloud.right() <= name.left(),
        "the cloud {cloud:?} sits inside the chip {chip:?}, before the name {name:?}"
    );
    assert!(
        (f32::from(cloud.size.width) - 9.).abs() < 0.6,
        "a 9px glyph: {cloud:?}"
    );

    let (_, weight) = painted(cx, &fx, "origin");
    assert_eq!(weight, gpui_kit::FontWeight::SEMIBOLD, "the origin pill");

    let main = bounds(cx, &fx, "graph-ref-branch-main");
    let ring = bounds(cx, &fx, "graph-ref-active-ring");
    for (got, want) in [
        (main.left() - ring.left(), 1.),
        (ring.right() - main.right(), 1.),
        (main.top() - ring.top(), 1.),
        (ring.bottom() - main.bottom(), 1.),
    ] {
        assert!(
            (f32::from(got) - want).abs() < 0.6,
            "the ring is {want}px outside the chip: {ring:?} / {main:?}"
        );
    }
    // `.ref-active { outline: 1px solid var(--accent) }` sits flush on the
    // chip's own green border at any zoom: the ring's inset was a scaled,
    // rounded 2px (3 at 140%), leaving a 1px gap that read as a double ring.
    cx.update(|cx| {
        explorer_gpui::ui::app_state::AppState::update_settings(cx, |s| s.zoom_level = 140.)
    });
    settle(cx, &fx);
    let main = bounds(cx, &fx, "graph-ref-branch-main");
    let ring = bounds(cx, &fx, "graph-ref-active-ring");
    for got in [
        main.left() - ring.left(),
        ring.right() - main.right(),
        main.top() - ring.top(),
        ring.bottom() - main.bottom(),
    ] {
        assert!(
            (f32::from(got) - 1.).abs() < 0.6,
            "140%: the ring is flush outside the chip: {ring:?} / {main:?}"
        );
    }
    let (quads, scale) = common::paint::painted_quads(cx, fx.handle);
    let edge = |b: gpui_kit::Bounds<gpui_kit::Pixels>| {
        let b = common::paint::f32_bounds(b);
        quads
            .iter()
            .find(|q| {
                (q.bounds.origin.x.0 / scale - b.origin.x).abs() < 0.5
                    && (q.bounds.origin.y.0 / scale - b.origin.y).abs() < 0.5
                    && (q.bounds.size.width.0 / scale - b.size.width).abs() < 0.5
                    && !q.border_color.is_transparent()
            })
            .map(|q| q.border_color)
            .expect("painted outline")
    };
    assert_ne!(
        edge(main),
        edge(ring),
        "the chip keeps its own border under the accent ring"
    );
}
