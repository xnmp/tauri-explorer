import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";
import { commentOnlyEdit, crateGraph, lineStartsInCode, loadRustSources, selectRust } from "../scripts/rust-affected.mjs";

// The shape `cargo metadata --format-version 1` prints, reduced to the fields
// the selector reads. `helper` is a second workspace member nothing depends on,
// so a subset is observable; `drag` -> `wry` -> app shows transitive dependents.
const ROOT = "/repo";
const id = (name: string) => `path+file://${ROOT}/${name}`;
const APP = id("src-tauri#tauri-explorer@1.0.0");
const HELPER = id("src-tauri/crates/helper#helper@0.1.0");
const WRY = id("src-tauri/vendor/wry#wry@0.1.0");
const DRAG = id("src-tauri/vendor/drag#drag@0.1.0");
const SERDE = "registry+https://github.com/rust-lang/crates.io-index#serde@1.0.0";
const metadata = {
  workspace_members: [APP, HELPER],
  packages: [
    { id: APP, name: "tauri-explorer", source: null, manifest_path: `${ROOT}/src-tauri/Cargo.toml` },
    { id: HELPER, name: "helper", source: null, manifest_path: `${ROOT}/src-tauri/crates/helper/Cargo.toml` },
    { id: WRY, name: "wry", source: null, manifest_path: `${ROOT}/src-tauri/vendor/wry/Cargo.toml` },
    { id: DRAG, name: "drag", source: null, manifest_path: `${ROOT}/src-tauri/vendor/drag/Cargo.toml` },
    { id: SERDE, name: "serde", source: "registry+https://github.com/rust-lang/crates.io-index", manifest_path: "/cargo/serde/Cargo.toml" },
  ],
  resolve: {
    nodes: [
      { id: APP, deps: [{ pkg: WRY }, { pkg: SERDE }] },
      { id: HELPER, deps: [{ pkg: SERDE }] },
      { id: WRY, deps: [{ pkg: DRAG }] },
      { id: DRAG, deps: [] },
      { id: SERDE, deps: [] },
    ],
  },
};
const sources = [
  { rel: "src-tauri/src/process_ext.rs", content: 'let png = include_bytes!("../../static/favicon.png");' },
  { rel: "src-tauri/crates/helper/src/lib.rs", content: 'include_str!("../../../../tests/contract/fixtures/git_status.json")' },
  { rel: "src-tauri/crates/helper/src/crop.rs", content: 'manifest.join("../../test_support/fixtures").join("crop-hdr.avif")' },
  { rel: "src-tauri/src/notes.rs", content: "// See CLAUDE.md for the policy." },
];

const select = (changed: string[], maxFiles = 50) => {
  const load = vi.fn(() => metadata);
  return { result: selectRust(changed, sources, { maxFiles, metadata: load, root: ROOT }), load };
};

describe("crateGraph", () => {
  it("keeps local packages with repo-relative directories and reverse edges", () => {
    const graph = crateGraph(metadata, ROOT);
    expect(graph.members).toEqual([APP, HELPER]);
    expect(graph.packages.map((p) => [p.name, p.dir])).toEqual([
      ["tauri-explorer", "src-tauri"],
      ["helper", "src-tauri/crates/helper"],
      ["wry", "src-tauri/vendor/wry"],
      ["drag", "src-tauri/vendor/drag"],
    ]);
    expect([...(graph.dependents.get(DRAG) ?? [])]).toEqual([WRY]);
    expect(graph.dependents.has(SERDE)).toBe(false);
  });
});

describe("selectRust", () => {
  it("tests only the touched workspace member", () => {
    expect(select(["src-tauri/crates/helper/src/lib.rs"]).result).toEqual({
      mode: "selected",
      reason: "changed crate(s) helper and their dependents",
      items: ["helper"],
    });
  });

  it("tests the workspace members that depend on a touched crate, transitively", () => {
    expect(select(["src-tauri/vendor/drag/src/lib.rs"]).result).toEqual({
      mode: "selected",
      reason: "changed crate(s) drag and their dependents",
      items: ["tauri-explorer"],
    });
  });

  it("maps an external file a Rust string literal names to the crate naming it", () => {
    expect(select(["static/favicon.png"]).result.items).toEqual(["tauri-explorer"]);
    expect(select(["tests/contract/fixtures/git_status.json"]).result.items).toEqual(["helper"]);
  });

  it("also tests a crate that reads a data file kept under the app crate's directory", () => {
    expect(select(["src-tauri/test_support/fixtures/crop-hdr.avif"]).result).toEqual({
      mode: "all",
      reason: "changed crate(s) helper, tauri-explorer affect every workspace member",
      items: [],
    });
  });

  it("runs every member when all of them are affected", () => {
    expect(select(["src-tauri/src/lib.rs", "src-tauri/crates/helper/src/lib.rs"]).result).toEqual({
      mode: "all",
      reason: "changed crate(s) helper, tauri-explorer affect every workspace member",
      items: [],
    });
  });

  it("selects nothing, without running cargo metadata, for changes that never reach Rust", () => {
    const { result, load } = select(["src/lib/domain/zoom.ts", "CLAUDE.md", "tests/domain/zoom.test.ts"]);
    expect(result).toEqual({ mode: "none", reason: "none of 3 changed file(s) feeds a Rust crate", items: [] });
    expect(load).not.toHaveBeenCalled();
  });

  it.each([
    ["src-tauri/Cargo.lock", "workspace-wide Cargo change: src-tauri/Cargo.lock"],
    ["src-tauri/Cargo.toml", "workspace-wide Cargo change: src-tauri/Cargo.toml"],
    ["rust-toolchain.toml", "workspace-wide Cargo change: rust-toolchain.toml"],
    ["src-tauri/.cargo/config.toml", "workspace-wide Cargo change: src-tauri/.cargo/config.toml"],
    ["tools/stray.rs", "Rust file outside src-tauri/: tools/stray.rs"],
    [".github/workflows/ci.yml", "CI test-selection change: .github/workflows/ci.yml"],
    ["scripts/rust-affected.mjs", "CI test-selection change: scripts/rust-affected.mjs"],
    ["turbo.json", "CI test-selection change: turbo.json"],
    ["scripts/test-cache.mjs", "CI test-selection change: scripts/test-cache.mjs"],
    ["scripts/ci-test-rust.sh", "CI test-selection change: scripts/ci-test-rust.sh"],
    ["src-tauri/icons/icon.unknownext", "unknown file type: src-tauri/icons/icon.unknownext"],
  ])("runs the full workspace for %s", (file, reason) => {
    const { result, load } = select(["src-tauri/crates/helper/src/lib.rs", file]);
    expect(result).toEqual({ mode: "all", reason, items: [] });
    expect(load).not.toHaveBeenCalled();
  });

  it("runs the full workspace when more files changed than the limit", () => {
    expect(select(["src-tauri/crates/helper/src/a.rs", "src-tauri/crates/helper/src/b.rs"], 1).result).toEqual({
      mode: "all",
      reason: "2 changed files exceed the selection limit of 1",
      items: [],
    });
  });

  it("propagates a cargo metadata failure so the CLI runs everything", () => {
    expect(() =>
      selectRust(["src-tauri/src/lib.rs"], sources, { maxFiles: 50, metadata: () => { throw new Error("offline"); } }),
    ).toThrow("offline");
  });
});

// #1974: comment-only Rust edits select nothing; anything the proof cannot
// place keeps the crate selected.
const BASE = [
  "//! Module docs: the old wording.",
  "//! Second line.",
  "",
  "use std::fmt;",
  "",
  "/// Adds one.",
  "///",
  "/// ```",
  "/// assert_eq!(add_one(1), 2);",
  "/// ```",
  "pub fn add_one(x: u32) -> u32 {",
  "    // Plain comment.",
  "    x + 1 // trailing",
  "}",
  "",
  "/// Steps:",
  "/// - first",
  "///   continued",
  "pub fn steps() {}",
  "",
  'const URL: &str = "https://example.test/a";',
  "const MULTI: &str = \"line one",
  "// not a comment, string content",
  '";',
  'const RAW: &str = r#"start',
  "// raw content",
  "\"# still raw",
  '"#;',
  "const Q: char = '\"';",
  "fn lifetimes<'a>(s: &'a str) -> &'a str { s }",
  "/* block",
  "   comment */",
  "",
].join("\n");

const edit = (from: string, to: string) => {
  if (!BASE.includes(from)) throw new Error(`fixture lacks ${from}`);
  return BASE.replace(from, to);
};

describe("commentOnlyEdit", () => {
  it("lexes every Rust file in the repository", () => {
    const files = execFileSync("git", ["ls-files", "src-tauri/*.rs"], { encoding: "utf8" }).split("\n").filter(Boolean);
    expect(files.length).toBeGreaterThan(0);
    for (const f of files) expect(lineStartsInCode(readFileSync(f, "utf8")), f).not.toBeNull();
  });

  it("marks lines inside strings, raw strings and block comments as not starting in code", () => {
    const lines = BASE.split("\n");
    const starts = lineStartsInCode(BASE) ?? [];
    expect(starts[lines.indexOf("// not a comment, string content")]).toBe(false);
    expect(starts[lines.indexOf("// raw content")]).toBe(false);
    expect(starts[lines.indexOf("   comment */")]).toBe(false);
    expect(starts[lines.indexOf("fn lifetimes<'a>(s: &'a str) -> &'a str { s }")]).toBe(true);
    expect(starts[lines.indexOf("    // Plain comment.")]).toBe(true);
  });

  it.each([
    ["`//!` module prose", "//! Module docs: the old wording.", "//! Module docs: the new wording (#1974)."],
    ["`///` item prose", "/// Adds one.", "/// Adds one to `x`."],
    ["a plain `//` comment", "    // Plain comment.", "    // Plain comment, reworded."],
    ["an extra line in a comment chunk", "//! Second line.", "//! Second line.\n//! Third line."],
  ])("proves %s inert", (_label, from, to) => {
    expect(commentOnlyEdit(BASE, edit(from, to))).toBeNull();
  });

  it.each([
    ["a code change", "x + 1 // trailing", "x + 2 // trailing", "changes code"],
    ["a trailing comment on a code line", "x + 1 // trailing", "x + 1 // reworded", "changes code"],
    ["`//` inside a string literal", "// not a comment, string content", "// edited string content", "changes code"],
    ["`//` inside a raw string spanning the hunk", "// raw content", "// edited raw content", "changes code"],
    ["a block comment", "   comment */", "   edited */", "changes code"],
    ["a block comment opening", "use std::fmt;", "/* new */\nuse std::fmt;", "changes code"],
    ["a doctest", "/// assert_eq!(add_one(1), 2);", "/// assert_eq!(add_one(1), 3);", "fenced code block"],
    ["a new fence", "/// Adds one.", "/// Adds one.\n/// ```", "Markdown structure"],
    ["a new comment where none was", "use std::fmt;", "// New.\nuse std::fmt;", "adds, removes or retypes"],
    ["a removed comment", "    // Plain comment.\n", "", "adds, removes or retypes"],
    ["a plain comment turned into a doc comment", "    // Plain comment.", "    /// Plain comment.", "adds, removes or retypes"],
    ["an added blank line", "//! Second line.", "//! Second line.\n", "adds, removes or retypes"],
    ["a re-indented comment", "    // Plain comment.", "  // Plain comment.", "re-indented"],
    ["trailing whitespace", "/// Adds one.", "/// Adds one. ", "trailing whitespace"],
    ["a tab", "/// Adds one.", "/// Adds\tone.", "tab"],
    ["a `////` comment", "    // Plain comment.", "    //// Plain comment.", "four_forward_slashes"],
    ["a `///!` comment", "/// Adds one.", "///! Adds one.", "suspicious_doc_comments"],
    ["a heading", "/// Adds one.", "/// # Panics", "Markdown structure"],
    ["a list item", "/// Adds one.", "/// - Adds one.", "Markdown structure"],
    ["a lazy list continuation", "///   continued", "/// continued lazily", "inside a Markdown list"],
    ["a removed blank doc line", "/// Adds one.\n///\n", "/// Adds one.\n", "removes a blank doc line"],
    ["an unterminated string", "/* block", '"/* block', "does not lex"],
  ])("keeps the crate selected for %s", (_label, from, to, reason) => {
    expect(commentOnlyEdit(BASE, edit(from, to))).toMatch(reason);
  });

  it("keeps the crate selected for doc prose in a file deriving a doc-reading macro", () => {
    const base = "/// Old help.\n#[derive(Parser)]\nstruct Cli {}\n";
    expect(commentOnlyEdit(base, base.replace("Old", "New"))).toMatch("doc-reading macro");
  });

  // Counterexamples from the adversarial review of #1974: both fail
  // `cargo clippy -- -D warnings` on the head side.
  it("rejects moving a doc line (clippy::doc_lazy_continuation)", () => {
    const base = "/// Summary.\n///\n/// - item one\n///\n/// trailing text\npub fn f() {}\n";
    const head = "/// Summary.\n///\n/// - item one\n/// trailing text\n///\npub fn f() {}\n";
    expect(commentOnlyEdit(base, head)).toMatch("moves a comment line");
  });

  it("rejects editing a setext heading (clippy::missing_safety_doc)", () => {
    const base = "/// Does a thing.\n///\n/// Safety\n/// ======\n///\n/// Valid pointer.\npub unsafe fn g() {}\n";
    expect(commentOnlyEdit(base, base.replace("/// ======", "/// notes."))).toMatch("Markdown structure");
    expect(commentOnlyEdit(base, base.replace("/// Safety", "/// Notes"))).toMatch("heading");
  });

  it.each([["thematic break", "/// ***"], ["HTML block", "/// <!-- note -->"], ["dash rule", "/// ---"]])(
    "rejects adding a %s", (_name, line) => {
      const base = "/// Summary.\n/// More prose.\nfn a() {}\n";
      expect(commentOnlyEdit(base, base.replace("/// More prose.", line))).toMatch("Markdown structure");
    });

  it("rejects an emptied doc run", () => {
    const base = "/// One.\nfn a() {}\n";
    expect(commentOnlyEdit(base, "///\nfn a() {}\n")).toMatch("becomes empty");
  });
});

describe("selectRust with the comment-only proof", () => {
  const blobs = (files: Record<string, [string | null, string | null]>) =>
    (side: "base" | "head", path: string) => files[path]?.[side === "base" ? 0 : 1] ?? null;

  it("selects nothing for a comment-only .rs edit, without cargo metadata", () => {
    const load = vi.fn(() => metadata);
    const read = blobs({ "src-tauri/src/a.rs": [BASE, edit("/// Adds one.", "/// Adds one to it.")] });
    const result = selectRust(["src-tauri/src/a.rs", "docs/x.md"], sources, { maxFiles: 50, metadata: load, root: ROOT, read });
    expect(result.mode).toBe("none");
    expect(result.reason).toContain("comment-only: src-tauri/src/a.rs");
    expect(load).not.toHaveBeenCalled();
  });

  it.each([
    ["a code edit", [BASE, edit("x + 1", "x + 2")]],
    ["a new file", [null, BASE]],
    ["a deleted file", [BASE, null]],
  ] as [string, [string | null, string | null]][])("tests the crate for %s", (_label, pair) => {
    const read = blobs({ "src-tauri/src/a.rs": pair });
    const result = selectRust(["src-tauri/src/a.rs"], sources, { maxFiles: 50, metadata: () => metadata, root: ROOT, read });
    expect(result).toMatchObject({ mode: "selected", items: ["tauri-explorer"] });
  });

  it("tests the crate for a comment edit to a file a Rust source reads as text", () => {
    const read = blobs({ "src-tauri/src/a.rs": [BASE, edit("/// Adds one.", "/// Adds one to it.")] });
    const withInclude = [...sources, { rel: "src-tauri/src/b.rs", content: 'include_str!("a.rs")' }];
    const result = selectRust(["src-tauri/src/a.rs"], withInclude, { maxFiles: 50, metadata: () => metadata, root: ROOT, read });
    expect(result.mode).toBe("selected");
  });

  // The replayed diff names the file at its b42448e6 path; the notice code it
  // touched has since moved to the platform crate's update_check.rs (#2040).
  it("replays #1973 (b42448e6): its //! rewording of update_check.rs selects nothing", () => {
    let out: string;
    try {
      out = execFileSync("node", ["scripts/rust-affected.mjs", "--json", "--max-files", "50", "b42448e6^1", "b42448e6"], {
        encoding: "utf8",
        stdio: ["ignore", "pipe", "ignore"],
      });
    } catch {
      return; // a shallow clone without the commit
    }
    const result = JSON.parse(out);
    if (result.reason === "selection failed") return;
    expect(result.mode).toBe("none");
    expect(result.reason).toContain("comment-only: src-tauri/src/update_check.rs");
  });
});

describe("rust-affected against the repository", () => {
  it("finds the include_bytes! inputs outside src-tauri", () => {
    const real = loadRustSources(process.cwd());
    expect(real.some((s) => s.rel === "src-tauri/crates/explorer-platform/src/process_ext.rs" && s.content.includes('/favicon.png"'))).toBe(true);
    expect(real.some((s) => s.rel.startsWith("src-tauri/target/"))).toBe(false);
  });

  it("runs the full workspace when the diff cannot be computed", () => {
    const out = execFileSync("node", ["scripts/rust-affected.mjs", "--json", "no-such-ref-1175", "HEAD"], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    });
    expect(JSON.parse(out)).toEqual({ mode: "all", reason: "selection failed", items: [] });
  });
});
