/**
 * APT and RPM repositories (#2001). A package that registers a repository it
 * cannot verify breaks `apt update` for everyone who installs it, so the
 * release must refuse a missing or wrong key. Installing and upgrading through
 * real apt and dnf is scripts/test-linux-repos.sh (linux-repos.yml).
 */

import { execFileSync, spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { parse } from "yaml";

const repoFile = (path: string) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");
const hasGpg = process.platform === "linux" && spawnSync("gpg", ["--version"]).status === 0;

describe.runIf(hasGpg)("linux-repos.sh", () => {
  let sandbox: string;
  let key: { fingerprint: string; secret: string };
  let locked: typeof key;
  const exported = () => join(sandbox, "packaging/linux-repos/keys/tauri-explorer.gpg");

  const run = (args: string[], env: Record<string, string>) =>
    spawnSync("bash", [join(sandbox, "scripts/linux-repos.sh"), ...args], {
      encoding: "utf8",
      env: { PATH: process.env.PATH ?? "", HOME: sandbox, ...env } as unknown as NodeJS.ProcessEnv,
    });

  beforeAll(() => {
    sandbox = mkdtempSync(join(tmpdir(), "linux-repos-"));
    mkdirSync(join(sandbox, "scripts"));
    copyFileSync(new URL("../scripts/linux-repos.sh", import.meta.url), join(sandbox, "scripts/linux-repos.sh"));
    const home = join(sandbox, "gnupg");
    mkdirSync(home, { mode: 0o700 });
    const gpg = (...args: string[]) =>
      execFileSync("gpg", ["--homedir", home, "--batch", "--quiet", ...args], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
    const newKey = (name: string, passphrase: string) => {
      const unlock = ["--pinentry-mode", "loopback", "--passphrase", passphrase];
      gpg(...unlock, "--quick-generate-key", name, "ed25519", "sign", "never");
      const fingerprint = /^fpr:+([0-9A-F]{40}):/m.exec(gpg("--with-colons", "--list-secret-keys", name))![1];
      return { fingerprint, secret: gpg(...unlock, "--armor", "--export-secret-keys", name) };
    };
    key = newKey("Test", "");
    locked = newKey("Locked", "passphrase");
    spawnSync("gpgconf", ["--homedir", home, "--kill", "all"]);
  });
  afterAll(() => rmSync(sandbox, { recursive: true, force: true }));

  it("skips, with a warning, while no key is configured", () => {
    const result = run(["prepare"], {});
    expect(result.status).toBe(0);
    expect(result.stdout).toBe("mode=skip\n");
    expect(result.stderr).toContain("::warning::");
    expect(existsSync(exported())).toBe(false);
  });

  it.each([
    ["the secret is missing", () => ({ LINUX_REPO_KEY: key.fingerprint }), /LINUX_REPO_PRIVATE_KEY is not/],
    ["the secret is another key", () => ({ LINUX_REPO_KEY: "A".repeat(40), LINUX_REPO_PRIVATE_KEY: key.secret }), /not the key/],
    ["the secret is not a key", () => ({ LINUX_REPO_KEY: key.fingerprint, LINUX_REPO_PRIVATE_KEY: "nonsense" }), /not a usable key/],
    ["the key needs a passphrase", () => ({ LINUX_REPO_KEY: locked.fingerprint, LINUX_REPO_PRIVATE_KEY: locked.secret }), /cannot sign/],
    ["the fingerprint is a short id", () => ({ LINUX_REPO_KEY: key.fingerprint.slice(-16), LINUX_REPO_PRIVATE_KEY: key.secret }), /40-digit/],
  ])("fails the release when %s", (_label, env, message) => {
    const result = run(["prepare"], env());
    expect(result.status).toBe(1);
    expect(result.stdout).not.toContain("mode=");
    expect(result.stderr).toMatch(message);
    expect(existsSync(exported())).toBe(false);
  });

  it("exports only the public half for the packages to carry", () => {
    const result = run(["prepare"], { LINUX_REPO_KEY: key.fingerprint, LINUX_REPO_PRIVATE_KEY: key.secret });
    expect(result.status).toBe(0);
    expect(result.stdout).toBe("mode=publish\n");
    const packets = execFileSync("gpg", ["--batch", "--list-packets", exported()], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
    expect(packets).toContain(":public key packet:");
    expect(packets).not.toContain("secret key packet");
  });

  it("never builds a repository without a key", () => {
    const result = run(["build", "a.deb", "a.rpm", join(sandbox, "site")], {});
    expect(result.status).toBe(1);
    expect(existsSync(join(sandbox, "site"))).toBe(false);
  });
});

describe("package configuration", () => {
  const { deb, rpm } = JSON.parse(repoFile("src-tauri/tauri.linux-repos.conf.json")).bundle.linux;
  const script = (path: string) => repoFile(path.replace(/^\.\.\//, ""));

  it("installs the key where each registered repository looks for it", () => {
    expect(script(deb.postInstallScript)).toContain(`Signed-By: ${Object.keys(deb.files)[0]}\n`);
    expect(script(rpm.postInstallScript)).toContain(`gpgkey=file://${Object.keys(rpm.files)[0]}\n`);
  });

  it("removes what it registered, and the update notice looks for the same files", () => {
    const detector = repoFile("src-tauri/crates/explorer-platform/src/update_check/system_updater.rs");
    for (const [scripts, path] of [
      [deb, "/etc/apt/sources.list.d/tauri-explorer.sources"],
      [rpm, "/etc/yum.repos.d/tauri-explorer.repo"],
    ] as const) {
      expect(script(scripts.postInstallScript)).toContain(`=${path}\n`);
      expect(script(scripts.postRemoveScript)).toContain(`rm -f ${path}`);
      expect(detector).toContain(`"${path}"`);
    }
  });
});

describe("release.yml", () => {
  const { jobs } = parse(repoFile(".github/workflows/release.yml"));

  it("publishes a repository exactly when packages register one", () => {
    expect(jobs["linux-repos"].if).toBe("vars.LINUX_REPO_KEY != ''");
    expect(jobs["linux-repos"].needs).toContain("release");
    const build = jobs.build.steps.find((s: { name?: string }) => s.name === "Build Tauri app").run as string;
    expect(build).toMatch(/if \[\[ \$LINUX_REPOS == publish \]\]; then\n\s+configs\+=\(--config src-tauri\/tauri\.linux-repos\.conf\.json\)/);
  });
});
