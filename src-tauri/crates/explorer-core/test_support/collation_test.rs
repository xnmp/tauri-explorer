//! Golden-corpus and fast-path tests for `collation` (#2073). The expected
//! orders in `tests/fixtures/name-collation.json` come from `Intl.Collator`
//! (`scripts/name-collation-fixture.mjs`), and the Vitest
//! `tests/domain/name-collation.test.ts` checks the same file against
//! `Intl.Collator` and the WebView's `sortEntries`.

use super::*;
use crate::dir_arena::{DirArenaBuilder, SortDirection, SortField, SortSpec};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Fixture {
    corpus: Vec<String>,
    orders: BTreeMap<String, Vec<usize>>,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!(
        "../../../../tests/fixtures/name-collation.json"
    ))
    .expect("name-collation fixture parses")
}

fn locale(tag: &str) -> Locale {
    tag.parse().expect("fixture locale parses")
}

fn native(wire: &str) -> Vec<u8> {
    wire_path::decode_bytes(wire)
        .unwrap_or_else(|e| panic!("{wire:?} is not a canonical wire string: {e:?}"))
        .into_owned()
}

/// The collator alone, with the same code point tie-break: the oracle the
/// rank-table fast path must agree with.
fn slow_compare(c: &NameCollator, a: &str, b: &str) -> Ordering {
    c.collator
        .compare(&a.to_lowercase(), &b.to_lowercase())
        .then_with(|| a.cmp(b))
}

#[test]
fn every_fixture_locale_matches_intl_collator() {
    let fixture = fixture();
    assert!(
        fixture.orders.len() >= 10,
        "fixture covers tailored locales"
    );
    for (tag, order) in &fixture.orders {
        let collator = NameCollator::new(&locale(tag));
        let expected: Vec<&str> = order.iter().map(|&i| fixture.corpus[i].as_str()).collect();

        let mut by_wire: Vec<&str> = fixture.corpus.iter().map(String::as_str).collect();
        by_wire.sort_by(|a, b| collator.compare_wire(a, b));
        assert_eq!(by_wire, expected, "wire order for {tag}");

        let mut by_native: Vec<Vec<u8>> = fixture.corpus.iter().map(|n| native(n)).collect();
        by_native.sort_by(|a, b| collator.compare_native(a, b));
        let by_native: Vec<String> = by_native
            .iter()
            .map(|n| wire_path::encode_bytes(n).into_owned())
            .collect();
        assert_eq!(by_native, expected, "native order for {tag}");

        // Precomputed collation keys (what sorts use for non-ASCII names).
        let keys = NameSortKeys::new(&collator, fixture.corpus.len());
        let mut by_key: Vec<usize> = (0..fixture.corpus.len()).collect();
        by_key.sort_by(|&a, &b| keys.compare_wire(a, &fixture.corpus[a], b, &fixture.corpus[b]));
        let by_key: Vec<&str> = by_key.iter().map(|&i| fixture.corpus[i].as_str()).collect();
        assert_eq!(by_key, expected, "sort-key order for {tag}");
    }
}

#[test]
fn arena_name_sort_and_top_k_follow_the_root_order() {
    // Unit tests run under root (`system_locale`), which `en` shares.
    let fixture = fixture();
    let expected: Vec<&str> = fixture.orders["en"]
        .iter()
        .map(|&i| fixture.corpus[i].as_str())
        .collect();
    let mut builder = DirArenaBuilder::with_capacity("/corpus".into(), fixture.corpus.len());
    for name in &fixture.corpus {
        builder.push(
            &native(name),
            false,
            false,
            false,
            true,
            None,
            1,
            Some(1),
            0,
            None,
        );
    }
    let arena = builder.build();
    let names = |indices: &[u32]| -> Vec<String> {
        indices
            .iter()
            .map(|&i| arena.row_unchecked(i).name_wire().into_owned())
            .collect()
    };

    let mut sorted = arena.filter_indices(true, "");
    arena.sort_indices(SortSpec::default(), &mut sorted);
    assert_eq!(names(&sorted), expected);

    for k in [1, 7, 25, 100] {
        let mut top = arena.filter_indices(true, "");
        arena.top_k_indices(SortSpec::default(), &mut top, k);
        assert_eq!(names(&top[..k]), expected[..k], "top {k}");
    }

    let mut descending = arena.filter_indices(true, "");
    arena.sort_indices(
        SortSpec {
            field: SortField::Name,
            direction: SortDirection::Desc,
        },
        &mut descending,
    );
    let mut reversed = expected.clone();
    reversed.reverse();
    assert_eq!(names(&descending), reversed);

    // Equal sizes: the Size sort's tie-break is the Name order.
    let mut by_size = arena.filter_indices(true, "");
    arena.sort_indices(
        SortSpec {
            field: SortField::Size,
            direction: SortDirection::Asc,
        },
        &mut by_size,
    );
    assert_eq!(names(&by_size), expected);
}

#[test]
fn fast_path_agrees_with_the_collator_on_ascii_names() {
    let mut names: Vec<String> = Vec::new();
    let alphabet = [
        "a", "A", "z", "0", "9", " ", "_", "-", ".", "aa", "ch", "h", "c", "y", "i", "\u{301}",
        "é", "\u{AD}", "\t",
    ];
    for x in alphabet {
        for y in alphabet {
            names.push(format!("{x}{y}"));
            names.push(format!("abcdef{x}{y}tail"));
        }
    }
    let fixture = fixture();
    names.extend(fixture.corpus.iter().cloned());
    for tag in ["en", "da", "cs", "sv", "th", "es-u-co-trad", "fr-CA"] {
        let collator = NameCollator::new(&locale(tag));
        for a in &names {
            for b in &names {
                let expected = slow_compare(&collator, a, b);
                assert_eq!(
                    collator.compare_wire(a, b),
                    expected,
                    "{tag}: {a:?} vs {b:?}"
                );
                let (ka, fa) = collator.prefix_key(a.as_bytes());
                let (kb, fb) = collator.prefix_key(b.as_bytes());
                if fa && fb && ka != kb {
                    assert_eq!(ka.cmp(&kb), expected, "{tag} prefix: {a:?} vs {b:?}");
                }
            }
        }
    }
}

#[test]
fn rank_table_is_used_only_where_ascii_order_is_per_character() {
    assert!(NameCollator::new(&Locale::UNKNOWN).has_ascii_fast_path());
    assert!(NameCollator::new(&locale("en")).has_ascii_fast_path());
    assert!(NameCollator::new(&locale("de")).has_ascii_fast_path());
    // Danish "aa" sorts as "å"; Czech "ch" after "h".
    assert!(!NameCollator::new(&locale("da")).has_ascii_fast_path());
    assert!(!NameCollator::new(&locale("cs")).has_ascii_fast_path());
}

#[test]
fn ties_fall_back_to_code_point_order() {
    let root = NameCollator::new(&Locale::UNKNOWN);
    for (a, b) in [
        ("README", "readme"),
        ("README", "ReadMe"),
        ("e\u{301}", "é"),
        ("a\u{AD}b", "ab"),
        ("AΣ", "Aς"),
    ] {
        assert_eq!(root.collate_wire(a, b), Ordering::Equal, "{a:?} = {b:?}");
        assert_eq!(root.compare_wire(a, b), a.cmp(b));
        assert_eq!(root.compare_wire(b, a), b.cmp(a));
        assert_eq!(root.compare_native(a.as_bytes(), b.as_bytes()), a.cmp(b));
    }
}

#[test]
fn reported_names_sort_like_the_webview() {
    let root = NameCollator::new(&Locale::UNKNOWN);
    let mut names = vec!["zed", "Fig", "Éclair", "eagle"];
    names.sort_by(|a, b| root.compare_wire(a, b));
    assert_eq!(names, ["eagle", "Éclair", "Fig", "zed"]);
    // Not numeric, like Intl.Collator's default.
    assert_eq!(root.compare_wire("file10", "file2"), Ordering::Less);
    // Punctuation before digits before letters, unlike byte order.
    assert_eq!(root.compare_wire("_a", "1a"), Ordering::Less);
    assert_eq!(
        root.compare_native("résumé_2.pdf".as_bytes(), "Résumé.pdf".as_bytes()),
        Ordering::Less
    );
}

#[test]
fn malformed_and_extreme_names_compare_without_panicking() {
    let root = NameCollator::new(&Locale::UNKNOWN);
    let long_a = vec![b'a'; 65_535];
    let mut long_b = long_a.clone();
    *long_b.last_mut().unwrap() = b'b';
    assert_eq!(root.compare_native(&long_a, &long_b), Ordering::Less);
    let invalid: [&[u8]; 5] = [b"", b"\xff", b"\x80abc", b"a\xc3", b"\xc3\xa9"];
    for a in invalid {
        for b in invalid {
            let ord = root.compare_native(a, b);
            assert_eq!(ord, root.compare_native(b, a).reverse(), "{a:?} vs {b:?}");
            assert_eq!(ord == Ordering::Equal, a == b);
        }
    }
}

#[test]
fn locale_tags_parse_from_posix_and_bcp47() {
    assert_eq!(parse_locale_tag("sv_SE.UTF-8"), Some(locale("sv-SE")));
    assert_eq!(parse_locale_tag("de_DE@euro"), Some(locale("de-DE")));
    assert_eq!(parse_locale_tag("zh-Hant-TW"), Some(locale("zh-Hant-TW")));
    assert_eq!(parse_locale_tag("C"), None);
    assert_eq!(parse_locale_tag("POSIX"), None);
    assert_eq!(parse_locale_tag("C.UTF-8"), None);
    assert_eq!(parse_locale_tag(""), None);
    assert_eq!(parse_locale_tag("not a locale!"), None);
}

#[test]
fn linux_locale_follows_lc_ctype_resolution_like_webkitgtk() {
    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        }
    };
    // LANGUAGE and LC_MESSAGES never count: WebKitGTK reads LC_CTYPE.
    let only_messages = env(&[
        ("LANGUAGE", "da"),
        ("LC_MESSAGES", "da_DK.UTF-8"),
        ("LANG", "en_US.UTF-8"),
    ]);
    assert_eq!(ctype_locale(only_messages).as_deref(), Some("en_US.UTF-8"));
    let ctype = env(&[("LC_CTYPE", "sv_SE.UTF-8"), ("LANG", "en_US.UTF-8")]);
    assert_eq!(ctype_locale(ctype).as_deref(), Some("sv_SE.UTF-8"));
    let all = env(&[("LC_ALL", "cs_CZ.UTF-8"), ("LC_CTYPE", "sv_SE.UTF-8")]);
    assert_eq!(ctype_locale(all).as_deref(), Some("cs_CZ.UTF-8"));
    let empty_all = env(&[("LC_ALL", ""), ("LANG", "fr_CA.UTF-8")]);
    assert_eq!(ctype_locale(empty_all).as_deref(), Some("fr_CA.UTF-8"));
    assert_eq!(ctype_locale(env(&[])), None);
}

#[test]
fn ignorable_only_names_sort_in_every_locale() {
    // icu_collator 2.1 panicked building a sort key for these under fr-CA's
    // backwards secondary level (#2073 review); keys must come back empty-safe.
    let names = ["\u{200B}", "\u{AD}", "\u{1}", "\u{7F}", "", "été", "b"];
    for tag in ["fr-CA", "en", "da", "th"] {
        let collator = NameCollator::new(&locale(tag));
        let keys = NameSortKeys::new(&collator, names.len());
        let mut order: Vec<usize> = (0..names.len()).collect();
        order.sort_by(|&a, &b| keys.compare_wire(a, names[a], b, names[b]));
        let mut expected: Vec<usize> = (0..names.len()).collect();
        expected.sort_by(|&a, &b| slow_compare(&collator, names[a], names[b]));
        assert_eq!(order, expected, "{tag}");
    }
}
