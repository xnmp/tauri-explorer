//! The filter's matches on their own (#2684): one flat list of every match
//! in the pane's folder and the folders its walk reached.

use explorer_core::dir_arena::DirArenaBuilder;

use super::*;

/// Every entry `filter` matches, in the pane's sort. A row's `parent` is the
/// folder that holds it. Hidden folders are not looked into.
pub fn build_results(
    root: &PaneModel,
    session: &PeekSession,
    sort: SortSpec,
    show_hidden: bool,
    filter: &str,
    hidden: ManuallyHidden<'_>,
) -> Tree {
    let root_path = root.path_wire().to_string();
    let walked = session.filter_listings(&root_path).unwrap_or_default();
    let keeps = HashSet::new();
    let visible = |arena: &DirArena, folder: &str, filter: &str| {
        visible(arena, folder, show_hidden, filter, &keeps, hidden)
    };
    let mut folders = vec![(root_path, Arc::clone(root.arena()))];
    let mut next = 0;
    while let Some((folder, arena)) = folders.get(next).cloned() {
        next += 1;
        for idx in visible(&arena, &folder, "") {
            let row = arena.row_unchecked(idx);
            if row.is_dir() {
                let path = row.path_wire();
                if let Some(scanned) = walked.get(&path) {
                    folders.push((path, Arc::clone(&scanned.arena)));
                }
            }
        }
    }
    let mut slots = Vec::new();
    // One listing of the matches, only to sort them as any folder is sorted.
    let mut matches = DirArenaBuilder::with_capacity(String::new(), 0);
    for (level, (folder, arena)) in folders.iter().enumerate() {
        for idx in visible(arena, folder, filter) {
            let row = arena.row_unchecked(idx);
            matches.push(
                row.name_bytes(),
                row.is_dir(),
                row.is_symlink(),
                row.is_git_repo(),
                row.is_stated(),
                row.is_empty(),
                row.size(),
                row.mtime_secs(),
                row.mtime_subsec_nanos(),
                None,
            );
            let level = level as u32;
            slots.push(Slot { level, idx });
        }
    }
    let mut order: Vec<u32> = (0..slots.len() as u32).collect();
    matches.build().sort_indices(sort, &mut order);
    let count = order.len();
    let rows: Vec<PeekRow<Slot>> = (order.into_iter().enumerate())
        .map(|(entry, at)| {
            let slot = slots[at as usize];
            let (folder, arena) = &folders[slot.level as usize];
            let row = arena.row_unchecked(slot.idx);
            let path = row.path_wire();
            PeekRow::Entry {
                item: slot,
                key: path.clone(),
                path,
                parent: folder.clone(),
                is_dir: row.is_dir(),
                depth: 0,
                can_peek: false,
                expanded: false,
                lineage_child: false,
                entry,
                set: (entry + 1, count),
            }
        })
        .collect();
    let rows = PeekRows {
        entry_rows: (0..count).collect(),
        rows,
        groups: Vec::new(),
        open: Vec::new(),
    };
    Tree::new(rows, folders.into_iter().map(|(_, arena)| arena).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use explorer_core::{MemoryVfs, SortDirection, SortField};

    fn results(filter: &str, show_hidden: bool, field: SortField) -> Vec<(String, String)> {
        let v = MemoryVfs::new();
        for (parent, dir) in [
            ("/r", "docs"),
            ("/r/docs", "deep"),
            ("/r", ".git"),
            ("/r", "gone"),
        ] {
            v.upsert_subdir(parent, dir, false, 0);
        }
        for (dir, name, size) in [
            ("/r", "note-b.md", 5),
            ("/r", "other.txt", 1),
            ("/r/docs", "note-a.md", 9),
            ("/r/docs/deep", "note-c.md", 7),
            ("/r/.git", "note-hidden.md", 1),
            ("/r/gone", "note-d.md", 1),
        ] {
            v.upsert_file(dir, name, size, 0);
        }
        let options = ScanOptions::default();
        let (arena, _) = v.scan_dir("/r", &options).unwrap();
        let sort = SortSpec {
            field,
            direction: SortDirection::Asc,
        };
        let root = PaneModel::new(Arc::new(arena), sort, show_hidden, filter.into());
        let mut session = PeekSession::default();
        let request = session.filter_scan_request("/r").unwrap();
        session.apply_filter_scan(request.ticket, filter_walk(&v, "/r"));
        let by_hand = |folder: &str, name: &str| folder == "/r" && name == "gone";
        let tree = build_results(&root, &session, sort, show_hidden, filter, &by_hand);
        (0..tree.len())
            .map(|pos| {
                let row = tree.row(pos).unwrap();
                assert_eq!(tree.position_of(&row.path_wire()), Some(pos));
                let Some(PeekRow::Entry { parent, .. }) = tree.entry_row(pos) else {
                    panic!("an entry");
                };
                (row.name_wire().into_owned(), parent.clone())
            })
            .collect()
    }

    fn pairs(of: &[(&str, &str)]) -> Vec<(String, String)> {
        of.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn matches_from_every_folder_sort_as_one_list_without_hidden_ones() {
        assert_eq!(
            results("note", false, SortField::Name),
            pairs(&[
                ("note-a.md", "/r/docs"),
                ("note-b.md", "/r"),
                ("note-c.md", "/r/docs/deep"),
            ])
        );
        assert_eq!(
            results("note", false, SortField::Size),
            pairs(&[
                ("note-b.md", "/r"),
                ("note-c.md", "/r/docs/deep"),
                ("note-a.md", "/r/docs"),
            ])
        );
    }

    #[test]
    fn a_matching_folder_is_a_result_and_hidden_ones_show_when_asked() {
        assert_eq!(
            results("d", false, SortField::Name)[..2],
            pairs(&[("deep", "/r/docs"), ("docs", "/r")])
        );
        assert!(results("hidden", false, SortField::Name).is_empty());
        assert_eq!(
            results("hidden", true, SortField::Name),
            pairs(&[("note-hidden.md", "/r/.git")])
        );
    }
}
