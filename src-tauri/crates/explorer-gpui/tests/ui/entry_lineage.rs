//! Headless UI tests for declarative entry lineage (`LB:lineage-peek`,
//! `LB:lineage-prompt-labels`, `LB:list-peek-lineage`, `RM-35`, `L:1431`,
//! `L:1443`, `L:1448`).

use crate::common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use explorer_gpui::domain::commands::CommandId;
use explorer_gpui::domain::entry_lineage::{EntryLineage, LineageParent, RawLineageLabel};
use explorer_gpui::domain::menu::MenuEntry;
use explorer_gpui::domain::navigation::ViewMode;
use explorer_gpui::domain::settings::Settings;
use explorer_gpui::model::config_watch::ManualConfigWatcher;
use explorer_gpui::model::entry_lineage::{EntryLineageProvider, ManualEntryLineage};
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::actions::Run;
use explorer_gpui::ui::app_state::AppState;
use explorer_gpui::ui::menus::{file_menu_entries, MenuCommand, MenuModel, ToggleLineageProvider};
use explorer_gpui::ui::pane::PaneView;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext,
    WindowBounds, WindowOptions,
};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    _config_dir: TempDir,
    root: PathBuf,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
    lineage: Arc<ManualEntryLineage>,
}

fn s(p: &Path) -> String {
    common::wire(p)
}

/// The id of the group under `parent` listing what it shares with `co`: the
/// co-parent is named by its comparison key, which folds case and separators
/// on Windows.
fn group_id(parent: &str, co: &str) -> String {
    let key = if cfg!(windows) {
        co.replace('\\', "/").to_lowercase()
    } else {
        co.to_string()
    };
    format!("{parent}\0group:{parent}|{key}")
}

fn provider() -> EntryLineageProvider {
    EntryLineageProvider {
        package_id: "xnmp.trace-explorer".into(),
        id: "trace.lineage".into(),
        title: "Traces".into(),
        method: "entry_lineage".into(),
    }
}

fn open_fixture(
    cx: &mut TestAppContext,
    files: &[&str],
    build_lineage: impl FnOnce(&Path) -> EntryLineage,
    configure: impl FnOnce(&mut Settings),
) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    for name in files {
        fs::write(root.join(name), "x").unwrap();
    }
    let start = s(&root);
    let lineage = Arc::new(ManualEntryLineage::new(vec![provider()]));
    lineage.set_response("xnmp.trace-explorer", &start, build_lineage(&root));
    let config_dir = tempfile::tempdir().unwrap();
    let config = explorer_gpui::domain::wire::canonicalize(config_dir.path()).unwrap();
    let watcher = ManualWatcher::default();
    let config_watch = ManualConfigWatcher::default();
    let (handle, ws) = cx.update(|cx| {
        let mut state = AppState::new(Some(config.join("gpui-state.json")));
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(watcher.clone());
        state.config_watcher = Rc::new(config_watch.clone());
        state.launcher = Arc::new(|_: &Path, _: Option<u32>| Ok(()));
        state.entry_lineage = Arc::clone(&lineage) as Arc<_>;
        state.settings.folder_peek = true;
        configure(&mut state.settings);
        ui::init(state, cx);
        cx.set_reduce_motion(true);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1200.0), px(800.0)),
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
    cx.update_window(handle, |_, w, _| w.activate_window())
        .unwrap();
    common::settle(cx, handle, 3);
    let fx = Fixture {
        _dir: dir,
        _config_dir: config_dir,
        root,
        handle,
        ws,
        lineage,
    };
    // These folders hold only images, so they open in the Images view (#2493),
    // which has no lineage: show the view the test asked for.
    let view = cx.read_global(|state: &AppState, _| state.settings.view_mode());
    let command = match view {
        ViewMode::Details => CommandId::ViewDetails,
        ViewMode::List => CommandId::ViewList,
        ViewMode::Tiles => CommandId::ViewTiles,
        ViewMode::Images => CommandId::ViewImages,
    };
    cx.dispatch_action(handle, Run::keys(command));
    common::settle(cx, handle, 2);
    fx
}

impl Fixture {
    fn pane(&self, cx: &mut TestAppContext) -> Entity<PaneView> {
        self.ws.read_with(cx, |ws, _| ws.active_pane().clone())
    }

    fn texts(&self, cx: &mut TestAppContext) -> Vec<String> {
        common::settle(cx, self.handle, 2);
        cx.update_window(self.handle, |_, w, cx| {
            w.render_frame(cx);
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .map(|t| t.text().to_string())
                .collect()
        })
        .unwrap()
    }
}

#[gpui_kit::test]
async fn lineage_groups_edits_labels_children_and_toggles_from_view_menu(cx: &mut TestAppContext) {
    let fx = open_fixture(
        cx,
        &["a.png", "b.png", "c.png", "m.png"],
        |root| {
            let mut parents = BTreeMap::new();
            parents.insert(
                s(&root.join("c.png")),
                vec![LineageParent::Entry {
                    path: s(&root.join("a.png")),
                }],
            );
            parents.insert(
                s(&root.join("m.png")),
                vec![
                    LineageParent::Entry {
                        path: s(&root.join("a.png")),
                    },
                    LineageParent::Entry {
                        path: s(&root.join("b.png")),
                    },
                ],
            );
            let mut labels = BTreeMap::new();
            labels.insert(
                s(&root.join("c.png")),
                RawLineageLabel {
                    prompt: Some("make it dramatic".into()),
                    title: Some("Dramatic edit".into()),
                },
            );
            EntryLineage {
                revision: "1.abc".into(),
                parents,
                labels: Some(labels),
            }
        },
        |_| {},
    );

    // Grouping is active: only roots a.png and b.png sit at depth 0, and Prompt column shows.
    let texts = fx.texts(cx);
    assert!(
        texts.iter().any(|t| t == "PROMPT"),
        "Prompt column header should show: {texts:?}"
    );
    assert!(texts.iter().any(|t| t == "a.png"));
    assert!(texts.iter().any(|t| t == "b.png"));
    assert!(
        !texts.iter().any(|t| t == "c.png"),
        "grouped child c.png should sit under a.png"
    );
    assert!(
        !texts.iter().any(|t| t == "m.png"),
        "merge child m.png should sit under group"
    );

    // Expand a.png: direct child shows its title label ("Dramatic edit") + Prompt cell ("make it dramatic"),
    // and multi-parent group row ("with b.png (1)") appears.
    let pane = fx.pane(cx);
    let a_path = s(&fx.root.join("a.png"));
    pane.update(cx, |p, cx| {
        p.state.toggle_peek(&a_path);
        cx.notify();
    });
    let texts = fx.texts(cx);
    assert!(
        texts.iter().any(|t| t == "Dramatic edit"),
        "child should display title label: {texts:?}"
    );
    assert!(
        texts.iter().any(|t| t == "make it dramatic"),
        "Prompt column should display prompt: {texts:?}"
    );
    assert!(
        texts.iter().any(|t| t == "with b.png (1)"),
        "co-parent group should show: {texts:?}"
    );

    // Expanding the co-parent group reveals the merge child m.png.
    let group_key = group_id(&a_path, &s(&fx.root.join("b.png")));
    pane.update(cx, |p, cx| {
        p.state.toggle_peek(&group_key);
        cx.notify();
    });
    let texts = fx.texts(cx);
    assert!(
        texts.iter().any(|t| t == "m.png"),
        "expanding co-parent group should show m.png: {texts:?}"
    );

    // RM-35: View section of background menu offers "Show Traces" checked.
    let entries = cx.update(|cx| {
        let mut model = MenuModel::of(pane.read(cx), cx);
        model.selected.clear();
        file_menu_entries(&model, |_| None)
    });
    let show_traces = entries.iter().find_map(|e| match e {
        MenuEntry::Item(i) if i.label == "Show Traces" => Some(i),
        _ => None,
    });
    let show_traces = show_traces.expect("Show Traces menu item");
    assert_eq!(show_traces.checked, Some(true));
    assert_eq!(
        show_traces.command,
        MenuCommand::action(ToggleLineageProvider("trace.lineage".into()))
    );

    // Toggling "Show Traces" off flattens the listing back to all 4 files.
    let _ = cx.update_window(fx.handle, |_, w, cx| {
        w.dispatch_action(Box::new(ToggleLineageProvider("trace.lineage".into())), cx);
    });
    cx.run_until_parked();
    let texts = fx.texts(cx);
    assert!(
        texts.iter().any(|t| t == "c.png"),
        "turning off Show Traces should flatten c.png"
    );
    assert!(
        texts.iter().any(|t| t == "m.png"),
        "turning off Show Traces should flatten m.png"
    );
}

#[gpui_kit::test]
async fn list_view_and_caretless_mode_render_lineage_peeks_and_late_reveal(
    cx: &mut TestAppContext,
) {
    let fx = open_fixture(
        cx,
        &["a.png", "b.png"],
        |_root| EntryLineage::default(),
        |s| {
            s.folder_peek_carets = false;
        },
    );
    let pane = fx.pane(cx);
    let a_path = s(&fx.root.join("a.png"));
    let b_path = s(&fx.root.join("b.png"));

    // Simulate #1443 late-reveal race: user reveals b.png while lineage is still empty (depth 0),
    // then lineage arrives grouping b.png under a.png.
    pane.update(cx, |p, cx| {
        p.state.set_view(ViewMode::List);
        p.state.selection.select_only(b_path.clone());
        p.state.revealed_path = Some(b_path.clone());
        let mut parents = BTreeMap::new();
        parents.insert(
            b_path.clone(),
            vec![LineageParent::Entry {
                path: a_path.clone(),
            }],
        );
        p.state.apply_lineage(
            &s(&fx.root),
            "trace.lineage",
            EntryLineage {
                revision: "2.late".into(),
                parents,
                labels: None,
            },
        );
        cx.notify();
    });
    let texts = fx.texts(cx);
    // Late reveal opened a.png automatically so b.png stayed visible in List view!
    assert!(texts.iter().any(|t| t == "a.png"));
    assert!(
        texts.iter().any(|t| t == "b.png"),
        "late reveal should open parent chain: {texts:?}"
    );
    assert_eq!(fx.lineage.call_count(), 1);
}

/// `PR1-R3` (`explorer.svelte.ts` `showLineageGroupPreview`): clicking a
/// lineage group row opens it and the Preview shows the group's parents and
/// size in place of a file, until a file is selected.
#[gpui_kit::test]
async fn clicking_a_lineage_group_row_previews_the_group_until_a_file_is_selected(
    cx: &mut TestAppContext,
) {
    let fx = open_fixture(
        cx,
        &["a.png", "b.png", "m.png", "n.png"],
        |root| {
            let both = |_: ()| {
                vec![
                    LineageParent::Entry {
                        path: s(&root.join("a.png")),
                    },
                    LineageParent::Entry {
                        path: s(&root.join("b.png")),
                    },
                ]
            };
            let mut parents = BTreeMap::new();
            parents.insert(s(&root.join("m.png")), both(()));
            parents.insert(s(&root.join("n.png")), both(()));
            EntryLineage {
                revision: "1".into(),
                parents,
                labels: None,
            }
        },
        |s| s.show_preview_pane = true,
    );
    let pane = fx.pane(cx);
    let a_path = s(&fx.root.join("a.png"));
    pane.update(cx, |p, cx| {
        p.state.toggle_peek(&a_path);
        cx.notify();
    });
    fx.texts(cx);
    assert_eq!(
        fx.ws.read_with(cx, |ws, cx| ws.preview().read(cx).header()),
        Some(("a.png".into(), "PNG Image".into())),
        "the first file before the click"
    );
    let key = group_id(&a_path, &s(&fx.root.join("b.png")));
    let row = gpui_kit::SharedString::from(format!("details-lineage-group-{key}"));
    cx.update_window(fx.handle, |_, w, cx| w.click(row, cx))
        .unwrap();
    let texts = fx.texts(cx);
    let (header, info) = fx.ws.read_with(cx, |ws, cx| {
        let p = ws.preview().read(cx);
        (
            p.header(),
            p.info()
                .into_iter()
                .map(|r| (r.label, r.value))
                .collect::<Vec<_>>(),
        )
    });
    assert_eq!(
        header,
        Some(("a.png with b.png".into(), "Lineage group".into()))
    );
    assert_eq!(
        info,
        [
            ("Parents", "a.png, b.png".to_string()),
            ("Files", "2".to_string())
        ]
    );
    for want in ["a.png, b.png", "2"] {
        assert!(
            texts.iter().any(|t| t == want),
            "the group preview draws {want:?}: {texts:?}"
        );
    }
    // A file selection takes the Preview back, and the target does not
    // return when the selection clears.
    let b = gpui_kit::SharedString::from(format!("entry-{}", s(&fx.root.join("b.png"))));
    cx.update_window(fx.handle, |_, w, cx| w.click(b, cx))
        .unwrap();
    fx.texts(cx);
    assert_eq!(
        fx.ws.read_with(cx, |ws, cx| ws.preview().read(cx).header()),
        Some(("b.png".into(), "PNG Image".into())),
        "a file selection replaces the group"
    );
    pane.update(cx, |p, cx| {
        p.state.selection.clear();
        cx.notify();
    });
    fx.texts(cx);
    assert_eq!(
        fx.ws.read_with(cx, |ws, cx| ws.preview().read(cx).header()),
        None,
        "clearing the selection does not bring the group back"
    );
}

fn merge_fixture(cx: &mut TestAppContext, configure: impl FnOnce(&mut Settings)) -> Fixture {
    open_fixture(
        cx,
        &["a.png", "b.png", "c.png", "m.png"],
        |root| {
            let both = vec![
                LineageParent::Entry {
                    path: s(&root.join("a.png")),
                },
                LineageParent::Entry {
                    path: s(&root.join("b.png")),
                },
            ];
            let mut parents = BTreeMap::new();
            parents.insert(s(&root.join("m.png")), both);
            parents.insert(
                s(&root.join("c.png")),
                vec![LineageParent::Entry {
                    path: s(&root.join("a.png")),
                }],
            );
            EntryLineage {
                revision: "1".into(),
                parents,
                labels: None,
            }
        },
        configure,
    )
}

/// `L:1431`: a merge output sits under each parent, so its path repeats in
/// the listing. The keyboard cursor walks every row, and a file list built
/// from the selection names the path once.
#[gpui_kit::test]
async fn a_merge_output_listed_under_two_parents_is_walked_per_row_and_listed_once(
    cx: &mut TestAppContext,
) {
    let fx = merge_fixture(cx, |_| {});
    let pane = fx.pane(cx);
    let (a, b) = (s(&fx.root.join("a.png")), s(&fx.root.join("b.png")));
    pane.update(cx, |p, cx| {
        p.state.toggle_peek(&a);
        p.state.toggle_peek(&b);
        p.state.toggle_peek(&group_id(&a, &b));
        p.state.toggle_peek(&group_id(&b, &a));
        cx.notify();
    });
    let rows = |cx: &mut TestAppContext| {
        pane.read_with(cx, |p, _| {
            p.state
                .tree()
                .unwrap()
                .rows
                .rows
                .iter()
                .filter_map(|r| match r {
                    explorer_gpui::domain::folder_peek::PeekRow::Entry { path, .. } => {
                        Some(basename(path))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        })
    };
    fn basename(p: &str) -> String {
        p.rsplit(['/', '\\']).next().unwrap().to_string()
    }
    assert_eq!(rows(cx), ["a.png", "m.png", "c.png", "b.png", "m.png"]);
    fx.texts(cx);
    cx.update_window(fx.handle, |_, w, cx| {
        w.click(gpui_kit::SharedString::from(format!("entry-{a}")), cx)
    })
    .unwrap();
    let mut walked = Vec::new();
    for _ in 0..4 {
        cx.simulate_keystrokes(fx.handle, "down");
        common::settle(cx, fx.handle, 2);
        walked.push(pane.read_with(cx, |p, _| {
            basename(&p.state.path_at(p.state.cursor().unwrap()))
        }));
    }
    assert_eq!(
        walked,
        ["m.png", "c.png", "b.png", "m.png"],
        "Down walks each row, past the first m.png"
    );
    // The merge output is selected once, however many rows show it.
    pane.update(cx, |p, _| {
        p.state.selection.select_only(s(&fx.root.join("m.png")))
    });
    let selected = pane.read_with(cx, |p, _| p.state.selected_entries());
    assert_eq!(selected.len(), 1, "{selected:?}");
}

/// `L:1443`: revealing a file before the lineage load lands selects it, and
/// grouping then opens its chain instead of hiding and deselecting it.
#[gpui_kit::test]
async fn a_reveal_that_beats_the_lineage_load_stays_selected_when_grouping_lands(
    cx: &mut TestAppContext,
) {
    let fx = merge_fixture(cx, |_| {});
    let pane = fx.pane(cx);
    let c = s(&fx.root.join("c.png"));
    // Start flat: the load has not landed for this view yet.
    pane.update(cx, |p, cx| {
        p.state.toggle_lineage_provider("trace.lineage");
        cx.notify();
    });
    fx.texts(cx);
    pane.update(cx, |p, cx| {
        p.reveal_entry(c.clone(), cx);
        // Grouping lands after the reveal.
        p.state.toggle_lineage_provider("trace.lineage");
        cx.notify();
    });
    let texts = fx.texts(cx);
    assert!(
        texts.iter().any(|t| t == "c.png"),
        "the revealed file is shown under its opened parent: {texts:?}"
    );
    let selected = pane.read_with(cx, |p, _| p.state.selected_paths());
    assert_eq!(selected, std::slice::from_ref(&c), "and still selected");
    // A user collapse afterwards is not undone by a re-projection.
    let a = s(&fx.root.join("a.png"));
    pane.update(cx, |p, cx| {
        p.state.selection.select_only(a.clone());
        p.state.toggle_peek(&a);
        p.state.toggle_lineage_provider("trace.lineage");
        p.state.toggle_lineage_provider("trace.lineage");
        cx.notify();
    });
    let texts = fx.texts(cx);
    assert!(
        !texts.iter().any(|t| t == "c.png"),
        "a collapse after the reveal stays collapsed: {texts:?}"
    );
}

/// `L:1448`: with carets off, a lineage parent (a file) has a pointer toggle
/// that opens and closes its peek without selecting-away; a plain file with
/// nothing to peek has none.
#[gpui_kit::test]
async fn caretless_lineage_parents_have_a_pointer_toggle(cx: &mut TestAppContext) {
    let fx = open_fixture(
        cx,
        &["a.png", "c.png", "z.png"],
        |root| {
            let mut parents = BTreeMap::new();
            parents.insert(
                s(&root.join("c.png")),
                vec![LineageParent::Entry {
                    path: s(&root.join("a.png")),
                }],
            );
            EntryLineage {
                revision: "1".into(),
                parents,
                labels: None,
            }
        },
        |s| s.folder_peek_carets = false,
    );
    let (a, z) = (s(&fx.root.join("a.png")), s(&fx.root.join("z.png")));
    let has = |cx: &mut TestAppContext, id: String| {
        cx.update_window(fx.handle, |_, w, _| {
            w.try_find(gpui_kit::SharedString::from(id)).is_some()
        })
        .unwrap()
    };
    fx.texts(cx);
    assert!(has(cx, format!("caret-{a}")), "the parent has a toggle");
    assert!(!has(cx, format!("caret-{z}")), "a plain file has none");
    let texts = fx.texts(cx);
    assert!(!texts.iter().any(|t| t == "c.png"));
    cx.update_window(fx.handle, |_, w, cx| {
        w.click(gpui_kit::SharedString::from(format!("caret-{a}")), cx)
    })
    .unwrap();
    let texts = fx.texts(cx);
    assert!(
        texts.iter().any(|t| t == "c.png"),
        "the toggle opens the parent: {texts:?}"
    );
}

/// #2364: Tiles badges a file whose edits are grouped under it as it does a
/// folder, with folder carets on or off (#1448); a plain file has none.
#[gpui_kit::test]
async fn a_tile_with_grouped_edits_has_an_arrow_that_opens_them(cx: &mut TestAppContext) {
    for carets in [true, false] {
        let fx = open_fixture(
            cx,
            &["a.png", "c.png", "z.png"],
            |root| EntryLineage {
                revision: "1".into(),
                parents: BTreeMap::from([(
                    s(&root.join("c.png")),
                    vec![LineageParent::Entry {
                        path: s(&root.join("a.png")),
                    }],
                )]),
                labels: None,
            },
            |s| {
                s.folder_peek_carets = carets;
                s.set_view_mode(ViewMode::Tiles);
            },
        );
        let caret =
            |name: &str| gpui_kit::SharedString::from(format!("caret-{}", s(&fx.root.join(name))));
        let has = |cx: &mut TestAppContext, id| {
            cx.update_window(fx.handle, |_, w, _| w.try_find(id).is_some())
                .unwrap()
        };
        let edit_listed =
            |cx: &mut TestAppContext| fx.texts(cx).iter().any(|t| t.contains("c.png"));
        assert!(!edit_listed(cx), "carets {carets}: the edit is grouped");
        assert!(has(cx, caret("a.png")), "carets {carets}: no arrow");
        assert!(!has(cx, caret("z.png")), "carets {carets}: a plain file");
        for open in [true, false] {
            cx.update_window(fx.handle, |_, w, cx| w.click(caret("a.png"), cx))
                .unwrap();
            assert_eq!(edit_listed(cx), open, "carets {carets}");
        }
    }
}

/// `L:1431`: the keyboard ring follows the occurrence the cursor reached, so
/// a merge output listed under two parents draws it on one row only.
#[gpui_kit::test]
async fn the_cursor_ring_sits_on_one_occurrence_of_a_repeated_merge_output(
    cx: &mut TestAppContext,
) {
    let fx = merge_fixture(cx, |_| {});
    let pane = fx.pane(cx);
    let (a, b) = (s(&fx.root.join("a.png")), s(&fx.root.join("b.png")));
    pane.update(cx, |p, cx| {
        p.state.toggle_peek(&a);
        p.state.toggle_peek(&b);
        p.state.toggle_peek(&group_id(&a, &b));
        p.state.toggle_peek(&group_id(&b, &a));
        cx.notify();
    });
    fx.texts(cx);
    cx.update_window(fx.handle, |_, w, cx| {
        w.click(gpui_kit::SharedString::from(format!("entry-{a}")), cx)
    })
    .unwrap();
    let find = |cx: &mut TestAppContext, id: gpui_kit::SharedString| {
        cx.update_window(fx.handle, |_, w, _| w.try_find(id).map(|e| e.bounds()))
            .unwrap()
    };
    let m = gpui_kit::SharedString::from(format!("entry-{}", s(&fx.root.join("m.png"))));
    let mut ring_y = Vec::new();
    for _ in 0..4 {
        cx.simulate_keystrokes(fx.handle, "down");
        common::settle(cx, fx.handle, 2);
        let cursor = pane.read_with(cx, |p, _| p.state.cursor().unwrap());
        let ring = find(cx, "focus-ring".into()).expect("a ring");
        ring_y.push((cursor, ring.origin.y));
    }
    // `entry-m.png` names the last of the two rows.
    let second_m = find(cx, m).expect("m row").origin.y;
    // Rows: a, m, c, b, m. Down visits 1, 2, 3, 4.
    assert_eq!(ring_y.iter().map(|r| r.0).collect::<Vec<_>>(), [1, 2, 3, 4]);
    assert!(
        ring_y[0].1 < second_m,
        "on the first m.png the ring is on that row, not the second"
    );
    assert_eq!(ring_y[3].1, second_m, "then it moves to the second");
}

/// #2287: "Select with Edits" adds every edit made from the selection, edits
/// of edits included, and shows them; "Toggle Show Lineage" hides and shows
/// the grouping. Both are offered only where they do something.
#[gpui_kit::test]
async fn the_lineage_commands_select_edits_and_toggle_the_grouping(cx: &mut TestAppContext) {
    let fx = open_fixture(
        cx,
        &["a.png", "b.png", "c.png", "other.png"],
        |root| {
            let from = |name: &str| {
                vec![LineageParent::Entry {
                    path: s(&root.join(name)),
                }]
            };
            EntryLineage {
                revision: "1".into(),
                parents: BTreeMap::from([
                    (s(&root.join("b.png")), from("a.png")),
                    (s(&root.join("c.png")), from("b.png")),
                ]),
                labels: None,
            }
        },
        |_| {},
    );
    let pane = fx.pane(cx);
    let path = |name: &str| s(&fx.root.join(name));
    let run = |cx: &mut TestAppContext, id: CommandId| {
        cx.dispatch_action(fx.handle, Run::keys(id));
        common::settle(cx, fx.handle, 3);
    };
    let select = |cx: &mut TestAppContext, name: &str| {
        let path = path(name);
        pane.update(cx, |p, cx| {
            p.state.selection.select_only(path);
            cx.notify();
        });
    };
    let offered = |cx: &mut TestAppContext, label: &str| {
        cx.simulate_keystrokes(fx.handle, "ctrl-shift-p");
        cx.simulate_input(fx.handle, label);
        common::settle(cx, fx.handle, 3);
        let rows = fx
            .ws
            .read_with(cx, |ws, cx| ws.picker().map(|p| p.read(cx).item_labels()));
        cx.simulate_keystrokes(fx.handle, "escape");
        common::settle(cx, fx.handle, 3);
        rows.expect("the palette")
            .iter()
            .any(|r| r.starts_with(label))
    };

    select(cx, "other.png");
    assert!(!offered(cx, "Select with Edits"), "it has no edits");
    select(cx, "a.png");
    assert!(offered(cx, "Select with Edits"));
    run(cx, CommandId::SelectWithEdits);
    let mut selected = pane.read_with(cx, |p, _| p.state.selected_paths());
    selected.sort();
    assert_eq!(selected, [path("a.png"), path("b.png"), path("c.png")]);
    let texts = fx.texts(cx);
    for name in ["b.png", "c.png"] {
        assert!(texts.iter().any(|t| t == name), "{name} shows: {texts:?}");
    }

    // Closed again, only the roots show.
    pane.update(cx, |p, cx| {
        p.state.toggle_peek(&path("a.png"));
        cx.notify();
    });
    let grouped = |cx: &mut TestAppContext| fx.texts(cx).iter().all(|t| t != "b.png");
    assert!(offered(cx, "Toggle Show Lineage"));
    assert!(grouped(cx));
    run(cx, CommandId::ToggleLineage);
    assert!(!grouped(cx), "the listing is flat");
    run(cx, CommandId::ToggleLineage);
    assert!(grouped(cx), "and grouped again");
}

/// A package command shows and hides its lineage in the pane, as the View
/// menu does.
#[gpui_kit::test]
async fn a_command_hides_and_shows_the_lineage(cx: &mut TestAppContext) {
    let fx = merge_fixture(cx, |_| {});
    let pane = fx.pane(cx);
    let nested = |fx: &Fixture, cx: &mut TestAppContext| !fx.texts(cx).iter().any(|t| t == "c.png");
    assert!(nested(&fx, cx));
    let toggle = |cx: &mut TestAppContext| {
        pane.update(cx, |p, cx| p.toggle_plugin_lineage("trace.lineage", cx));
    };
    toggle(cx);
    assert!(!nested(&fx, cx));
    toggle(cx);
    assert!(nested(&fx, cx));
    // One this folder does not have changes nothing.
    pane.update(cx, |p, cx| p.toggle_plugin_lineage("other", cx));
    assert!(nested(&fx, cx));
}

/// `edit.png`, made from `a.png` and labelled by its prompt, under it in an
/// open peek of `view`.
fn labelled_edit(cx: &mut TestAppContext, view: ViewMode) -> (Fixture, String, usize) {
    // Thumbnails are made on the platform runtime.
    cx.executor().allow_parking();
    let fx = open_fixture(
        cx,
        &["a.png", "edit.png"],
        |root| {
            image::RgbImage::from_pixel(64, 64, image::Rgb([200, 0, 0]))
                .save(root.join("edit.png"))
                .unwrap();
            let edit = s(&root.join("edit.png"));
            let parent = LineageParent::Entry {
                path: s(&root.join("a.png")),
            };
            let label = RawLineageLabel {
                prompt: Some("make it dramatic".into()),
                title: Some("Dramatic edit".into()),
            };
            EntryLineage {
                revision: "1.abc".into(),
                parents: BTreeMap::from([(edit.clone(), vec![parent])]),
                labels: Some(BTreeMap::from([(edit, label)])),
            }
        },
        |_| {},
    );
    let (a, edit) = (s(&fx.root.join("a.png")), s(&fx.root.join("edit.png")));
    let pos = fx.pane(cx).update(cx, |p, cx| {
        p.state.set_view(view);
        p.state.toggle_peek(&a);
        cx.notify();
        (0..p.state.len()).find(|&i| p.state.path_at(i) == edit)
    });
    // Tiles break it over two lines.
    let texts = fx.texts(cx);
    assert!(texts.iter().any(|t| t.starts_with("Dramatic")), "{texts:?}");
    (fx, edit, pos.expect("the edit is listed under its source"))
}

/// Its label has no extension; what it is goes by its file's name.
#[gpui_kit::test]
fn a_labelled_image_shows_its_thumbnail(cx: &mut TestAppContext) {
    let (fx, edit, pos) = labelled_edit(cx, ViewMode::Tiles);
    let shown = (0..500).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(10));
        common::settle(cx, fx.handle, 2);
        cx.update_window(fx.handle, |_, w, _| {
            w.try_find(("tile-thumb", pos)).is_some()
        })
        .unwrap()
    });
    let asked = cx.update(|cx| {
        let started = ui::thumbnails::loads_started(cx);
        started.iter().filter(|(k, _)| k.path == edit).count()
    });
    assert!(shown, "no thumbnail; loads started for it: {asked}");
}

#[gpui_kit::test]
fn a_labelled_file_keeps_its_type(cx: &mut TestAppContext) {
    let (fx, ..) = labelled_edit(cx, ViewMode::Details);
    let texts = fx.texts(cx);
    let types = texts.iter().filter(|t| *t == "PNG Image").count();
    assert_eq!(types, 2, "{texts:?}");
}

/// The label's tooltip names the file, then the prompt (`EntryName`'s
/// `tooltip` in `FileItem.svelte`).
#[gpui_kit::test]
fn a_labels_tooltip_names_the_file(cx: &mut TestAppContext) {
    use gpui_kit::InputEvent as _;
    for view in [ViewMode::Details, ViewMode::List, ViewMode::Tiles] {
        let (fx, edit, _) = labelled_edit(cx, view);
        let label = cx
            .update_window(fx.handle, |_, w, cx| {
                w.render_frame(cx);
                let texts = gpui_kit::base::test_support::texts(w);
                let found = texts.into_iter().find(|t| t.text().starts_with("Dramatic"));
                found.expect("its label").bounds().center()
            })
            .unwrap();
        for x in [0., 1.] {
            cx.update_window(fx.handle, |_, w, cx| {
                let to = gpui_kit::MouseMoveEvent {
                    position: label + gpui_kit::point(px(x), px(0.)),
                    pressed_button: None,
                    modifiers: Default::default(),
                };
                w.dispatch_event(to.to_platform_input(), cx);
            })
            .unwrap();
            common::settle(cx, fx.handle, 2);
        }
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(700));
        let texts = fx.texts(cx);
        assert!(
            texts.iter().any(|t| t == "edit.png\nmake it dramatic"),
            "{view:?}, {edit}: {texts:?}"
        );
    }
}
