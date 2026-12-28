/**
 * Name order shared by both shells (#2073). The fixture's expected orders are
 * `Intl.Collator` orders of lowercased names, ties broken by code point
 * order: what explorer-core's ICU4X comparator (`collation.rs`) implements and
 * its Rust golden test checks against the same file.
 */
import { describe, expect, it } from "vitest";
import fixture from "../fixtures/name-collation.json";
import { buildFixture, nameComparator } from "../../scripts/name-collation-fixture.mjs";
import { sortEntries, type FileEntry } from "$lib/domain/file";

const entry = (name: string): FileEntry => ({
  name,
  path: `/corpus/${name}`,
  kind: "file",
  size: 0,
  modified: "2026-01-01T00:00:00",
});

const orderOf = (locale: string): string[] =>
  (fixture.orders as Record<string, number[]>)[locale].map((i) => fixture.corpus[i]);

/** The fixture locale the runtime's default `Intl.Collator` sorts like, if any. */
function defaultLocaleOrder(): string[] | undefined {
  const compare = nameComparator(undefined);
  const sorted = [...fixture.corpus].sort(compare);
  return Object.keys(fixture.orders)
    .map(orderOf)
    .find((order) => order.every((name, i) => name === sorted[i]));
}

/** A deterministic shuffle so the sort does real work. */
function shuffled<T>(items: readonly T[]): T[] {
  const out = [...items];
  let seed = 2073;
  for (let i = out.length - 1; i > 0; i--) {
    seed = (seed * 1103515245 + 12345) % 2 ** 31;
    const j = seed % (i + 1);
    [out[i], out[j]] = [out[j], out[i]];
  }
  return out;
}

describe("name collation fixture", () => {
  it("is the Intl.Collator order of its corpus in every locale", () => {
    // Fails when the corpus or this runtime's collation data moved: regenerate
    // with `node scripts/name-collation-fixture.mjs` and rerun the Rust test.
    expect(buildFixture()).toEqual(fixture);
  });

  it("orders the #2022 report like the WebView", () => {
    const order = orderOf("en");
    const at = (name: string) => order.indexOf(name);
    expect(at("eagle")).toBeLessThan(at("Éclair"));
    expect(at("Éclair")).toBeLessThan(at("Fig"));
    expect(at("Fig")).toBeLessThan(at("zed"));
    // Numeric ordering (#2492): "file2" sorts before "file10".
    expect(at("file2")).toBeLessThan(at("file10"));
    // Swedish puts å after z; root keeps it with a.
    expect(orderOf("sv").indexOf("ångström")).toBeGreaterThan(orderOf("sv").indexOf("zed"));
    expect(at("ångström")).toBeLessThan(at("az"));
  });

  it("covers the edge cases the Rust side must handle", () => {
    const names = new Set(fixture.corpus);
    expect(names.has("")).toBe(true);
    expect(fixture.corpus.some((name) => name.length >= 4096)).toBe(true);
    // Escaped invalid UTF-8 bytes (U+EF80..U+EFFF, ADR 0031).
    expect(fixture.corpus.some((name) => /[-]/u.test(name))).toBe(true);
    expect(fixture.corpus.some((name) => /\p{Extended_Pictographic}/u.test(name))).toBe(true);
    expect(fixture.corpus.some((name) => /\p{Script=Han}/u.test(name))).toBe(true);
  });
});

describe("sortEntries against core's order", () => {
  const expected = defaultLocaleOrder();

  it.skipIf(!expected)("accepts core's order as already sorted", () => {
    const input = expected!.map(entry);
    expect(sortEntries(input).map((e) => e.name)).toEqual(expected);
  });

  it.skipIf(!expected)("sorts a shuffled corpus into core's order, up to collator ties", () => {
    const rank = new Map(expected!.map((name, i) => [name, i]));
    const collator = new Intl.Collator(undefined, { numeric: true });
    const got = sortEntries(shuffled(expected!).map(entry)).map((e) => e.name);
    expect([...got].sort()).toEqual([...expected!].sort());
    for (let i = 1; i < got.length; i++) {
      const [a, b] = [got[i - 1], got[i]];
      // Equal names keep their input order in the WebView; core orders them by code point.
      if (collator.compare(a.toLowerCase(), b.toLowerCase()) === 0) continue;
      expect(rank.get(a)!, `${JSON.stringify(a)} before ${JSON.stringify(b)}`).toBeLessThan(rank.get(b)!);
    }
  });
});
