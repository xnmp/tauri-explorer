#!/usr/bin/env node
/**
 * CI purity guard for the shell-agnostic crates `explorer-core` (#2007) and
 * `explorer-platform` (#2022).
 *
 * Ensures neither pulls in Tauri, Wry, Tao, GTK/WebKitGTK, WebView2, or GPUI
 * dependencies so both stay UI-agnostic and usable from any shell.
 */
import { execFileSync } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const MANIFEST = path.join(REPO_ROOT, "src-tauri/crates/explorer-gpui/Cargo.toml");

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
  "gpui-pre",
  "gpui-kit",
]);

const PURE_CRATES = ["explorer-core", "explorer-platform"];

let failed = false;
for (const crate of PURE_CRATES) {
  const output = execFileSync(
    "cargo",
    ["tree", "--manifest-path", MANIFEST, "-p", crate, "--target", "all", "--prefix", "none", "--format", "{p}"],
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
    failed = true;
    console.error(`FAIL: ${crate} depends on forbidden UI/WebView crate(s):`);
    for (const v of violations) console.error(`  ${v}`);
  } else {
    console.log(`PASS: ${crate} dependency tree is free of Tauri/WebView/UI crates.`);
  }
}

if (failed) process.exit(1);
