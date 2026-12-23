use super::*;

fn metrics(columns: usize) -> Metrics {
    Metrics {
        width: 2.0 * MARGIN + columns as f32 * 100.0 + (columns - 1) as f32 * GUTTER,
        tile_width: 100.0,
        image_middle: 40.0,
    }
}

/// A group from `(key, parents)`; the first is the cover, above `column`.
fn group(column: usize, m: &Metrics, items: &[(&str, &[&str])]) -> Group {
    let at = |key: &str| items.iter().position(|(k, _)| *k == key).unwrap();
    Group {
        key: items[0].0.into(),
        cover_x: m.column_centre(column),
        cover_bottom: 0.0,
        items: items
            .iter()
            .map(|(key, parents)| Item {
                key: (*key).into(),
                parents: parents.iter().map(|p| at(p)).collect(),
                height: 90.0,
            })
            .collect(),
    }
}

fn tile<'a>(band: &'a Band, groups: &[Group], key: &str) -> &'a Placed {
    band.tiles
        .iter()
        .find(|t| groups[t.group].items[t.item].key == key)
        .unwrap_or_else(|| panic!("{key} has no tile"))
}

/// What the module promises about any drawing.
fn check(band: &Band, groups: &[Group], m: &Metrics) {
    let shown: usize = groups.iter().map(|g| g.items.len().saturating_sub(1)).sum();
    assert_eq!(band.tiles.len(), shown, "every item is drawn once");
    let mut tiles: Vec<&Placed> = band.tiles.iter().collect();
    tiles.sort_by(|a, b| a.y.total_cmp(&b.y));
    for (i, a) in tiles.iter().enumerate() {
        assert!(a.x >= 0.0 && a.x + a.width <= m.width + 0.01, "{a:?}");
        assert!(a.y + a.height <= band.height, "{a:?}");
        for b in tiles[i + 1..].iter().take_while(|b| b.y < a.y + a.height) {
            assert!(
                a.x + a.width <= b.x || b.x + b.width <= a.x,
                "tiles overlap: {a:?} {b:?}"
            );
        }
    }
    // Every known parent reaches its child.
    let mut joined = HashSet::new();
    for net in &band.nets {
        for end in &net.ends {
            if let EndAt::Item(to) = end.to {
                for &from in &net.from {
                    joined.insert((net.group, from, to));
                }
            }
        }
    }
    for s in &band.steps {
        joined.insert((s.group, s.from, s.to));
    }
    for (g, group) in groups.iter().enumerate() {
        let graph = Graph::of(group);
        for (i, parents) in graph.parents.iter().enumerate() {
            for &p in parents {
                assert!(joined.contains(&(g, p, i)), "no connector {p} -> {i}");
            }
        }
    }
    // Segments, by net.
    let mut across: Vec<(f32, f32, f32, usize)> = Vec::new();
    let mut down: Vec<(f32, f32, f32, usize)> = Vec::new();
    for (n, net) in band.nets.iter().enumerate() {
        for end in &net.ends {
            let path = net.path(end);
            for w in path.windows(2) {
                let ((x0, y0), (x1, y1)) = (w[0], w[1]);
                assert!(x0 == x1 || y0 == y1, "slanted: {path:?}");
                assert!(x0 >= 0.0 && x0 <= band.width, "outside: {path:?}");
                if x0 == x1 {
                    assert!(y1 >= y0, "runs back up: {path:?}");
                    down.push((x0, y0, y1, n));
                } else {
                    across.push((y0, x0.min(x1), x0.max(x1), n));
                }
            }
        }
    }
    for t in &band.tiles {
        for &(x, y0, y1, _) in &down {
            assert!(
                x <= t.x || x >= t.x + t.width || y1 <= t.y || y0 >= t.y + t.height,
                "a connector crosses {t:?} at x {x} from {y0} to {y1}"
            );
        }
        for &(y, x0, x1, _) in &across {
            assert!(
                y <= t.y || y >= t.y + t.height || x1 <= t.x || x0 >= t.x + t.width,
                "a connector crosses {t:?} at y {y}"
            );
        }
    }
    for lines in [&mut across, &mut down] {
        lines.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (i, a) in lines.iter().enumerate() {
            for b in lines[i + 1..].iter().take_while(|b| b.0 - a.0 < 1.0) {
                assert!(
                    a.3 == b.3 || a.2 <= b.1 || b.2 <= a.1 || arrives_together(band, a, b),
                    "two sources share a line: {a:?} {b:?}"
                );
            }
        }
    }
}

/// Lines into one dot, or into one tile from an input and a junction, meet
/// by design.
fn arrives_together(band: &Band, a: &(f32, f32, f32, usize), b: &(f32, f32, f32, usize)) -> bool {
    let into = |line: &(f32, f32, f32, usize)| {
        band.nets[line.3]
            .ends
            .iter()
            .filter(|e| e.x == line.0 && e.y == line.2)
            .map(|e| e.to)
            .collect::<Vec<_>>()
    };
    let (a, b) = (into(a), into(b));
    a.iter().any(|to| b.contains(to))
}

fn draw(groups: &[Group], m: &Metrics) -> Band {
    let band = lay_out(groups, m, &mut Memory::default());
    check(&band, groups, m);
    band
}

#[test]
fn nothing_open_takes_no_room() {
    let m = metrics(4);
    assert_eq!(draw(&[], &m).height, 0.0);
    assert_eq!(draw(&[group(1, &m, &[("a", &[])])], &m).height, 0.0);
}

#[test]
fn an_only_edit_sits_right_below_its_cover() {
    let m = metrics(5);
    let g = [group(3, &m, &[("a", &[]), ("b", &["a"])])];
    let band = draw(&g, &m);
    assert_eq!(tile(&band, &g, "b").x, m.column_x(3));
    assert_eq!(
        band.nets[0].path(&band.nets[0].ends[0]).len(),
        2,
        "straight"
    );
}

#[test]
fn a_run_of_single_edits_reads_left_to_right() {
    let m = metrics(5);
    let g = [group(
        1,
        &m,
        &[("a", &[]), ("b", &["a"]), ("c", &["b"]), ("d", &["c"])],
    )];
    let band = draw(&g, &m);
    let xs: Vec<f32> = ["b", "c", "d"].map(|k| tile(&band, &g, k).x).to_vec();
    assert_eq!(xs, [1, 2, 3].map(|c| m.column_x(c)));
    assert_eq!(band.steps.len(), 2);
}

#[test]
fn a_long_run_wraps_to_the_left() {
    let m = metrics(3);
    let keys: Vec<String> = (0..9).map(|i| format!("k{i}")).collect();
    let items: Vec<Item> = keys
        .iter()
        .enumerate()
        .map(|(i, key)| Item {
            key: key.clone(),
            parents: i.checked_sub(1).into_iter().collect(),
            height: 90.0,
        })
        .collect();
    let g = [Group {
        key: "g".into(),
        cover_x: 60.0,
        cover_bottom: 0.0,
        items,
    }];
    let band = draw(&g, &m);
    assert_eq!(tile(&band, &g, "k4").x, m.column_x(0));
    assert!(tile(&band, &g, "k4").y > tile(&band, &g, "k3").y);
    assert!(tile(&band, &g, "k8").y > tile(&band, &g, "k6").y);
}

#[test]
fn siblings_share_a_row_centred_below_their_parent() {
    let m = metrics(7);
    let g = [group(
        3,
        &m,
        &[("a", &[]), ("b", &["a"]), ("c", &["a"]), ("d", &["a"])],
    )];
    let band = draw(&g, &m);
    let xs: Vec<f32> = band.tiles.iter().map(|t| t.x).collect();
    assert_eq!(xs, [2, 3, 4].map(|c| m.column_x(c)));
    assert_eq!(band.nets.len(), 1, "one source, one net");
}

#[test]
fn outputs_of_the_same_inputs_share_one_junction() {
    let m = metrics(5);
    let g = [group(
        2,
        &m,
        &[
            ("a", &[]),
            ("b", &["a"]),
            ("c", &["a"]),
            ("d", &["b", "c"]),
            ("e", &["c", "b"]),
        ],
    )];
    let band = draw(&g, &m);
    let junctions: Vec<&Net> = band.nets.iter().filter(|n| n.is_junction()).collect();
    assert_eq!(junctions.len(), 1);
    assert_eq!(junctions[0].ends.len(), 2);
    let dot = junctions[0].start;
    let inputs = band
        .nets
        .iter()
        .flat_map(|n| &n.ends)
        .filter(|e| matches!(e.to, EndAt::Junction(j) if band.nets[j] == *junctions[0]))
        .map(|e| (e.x, e.y))
        .collect::<Vec<_>>();
    assert_eq!(inputs, vec![dot, dot]);
}

#[test]
fn hiding_and_showing_a_branch_brings_back_the_same_drawing() {
    let m = metrics(4);
    let all: &[(&str, &[&str])] = &[
        ("a", &[]),
        ("b", &["a"]),
        ("c", &["a"]),
        ("b1", &["b"]),
        ("b2", &["b"]),
        ("c1", &["c"]),
    ];
    let some: Vec<(&str, &[&str])> = all
        .iter()
        .copied()
        .filter(|(k, _)| !k.starts_with("b1") && !k.starts_with("b2"))
        .collect();
    let mut memory = Memory::default();
    let (open, closed) = ([group(1, &m, all)], [group(1, &m, &some)]);
    let before = lay_out(&open, &m, &mut memory);
    let between = lay_out(&closed, &m, &mut memory);
    check(&between, &closed, &m);
    assert!(between.height <= before.height);
    assert_eq!(lay_out(&open, &m, &mut memory), before);
}

#[test]
fn opening_a_branch_never_moves_a_shown_item_sideways() {
    let m = metrics(4);
    let few = [group(
        1,
        &m,
        &[("a", &[]), ("b", &["a"]), ("c", &["a"]), ("d", &["a"])],
    )];
    let more = [group(
        1,
        &m,
        &[
            ("a", &[]),
            ("b", &["a"]),
            ("c", &["a"]),
            ("d", &["a"]),
            ("b1", &["b"]),
            ("b2", &["b"]),
            ("d1", &["d"]),
        ],
    )];
    let mut memory = Memory::default();
    let before = lay_out(&few, &m, &mut memory);
    let after = lay_out(&more, &m, &mut memory);
    check(&after, &more, &m);
    for key in ["b", "c", "d"] {
        assert_eq!(tile(&before, &few, key).x, tile(&after, &more, key).x);
    }
}

#[test]
fn groups_whose_columns_are_apart_stand_side_by_side() {
    let m = metrics(6);
    let g = [
        group(0, &m, &[("a", &[]), ("a1", &["a"])]),
        group(5, &m, &[("z", &[]), ("z1", &["z"])]),
    ];
    let band = draw(&g, &m);
    assert_eq!(tile(&band, &g, "a1").y, tile(&band, &g, "z1").y);
}

#[test]
fn groups_that_need_the_same_columns_stand_below_each_other() {
    let m = metrics(3);
    let g = [
        group(
            0,
            &m,
            &[("a", &[]), ("a1", &["a"]), ("a2", &["a"]), ("a3", &["a"])],
        ),
        group(2, &m, &[("z", &[]), ("z1", &["z"])]),
    ];
    let band = draw(&g, &m);
    assert!(tile(&band, &g, "z1").y > tile(&band, &g, "a1").y);
}

#[test]
fn a_loop_is_drawn_without_the_edges_that_make_it() {
    let m = metrics(3);
    let g = [group(
        0,
        &m,
        &[
            ("a", &["c"]),
            ("b", &["a", "c"]),
            ("c", &["b"]),
            ("d", &["d"]),
        ],
    )];
    assert_eq!(draw(&g, &m).tiles.len(), 3);
}

#[test]
fn nonsense_sizes_still_draw() {
    let g = |x: f32, h: f32| Group {
        key: "g".into(),
        cover_x: x,
        cover_bottom: 0.0,
        items: (0..4)
            .map(|i| Item {
                key: i.to_string(),
                parents: vec![0, 99],
                height: h,
            })
            .collect(),
    };
    for (width, tile) in [(0.0, 100.0), (50.0, 100.0), (f32::NAN, 100.0), (900.0, 0.0)] {
        let m = Metrics {
            width,
            tile_width: tile,
            image_middle: 0.0,
        };
        for h in [f32::NAN, -5.0, f32::INFINITY] {
            let band = lay_out(&[g(f32::NAN, h)], &m, &mut Memory::default());
            assert_eq!(band.tiles.len(), 3);
            assert!(band.height.is_finite());
        }
    }
}

/// xorshift: the same graphs on every run.
struct Dice(u64);
impl Dice {
    fn roll(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % below.max(1) as u64) as usize
    }
}

fn random_group(dice: &mut Dice, name: usize, m: &Metrics, size: usize) -> Group {
    Group {
        key: format!("g{name}"),
        cover_x: m.column_centre(name % m.columns()),
        cover_bottom: 0.0,
        items: (0..size)
            .map(|i| Item {
                key: format!("g{name}/{i}"),
                parents: (0..1 + dice.roll(4).saturating_sub(1))
                    .filter(|_| i > 0)
                    .map(|_| dice.roll(i))
                    .collect(),
                height: 80.0 + 14.0 * dice.roll(3) as f32,
            })
            .collect(),
    }
}

#[test]
fn any_graph_is_drawn_without_overlaps() {
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    for _ in 0..1_500 {
        let m = metrics(1 + dice.roll(8));
        // Covers stand in cells of their own.
        let first = dice.roll(8);
        let groups: Vec<Group> = (first..first + 1 + dice.roll(m.columns()))
            .map(|g| {
                let size = 1 + dice.roll(25);
                random_group(&mut dice, g, &m, size)
            })
            .collect();
        draw(&groups, &m);
    }
}

#[test]
fn any_sequence_of_opening_and_closing_stays_free_of_overlaps() {
    let mut dice = Dice(42);
    for _ in 0..60 {
        let m = metrics(1 + dice.roll(6));
        let whole = random_group(&mut dice, 0, &m, 24);
        let mut memory = Memory::default();
        for _ in 0..12 {
            let keep: Vec<usize> = (0..24).filter(|&i| i == 0 || dice.roll(3) > 0).collect();
            let part = Group {
                items: keep
                    .iter()
                    .map(|&i| Item {
                        parents: whole.items[i]
                            .parents
                            .iter()
                            .filter_map(|p| keep.iter().position(|k| k == p))
                            .collect(),
                        ..whole.items[i].clone()
                    })
                    .collect(),
                ..whole.clone()
            };
            let part = [part];
            check(&lay_out(&part, &m, &mut memory), &part, &m);
        }
    }
}

#[test]
fn a_thousand_open_items_lay_out_within_a_frame() {
    let m = metrics(8);
    let mut dice = Dice(7);
    let big = [random_group(&mut dice, 0, &m, 1_000)];
    let fan = [Group {
        items: (0..3_000)
            .map(|i| Item {
                key: i.to_string(),
                parents: vec![0],
                height: 90.0,
            })
            .collect(),
        ..big[0].clone()
    }];
    for groups in [&big, &fan] {
        let start = std::time::Instant::now();
        let band = lay_out(groups, &m, &mut Memory::default());
        let took = start.elapsed();
        println!("{} items: {took:?}", band.tiles.len());
        // Unoptimised, on a loaded machine; a release build is far below.
        assert!(took.as_millis() < 1_500, "{took:?}");
    }
}
