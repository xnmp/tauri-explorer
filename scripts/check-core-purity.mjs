#!/usr/bin/env node
/**
 * CI purity guard for `crates/explorer-core` (#2007).
 *
 * Ensures `explorer-core` never pulls in Tauri, Wry, Tao, GTK/WebKitGTK,
 * WebView2, or GPUI dependencies so it remains a pure, UI-agnostic Rust engine.
 */
import { execFileSync } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const MANIFEST = path.join(REPO_ROOT, "src-tauri/Cargo.toml");

const FORBIDDEN = new Set([
  "tauri",
  "tauri-runtime",
  "tauri-runtime-wry",
  "wry",
  "tao",
  "gtk",
  "gtk-sys",
  "gdk",
  "gdk-sys",
  "webkit2gtk",
  "webkit2gtk-sys",
  "webview2-com",
  "gpui",
]);

const output = execFileSync(
  "cargo",
  ["tree", "--manifest-path", MANIFEST, "-p", "explorer-core", "--prefix", "none", "--format", "{p}"],
  { cwd: REPO_ROOT, encoding: "utf8", maxBuffer: 16 * 1024 * 1024 },
);

const violations = [];
for (const line of output.split("\n")) {
  const pkg = line.trim().split(/\s+/)[0];
  if (pkg && FORBIDDEN.has(pkg)) {
    violations.push(line.trim());
  }
}

if (violations.length > 0) {
  console.error("FAIL: explorer-core depends on forbidden UI/WebView crate(s):");
  for (const v of violations) console.error(`  ${v}`);
  process.exit(1);
}

console.log("PASS: explorer-core dependency tree is free of Tauri/WebView/UI crates.");
