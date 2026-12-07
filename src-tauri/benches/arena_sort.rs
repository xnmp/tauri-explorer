//! Arena Name-sort benches for `explorer_core::DirArena` (#2073).
//!
//! Covers the paths `PaneModel` drives: a full Name sort (rayon above 8,192
//! rows), the top-k introselect used for the first visible window, and a Type
//! sort whose ties fall through to the name comparator. `ascii` is the common
//! case (stays on the packed-prefix fast path); `mixed` makes one name in five
//! non-ASCII (accents, CJK, emoji) so the full collator path is exercised.
//!
//! Re-run `cargo bench --bench arena_sort` after touching
//! `explorer-core/src/collation.rs` or `dir_arena.rs` and compare against the
//! numbers recorded in `docs/lessons/2073-name-collation.md`.

use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion};
use explorer_core::{DirArena, DirArenaBuilder, SortDirection, SortField, SortSpec};

const NON_ASCII_STEMS: [&str; 5] = ["Éclair", "über", "日本語", "🦀crab", "Ångström"];

fn build_arena(count: usize, mixed: bool) -> DirArena {
    let mut b = DirArenaBuilder::with_capacity("/bench".into(), count);
    for i in 0..count {
        let shuffled = (i * 7919) % count;
        let stem = if mixed && i % 5 == 0 {
            NON_ASCII_STEMS[(i / 5) % NON_ASCII_STEMS.len()]
        } else if i % 2 == 0 {
            "Entry"
        } else {
            "entry"
        };
        let ext = ["txt", "rs", "md", "png"][i % 4];
        let name = format!("{stem}_{shuffled:06}.{ext}");
        b.push(
            name.as_bytes(),
            i % 9 == 0,
            false,
            false,
            true,
            None,
            shuffled as u64,
            Some(shuffled as i64),
            0,
            None,
        );
    }
    b.build()
}

fn bench_arena_sort(c: &mut Criterion) {
    let mut group = c.benchmark_group("arena_sort");
    for &(label, mixed) in &[("ascii", false), ("mixed", true)] {
        for &count in &[10_000usize, 100_000] {
            let arena = build_arena(count, mixed);
            let indices = arena.filter_indices(true, "");
            let id = format!("{label}_{count}");
            group.bench_with_input(BenchmarkId::new("name", &id), &indices, |bench, idx| {
                bench.iter_batched(
                    || idx.clone(),
                    |mut v| arena.sort_indices(SortSpec::default(), std::hint::black_box(&mut v)),
                    criterion::BatchSize::LargeInput,
                );
            });
            group.bench_with_input(
                BenchmarkId::new("top_k_100", &id),
                &indices,
                |bench, idx| {
                    bench.iter_batched(
                        || idx.clone(),
                        |mut v| {
                            arena.top_k_indices(
                                SortSpec::default(),
                                std::hint::black_box(&mut v),
                                100,
                            )
                        },
                        criterion::BatchSize::LargeInput,
                    );
                },
            );
            let type_spec = SortSpec {
                field: SortField::Type,
                direction: SortDirection::Asc,
            };
            group.bench_with_input(BenchmarkId::new("type", &id), &indices, |bench, idx| {
                bench.iter_batched(
                    || idx.clone(),
                    |mut v| arena.sort_indices(type_spec, std::hint::black_box(&mut v)),
                    criterion::BatchSize::LargeInput,
                );
            });
        }
    }
    group.finish();
}

criterion_group!(benches, bench_arena_sort);
criterion_main!(benches);
