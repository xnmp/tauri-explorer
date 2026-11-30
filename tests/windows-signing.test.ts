/**
 * Windows release signing switch (#1978): release.yml signs the installers
 * through SignPath only when WINDOWS_SIGNING is 1, and must never ship
 * unsigned installers silently once it is.
 */

import { spawnSync } from "node:child_process";
import { describe, expect, it } from "vitest";
import { ATTRIBUTION, REQUIRED_SETTINGS, releaseCredit, signingMode } from "../scripts/windows-signing.mjs";

const configured = Object.fromEntries(REQUIRED_SETTINGS.map((name) => [name, `value-of-${name}`]));
const script = new URL("../scripts/windows-signing.mjs", import.meta.url).pathname;

function run(args: string[], env: Record<string, string>) {
  // Only the variables under test: the runner's own environment must not leak in.
  return spawnSync(process.execPath, [script, ...args], { env: { PATH: process.env.PATH ?? "", ...env }, encoding: "utf8" });
}

describe("signingMode (#1978)", () => {
  it.each([[undefined], [""], ["0"], ["  "]])("skips signing when WINDOWS_SIGNING is %j", (flag) => {
    expect(signingMode({ WINDOWS_SIGNING: flag })).toEqual({ mode: "skip" });
  });

  it("skips even with SignPath configured, so credentials alone never switch it on", () => {
    expect(signingMode({ ...configured })).toEqual({ mode: "skip" });
  });

  it("signs when switched on and every setting is present", () => {
    expect(signingMode({ ...configured, WINDOWS_SIGNING: "1" })).toEqual({ mode: "sign" });
  });

  it("fails closed, naming each missing or blank setting", () => {
    const env = { ...configured, WINDOWS_SIGNING: "1", SIGNPATH_API_TOKEN: "", SIGNPATH_PROJECT_SLUG: "   " };
    delete (env as Record<string, string | undefined>).SIGNPATH_ORGANIZATION_ID;
    expect(() => signingMode(env)).toThrow(
      /SIGNPATH_API_TOKEN, SIGNPATH_ORGANIZATION_ID, SIGNPATH_PROJECT_SLUG$/,
    );
  });

  it.each([["true"], ["yes"], ["2"]])("rejects the ambiguous switch value %j", (flag) => {
    expect(() => signingMode({ ...configured, WINDOWS_SIGNING: flag })).toThrow(/must be 1, 0 or unset/);
  });
});

describe("releaseCredit (#1978)", () => {
  it.each([["1"], [" 1 "]])("credits SignPath whenever signingMode would sign (%j)", (flag) => {
    expect(signingMode({ ...configured, WINDOWS_SIGNING: flag }).mode).toBe("sign");
    expect(releaseCredit({ WINDOWS_SIGNING: flag })).toBe(`\n---\n\n${ATTRIBUTION}\n`);
  });

  it.each([[undefined], [""], ["0"]])("adds nothing to unsigned releases (%j)", (flag) => {
    expect(releaseCredit({ WINDOWS_SIGNING: flag })).toBe("");
  });
});

describe("windows-signing.mjs CLI (#1978)", () => {
  it("writes a GITHUB_OUTPUT line and warns when unsigned", () => {
    const result = run(["mode"], {});
    expect(result.status).toBe(0);
    expect(result.stdout).toBe("mode=skip\n");
    expect(result.stderr).toContain("::warning::");
  });

  it("writes mode=sign when configured", () => {
    const result = run(["mode"], { ...configured, WINDOWS_SIGNING: "1" });
    expect(result.status).toBe(0);
    expect(result.stdout).toBe("mode=sign\n");
  });

  it("exits non-zero with a workflow error, and no output line, when misconfigured", () => {
    const result = run(["mode"], { WINDOWS_SIGNING: "1" });
    expect(result.status).toBe(1);
    expect(result.stdout).toBe("");
    expect(result.stderr).toMatch(/^::error::.*SIGNPATH_API_TOKEN/);
  });

  it("prints SignPath Foundation's required credit verbatim", () => {
    const result = run(["attribution"], {});
    expect(result.status).toBe(0);
    expect(result.stdout).toBe(`${ATTRIBUTION}\n`);
    // signpath.org/terms: the exact sentence, with or without its links.
    const plain = result.stdout.replace(/\[([^\]]+)\]\([^)]+\)/g, "$1");
    expect(plain).toContain("Free code signing provided by SignPath.io, certificate by SignPath Foundation.");
    expect(plain).toContain("Code signing policy");
  });

  it("prints the release-notes credit only when signing is on", () => {
    expect(run(["credit"], { WINDOWS_SIGNING: "1" }).stdout).toBe(`\n---\n\n${ATTRIBUTION}\n`);
    expect(run(["credit"], {}).stdout).toBe("");
  });

  it("rejects an unknown command", () => {
    expect(run(["sign"], {}).status).toBe(2);
  });
});
