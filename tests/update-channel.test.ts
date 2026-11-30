/**
 * Version reset (#1783): 1.x installs compare plain versions against
 * `releases/latest`, so every release (GitHub "Latest", #1972) carries the
 * v1.28.2 bridge's own `latest.json`, while the bridge and later builds follow
 * the update-channel manifest in release order.
 */

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { parse } from "yaml";
import {
  BRIDGE_TAG,
  CHANNEL_TAG,
  bridgeManifestProblem,
  channelProblem,
  isReleasedAfter,
} from "../scripts/update-channel.mjs";

describe("release order (mirrors release_order.rs)", () => {
  // One vector file serves both implementations (#1803): release_order.rs's
  // `shared_release_order_vectors` test reads the same file.
  const vectors = JSON.parse(
    readFileSync(new URL("../src-tauri/test_support/release-order-vectors.json", import.meta.url), "utf8"),
  ) as [string, string, boolean][];

  it("has a vector for each era boundary, pre-releases, equal and v-prefixed versions", () => {
    expect(vectors.length).toBeGreaterThan(30);
    for (const vector of vectors) {
      expect(vector).toEqual([expect.any(String), expect.any(String), expect.any(Boolean)]);
    }
    expect(vectors.some(([c, i]) => c.startsWith("v") || i.startsWith("v"))).toBe(true);
    expect(vectors.some(([c, i]) => c.includes("-") || i.includes("-"))).toBe(true);
  });

  it.each(vectors)("isReleasedAfter(%j, %j) is %j", (candidate, current, expected) => {
    expect(isReleasedAfter(candidate, current)).toBe(expected);
  });

  it("rejects anything but SemVer", () => {
    expect(() => isReleasedAfter("latest", "0.28.0")).toThrow(/SemVer/);
    expect(() => isReleasedAfter("0.28", "0.28.0")).toThrow(/SemVer/);
  });
});

describe("bridge manifest", () => {
  const repo = "xnmp/tauri-explorer";
  const base = `https://github.com/${repo}/releases/download/v1.28.2/`;
  const bridge = {
    version: "1.28.2",
    notes: "the last 1.x release",
    pub_date: "2026-11-18T12:48:41.014Z",
    platforms: {
      "linux-x86_64-appimage": { signature: "sig-a", url: `${base}tauri-explorer_1.28.2_amd64.AppImage` },
      "windows-x86_64-nsis": { signature: "sig-w", url: `${base}tauri-explorer_1.28.2_x64-setup.exe` },
    },
  };
  const withPlatform = (entry: unknown) => ({ ...bridge, platforms: { ...bridge.platforms, "darwin-aarch64-app": entry } });

  it("accepts the bridge's own manifest", () => {
    expect(BRIDGE_TAG).toBe("v1.28.2");
    expect(bridgeManifestProblem(bridge, repo)).toBeNull();
  });

  it("refuses a manifest for any other version, which 1.x installs would misorder", () => {
    // The newest release's own manifest: plain order puts 0.36.0 below every 1.x install.
    expect(bridgeManifestProblem({ ...bridge, version: "0.36.0" }, repo)).toMatch(/"0.36.0", not 1.28.2/);
    expect(bridgeManifestProblem({ ...bridge, version: "v1.28.2" }, repo)).toMatch(/not 1.28.2/);
    expect(bridgeManifestProblem({ ...bridge, version: undefined }, repo)).toMatch(/undefined, not 1.28.2/);
  });

  it("refuses platforms served from anywhere but the bridge release", () => {
    const elsewhere = { signature: "s", url: `https://github.com/${repo}/releases/download/v0.36.0/x.app.tar.gz` };
    expect(bridgeManifestProblem(withPlatform(elsewhere), repo)).toMatch(/darwin-aarch64-app is not served from/);
    expect(bridgeManifestProblem(withPlatform({ signature: "s", url: base }), repo)).toMatch(/not served/);
    expect(bridgeManifestProblem(withPlatform({ signature: "s" }), repo)).toMatch(/not served/);
    expect(bridgeManifestProblem(bridge, "someone/fork")).toMatch(/not served from https:\/\/github.com\/someone\/fork/);
    expect(bridgeManifestProblem(withPlatform(null), repo)).toMatch(/not served/);
  });

  it("refuses unsigned platforms and malformed manifests", () => {
    expect(bridgeManifestProblem(withPlatform({ signature: "", url: `${base}a.dmg` }), repo)).toMatch(/no signature/);
    expect(bridgeManifestProblem(withPlatform({ url: `${base}a.dmg` }), repo)).toMatch(/no signature/);
    expect(bridgeManifestProblem({ ...bridge, platforms: {} }, repo)).toMatch(/no platforms/);
    expect(bridgeManifestProblem({ ...bridge, platforms: undefined }, repo)).toMatch(/no platforms/);
    expect(bridgeManifestProblem(null, repo)).toMatch(/not an object/);
    expect(bridgeManifestProblem("1.28.2", repo)).toMatch(/not an object/);
  });
});

describe("update channel", () => {
  it("accepts the first manifest and every later release", () => {
    expect(channelProblem("v1.28.2", undefined)).toBeNull();
    expect(channelProblem("v0.28.0", { version: "1.28.2" })).toBeNull();
    expect(channelProblem("v0.28.1", { version: "0.28.0" })).toBeNull();
  });

  it("allows the same release again, for a re-run after a failed upload", () => {
    expect(channelProblem("v0.28.0", { version: "0.28.0" })).toBeNull();
  });

  it("refuses to move the channel back, or to carry a pre-release", () => {
    expect(channelProblem("v1.28.3", { version: "0.28.0" })).toMatch(/not released after the channel's 0.28.0/);
    expect(channelProblem("v0.28.0", { version: "0.28.1" })).toMatch(/not released after/);
    expect(channelProblem("v0.28.0", {})).toMatch(/no version/);
    expect(channelProblem("v0.29.0-rc.1", { version: "0.28.0" })).toMatch(/pre-release/);
    expect(channelProblem("v0.29.0-rc.1", undefined)).toMatch(/pre-release/);
  });
});

describe("release.yml", () => {
  const release = parse(readFileSync(new URL("../.github/workflows/release.yml", import.meta.url), "utf8"));
  const steps: { name?: string; run?: string }[] = release.jobs.release.steps;
  const run = (name: string) => {
    const step = steps.find((s) => s.name === name);
    expect(step, name).toBeDefined();
    return step?.run ?? "";
  };

  it("runs one release at a time", () => {
    expect(release.concurrency).toEqual({ group: "release", "cancel-in-progress": false });
  });

  it("checks the channel before publishing anything, and uploads to it last", () => {
    const names = steps.map((s) => s.name);
    const check = names.indexOf("Check the update channel");
    expect(check).toBeGreaterThan(-1);
    expect(check).toBeLessThan(names.indexOf("Create release"));
    expect(names.indexOf("Publish to the update channel")).toBe(names.length - 1);
    const checkRun = run("Check the update channel");
    expect(checkRun).toContain(`channel=${CHANNEL_TAG}`);
    expect(checkRun).toMatch(/gh release create "\$channel" --prerelease --latest=false/);
    expect(checkRun).toMatch(/update-channel\.mjs check --version "\$VERSION"/);
    expect(run("Publish to the update channel")).toBe(`gh release upload ${CHANNEL_TAG} latest-alpha.json --clobber`);
  });

  it("marks every release Latest and gives it the verified bridge manifest as latest.json", () => {
    const step = steps.find((s) => s.name === "Create release") as { env?: Record<string, string> } | undefined;
    expect(step?.env?.BRIDGE_TAG).toBe(BRIDGE_TAG);
    const create = run("Create release");
    const download = create.indexOf('gh release download "$BRIDGE_TAG" --pattern latest.json --output latest.json');
    const verify = create.indexOf('update-channel.mjs bridge --manifest latest.json --repo "$GITHUB_REPOSITORY"');
    expect(download).toBeGreaterThan(-1);
    expect(verify).toBeGreaterThan(download);
    expect(create.indexOf("assets+=(latest.json)")).toBeGreaterThan(verify);
    expect(create.indexOf('gh release create "$VERSION"')).toBeGreaterThan(verify);
    expect(create).toMatch(/--latest \\\n/);
    expect(create).not.toMatch(/--latest=/);
    // The newest release's own manifest must never reach old installs as latest.json.
    expect(create).not.toMatch(/cp latest-alpha\.json latest\.json/);
    expect(create).toContain("assets+=(latest-alpha.json)");
  });

  it("lets a re-run continue past an already published release", () => {
    const create = run("Create release");
    expect(create.indexOf('gh release view "$VERSION"')).toBeLessThan(create.indexOf('gh release create "$VERSION"'));
    expect(create).toMatch(/already published[^\n]*\n\s*exit 0/);
  });

  it("matches the endpoint installed apps read", () => {
    const config = JSON.parse(readFileSync(new URL("../src-tauri/tauri.conf.json", import.meta.url), "utf8"));
    expect(config.plugins.updater.endpoints).toEqual([
      `https://github.com/xnmp/tauri-explorer/releases/download/${CHANNEL_TAG}/latest-alpha.json`,
    ]);
  });
});
