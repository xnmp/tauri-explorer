#!/usr/bin/env node
// rust-affected.mjs — select the Cargo packages a diff affects (#1175).
//
// Usage:  node scripts/rust-affected.mjs [--max-files N] [base] [head]
//   Prints a test-selection.mjs Selection as JSON. Its items are workspace
//   member names for `cargo test -p <name>`.
//
// Rules, in order (over-selection is safe; silent under-selection is not):
//   1. Shared escalations (too many files, unusual path, unknown type) -> all.
//   2. CI selection itself (ci.yml, this script, test-selection.mjs) or the
//      test-result cache wiring (turbo.json, test-cache.mjs, ci-test-rust.sh) -> all.
//   3. Cargo.lock, the workspace Cargo.toml, toolchain or .cargo config -> all.
//   4. A Rust source or manifest outside src-tauri/ -> all (no known crate).
//   5. A file under src-tauri/ touches the local package whose directory most
//      deeply contains it; a file elsewhere whose basename ends a string
//      literal in the Rust sources (include_bytes!, fixture paths) touches the
//      package that names it.
//   6. Affected = touched packages plus every local package that depends on
//      them, transitively, from `cargo metadata`'s resolve graph. Workspace
//      members among them are tested; all of them -> all.
//   A modified .rs file whose edit is proven comment-only (commentOnlyEdit:
//   only `//`, `///` and `//!` prose inside existing comment chunks changes,
//   lexed with the whole old and new file so string and raw-string content
//   and block comments are never taken for comments) touches nothing (#1974).
//   A release version bump (scripts/version-only.mjs) -> none: no crate's
//   behaviour depends on its version, and native smoke still builds and boots
//   the binary (#1367).
//   `cargo metadata` runs only when some file touches Rust; a failure -> all.

import { execFileSync } from "node:child_process";
import { readFileSync, readdirSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { ROOT, allOf, baseName, runCli, sharedEscalation } from "./test-selection.mjs";

/** @typedef {import("./test-selection.mjs").Selection} Selection */
/** @typedef {{ name: string, dir: string, id: string }} LocalPackage */
/** @typedef {{ members: string[], packages: LocalPackage[], dependents: Map<string, Set<string>> }} CrateGraph */
/** @typedef {{ rel: string, content: string }} RustSource */
/** @typedef {import("./version-only.mjs").BlobReader} BlobReader */

const CRATE_ROOT = "src-tauri";
const MANIFEST = `${CRATE_ROOT}/Cargo.toml`;

const SELECTION_INPUTS = new Set([
  ".github/workflows/ci.yml",
  "scripts/rust-affected.mjs",
  "scripts/test-selection.mjs",
  "scripts/version-only.mjs",
  // How the target runs through the test-result cache (#1176).
  "turbo.json",
  "scripts/test-cache.mjs",
  "scripts/ci-test-rust.sh",
]);

/** @param {string} f */
const isWorkspaceWide = (f) =>
  f === MANIFEST ||
  f === `${CRATE_ROOT}/Cargo.lock` ||
  f === `${CRATE_ROOT}/crates/explorer-gpui/Cargo.lock` ||
  /(^|\/)rust-toolchain(\.toml)?$/.test(f) ||
  /(^|\/)\.cargo\/config(\.toml)?$/.test(f);

/**
 * Reduce `cargo metadata --format-version 1` to its local (path) packages and
 * the reverse dependency edges between them.
 * @param {any} metadata
 * @param {string} root repository root the package directories are made relative to
 * @returns {CrateGraph}
 */
export function crateGraph(metadata, root = ROOT) {
  /** @type {Map<string, LocalPackage>} */
  const local = new Map();
  for (const p of metadata.packages) {
    if (p.source !== null) continue;
    const dir = relative(root, dirname(p.manifest_path)).split("\\").join("/");
    local.set(p.id, { name: p.name, dir, id: p.id });
  }
  /** @type {Map<string, Set<string>>} */
  const dependents = new Map();
  for (const node of metadata.resolve?.nodes ?? []) {
    if (!local.has(node.id)) continue;
    for (const dep of node.deps ?? []) {
      if (!local.has(dep.pkg)) continue;
      if (!dependents.has(dep.pkg)) dependents.set(dep.pkg, new Set());
      /** @type {Set<string>} */ (dependents.get(dep.pkg)).add(node.id);
    }
  }
  const members = metadata.workspace_members.filter((/** @type {string} */ id) => local.has(id));
  return { members, packages: [...local.values()], dependents };
}

/**
 * @param {string} file repo-relative path
 * @param {LocalPackage[]} packages
 */
function owningPackage(file, packages) {
  let best = null;
  for (const p of packages) {
    if ((file === p.dir || file.startsWith(`${p.dir}/`)) && (!best || p.dir.length > best.dir.length)) best = p;
  }
  return best;
}

/** Rust sources, manifests and build scripts that may name external inputs. */
export function loadRustSources(root = ROOT) {
  /** @type {RustSource[]} */
  const out = [];
  /** @param {string} rel */
  const walk = (rel) => {
    for (const entry of readdirSync(join(root, rel), { withFileTypes: true })) {
      const child = `${rel}/${entry.name}`;
      if (entry.isDirectory()) {
        if (entry.name !== "target" && entry.name !== "node_modules") walk(child);
      } else if (/\.(rs|toml|json)$/.test(entry.name)) {
        out.push({ rel: child, content: readFileSync(join(root, child), "utf8") });
      }
    }
  };
  walk(CRATE_ROOT);
  return out;
}

// --- comment-only proof (#1974) ------------------------------------------
//
// A Rust line comment is not a token, and a doc comment is a #[doc] attribute
// that only rustdoc, doctests and doc-reading macros see. So a diff that only
// edits comment lines changes no build, test or clippy input, if it is lexed
// with the whole file (a `//` inside a multi-line string or raw string is
// string content, not a comment). The proof is deliberately narrow; anything
// it cannot place keeps the crate selected:
//   - every code line (any line not wholly blank or a `//` comment, including
//     lines inside strings and block comments, and lines that end with a
//     trailing comment) is byte-identical, in order;
//   - each run of non-code lines between two code lines keeps its shape:
//     the same blank lines and the same comment chunks of the same kinds, so
//     no comment appears, disappears or turns into a doc comment, and rustfmt
//     and clippy's blank-line lints see the same layout;
//   - changed lines carry no tab, trailing whitespace or `////` / `///!`
//     (clippy lints) and keep the indentation of their chunk (rustfmt);
//   - changed doc lines are plain prose: not Markdown structure (headings,
//     list items, quotes, tables, fences, indented code, link definitions,
//     footnotes) or inside a list; no removed blank doc line; fenced code
//     blocks (doctests) are identical; no doc run becomes empty; and the file
//     derives no doc-reading macro (clap, schemars, displaydoc, ...).

/** Derives that turn doc comments into runtime strings. */
const DOC_READING_DERIVE =
  /#\s*\[\s*derive\s*\([^\]]*\b(Parser|Args|Subcommand|ValueEnum|JsonSchema|ToSchema|Type|Documented|DocumentedFields|Display|FromArgs|Bpaf)\b/;

/**
 * Whether each line of `text` starts in code (true) or inside a string, raw
 * string or block comment (false). Null when the text does not lex
 * (unterminated literal or block comment).
 * @param {string} text
 * @returns {boolean[] | null}
 */
export function lineStartsInCode(text) {
  const starts = [true];
  /** @type {"code" | "line" | "block" | "str" | "raw"} */
  let mode = "code";
  let depth = 0;
  let hashes = 0;
  const n = text.length;
  for (let i = 0; i < n; i++) {
    const c = text[i];
    const next = text[i + 1];
    if (c === "\n") {
      if (mode === "line") mode = "code";
      starts.push(mode === "code");
      continue;
    }
    if (mode === "line") continue;
    if (mode === "block") {
      if (c === "/" && next === "*") { depth++; i++; }
      else if (c === "*" && next === "/") { depth--; i++; if (depth === 0) mode = "code"; }
      continue;
    }
    if (mode === "str") {
      if (c === "\\") { if (next !== "\n") i++; }
      else if (c === '"') mode = "code";
      continue;
    }
    if (mode === "raw") {
      if (c === '"' && text.slice(i + 1, i + 1 + hashes) === "#".repeat(hashes)) { mode = "code"; i += hashes; }
      continue;
    }
    if (c === "/" && next === "/") { mode = "line"; i++; continue; }
    if (c === "/" && next === "*") { mode = "block"; depth = 1; i++; continue; }
    if (c === '"') { mode = "str"; continue; }
    const identBefore = i > 0 && /[A-Za-z0-9_]/.test(text[i - 1]);
    if (!identBefore && (c === "r" || ((c === "b" || c === "c") && next === "r"))) {
      const j = i + (c === "r" ? 1 : 2);
      let h = 0;
      while (text[j + h] === "#") h++;
      if (text[j + h] === '"') { mode = "raw"; hashes = h; i = j + h; }
      continue;
    }
    if (c === "'") {
      if (next === "\\") {
        // An escaped char literal: '\n', '\'', '\u{1F600}'.
        const close = text.indexOf("'", i + 3);
        const nl = text.indexOf("\n", i + 1);
        if (close < 0 || (nl >= 0 && nl < close)) return null;
        i = close;
      } else if (next !== undefined && next !== "\n") {
        const len = (text.codePointAt(i + 1) ?? 0) > 0xffff ? 2 : 1;
        // A char literal; otherwise a lifetime or label.
        if (text[i + 1 + len] === "'") i += 1 + len;
      }
    }
  }
  return mode === "code" || mode === "line" ? starts : null;
}

/** @typedef {{ kind: "code" | "blank" | "plain" | "outer" | "inner", text: string, indent: string }} RustLine */

/**
 * @param {string} text
 * @returns {RustLine[] | null}
 */
function rustLines(text) {
  const starts = lineStartsInCode(text);
  if (!starts) return null;
  return text.split("\n").map((line, k) => {
    const indent = /^[ \t]*/.exec(line)?.[0] ?? "";
    const rest = line.slice(indent.length);
    /** @type {RustLine["kind"]} */
    let kind = "code";
    if (starts[k]) {
      if (rest === "") kind = "blank";
      else if (rest.startsWith("//!")) kind = "inner";
      else if (rest.startsWith("///") && !rest.startsWith("////")) kind = "outer";
      else if (rest.startsWith("//")) kind = "plain";
    }
    return { kind, text: line, indent };
  });
}

/** @param {RustLine} l */
const isDoc = (l) => l.kind === "outer" || l.kind === "inner";

/**
 * Doc text of a doc line: after its marker and one optional space.
 * @param {RustLine} l
 */
const docText = (l) => l.text.slice(l.indent.length + 3).replace(/^ /, "");

/** Markdown structure that clippy's doc lints, rustdoc or doctests read. */
const MARKDOWN_STRUCTURE = /^\s*([-*+](\s|$)|\d+[.)](\s|$)|#|>|\||```|~~~|\[[^\]]*\]:|<)|^ {4}|\[\^|^\s*[=\-*_][=\-*_\s]*$/;
/** A setext heading underline (or thematic break): makes the line above it a heading. */
const SETEXT_UNDERLINE = /^\s*(=+|-+)\s*$/;

/**
 * Doc lines of a gap that are setext heading text: the doc line right above
 * an underline. Clippy reads heading text (`missing_safety_doc` looks for a
 * "Safety" heading), so prose there is structure.
 * @param {RustLine[]} lines
 */
function setextHeadingLines(lines) {
  const out = new Set();
  for (let i = 0; i + 1 < lines.length; i++) {
    if (isDoc(lines[i]) && isDoc(lines[i + 1]) && SETEXT_UNDERLINE.test(docText(lines[i + 1]))) out.add(lines[i]);
  }
  return out;
}

/**
 * Whether the lines of `a` that are not in `dropped`, in order, equal those
 * of `b` not in `extra`: the edit only replaces lines, never moves one.
 * @param {RustLine[]} a @param {Set<RustLine>} dropped
 * @param {RustLine[]} b @param {Set<RustLine>} extra
 */
function keepsOrder(a, dropped, b, extra) {
  const x = a.filter((l) => !dropped.has(l)).map((l) => l.text);
  const y = b.filter((l) => !extra.has(l)).map((l) => l.text);
  return x.length === y.length && x.every((t, i) => t === y[i]);
}
const LIST_ITEM = /^\s*([-*+]|\d+[.)])(\s|$)/;

/**
 * Fenced code blocks among a gap's doc lines, in order, fences included.
 * @param {RustLine[]} lines
 */
function docCodeBlocks(lines) {
  const blocks = [];
  /** @type {string[] | null} */
  let open = null;
  for (const l of lines) {
    if (!isDoc(l)) continue;
    const t = docText(l);
    if (/^\s*(```|~~~)/.test(t)) {
      if (open) { open.push(t); blocks.push(`${l.kind}\n${open.join("\n")}`); open = null; }
      else open = [t];
    } else if (open) open.push(t);
  }
  if (open) blocks.push(`unclosed\n${open.join("\n")}`);
  return blocks;
}

/**
 * Lines of `a` not matched by an equal line of `b` (multiset difference).
 * @param {RustLine[]} a
 * @param {RustLine[]} b
 */
function unmatched(a, b) {
  /** @type {Map<string, number>} */
  const pool = new Map();
  for (const l of b) pool.set(l.text, (pool.get(l.text) ?? 0) + 1);
  return a.filter((l) => {
    const left = pool.get(l.text) ?? 0;
    if (left > 0) { pool.set(l.text, left - 1); return false; }
    return true;
  });
}

/**
 * Doc lines of a gap inside a Markdown list: from a list item up to the next
 * blank doc line or non-doc line.
 * @param {RustLine[]} gap
 */
function listLines(gap) {
  /** @type {Set<RustLine>} */
  const inList = new Set();
  let open = false;
  for (const l of gap) {
    if (!isDoc(l)) { open = false; continue; }
    const t = docText(l);
    if (t.trim() === "") open = false;
    else if (LIST_ITEM.test(t)) open = true;
    if (open) inList.add(l);
  }
  return inList;
}

/**
 * Shape of a gap: its blank lines and comment chunks, consecutive comment
 * lines of one kind collapsed.
 * @param {RustLine[]} gap
 */
function gapShape(gap) {
  /** @type {string[]} */
  const out = [];
  for (const l of gap) {
    const tag = l.kind === "blank" ? "B" : l.kind[0];
    if (tag !== "B" && out[out.length - 1] === tag) continue;
    out.push(tag);
  }
  return out.join("");
}

/**
 * Split lines into code lines and the gaps of non-code lines between them:
 * gaps[k] precedes code[k]; the last gap follows the last code line.
 * @param {RustLine[]} lines
 */
function gapsOf(lines) {
  /** @type {string[]} */
  const code = [];
  /** @type {RustLine[][]} */
  const gaps = [[]];
  for (const l of lines) {
    if (l.kind === "code") { code.push(l.text); gaps.push([]); }
    else gaps[gaps.length - 1].push(l);
  }
  return { code, gaps };
}

/**
 * Why the edit from `baseText` to `headText` may change a build, test or lint
 * result, or null when it provably edits only comments.
 * @param {string} baseText
 * @param {string} headText
 * @returns {string | null}
 */
export function commentOnlyEdit(baseText, headText) {
  if (baseText === headText) return null;
  const baseLines = rustLines(baseText);
  const headLines = rustLines(headText);
  if (!baseLines || !headLines) return "does not lex";
  const base = gapsOf(baseLines);
  const head = gapsOf(headLines);
  if (base.code.length !== head.code.length || base.code.some((l, k) => l !== head.code[k])) return "changes code";
  const docsRead = DOC_READING_DERIVE.test(baseText) || DOC_READING_DERIVE.test(headText);
  for (let k = 0; k < base.gaps.length; k++) {
    const was = base.gaps[k];
    const now = head.gaps[k];
    if (was.length === now.length && was.every((l, i) => l.text === now[i].text)) continue;
    if (gapShape(was) !== gapShape(now)) return "adds, removes or retypes a comment or blank line";
    const added = unmatched(now, was);
    const removed = unmatched(was, now);
    // A multiset difference cannot see a moved line: moving a doc line can
    // turn prose into a lazy list continuation (clippy::doc_lazy_continuation).
    const moved = !keepsOrder(was, new Set(removed), now, new Set(added));
    const indents = new Set(was.filter((l) => l.kind !== "blank").map((l) => l.indent));
    for (const l of added) {
      if (/\t|[ \r]$/.test(l.text)) return "changed comment has a tab or trailing whitespace";
      if (!indents.has(l.indent)) return "changed comment is re-indented";
    }
    const changed = [...added, ...removed];
    if (changed.some((l) => l.kind === "plain" && l.text.startsWith("////", l.indent.length))) {
      return "`////` comment (clippy::four_forward_slashes)";
    }
    const docChanges = changed.filter(isDoc);
    if (docChanges.length === 0) {
      if (moved) return "moves a comment line";
      continue;
    }
    if (docsRead) return "doc comment in a file that derives a doc-reading macro";
    const headingsNow = setextHeadingLines(now);
    const headingsWas = setextHeadingLines(was);
    if (added.some((l) => headingsNow.has(l)) || removed.some((l) => headingsWas.has(l))) {
      return "doc comment changes a heading";
    }
    for (const l of docChanges) {
      const t = docText(l);
      if (l.kind === "outer" && l.text.startsWith("///!", l.indent.length)) return "`///!` doc comment (clippy::suspicious_doc_comments)";
      if (MARKDOWN_STRUCTURE.test(t)) return "doc comment changes Markdown structure";
    }
    if (moved) return "moves a comment line";
    if (removed.some((l) => isDoc(l) && docText(l).trim() === "")) return "removes a blank doc line (joins paragraphs)";
    const nowList = listLines(now);
    const wasList = listLines(was);
    if (added.some((l) => nowList.has(l)) || removed.some((l) => wasList.has(l))) return "doc comment inside a Markdown list";
    const blocksWas = docCodeBlocks(was);
    const blocksNow = docCodeBlocks(now);
    if (blocksWas.length !== blocksNow.length || blocksWas.some((b, i) => b !== blocksNow[i])) {
      return "doc comment changes a fenced code block (doctest)";
    }
    // No doc run may become empty (clippy::empty_docs).
    /** @type {RustLine[]} */
    let run = [];
    for (const l of [...now, null]) {
      if (l && isDoc(l) && (run.length === 0 || run[0].kind === l.kind)) { run.push(l); continue; }
      if (run.length > 0 && run.every((r) => docText(r).trim() === "")) return "doc comment becomes empty";
      run = l && isDoc(l) ? [l] : [];
    }
  }
  return null;
}

/**
 * The sources whose string literals name a changed file. Only literals ending
 * in the name count, so comments mentioning CLAUDE.md or a doc are not inputs.
 * @param {string} file
 * @param {RustSource[]} sources
 */
function namingSources(file, sources) {
  const name = baseName(file);
  return sources
    .filter((s) => s.content.includes(`"${name}"`) || s.content.includes(`/${name}"`))
    .map((s) => s.rel);
}

/**
 * @param {string[]} changed
 * @param {RustSource[]} sources
 * @param {{ maxFiles: number, metadata: () => any, root?: string, versionOnly?: boolean, read?: BlobReader }} options
 *   metadata is called only when some changed file reaches Rust; root is the
 *   repository directory its manifest paths are relative to; versionOnly: the
 *   diff only bumps release versions (scripts/version-only.mjs); read: both
 *   sides of a changed file for the comment-only proof (without it every
 *   changed .rs file touches its crate).
 * @returns {Selection}
 */
export function selectRust(changed, sources, { maxFiles, metadata, root = ROOT, versionOnly = false, read }) {
  if (changed.length === 0) return { mode: "none", reason: "no changed files", items: [] };
  const shared = sharedEscalation(changed, maxFiles);
  if (shared) return allOf([shared]);
  if (versionOnly) {
    return { mode: "none", reason: "version-only change; native smoke still builds and boots the binary", items: [] };
  }

  /** @type {string[]} */
  const reasons = [];
  /** Changed file -> the files whose package it touches. */
  const touching = [];
  /** Modified .rs files proven to edit only comments. */
  const commentOnly = [];
  for (const f of changed) {
    if (SELECTION_INPUTS.has(f)) { reasons.push(`CI test-selection change: ${f}`); continue; }
    if (isWorkspaceWide(f)) { reasons.push(`workspace-wide Cargo change: ${f}`); continue; }
    if (f.startsWith(`${CRATE_ROOT}/`)) {
      if (read && f.endsWith(".rs") && provenCommentOnly(f, sources, read)) commentOnly.push(f);
      else touching.push(f);
      // A data file under the app crate's directory (a test fixture, an
      // icon) can be read by another crate's tests through a relative
      // path: the platform crate's crop and thumbnail tests read
      // src-tauri/test_support/fixtures/ and src-tauri/tests/fixtures/ (#2027).
      if (!f.endsWith(".rs")) touching.push(...namingSources(f, sources));
      continue;
    }
    if (/\.rs$|(^|\/)Cargo\.(toml|lock)$/.test(f)) { reasons.push(`Rust file outside ${CRATE_ROOT}/: ${f}`); continue; }
    touching.push(...namingSources(f, sources));
  }
  if (reasons.length > 0) return allOf(reasons);
  if (touching.length === 0) {
    const proven = commentOnly.length > 0 ? ` (comment-only: ${commentOnly.join(", ")})` : "";
    return { mode: "none", reason: `none of ${changed.length} changed file(s) feeds a Rust crate${proven}`, items: [] };
  }

  const graph = crateGraph(metadata(), root);
  /** @type {Set<string>} */
  const touched = new Set();
  for (const f of touching) {
    const owner = owningPackage(f, graph.packages);
    if (!owner) return allOf([`changed file belongs to no known crate: ${f}`]);
    touched.add(owner.id);
  }
  const affected = new Set(touched);
  const queue = [...touched];
  while (queue.length > 0) {
    for (const parent of graph.dependents.get(/** @type {string} */ (queue.pop())) ?? []) {
      if (!affected.has(parent)) { affected.add(parent); queue.push(parent); }
    }
  }
  const byId = new Map(graph.packages.map((p) => [p.id, p.name]));
  const touchedNames = [...touched].map((id) => byId.get(id)).sort().join(", ");
  const tested = graph.members.filter((id) => affected.has(id));
  if (tested.length === 0) return { mode: "none", reason: `changed crate(s) ${touchedNames} have no dependent workspace member`, items: [] };
  if (tested.length === graph.members.length) {
    return allOf([`changed crate(s) ${touchedNames} affect every workspace member`]);
  }
  const items = tested.map((id) => /** @type {string} */ (byId.get(id))).sort();
  return { mode: "selected", reason: `changed crate(s) ${touchedNames} and their dependents`, items };
}

/**
 * Whether a modified .rs file only edits comments: both sides exist, no Rust
 * source names it in a string literal (include_str!, #[path]), and
 * commentOnlyEdit proves it.
 * @param {string} f
 * @param {RustSource[]} sources
 * @param {BlobReader} read
 */
function provenCommentOnly(f, sources, read) {
  const name = baseName(f);
  if (sources.some((s) => s.content.includes(`"${name}"`) || s.content.includes(`/${name}"`))) return false;
  const was = read("base", f);
  const now = read("head", f);
  return was !== null && now !== null && commentOnlyEdit(was, now) === null;
}

function cargoMetadata() {
  const out = execFileSync(
    "cargo",
    ["metadata", "--format-version", "1", "--locked", "--manifest-path", join(ROOT, MANIFEST)],
    { cwd: ROOT, encoding: "utf8", maxBuffer: 256 * 1024 * 1024, stdio: ["ignore", "pipe", "inherit"] },
  );
  return JSON.parse(out);
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  runCli("rust-affected", (changed, maxFiles, { versionOnly, read }) =>
    selectRust(changed, loadRustSources(), { maxFiles, metadata: cargoMetadata, versionOnly, read }));
}
