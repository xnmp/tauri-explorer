#!/usr/bin/env node
// update-channel.mjs — where each release's updater manifest goes (#1783).
//
// Versions reset from 1.28 to the 0.28 alpha line. Installs from 1.28.1 and
// earlier compare plain versions against `releases/latest` (the self-update
// `latest.json`, and the GitHub API for the notify-only notice), so they can
// never see an alpha release. Two rules keep every install moving:
//
//   GitHub "Latest"  every release, so the repo page names the newest one
//                    (#1972). Each also carries the v1.28.2 bridge's own
//                    `latest.json`, unchanged: old self-updating installs
//                    read it there and update to the bridge. Old notify-only
//                    installs see a lower plain version and show no notice.
//   update-channel   a prerelease that is never "Latest", whose
//                    `latest-alpha.json` asset always describes the newest
//                    release. The bridge and every later build read only it
//                    (tauri.conf.json `plugins.updater.endpoints`, and
//                    update_check.rs for the notice), ordering releases with
//                    src-tauri/crates/explorer-platform/src/update_check/
//                    release_order.rs, mirrored here by `isReleasedAfter`.
//
// Usage (release.yml):
//   node scripts/update-channel.mjs bridge --manifest <latest.json> --repo <owner/name>
//     fails unless <latest.json> is the bridge's signed manifest: version
//     1.28.2, every platform served from the bridge release.
//   node scripts/update-channel.mjs check --version <version> [--channel <latest-alpha.json>]
//     fails unless <version> is the channel's current release or one released
//     after it, and is not a pre-release.

import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

export const CHANNEL_TAG = "update-channel";

/** The last 1.x release: the first that follows the update channel. */
export const BRIDGE_TAG = "v1.28.2";

/** The first minor of the alpha line, and the last minor of the 1.x line. */
const RESET_MINOR = 28;

/** @param {string} version */
function parse(version) {
  const match = /^v?(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$/.exec(version);
  if (!match) throw new Error(`Not a SemVer version: ${version}`);
  return { numbers: [Number(match[1]), Number(match[2]), Number(match[3])], pre: match[4] };
}

/** @param {number[]} numbers */
function era([major, minor]) {
  if (major === 0 && minor < RESET_MINOR) return 0;
  if (major === 1 && minor <= RESET_MINOR) return 1;
  return 2;
}

/**
 * Whether `candidate` was released after `current` (release_order.rs): era
 * first (0.0–0.27, 1.0–1.28, then 0.28 onwards), then version order, with a
 * pre-release before its release.
 * @param {string} candidate
 * @param {string} current
 */
export function isReleasedAfter(candidate, current) {
  const c = parse(candidate);
  const i = parse(current);
  if (era(c.numbers) !== era(i.numbers)) return era(c.numbers) > era(i.numbers);
  for (let at = 0; at < 3; at++) {
    if (c.numbers[at] !== i.numbers[at]) return c.numbers[at] > i.numbers[at];
  }
  return c.pre === undefined && i.pre !== undefined;
}

/**
 * Why `manifest` is not the bridge's updater manifest for `repo`, or null.
 * Every release republishes it as `latest.json`, so a 1.x install that reads
 * `releases/latest` is offered the bridge and nothing else.
 * @param {unknown} manifest
 * @param {string} repo `owner/name`
 */
export function bridgeManifestProblem(manifest, repo) {
  if (typeof manifest !== "object" || manifest === null) return "the manifest is not an object";
  const { version, platforms } = /** @type {{ version?: unknown, platforms?: unknown }} */ (manifest);
  const bridge = BRIDGE_TAG.replace(/^v/, "");
  if (version !== bridge) return `the manifest's version is ${JSON.stringify(version)}, not ${bridge}`;
  if (typeof platforms !== "object" || platforms === null || Object.keys(platforms).length === 0) {
    return "the manifest has no platforms";
  }
  const base = `https://github.com/${repo}/releases/download/${BRIDGE_TAG}/`;
  for (const [key, entry] of Object.entries(platforms)) {
    const { url, signature } = entry ?? {};
    if (typeof url !== "string" || !url.startsWith(base) || url.length === base.length) {
      return `${key} is not served from ${base}`;
    }
    if (typeof signature !== "string" || signature.length === 0) return `${key} has no signature`;
  }
  return null;
}

/**
 * Why `version` must not replace the channel manifest, or null. Release
 * order must not go back; the same release again is allowed.
 * @param {string} version
 * @param {{ version?: unknown } | undefined} channel the current `latest-alpha.json`, if any
 */
export function channelProblem(version, channel) {
  // Every install follows the one channel, so a pre-release would reach all of them.
  if (parse(version).pre !== undefined) return `${version} is a pre-release; the update channel has no pre-releases`;
  if (channel === undefined) return null;
  if (typeof channel?.version !== "string") return "the channel manifest has no version";
  // The same release again is a re-run after a failed upload.
  if (channel.version === version.replace(/^v/, "")) return null;
  return isReleasedAfter(version, channel.version)
    ? null
    : `${version} was not released after the channel's ${channel.version}`;
}

/** @param {string} name */
function arg(name) {
  const at = process.argv.indexOf(`--${name}`);
  const value = at >= 0 ? process.argv[at + 1] : undefined;
  if (!value) throw new Error(`Missing --${name}`);
  return value;
}

function main() {
  const [command] = process.argv.slice(2);
  if (command === "bridge") {
    const problem = bridgeManifestProblem(JSON.parse(readFileSync(arg("manifest"), "utf8")), arg("repo"));
    if (problem) throw new Error(`Not the ${BRIDGE_TAG} bridge manifest: ${problem}`);
    console.log(`latest.json: the ${BRIDGE_TAG} bridge manifest`);
    return;
  }
  if (command === "check") {
    const version = arg("version");
    const channel = process.argv.includes("--channel")
      ? JSON.parse(readFileSync(arg("channel"), "utf8"))
      : undefined;
    const problem = channelProblem(version, channel);
    if (problem) throw new Error(`Refusing to update ${CHANNEL_TAG}: ${problem}`);
    console.log(`${CHANNEL_TAG}: ${channel?.version ?? "(empty)"} -> ${version.replace(/^v/, "")}`);
    return;
  }
  throw new Error(`Unknown command: ${command ?? "(none)"}`);
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  try {
    main();
  } catch (error) {
    console.error(`::error::${error instanceof Error ? error.message : String(error)}`);
    process.exit(1);
  }
}
