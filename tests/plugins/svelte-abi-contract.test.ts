// Plugin Svelte ABI contract (#1597 "Svelte ABI string is duplicated").
// Precompiled packages call svelte/internal/client, so the host accepts only
// packages built against the Svelte it bundles. The version lived as three
// hand-copied literals; a dependency bump that changed only package.json
// would leave the host advertising and admitting the old runtime's ABI.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { SVELTE_ABI } from "$lib/plugins/svelte-abi";

const read = (path: string) => readFileSync(new URL(`../../${path}`, import.meta.url), "utf8");

describe("plugin Svelte ABI", () => {
  const pin: string = JSON.parse(read("package.json")).devDependencies.svelte;

  it("pins svelte exactly, since the ABI admits a single release", () => {
    expect(pin).toMatch(/^\d+\.\d+\.\d+$/);
  });

  it("matches the svelte version the frontend bundles", () => {
    expect(SVELTE_ABI).toBe(pin);
  });

  it("matches the native package validator", () => {
    const rust = read("src-tauri/crates/explorer-platform/src/installed_plugins/package.rs");
    const match = rust.match(/const SVELTE_VERSION: &str = "([^"]+)";/);
    expect(match?.[1]).toBe(pin);
  });

  it("has a single frontend definition", () => {
    for (const path of ["src/lib/plugins/installed.ts", "src/lib/plugins/runtime-sdk.ts"]) {
      expect(read(path)).not.toMatch(/SVELTE_ABI\s*=\s*"/);
    }
  });
});
