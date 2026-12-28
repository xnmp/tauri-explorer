//! The Name order both shells display (#2073, #2492).
//!
//! The WebView sorts names with `new Intl.Collator(undefined, { numeric: true })`
//! (the user's locale, numeric ordering on) over lowercased names
//! (`src/lib/domain/file.ts`, `sortEntries`). This module reproduces that order
//! with ICU4X so the GPUI shell, which shows explorer-core's order directly,
//! sorts like the WebView, and the WebView's already-sorted check passes on
//! core's listings:
//!
//! * names are compared in their wire form ([`crate::wire_path`]), lowercased
//!   with `str::to_lowercase` (the same Unicode mapping as JS `toLowerCase`);
//! * the collator uses ICU's defaults with numeric ordering enabled (`kn=true`),
//!   matching `Intl.Collator(locale, { numeric: true })`: tertiary strength,
//!   numeric ordering ("file2" < "file10"), non-ignorable punctuation unless
//!   the locale's data says otherwise;
//! * the locale is the one the platform WebView resolves `Intl.Collator()`
//!   against: `LC_ALL`/`LC_CTYPE`/`LANG` on Linux (WebKitGTK), the preferred
//!   UI languages on Windows (WebView2) and macOS (WKWebView);
//! * names the collator calls equal ("README" and "readme", "007" and "7",
//!   "é" and "e\u{301}") fall back to code point order of their wire names, so
//!   the order is total and the same in every shell.
//!
//! The arena's hot path stays on integer compares for ASCII: each locale's
//! collator is probed once for a per-character rank of printable ASCII and
//! the few characters and pairs it does not cover (`derive_ascii_order`), digit
//! runs up to 254 significant digits are compared numerically in place, and
//! each other name's collation key is built once ([`NameKeys`]).

use crate::wire_path;
use icu_collator::options::CollatorOptions;
use icu_collator::preferences::CollationNumericOrdering;
use icu_collator::{CollatorBorrowed, CollatorPreferences};
use icu_locale_core::Locale;
use std::cmp::Ordering;
use std::sync::OnceLock;

/// Printable ASCII: the bytes the rank table may cover. Controls are
/// completely ignorable in collation, so they always take the collator.
const PRINTABLE: std::ops::RangeInclusive<u8> = 0x20..=0x7E;

/// Maximum significant digits in one numeric segment before ICU4X/ICU4C chunks
/// it into 254-digit segments; longer runs defer to the collator so both agree.
const MAX_FAST_DIGITS: usize = 254;

/// A locale's name order: [`NameCollator::compare_wire`] is the contract.
pub struct NameCollator {
    collator: CollatorBorrowed<'static>,
    locale: Locale,
    /// 1-based collation rank of each printable ASCII byte (an uppercase
    /// letter shares its lowercase letter's rank); 0 sends a name to the
    /// collator: a control, or punctuation the locale ignores. 256 entries
    /// so a lookup needs no bounds check; bytes from 0x80 are always 0.
    ascii_ranks: [u8; 256],
    /// The ranked pairs that sort as one unit ("aa" in Danish), which send a
    /// name to the collator too; `None` in the many locales without any.
    contractions: Option<Contractions>,
}

impl std::fmt::Debug for NameCollator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NameCollator")
            .field("locale", &self.locale.to_string())
            .field("ascii_fast_path", &self.has_ascii_fast_path())
            .finish()
    }
}

impl NameCollator {
    /// The collator for `locale`, falling back to the CLDR root order when the
    /// compiled data has nothing for it.
    pub fn new(locale: &Locale) -> Self {
        let mut prefs = CollatorPreferences::from(locale);
        prefs.numeric_ordering = Some(CollationNumericOrdering::True);
        let mut root_prefs = CollatorPreferences::default();
        root_prefs.numeric_ordering = Some(CollationNumericOrdering::True);
        let collator = CollatorBorrowed::try_new(prefs, CollatorOptions::default())
            .or_else(|_| CollatorBorrowed::try_new(root_prefs, CollatorOptions::default()))
            // Compiled data always carries the root collation.
            .expect("ICU4X compiled data includes the root collation");
        let AsciiOrder {
            ranks,
            contractions,
        } = derive_ascii_order(&collator);
        Self {
            collator,
            locale: locale.clone(),
            ascii_ranks: ranks,
            contractions,
        }
    }

    /// The process-wide collator for the user's locale, built on first use.
    pub fn system() -> &'static NameCollator {
        static SYSTEM: OnceLock<NameCollator> = OnceLock::new();
        SYSTEM.get_or_init(|| NameCollator::new(&system_locale()))
    }

    /// The locale this collator was built for (`und` for the root order).
    pub fn locale(&self) -> &Locale {
        &self.locale
    }

    /// Whether ASCII names compare through the rank table.
    pub fn has_ascii_fast_path(&self) -> bool {
        self.ascii_ranks[usize::from(b'a')] != 0
    }

    /// Total order of two wire names: `Intl.Collator` order of the lowercased
    /// names, then code point order of the names themselves.
    pub fn compare_wire(&self, a: &str, b: &str) -> Ordering {
        self.collate_wire(a, b).then_with(|| a.cmp(b))
    }

    /// [`Self::compare_wire`] for native name bytes (as the arena stores them).
    pub fn compare_native(&self, a: &[u8], b: &[u8]) -> Ordering {
        // ASCII bytes are their own wire form, so the fast path and its byte
        // tie-break need no encoding.
        if let Some(ord) = self.ascii_order(a, b) {
            return ord.then_with(|| a.cmp(b));
        }
        self.compare_wire(&wire_path::encode_bytes(a), &wire_path::encode_bytes(b))
    }

    /// `Intl.Collator` order alone: `Equal` for names it does not distinguish.
    pub fn collate_wire(&self, a: &str, b: &str) -> Ordering {
        if let Some(ord) = self.ascii_order(a.as_bytes(), b.as_bytes()) {
            return ord;
        }
        self.collator.compare(&a.to_lowercase(), &b.to_lowercase())
    }

    /// The collation sort key of a wire name: byte order of two keys is
    /// [`Self::collate_wire`] order of their names. For sorts that would
    /// otherwise call the collator many times per name ([`NameSortKeys`]).
    pub fn sort_key(&self, wire: &str) -> Box<[u8]> {
        let mut key = Vec::with_capacity(wire.len() * 3);
        let Ok(()) = self
            .collator
            .write_sort_key_to(&wire.to_lowercase(), &mut key);
        key.into_boxed_slice()
    }

    #[inline]
    fn rank(&self, byte: u8) -> u8 {
        self.ascii_ranks[usize::from(byte)]
    }

    /// Whether the bytes at `i` and `i + 1` of `name`, both ranked, sort as
    /// one unit.
    #[inline]
    fn contracts(&self, name: &[u8], i: usize) -> bool {
        let Some(table) = &self.contractions else {
            return false;
        };
        matches!(name.get(i..i + 2), Some(&[x, y])
            if table[usize::from(x & 0x7F)] >> (y & 0x7F) & 1 != 0)
    }

    /// Packs the ranks of the first 7 bytes of `name` into bits 55..0 (big
    /// endian, 0 past the end) and reports whether two such keys may decide an
    /// order on their own: every byte up to the 8th must be ranked, since a
    /// difference at byte `i` is final only when byte `i + 1` cannot combine
    /// with it (a combining mark after an ASCII letter forms a contraction in
    /// many locales, e.g. Swedish "a\u{30A}" = "å"; so does Danish "aa").
    ///
    /// A digit run starting at byte `i < 7` packs `rank(b'0')` at byte `i`
    /// (putting all numbers between the adjacent non-digits) and its numeric
    /// value, saturated, in the remaining low bytes; ties (same value,
    /// saturated values, or digits at `i == 6`) fall through to `ascii_order`.
    #[inline]
    pub(crate) fn prefix_key(&self, name: &[u8]) -> (u64, bool) {
        let mut key = 0u64;
        for (i, &byte) in name.iter().take(8).enumerate() {
            let rank = self.rank(byte);
            if rank == 0 || (i > 0 && self.contracts(name, i - 1)) {
                return (key, false);
            }
            if i < 7 {
                if byte.is_ascii_digit() {
                    let (end, sig) = scan_digits(name, i);
                    if sig.len() > MAX_FAST_DIGITS
                        || name.get(end).is_some_and(|&c| self.rank(c) == 0)
                    {
                        return (key, false);
                    }
                    key |= u64::from(self.rank(b'0')) << (48 - i * 8);
                    let rem_bits = (6 - i) * 8;
                    if rem_bits > 0 {
                        let max = (1u64 << rem_bits) - 1;
                        let mut val = 0u64;
                        for &d in sig {
                            val = val.saturating_mul(10).saturating_add(u64::from(d - b'0'));
                            if val >= max {
                                val = max;
                                break;
                            }
                        }
                        key |= val;
                    }
                    return (key, true);
                }
                key |= u64::from(rank) << (48 - i * 8);
            }
        }
        (key, true)
    }

    /// The order of two names decided by the rank table, or `None` when the
    /// collator must decide. A difference at byte `i` is final when both
    /// names are ranked through byte `i + 1` (or end before it) and byte `i`
    /// forms a unit with neither neighbour; digit runs up to `MAX_FAST_DIGITS`
    /// significant digits compare numerically in place, and a name that is a
    /// prefix of the other sorts first, as the shorter collation-element
    /// sequence does.
    #[inline]
    pub(crate) fn ascii_order(&self, a: &[u8], b: &[u8]) -> Option<Ordering> {
        let (mut ia, mut ib) = (0, 0);
        while ia < a.len() && ib < b.len() {
            let (ba, bb) = (a[ia], b[ib]);
            let (ra, rb) = (self.rank(ba), self.rank(bb));
            if ra == 0 || rb == 0 {
                return None;
            }
            if ba.is_ascii_digit() && bb.is_ascii_digit() {
                let (end_a, sig_a) = scan_digits(a, ia);
                let (end_b, sig_b) = scan_digits(b, ib);
                if sig_a.len() > MAX_FAST_DIGITS
                    || sig_b.len() > MAX_FAST_DIGITS
                    || a.get(end_a).is_some_and(|&c| self.rank(c) == 0)
                    || b.get(end_b).is_some_and(|&c| self.rank(c) == 0)
                {
                    return None;
                }
                let ord = sig_a.len().cmp(&sig_b.len()).then_with(|| sig_a.cmp(sig_b));
                if ord != Ordering::Equal {
                    return Some(ord);
                }
                ia = end_a;
                ib = end_b;
                continue;
            }
            if ra != rb {
                return (self.stands_alone(a, ia) && self.stands_alone(b, ib)).then(|| ra.cmp(&rb));
            }
            ia += 1;
            ib += 1;
        }
        match (ia < a.len(), ib < b.len()) {
            (false, false) => Some(Ordering::Equal),
            (false, true) => self.longer_sorts_after(b, ib).then_some(Ordering::Less),
            (true, false) => self.longer_sorts_after(a, ia).then_some(Ordering::Greater),
            (true, true) => unreachable!(),
        }
    }

    /// Whether the ranked byte at `i`, after ranked ones, combines with
    /// neither of its neighbours.
    #[inline]
    fn stands_alone(&self, name: &[u8], i: usize) -> bool {
        name.get(i + 1).is_none_or(|&byte| self.rank(byte) != 0)
            && !(i > 0 && self.contracts(name, i - 1))
            && !self.contracts(name, i)
    }

    /// Whether `name`, extending a shorter name that ends at `at`, sorts after
    /// it: its next byte is ranked (never ignorable) and stands alone.
    #[inline]
    fn longer_sorts_after(&self, name: &[u8], at: usize) -> bool {
        self.rank(name[at]) != 0 && self.stands_alone(name, at)
    }
}

/// Collation keys of a fixed list of names, each built on first need; the
/// table itself is allocated only when some comparison first needs a key. A
/// directory's names keep theirs as long as its arena, so a filter keystroke
/// or a new sort order builds none again (#2074).
#[derive(Debug, Clone, Default)]
pub struct NameKeys(OnceLock<Box<[LazyKey]>>);

impl NameKeys {
    pub(crate) fn memory_bytes(&self) -> usize {
        let Some(keys) = self.0.get() else { return 0 };
        let built = keys.iter().filter_map(OnceLock::get).map(|key| key.len());
        std::mem::size_of_val(&**keys) + built.sum::<usize>()
    }

    #[cfg(test)]
    pub(crate) fn built(&self, slot: usize) -> Option<&[u8]> {
        self.0.get()?[slot].get().map(|key| &**key)
    }
}

type LazyKey = OnceLock<Box<[u8]>>;

/// Name comparisons over a list of names with each name's collation key
/// computed at most once ([`NameKeys`]): ASCII pairs the rank table decides
/// never build a key, so an ASCII directory allocates nothing. Names are
/// addressed by a slot below `len`, which must mean the same name for as long
/// as `keys` lives. `Sync`, for rayon sorts.
pub struct NameSortKeys<'a> {
    names: &'a NameCollator,
    len: usize,
    keys: &'a NameKeys,
}

impl<'a> NameSortKeys<'a> {
    pub fn new(names: &'a NameCollator, len: usize, keys: &'a NameKeys) -> Self {
        Self { names, len, keys }
    }

    /// [`NameCollator::compare_native`] of the names in slots `ia` and `ib`.
    #[inline]
    pub fn compare_native(&self, ia: usize, a: &[u8], ib: usize, b: &[u8]) -> Ordering {
        if let Some(ord) = self.names.ascii_order(a, b) {
            return ord.then_with(|| a.cmp(b));
        }
        self.key(ia, || wire_path::encode_bytes(a))
            .cmp(self.key(ib, || wire_path::encode_bytes(b)))
            .then_with(|| wire_path::encode_bytes(a).cmp(&wire_path::encode_bytes(b)))
    }

    /// [`NameCollator::compare_wire`] of the names in slots `ia` and `ib`.
    #[inline]
    pub fn compare_wire(&self, ia: usize, a: &str, ib: usize, b: &str) -> Ordering {
        if let Some(ord) = self.names.ascii_order(a.as_bytes(), b.as_bytes()) {
            return ord.then_with(|| a.cmp(b));
        }
        self.key(ia, || a.into())
            .cmp(self.key(ib, || b.into()))
            .then_with(|| a.cmp(b))
    }

    /// Builds the key of the native name in `slot` now, so a later
    /// comparison finds it ready. For one-thread algorithms (top-k selection)
    /// whose callers can build the keys in parallel first.
    pub fn prepare_native(&self, slot: usize, name: &[u8]) {
        self.key(slot, || wire_path::encode_bytes(name));
    }

    fn key<'w>(&self, slot: usize, wire: impl FnOnce() -> std::borrow::Cow<'w, str>) -> &[u8] {
        let keys = self
            .keys
            .0
            .get_or_init(|| (0..self.len).map(|_| OnceLock::new()).collect());
        keys[slot].get_or_init(|| self.names.sort_key(&wire()))
    }
}

/// Total order of two wire names under the user's locale (see the module docs).
pub fn cmp_wire_names(a: &str, b: &str) -> Ordering {
    NameCollator::system().compare_wire(a, b)
}

/// Total order of two native names under the user's locale.
pub fn cmp_native_names(a: &[u8], b: &[u8]) -> Ordering {
    NameCollator::system().compare_native(a, b)
}

/// How a locale orders printable ASCII names.
struct AsciiOrder {
    /// See [`NameCollator::ascii_ranks`].
    ranks: [u8; 256],
    /// See [`NameCollator::contractions`].
    contractions: Option<Contractions>,
}

/// Bit `y` of entry `x`: the characters `x` and `y` (in either case) sort as
/// one unit when `y` follows `x`.
type Contractions = Box<[u128; 128]>;

/// Ranks printable ASCII by the collator, leaving out what the locale does not
/// order one character at a time:
///
/// * a character it ignores, or tells from its neighbour only at a secondary
///   level (Thai punctuation), gets no rank;
/// * a pair that sorts as one unit ("aa" in Danish, "ch" in Czech), or is part
///   of one ("c'h" in Breton), is listed in `contractions`.
///
/// Then proves the rest is the collator's order: every name of one or two
/// characters, in rank-lexicographic order without those pairs, must compare
/// strictly increasing; otherwise nothing is ranked. Assumes that a unit of
/// three ASCII characters ends in a listed pair (Hungarian "dzs" in "zs",
/// "ccs" in "cs") or is one round an apostrophe, which holds for CLDR's tailorings
/// (`three_character_names_agree_with_every_tailored_locale`).
fn derive_ascii_order(collator: &CollatorBorrowed<'_>) -> AsciiOrder {
    let less = |a: &[u8], b: &[u8]| collator.compare_utf8(a, b) == Ordering::Less;
    // A unit sorts before its first character, or after every name that
    // starts with that character: U+FFFF has the highest weight there is.
    // Only letters form units, some round an apostrophe (Breton "c'h").
    let is_unit =
        |name: &[u8]| !less(&name[..1], name) || !less(name, &[name[0], 0xEF, 0xBF, 0xBF]);
    let letters = || b'a'..=b'z';
    let joins = |x: u8, y: u8| match (x.is_ascii_alphabetic(), y.is_ascii_alphabetic()) {
        (true, true) => is_unit(&[x, y]),
        (true, false) => y == b'\'' && letters().any(|z| is_unit(&[x, y, z])),
        (false, true) => x == b'\'' && letters().any(|w| is_unit(&[w, x, y])),
        (false, false) => false,
    };
    let mut chars: Vec<u8> = PRINTABLE
        .filter(|b| !b.is_ascii_uppercase() && less(b"", &[*b]))
        .collect();
    chars.sort_by(|&x, &y| collator.compare_utf8(&[x], &[y]));
    // A difference between neighbours must outweigh whatever follows it.
    // Use non-digit bounds so `w[0]` + `high` does not merge into a number.
    let low = chars.iter().copied().find(|c| !c.is_ascii_digit());
    let high = chars.iter().rev().copied().find(|c| !c.is_ascii_digit());
    if let (Some(low), Some(high)) = (low, high) {
        let tied: Vec<u8> = chars
            .windows(2)
            .filter(|w| !less(&[w[0], high], &[w[1], low]))
            .flatten()
            .copied()
            .collect();
        chars.retain(|c| !tied.contains(c));
    }

    // Verify digits 0..=9 are consecutive and ordered numerically; otherwise
    // leave digits unranked so they go to the collator.
    let digits_ok = chars.windows(10).any(|w| w == *b"0123456789")
        && collator.compare_utf8(b"00", b"0") == Ordering::Equal
        && collator.compare_utf8(b"09", b"9") == Ordering::Equal
        && less(b"9", b"10");
    if !digits_ok {
        chars.retain(|c| !c.is_ascii_digit());
    }

    let mut contractions: Option<Contractions> = None;
    let mut previous = Vec::new();
    for &x in &chars {
        let (units, seconds): (Vec<u8>, Vec<u8>) = chars.iter().partition(|&&y| joins(x, y));
        for y in units {
            let table = contractions.get_or_insert_with(|| Box::new([0; 128]));
            for x in [x, x.to_ascii_uppercase()] {
                for y in [y, y.to_ascii_uppercase()] {
                    table[usize::from(x)] |= 1 << y;
                }
            }
        }
        let names = seconds
            .iter()
            // Two adjacent digits form one number rather than two characters.
            .filter(|&&y| !(x.is_ascii_digit() && y.is_ascii_digit()))
            .map(|&y| vec![x, y]);
        for name in std::iter::once(vec![x]).chain(names) {
            if !less(&previous, &name) {
                return AsciiOrder {
                    ranks: [0; 256],
                    contractions: None,
                };
            }
            previous = name;
        }
        if x == b'9' {
            // The largest fast-path number (followed by the highest non-digit)
            // must still sort after "9<high>" and before the next ranked char.
            let mut max_num = vec![b'9'; MAX_FAST_DIGITS];
            if let Some(h) = high {
                max_num.push(h);
            }
            if !less(&previous, &max_num) {
                return AsciiOrder {
                    ranks: [0; 256],
                    contractions: None,
                };
            }
            previous = max_num;
        }
    }

    let mut ranks = [0u8; 256];
    for (i, &c) in chars.iter().enumerate() {
        // At most 69 printable non-uppercase bytes, so ranks fit in a byte.
        let rank = u8::try_from(i + 1).unwrap_or(u8::MAX);
        ranks[usize::from(c)] = rank;
        ranks[usize::from(c.to_ascii_uppercase())] = rank;
    }
    AsciiOrder {
        ranks,
        contractions,
    }
}

/// Scans the maximal ASCII digit run starting at `start` (which must be an
/// ASCII digit), returning `(end, significant_digits)` with leading `'0'`s
/// stripped.
#[inline]
fn scan_digits(name: &[u8], start: usize) -> (usize, &[u8]) {
    let mut end = start;
    while end < name.len() && name[end].is_ascii_digit() {
        end += 1;
    }
    let mut sig = start;
    while sig < end && name[sig] == b'0' {
        sig += 1;
    }
    (end, &name[sig..end])
}

/// The locale the platform WebView resolves `Intl.Collator()` against, or
/// root when it names none.
#[cfg(not(test))]
fn system_locale() -> Locale {
    webview_locale_tag()
        .and_then(|tag| parse_locale_tag(&tag))
        .unwrap_or(Locale::UNKNOWN)
}

/// WebKitGTK's `platformLanguage` (WTF `LanguageUnix.cpp`) reads
/// `setlocale(LC_CTYPE, nullptr)` after GTK's `setlocale(LC_ALL, "")`, which
/// resolves `LC_ALL`, then `LC_CTYPE`, then `LANG`; `LANGUAGE` and
/// `LC_MESSAGES` (which `sys-locale` prefers) do not affect it. `C`/`POSIX`
/// becomes `en-US` there, whose collation is root, as it is here.
#[cfg(all(
    not(test),
    unix,
    not(any(target_vendor = "apple", target_os = "android"))
))]
fn webview_locale_tag() -> Option<String> {
    ctype_locale(|name| std::env::var(name).ok())
}

/// POSIX `LC_CTYPE` resolution: the first non-empty of `LC_ALL`, `LC_CTYPE`,
/// `LANG`.
#[cfg_attr(
    any(test, not(unix), target_vendor = "apple", target_os = "android"),
    allow(dead_code)
)]
fn ctype_locale(var: impl Fn(&str) -> Option<String>) -> Option<String> {
    ["LC_ALL", "LC_CTYPE", "LANG"]
        .into_iter()
        .filter_map(var)
        .find(|value| !value.is_empty())
}

/// WebView2 and WKWebView follow the user's preferred UI languages, which
/// `sys-locale` reads (`GetUserPreferredUILanguages`,
/// `CFLocaleCopyPreferredLanguages`).
#[cfg(all(
    not(test),
    not(all(unix, not(any(target_vendor = "apple", target_os = "android"))))
))]
fn webview_locale_tag() -> Option<String> {
    sys_locale::get_locale()
}

/// Unit tests sort under the root order whatever the host's locale, so their
/// expectations do not depend on the machine running them.
#[cfg(test)]
fn system_locale() -> Locale {
    Locale::UNKNOWN
}

/// Parses a BCP 47 tag or a POSIX locale name (`sv_SE.UTF-8@euro`); `C` and
/// `POSIX` name no language and give `None`.
pub fn parse_locale_tag(tag: &str) -> Option<Locale> {
    let base = tag.split(['.', '@']).next().unwrap_or("").trim();
    if base.is_empty() || base.eq_ignore_ascii_case("c") || base.eq_ignore_ascii_case("posix") {
        return None;
    }
    base.replace('_', "-").parse().ok()
}

#[cfg(test)]
#[path = "../test_support/collation_test.rs"]
mod tests;
