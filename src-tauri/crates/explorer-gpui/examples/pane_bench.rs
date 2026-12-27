//! Times the pane model's work on the UI thread, to compare builds (#2433):
//!
//! `cargo run --release --example pane_bench -- [ENTRIES]`
//!
//! Each line is `name<TAB>median ms<TAB>min ms`.
use explorer_core::{DirArena, DirArenaBuilder};
use explorer_gpui::model::pane::PaneState;
use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

const DIR: &str = "/bench/folder";

fn arena(entries: usize, extra: usize) -> Arc<DirArena> {
    let mut b = DirArenaBuilder::with_capacity(DIR.into(), entries + extra);
    for i in 0..entries + extra {
        let name = format!(
            "Entry_{:07}.{}",
            (i * 7919) % (entries + extra),
            ["txt", "rs", "png"][i % 3]
        );
        let mtime = Some(1_700_000_000 + i as i64 * 61);
        b.push(
            name.as_bytes(),
            i % 9 == 0,
            false,
            false,
            true,
            None,
            i as u64,
            mtime,
            0,
            None,
        );
    }
    Arc::new(b.build())
}

fn time<S, T>(name: &str, mut setup: impl FnMut() -> S, mut work: impl FnMut(S) -> T) {
    let mut times: Vec<f64> = (0..21)
        .map(|_| {
            let input = setup();
            let started = Instant::now();
            let output = black_box(work(input));
            let elapsed = started.elapsed().as_secs_f64() * 1000.0;
            drop(output);
            elapsed
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!("{name}\t{:.3}\t{:.3}", times[times.len() / 2], times[0]);
}

fn listed(entries: usize) -> PaneState {
    let mut pane = PaneState::new(DIR);
    let request = pane.reload();
    assert!(pane.apply_load(request.ticket, Ok(arena(entries, 0))));
    pane
}

fn main() {
    let entries = std::env::args()
        .nth(1)
        .map_or(100_000, |n| n.parse().unwrap());
    println!("# {entries} entries");
    time(
        "folder lands",
        || {
            let mut pane = PaneState::new(DIR);
            let request = pane.reload();
            (pane, request.ticket, arena(entries, 0))
        },
        |(mut pane, ticket, arena)| {
            pane.apply_load(ticket, Ok(arena));
            pane
        },
    );
    for (name, extra) in [
        ("refresh lands, unchanged", 0),
        ("refresh lands, one new file", 1),
    ] {
        time(
            name,
            || {
                let mut pane = listed(entries);
                let request = pane.reload();
                (pane, request.ticket, arena(entries, extra))
            },
            |(mut pane, ticket, arena)| {
                pane.apply_load(ticket, Ok(arena));
                pane
            },
        );
    }
    // What stays on the UI thread once the reading thread prepared it.
    time(
        "prepared folder lands",
        || {
            let mut pane = PaneState::new(DIR);
            let request = pane.reload();
            let model = pane.listing_view().prepare(arena(entries, 0));
            (pane, request.ticket, model)
        },
        |(mut pane, ticket, model)| {
            pane.apply_prepared(ticket, Ok(model));
            pane
        },
    );
    for (name, extra) in [
        ("prepared refresh lands, unchanged", 0),
        ("prepared refresh lands, one new file", 1),
    ] {
        time(
            name,
            || {
                let mut pane = listed(entries);
                let request = pane.reload();
                let model = pane.listing_view().prepare(arena(entries, extra));
                (pane, request.ticket, model)
            },
            |(mut pane, ticket, model)| {
                pane.apply_prepared(ticket, Ok(model));
                pane
            },
        );
    }
    let mut pane = listed(entries);
    pane.select_all();
    time(
        "status bar counts, all selected (each frame)",
        || (),
        |()| pane.selection_counts(),
    );
    time(
        "select all",
        || listed(entries),
        |mut p| {
            p.select_all();
            p
        },
    );
    time(
        "leave a big folder (drop listing)",
        || listed(entries),
        drop,
    );
    time(
        "type one filter letter",
        || listed(entries),
        |mut p| {
            p.set_filter("99");
            p
        },
    );
}
