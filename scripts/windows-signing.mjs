#!/usr/bin/env node
// windows-signing.mjs — decide whether a release signs its Windows installers
// through SignPath Foundation, and the attribution its release notes carry
// (#1978, docs/windows-signing.md).
//
// Usage:  node scripts/windows-signing.mjs mode         (prints mode=sign|skip)
//         node scripts/windows-signing.mjs credit       (release-notes credit, or nothing)
//         node scripts/windows-signing.mjs attribution  (prints the credit)
//
// release.yml's Windows build runs `mode` before `cargo tauri build` and
// appends its line to $GITHUB_OUTPUT; the release job appends `credit` to the
// release notes. The repository variable WINDOWS_SIGNING is the
// switch: unset or "0" releases unsigned installers, as before SignPath
// approved the project; "1" signs them and fails closed when any SignPath
// setting is missing, so a misconfigured release never ships unsigned
// installers silently.

import { fileURLToPath } from "node:url";

/** Settings release.yml passes through from the repository's secrets/vars. */
export const REQUIRED_SETTINGS = [
  "SIGNPATH_API_TOKEN",
  "SIGNPATH_ORGANIZATION_ID",
  "SIGNPATH_PROJECT_SLUG",
  "SIGNPATH_SIGNING_POLICY_SLUG",
];

/**
 * The credit SignPath Foundation's terms require on every signed release
 * (https://signpath.org/terms), plus the link to this project's policy.
 */
export const ATTRIBUTION = [
  "Free code signing provided by [SignPath.io](https://signpath.io), certificate by [SignPath Foundation](https://signpath.org).",
  "[Code signing policy](https://github.com/xnmp/tauri-explorer/blob/main/docs/code-signing-policy.md)",
].join(" ");

/**
 * @param {Record<string, string | undefined>} env
 * @returns {{ mode: "sign" | "skip" }}
 * @throws {Error} when signing is switched on but cannot run as configured
 */
export function signingMode(env) {
  const flag = (env.WINDOWS_SIGNING ?? "").trim();
  if (flag === "" || flag === "0") return { mode: "skip" };
  if (flag !== "1") {
    throw new Error(`WINDOWS_SIGNING must be 1, 0 or unset; got ${JSON.stringify(flag)}`);
  }
  const missing = REQUIRED_SETTINGS.filter((name) => !(env[name] ?? "").trim());
  if (missing.length > 0) {
    throw new Error(`WINDOWS_SIGNING is 1 but these are not configured: ${missing.join(", ")}`);
  }
  return { mode: "sign" };
}

/**
 * The release-notes section for a release built with `env`: the credit when
 * WINDOWS_SIGNING switches signing on, otherwise nothing. Parses the switch
 * exactly as signingMode does, so a release that signed always credits it.
 * @param {Record<string, string | undefined>} env
 * @returns {string}
 */
export function releaseCredit(env) {
  return (env.WINDOWS_SIGNING ?? "").trim() === "1" ? `\n---\n\n${ATTRIBUTION}\n` : "";
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const command = process.argv[2];
  if (command === "credit") {
    process.stdout.write(releaseCredit(process.env));
  } else if (command === "attribution") {
    process.stdout.write(`${ATTRIBUTION}\n`);
  } else if (command === "mode") {
    try {
      const { mode } = signingMode(process.env);
      if (mode === "skip") {
        console.error("::warning::Windows installers are unsigned: WINDOWS_SIGNING is not 1 (docs/windows-signing.md)");
      }
      process.stdout.write(`mode=${mode}\n`);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      console.error(`::error::${message} (docs/windows-signing.md)`);
      process.exit(1);
    }
  } else {
    console.error("Usage: node scripts/windows-signing.mjs mode|credit|attribution");
    process.exit(2);
  }
}
