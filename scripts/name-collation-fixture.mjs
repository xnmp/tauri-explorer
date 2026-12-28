#!/usr/bin/env node
/**
 * Writes tests/fixtures/name-collation.json (#2073): a corpus of wire names
 * and, per locale, the order the WebView's Name sort gives them.
 *
 * The WebView sorts names with `Intl.Collator` over lowercased names
 * (`sortEntries`, src/lib/domain/file.ts); explorer-core reproduces that with
 * ICU4X (`explorer-core/src/collation.rs`) and breaks the collator's ties by
 * code point order of the names. The expected orders below use that same
 * comparator, so `tests/domain/name-collation.test.ts` (Intl.Collator and
 * `sortEntries`) and the Rust golden test (`collation_test.rs`) both check
 * against one file and cannot drift apart.
 *
 * Regenerate after changing the corpus: `node scripts/name-collation-fixture.mjs`.
 * Orders are stored as indices into `corpus`.
 */
import { writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";

const base = [
  // The #2022 report
  "Éclair", "eagle", "Fig", "zed", "éclair", "Eclair", "eclair",
  // ASCII case, punctuation, digits
  "README.md", "readme.md", "ReadMe.md", "Readme", "readme", "README",
  "file1", "file10", "file2", "file02", "file 2", "file-2", "file_2", "file.2", "file~2", "file#2", "file+2", "file(2)", "file[2]", "file,2",
  "a", "A", "aa", "Aa", "ab", "a b", "a-b", "a_b", "a.b", "a'b", "a@b", "a$b", "a&b", "a%b", "a^b", "a=b", "a!b", "a;b", "a{b}", "a`b",
  "_underscore", "-dash", ".hidden", "..double", "~tilde", "#hash", "!bang", "$dollar", "@at", "+plus", "=eq", "0zero", "9nine", "10ten", "Zz", "zZ",
  "Alpha.txt", "zebra.txt", "docs", "Résumé.pdf", "résumé_2.pdf", "resume.pdf", "Resume.PDF",
  // Shared 7-byte prefixes (the arena's packed-prefix fast path boundary)
  "abcdefg", "abcdefgh", "abcdefgH", "abcdefg_", "abcdefg.", "abcdefg-h", "abcdefgé", "abcdefge\u0301", "abcdefÉ", "abcdef", "abcdefgz",
  "abcdefa\u030A", "abcdefb", "abcdefaz",
  // Latin accents and letters tailored by sv/da/de/es/cs/tr
  "über", "uber", "Ubung", "Übung", "uzbek", "ångström", "Angstrom", "ar", "az", "aalborg", "Aarhus", "abe", "æble", "Ærø", "øre", "Ole", "oz", "Ozon", "Öl", "ol",
  "straße", "strasse", "strasze", "Straßburg", "naïve", "naive", "niño", "nino", "nz", "ñandú", "chata", "cibule", "hrad", "chrám", "Ďábel", "dabel",
  "İstanbul", "istanbul", "Istanbul", "ılık", "ilk", "Ilık", "şeker", "seker", "sz", "çay", "cay", "cz",
  "Łódź", "lodz", "Ljubljana", "llama", "luz", "œuvre", "oeuvre", "þorn", "thorn", "ŋ", "ð",
  // Combining sequences vs precomposed (canonically equivalent ties)
  "e\u0301", "é", "E\u0301", "É", "a\u0308", "ä",
  // Greek, Cyrillic, Hebrew, Arabic, Thai
  "AΣ", "Aς", "Aσ", "αλφα", "Άλφα", "βήτα", "ωμέγα", "ΩΜΕΓΑ", "азбука", "Азбука", "ёж", "ежевика", "яблоко", "шалом", "שלום", "عربي", "ไทย", "กข",
  // CJK, kana, hangul, fullwidth
  "日本語", "日本", "中文", "汉字", "漢字", "中国", "一", "二", "三", "かな", "カナ", "ひらがな", "カタカナ", "ｶﾀｶﾅ", "한국어", "가나다", "ＡＢＣ", "ａｂｃ", "abc",
  // Emoji and symbols
  "🦀", "🦀crab", "crab🦀", "🎉party", "😀", "😀😀", "❤", "☃snow", "€uro", "£", "©copy", "±", "→arrow",
  // Ignorables and controls
  "a\u00ADb", "a\u200Bb", "a\u200Db", "\u200B", "\u00AD", "\u0001", "\u007F", "tab\there", "bell\u0007", "nul\u0001x", "zero\u200Bwidth",
  // Empty and whitespace-only
  "", " ", "  ", " leading", "trailing ",
  // Private use / wire escapes of invalid UTF-8 bytes (0x80..=0xFF -> U+EF80..=U+EFFF)
  "bad\uEFFFname", "bad\uEF80name", "\uEFC3x", "lossy\uEFFE", "Lossy\uEFFE", "\uE000private",
  // Supplementary-plane vs BMP private use (code point vs UTF-16 tie-break edges)
  "\u{1F600}x", "\uFFFDreplacement",
];
const long = [
  "a".repeat(255),
  "a".repeat(254) + "b",
  "A".repeat(255),
  "é".repeat(127),
  "x".repeat(4096),
  "x".repeat(4095) + "é",
  "日".repeat(85),
  "long_" + "name_".repeat(50) + "end",
];
const corpus = [...base, ...long];

/** `en` is CLDR root (also de, fr); the rest tailor root in ways the corpus exercises (fr-CA: backwards accents). */
const LOCALES = ["en", "sv", "da", "de", "es", "cs", "tr", "pl", "fr", "fr-CA", "ja", "zh", "zh-TW", "ko", "th"];

/**
 * Code point order (not UTF-16 code units): the Rust side compares `str`s.
 * @param {string} a
 * @param {string} b
 */
function compareCodePoints(a, b) {
  const x = Array.from(a);
  const y = Array.from(b);
  for (let i = 0; i < Math.min(x.length, y.length); i++) {
    const d = /** @type {number} */ (x[i].codePointAt(0)) - /** @type {number} */ (y[i].codePointAt(0));
    if (d !== 0) return d;
  }
  return x.length - y.length;
}

/**
 * The Name order explorer-core implements, for one locale.
 * @param {string | undefined} locale undefined: the runtime's default locale
 * @returns {(a: string, b: string) => number}
 */
export function nameComparator(locale) {
  const collator = new Intl.Collator(locale, { numeric: true });
  return (a, b) => collator.compare(a.toLowerCase(), b.toLowerCase()) || compareCodePoints(a, b);
}

/** @returns {{ corpus: string[], orders: Record<string, number[]> }} */
export function buildFixture() {
  /** @type {Record<string, number[]>} */
  const orders = {};
  for (const locale of LOCALES) {
    const compare = nameComparator(locale);
    orders[locale] = corpus.map((_, i) => i).sort((i, j) => compare(corpus[i], corpus[j]));
  }
  return { corpus, orders };
}

const FIXTURE = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../tests/fixtures/name-collation.json");

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const fixture = buildFixture();
  const orders = Object.entries(fixture.orders).map(([locale, order]) => `    ${JSON.stringify(locale)}: ${JSON.stringify(order)}`);
  const body = `{\n  "corpus": [\n${fixture.corpus.map((name) => `    ${JSON.stringify(name)}`).join(",\n")}\n  ],\n  "orders": {\n${orders.join(",\n")}\n  }\n}\n`;
  writeFileSync(FIXTURE, body);
  console.log(`wrote ${FIXTURE}: ${fixture.corpus.length} names, ${orders.length} locales`);
}
