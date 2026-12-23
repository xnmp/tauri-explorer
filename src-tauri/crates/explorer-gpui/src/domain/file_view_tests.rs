use super::*;
use explorer_platform::installed_plugins::file_view::FileGroupPart;

fn item(id: &str, path: Option<&str>, parents: &[&str]) -> FileItem {
    FileItem {
        id: id.into(),
        title: id.into(),
        path: path.map(str::to_string),
        available: path.is_some(),
        parents: parents.iter().map(|p| p.to_string()).collect(),
        ..FileItem::default()
    }
}

fn group(id: &str, path: Option<&str>, members: &[&str], items: Vec<FileItem>) -> FileGroup {
    FileGroup {
        id: id.into(),
        title: id.into(),
        path: path.map(str::to_string),
        available: path.is_some(),
        members: members.iter().map(|m| m.to_string()).collect(),
        count: members.len() + 1,
        open: !items.is_empty(),
        items,
        ..FileGroup::default()
    }
}

fn groups(list: Vec<FileGroup>) -> Groups {
    let mut groups = Groups::default();
    let whole = FileViewUpdate {
        reset: true,
        groups: list,
        ..FileViewUpdate::default()
    };
    assert_eq!(groups.receive(whole), Ok(true));
    groups
}

fn listing(names: &[&str]) -> Vec<(usize, String)> {
    names.iter().map(|n| n.to_string()).enumerate().collect()
}

fn names(cells: &[Cell], listing: &[(usize, String)]) -> Vec<String> {
    cells
        .iter()
        .map(|c| match c {
            Cell::Create => "+".into(),
            Cell::Entry(pos) => listing[*pos].1.clone(),
            Cell::Group { id, cover } => {
                format!("[{id}{}]", if cover.is_some() { "" } else { "?" })
            }
        })
        .collect()
}

fn sizes(columns: usize) -> Sizes {
    Sizes {
        columns,
        width: 16.0 + columns as f32 * 140.0,
        pad_x: 8.0,
        pad_y: 8.0,
        gap: 0.0,
        cell_width: 140.0,
        cell_height: 150.0,
        pitch: 156.0,
        item: ItemSizes::of(120.0, 500.0),
    }
}

fn layout(names: &[&str], groups: &Groups, columns: usize) -> Layout {
    let listing = listing(names);
    let cells = cells(listing.iter().cloned(), groups, false, false);
    Layout::build(
        cells,
        groups,
        |i| listing[i].1.clone(),
        &sizes(columns),
        &mut Memory::default(),
    )
}

#[test]
fn a_group_takes_its_covers_place_and_its_files_leave_the_listing() {
    let list = listing(&["a", "b", "c", "d"]);
    let g = groups(vec![group("G", Some("c"), &["a"], vec![])]);
    let shown =
        |creating, filtered| names(&cells(list.iter().cloned(), &g, creating, filtered), &list);
    assert_eq!(shown(false, false), ["b", "[G]", "d"]);
    assert_eq!(shown(true, false), ["+", "b", "[G]", "d"]);
}

#[test]
fn groups_whose_cover_is_not_listed_follow_in_order() {
    let list = listing(&["a", "m"]);
    let mut late = group("late", None, &["m"], vec![]);
    late.order = 5;
    let mut early = group("early", Some("elsewhere/x"), &[], vec![]);
    early.order = -1;
    let g = groups(vec![late, early]);
    let shown = |filtered| names(&cells(list.iter().cloned(), &g, false, filtered), &list);
    assert_eq!(shown(false), ["a", "[early?]", "[late?]"]);
    assert_eq!(
        shown(true),
        ["a", "m"],
        "a filter's match in a group that does not match shows by itself"
    );
}

#[test]
fn an_open_group_pushes_the_rows_under_its_own_down() {
    let closed = groups(vec![group("G", Some("a"), &["b"], vec![])]);
    let open = groups(vec![group(
        "G",
        Some("a"),
        &["b"],
        vec![item("G", Some("a"), &[]), item("i", Some("b"), &["G"])],
    )]);
    let files = ["a", "b", "c", "d", "e"];
    let (before, after) = (layout(&files, &closed, 2), layout(&files, &open, 2));
    let y = |l: &Layout, p: &str| l.spots().rect(p).unwrap().y;
    assert_eq!(y(&before, "c"), y(&after, "c"), "the row it is in stays");
    let tile = after.spots().rect("b").expect("the member has a tile");
    assert!(tile.y >= y(&after, "a") + 150.0);
    assert!(y(&after, "d") >= tile.y + tile.height);
    assert!(y(&after, "d") > y(&before, "d"));
    assert_eq!(
        after.height - before.height,
        y(&after, "d") - y(&before, "d")
    );
    assert!(before.spots().rect("b").is_none(), "closed, it has none");
}

#[test]
fn reading_order_is_the_row_then_what_is_open_under_it() {
    let g = groups(vec![group(
        "G",
        Some("a"),
        &["b"],
        vec![item("G", Some("a"), &[]), item("i", Some("b"), &["G"])],
    )]);
    let l = layout(&["a", "b", "c", "d"], &g, 2);
    let spots = l.spots();
    let order: Vec<String> = (0..spots.len()).map(|i| spots.path(i)).collect();
    assert_eq!(order, ["a", "c", "b", "d"]);
    let go = |key, from: &str| {
        spots
            .step(key, spots.index_of(from), 400.0)
            .map(|i| spots.path(i))
    };
    assert_eq!(go(Move::Down, "a").as_deref(), Some("b"));
    assert_eq!(go(Move::Down, "b").as_deref(), Some("d"));
    assert_eq!(go(Move::Up, "d").as_deref(), Some("b"));
    assert_eq!(go(Move::Right, "c").as_deref(), Some("b"));
    assert_eq!(
        go(Move::Down, "d").as_deref(),
        Some("d"),
        "the last row stays"
    );
    assert_eq!(go(Move::End, "a").as_deref(), Some("d"));
    assert_eq!(spots.step(Move::Down, None, 400.0), Some(0));
    assert_eq!(Spots::default().step(Move::Down, None, 400.0), None);
}

#[test]
fn lineage_is_what_a_file_was_made_from_and_what_was_made_from_it() {
    let g = groups(vec![group(
        "a",
        Some("a"),
        &[],
        vec![
            item("a", Some("a"), &[]),
            item("b", Some("b"), &["a"]),
            item("c", Some("c"), &["b"]),
            item("sibling", Some("s"), &["a"]),
        ],
    )]);
    let related = |p: &str| {
        g.lineage(|q| q == p).map(|set| {
            let mut ids: Vec<String> = set.into_iter().map(|(_, id)| id).collect();
            ids.sort();
            ids
        })
    };
    assert_eq!(related("b").unwrap(), ["a", "b", "c"]);
    assert_eq!(related("sibling"), None, "unknown paths select nothing");
    assert_eq!(related("s").unwrap(), ["a", "sibling"]);
}

#[test]
fn frames_of_one_change_apply_together() {
    let mut g = groups(vec![group("old", Some("o"), &[], vec![])]);
    let frame = |reset, id: &str, more| FileViewUpdate {
        reset,
        groups: vec![group(id, Some(id), &[], vec![])],
        more,
        ..FileViewUpdate::default()
    };
    let before = g.revision();
    assert_eq!(g.receive(frame(true, "x", true)), Ok(false));
    assert!(g.get("old").is_some() && g.get("x").is_none(), "held back");
    assert_eq!(g.revision(), before);
    assert_eq!(g.receive(frame(false, "y", false)), Ok(true));
    assert!(g.get("old").is_none() && g.get("x").is_some() && g.get("y").is_some());
    let removal = FileViewUpdate {
        removed: vec!["x".into(), "never sent".into()],
        ..FileViewUpdate::default()
    };
    assert_eq!(g.receive(removal), Ok(true));
    assert!(g.get("x").is_none() && g.get("y").is_some());
}

#[test]
fn a_group_too_big_for_a_frame_arrives_in_parts() {
    let mut g = Groups::default();
    let open = group(
        "a",
        Some("a"),
        &["m1"],
        vec![item("a", Some("a"), &[]), item("b", Some("b"), &["c"])],
    );
    let part = |id: &str, items| FileGroupPart {
        id: id.into(),
        members: vec!["m2".into()],
        items,
    };
    let first = FileViewUpdate {
        groups: vec![open.clone()],
        more: true,
        ..FileViewUpdate::default()
    };
    let rest = |id: &str, items| FileViewUpdate {
        parts: vec![part(id, items)],
        ..FileViewUpdate::default()
    };
    assert_eq!(g.receive(first), Ok(false));
    assert_eq!(
        g.receive(rest("a", vec![item("c", Some("c"), &["a"])])),
        Ok(true)
    );
    let whole = g.get("a").unwrap();
    assert_eq!((whole.items.len(), whole.members.len()), (3, 2));
    assert!(
        g.receive(rest("a", vec![])).is_err(),
        "nothing of this change to continue"
    );
    let broken = FileViewUpdate {
        groups: vec![open],
        ..FileViewUpdate::default()
    };
    assert!(
        Groups::default().receive(broken).is_err(),
        "made from an item never sent"
    );
}

#[test]
fn unavailable_files_are_not_selectable() {
    let mut gone = item("gone", Some("g"), &["a"]);
    gone.available = false;
    let g = groups(vec![group(
        "a",
        Some("a"),
        &[],
        vec![
            item("a", Some("a"), &[]),
            gone,
            item("pending", None, &["a"]),
        ],
    )]);
    let l = layout(&["a"], &g, 3);
    assert_eq!(l.spots().len(), 1);
    assert_eq!(
        l.rows[0].band.as_ref().unwrap().tiles.len(),
        2,
        "drawn all the same"
    );
    assert!(g.find("g").is_none());
}

#[test]
fn nothing_and_nonsense_lay_out() {
    let empty = layout(&[], &Groups::default(), 0);
    assert_eq!((empty.rows.len(), empty.spots().len()), (0, 0));
    assert!(empty.rows_between(-10.0, 1e9).is_empty());
    let g = groups(vec![group(
        "G",
        Some("a"),
        &["a", "zz"],
        vec![item("G", Some("a"), &["G"])],
    )]);
    let mut odd = sizes(1);
    odd.width = 0.0;
    odd.cell_width = 0.0;
    let list = listing(&["a"]);
    let l = Layout::build(
        cells(list.iter().cloned(), &g, false, false),
        &g,
        |i| list[i].1.clone(),
        &odd,
        &mut Memory::default(),
    );
    assert_eq!(l.spots().len(), 1);
    assert!(l.height.is_finite());
}

/// A folder of 10,000 files with 2,000 groups, one of them open with 1,000
/// items: the budget of issue #2307 is a frame (16 ms) in a release build.
#[test]
fn a_large_folder_lays_out_quickly_and_draws_only_what_is_near() {
    let files: Vec<String> = (0..10_000).map(|i| format!("f{i:05}")).collect();
    let mut list: Vec<FileGroup> = (0..2_000)
        .map(|i| {
            group(
                &format!("g{i}"),
                Some(&files[i * 4]),
                &[&files[i * 4 + 1]],
                vec![],
            )
        })
        .collect();
    let items = (0..1_000)
        .map(|i| {
            let (id, path) = (format!("i{i}"), format!("m{i}"));
            let parent = format!("i{}", i / 3);
            match i {
                0 => item("g0", Some(&files[0]), &[]),
                1..=2 => item(&id, Some(&path), &["g0"]),
                _ => item(&id, Some(&path), &[&parent]),
            }
        })
        .collect();
    list[0] = group("g0", Some(&files[0]), &[], items);
    let g = groups(list);
    let refs: Vec<&str> = files.iter().map(String::as_str).collect();
    let start = std::time::Instant::now();
    let l = layout(&refs, &g, 8);
    let took = start.elapsed();
    println!("10,000 files, 1,000 open items: {took:?}");
    let slow = if cfg!(debug_assertions) { 1_500 } else { 60 };
    assert!(took.as_millis() < slow, "{took:?}");
    let drawn = l.rows_between(100_000.0, 101_000.0);
    assert!(drawn.len() <= 8, "{} rows for 1,000 px", drawn.len());
}
