//! Golden-corpus and fast-path tests for `collation` (#2073). The expected
//! orders in `tests/fixtures/name-collation.json` come from `Intl.Collator`
//! (`scripts/name-collation-fixture.mjs`), and the Vitest
//! `tests/domain/name-collation.test.ts` checks the same file against
//! `Intl.Collator` and the WebView's `sortEntries`.

use super::*;
use crate::dir_arena::{DirArenaBuilder, SortDirection, SortField, SortSpec};
use rayon::prelude::*;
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
        let table = NameKeys::default();
        let keys = NameSortKeys::new(&collator, fixture.corpus.len(), &table);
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

/// The languages whose CLDR collation differs from root, with the variants
/// `Intl.Collator` takes from a plain locale tag.
const TAILORED: &[&str] = &[
    "af", "am", "ar", "as", "az", "be", "bn", "br", "bs", "ceb", "cs", "cy", "da", "de-AT", "dsb",
    "ee", "el", "eo", "es", "et", "fa", "fi", "fil", "fo", "fr-CA", "fy", "gl", "gu", "ha", "haw",
    "he", "hi", "hr", "hsb", "hu", "hy", "ig", "is", "ja", "ka", "kk", "kl", "km", "kn", "ko",
    "kok", "lkt", "ln", "lt", "lv", "mk", "ml", "mr", "mt", "my", "nb", "ne", "nn", "no", "om",
    "or", "pa", "pl", "ps", "ro", "ru", "se", "si", "sk", "sl", "smn", "sq", "sr", "sr-Latn", "sv",
    "ta", "te", "th", "tk", "tn", "to", "tr", "ug", "uk", "ur", "uz", "vi", "wae", "wo", "yi",
    "yo", "zh", "zh-TW",
];

/// #2074: the pairs a locale contracts are left to the collator, and that is
/// enough for units of three characters (Hungarian "dzs", "ccs") too.
#[test]
fn three_character_names_agree_with_every_tailored_locale() {
    let letters: Vec<u8> = (b'a'..=b'z').chain(*b" -.0'").collect();
    let mut names = Vec::new();
    for &x in &letters {
        for &y in &letters {
            names.push(vec![x, y]);
            names.extend(letters.iter().map(|&z| vec![x, y, z]));
        }
    }
    let names: Vec<String> = names
        .into_iter()
        .map(|name| String::from_utf8(name).unwrap())
        .collect();
    // Every pair would be hundreds of millions of comparisons, so each name
    // meets its neighbours in the collator's order, where a misplaced name
    // must show, and names spread over the rest of it.
    let steps = [1, 2, 3, 5, 17, 101, 997, 9973];
    TAILORED.par_iter().for_each(|tag| {
        let collator = NameCollator::new(&locale(tag));
        let mut sorted: Vec<(Box<[u8]>, &str)> = names
            .iter()
            .map(|name| (collator.sort_key(name), name.as_str()))
            .collect();
        sorted.sort();
        for (i, (_, a)) in sorted.iter().enumerate() {
            for (_, b) in steps.iter().filter_map(|step| sorted.get(i + step)) {
                let decided = collator.ascii_order(a.as_bytes(), b.as_bytes());
                assert!(
                    decided.is_none_or(|ord| ord.then(a.cmp(b)) == Ordering::Less),
                    "{tag}: {a:?} vs {b:?} is {decided:?}"
                );
                let (ka, fa) = collator.prefix_key(a.as_bytes());
                let (kb, fb) = collator.prefix_key(b.as_bytes());
                assert!(!(fa && fb) || ka <= kb, "{tag} prefix: {a:?} vs {b:?}");
            }
        }
    });
}

#[test]
fn the_rank_table_leaves_out_only_what_a_locale_orders_otherwise() {
    let decides = |tag: &str, a: &str, b: &str| {
        NameCollator::new(&locale(tag))
            .ascii_order(a.as_bytes(), b.as_bytes())
            .is_some()
    };
    for tag in ["und", "en", "de", "da", "cs", "hu", "th"] {
        assert!(decides(tag, "banana", "bandana"), "{tag}");
    }
    // Danish "aa" sorts as "å", Czech "ch" after "h"; Thai ignores "-".
    assert!(!decides("da", "Aarhus", "Abc") && decides("en", "Aarhus", "Abc"));
    assert!(!decides("cs", "chata", "cena") && decides("en", "chata", "cena"));
    // Breton "c'h" follows "ch"; neither "c'" nor "'h" is a unit.
    let br = NameCollator::new(&locale("br"));
    let names = ["c't", "can", "cz", "chapel", "c'hoar", "dor"];
    let table = NameKeys::default();
    let keys = NameSortKeys::new(&br, names.len(), &table);
    for (i, a) in names.iter().enumerate() {
        for (j, b) in names.iter().enumerate() {
            // By key, as sorts compare: ICU4X's `compare` skips the common
            // "c'" and then misses the unit in "c'h" vs "c't".
            assert_eq!(keys.compare_wire(i, a, j, b), i.cmp(&j), "{a} vs {b}");
        }
    }
    assert!(!decides("th", "a-b", "ab") && decides("en", "a-b", "ab"));
}

/// #2074: a second sort, or one of a filtered view, finds the keys built.
#[test]
fn an_arena_builds_each_collation_key_once() {
    let mut builder = DirArenaBuilder::with_capacity("/keys".into(), 3);
    for name in ["éa", "éb", "éc"] {
        builder.push(
            name.as_bytes(),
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
    let key = |i: usize| arena.name_key_ptr(i);
    assert_eq!(key(0), None, "none before a sort needs one");
    let unsorted = arena.memory_bytes();
    let mut all = arena.filter_indices(true, "");
    arena.sort_indices(SortSpec::default(), &mut all);
    let built: Vec<_> = (0..3).map(key).collect();
    assert!(built.iter().all(Option::is_some));
    let mut filtered = vec![2, 0];
    arena.sort_indices(SortSpec::default(), &mut filtered);
    assert_eq!(filtered, [0, 2]);
    assert_eq!((0..3).map(key).collect::<Vec<_>>(), built, "none rebuilt");
    assert!(arena.memory_bytes() > unsorted, "the keys count");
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
        let table = NameKeys::default();
        let keys = NameSortKeys::new(&collator, names.len(), &table);
        let mut order: Vec<usize> = (0..names.len()).collect();
        order.sort_by(|&a, &b| keys.compare_wire(a, names[a], b, names[b]));
        let mut expected: Vec<usize> = (0..names.len()).collect();
        expected.sort_by(|&a, &b| slow_compare(&collator, names[a], names[b]));
        assert_eq!(order, expected, "{tag}");
    }
}
