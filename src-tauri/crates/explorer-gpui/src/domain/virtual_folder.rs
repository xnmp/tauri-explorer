//! The Demo plugin's `demo://` virtual folder and its recordings' Details
//! cells (`src/lib/plugins/demo/index.ts`): a fixed tree the plugin lists
//! instead of a disk, so the shell's virtual-location paths have a client.

/// The location the plugin's "Open Virtual Folder" command opens.
pub const DEMO_ROOT: &str = "demo://";

/// Every demo entry is "modified" 2024-01-01T12:00:00Z.
pub const DEMO_MTIME_SECS: i64 = 1_704_110_400;

/// One listed entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DemoEntry {
    pub name: &'static str,
    pub dir: bool,
    pub size: u64,
}

const fn file(name: &'static str, size: u64) -> DemoEntry {
    DemoEntry {
        name,
        dir: false,
        size,
    }
}

const ROOT: &[DemoEntry] = &[
    DemoEntry {
        name: "subfolder",
        dir: true,
        size: 0,
    },
    file("hello.txt", 12),
    file("readme.md", 128),
    file("theme-source.png", 64),
    file("final-game.demorec", 256),
    file("practice.demorec", 256),
];

const SUBFOLDER: &[DemoEntry] = &[file("nested-note.txt", 24), file("nested-data.json", 48)];

/// What the plugin lists at `path` (`demo://`, `demo://subfolder`); `None`
/// for a path that is not its.
pub fn demo_listing(path: &str) -> Option<&'static [DemoEntry]> {
    match path.strip_prefix(DEMO_ROOT)?.trim_matches('/') {
        "" => Some(ROOT),
        "subfolder" => Some(SUBFOLDER),
        _ => None,
    }
}

/// The extension the Matchup and Map columns apply to.
pub const RECORDING_EXTENSION: &str = "demorec";

/// A recording's `(matchup, map, seconds)` by file name.
pub fn recording(name: &str) -> Option<(&'static str, &'static str, u32)> {
    match name {
        "final-game.demorec" => Some(("PvZ", "Fighting Spirit", 734)),
        "practice.demorec" => Some(("TvT", "Circuit Breaker", 1261)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_root_lists_the_plugins_files_and_its_subfolder() {
        let root = demo_listing("demo://").unwrap();
        assert_eq!(root.len(), 6);
        assert!(root[0].dir && root[0].name == "subfolder");
        let nested: Vec<_> = demo_listing("demo://subfolder/")
            .unwrap()
            .iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(nested, ["nested-note.txt", "nested-data.json"]);
    }

    #[test]
    fn a_path_outside_the_plugin_is_not_listed() {
        assert!(demo_listing("demo://nowhere").is_none());
        assert!(demo_listing("trash://").is_none());
        assert!(demo_listing("/home").is_none());
    }

    #[test]
    fn only_the_two_recordings_have_cells() {
        assert_eq!(
            recording("final-game.demorec"),
            Some(("PvZ", "Fighting Spirit", 734))
        );
        assert!(recording("hello.txt").is_none());
    }
}
