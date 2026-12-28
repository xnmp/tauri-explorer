//! The UI suites, as one test program: linking one per file took most of a
//! Windows CI run (#2306). Each test relies on having a process of its own
//! (some set environment variables), so run them with `cargo nextest run`.

#[path = "../common/mod.rs"]
mod common;

mod ai_columns;
mod ai_filter;
mod backdrop;
mod chrome;
mod clipboard;
mod cross_pane;
mod details;
mod details_metadata;
mod dialogs;
mod distinct_name;
mod drag_ghost;
mod entry_lineage;
mod fields;
mod file_picker;
mod file_views;
mod folder_changes;
mod git;
mod git_graph;
mod git_graph_avatars;
mod git_graph_network;
mod git_graph_pr;
mod git_issues;
mod history;
mod html_preview;
mod icon_packs;
mod image_crop;
mod kit_widgets;
mod language_models;
mod layout_invariants;
mod layouts;
mod markdown_math;
mod marquee;
mod miller;
mod navigation_log;
mod new_tab_home;
mod open_with;
mod os_drag;
mod pane_drop;
mod pane_title;
mod pdf_preview;
mod peek;
mod photos;
mod plugin_columns;
mod plugin_file_view;
mod plugins;
mod plugins_dialog;
mod popup_layers;
mod preview;
mod recovery;
mod report;
mod row_thumbnails;
mod scar_verification;
mod scm;
mod scm_actions;
mod search;
mod settings;
mod shared_history;
mod sidebar_drag;
mod sorting;
mod tabs;
mod terminal;
mod themes;
mod thumbnail_size;
mod thumbnails;
mod transfers;
mod trash;
mod update_notice;
mod video_preview;
mod volumes;
mod webview_gaps;
mod window_chrome;
mod windows;
mod workspace;

/// A file nobody declares above would silently never run.
#[test]
fn every_file_here_is_a_module() {
    let declared = include_str!("main.rs");
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/ui");
    for entry in std::fs::read_dir(folder).expect("tests/ui") {
        let name = entry.expect("entry").file_name();
        let module = name.to_str().and_then(|n| n.strip_suffix(".rs"));
        let Some(module) = module.filter(|m| *m != "main") else {
            continue;
        };
        assert!(
            declared.contains(&format!("\nmod {module};")),
            "declare `mod {module};` in tests/ui/main.rs"
        );
    }
}
