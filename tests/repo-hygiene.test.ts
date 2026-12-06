import { execFileSync, spawnSync } from "node:child_process";
import { builtinModules } from "node:module";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const readRepositoryFile = (path: string) =>
  readFileSync(new URL(`../${path}`, import.meta.url), "utf8");

describe("public repository hygiene", () => {
  it("groups routine Dependabot updates once per configured ecosystem", () => {
    const dependabot = readRepositoryFile(".github/dependabot.yml");
    const updates = dependabot.split(/^  - package-ecosystem: /m).slice(1);

    for (const ecosystem of ["bun", "cargo", "github-actions"]) {
      const update = updates.find((entry) => entry.startsWith(`"${ecosystem}"`));

      expect(update).toMatch(
        /groups:\n      routine-dependencies:\n        patterns:\n          - "\*"/,
      );
    }
  });

  it("uses Dependabot's bun ecosystem, which reads bun.lock (#1479)", () => {
    const dependabot = readRepositoryFile(".github/dependabot.yml");

    expect(dependabot).toMatch(/^  - package-ecosystem: "bun"\n    directory: "\/"$/m);
    expect(dependabot).not.toMatch(/package-ecosystem: "npm"/);
  });

  it("keeps zip major bumps out of the cargo Dependabot job, which renames its bzip2 feature (#1497)", () => {
    const dependabot = readRepositoryFile(".github/dependabot.yml");
    const cargo = dependabot
      .split(/^  - package-ecosystem: /m)
      .find((entry) => entry.startsWith('"cargo"'));

    expect(cargo).toMatch(
      /ignore:\n(?:\s*#.*\n)*\s*- dependency-name: "zip"\n\s*update-types: \["version-update:semver-major"\]/,
    );
    expect(readRepositoryFile("src-tauri/crates/explorer-platform/Cargo.toml")).toMatch(/^zip = \{ version = "2",.*"bzip2"/m);
  });

  it("declares build scripts for vendored crates with links, so manifest-only Dependabot can parse them (#1479)", () => {
    const vendorRoot = new URL("../src-tauri/vendor/", import.meta.url);
    const manifests = readdirSync(vendorRoot, { withFileTypes: true })
      .filter((entry) => entry.isDirectory())
      .map((entry) => `src-tauri/vendor/${entry.name}/Cargo.toml`)
      .filter((path) => existsSync(new URL(`../${path}`, import.meta.url)));
    const linking = manifests.filter((path) =>
      /^links\s*=/m.test(readRepositoryFile(path)),
    );

    expect(linking).toContain("src-tauri/vendor/explorer-avif/Cargo.toml");
    for (const path of linking) {
      expect(readRepositoryFile(path), path).toMatch(/^build\s*=\s*"build\.rs"$/m);
    }
  });

  it("keeps committed visual proof eligible for review", () => {
    const projectRoot = new URL("../", import.meta.url);
    const result = spawnSync(
      "git",
      ["check-ignore", "--quiet", "--no-index", "evidence/ac-proof.png"],
      { cwd: projectRoot, stdio: "ignore" },
    );

    expect(result.status).toBe(1);
  });

  it("installs CI dependencies from the committed lockfile (#1597)", () => {
    const sources = execFileSync(
      "git",
      ["ls-files", ".github/workflows/*.yml", ".github/actions/*.yml"],
      { cwd: new URL("../", import.meta.url), encoding: "utf8" },
    ).trim().split("\n");
    const unfrozen = sources.flatMap((path) =>
      readRepositoryFile(path)
        .split("\n")
        .filter((line) => /\bbun install\b/.test(line) && !/--frozen-lockfile/.test(line))
        .map((line) => `${path}: ${line.trim()}`),
    );

    expect(unfrozen).toEqual([]);
  });

  it("declares every package that test, e2e and script sources import (#1597)", () => {
    const pkg = JSON.parse(readRepositoryFile("package.json"));
    const declared = new Set([
      ...Object.keys(pkg.dependencies ?? {}),
      ...Object.keys(pkg.devDependencies ?? {}),
    ]);
    const sources = execFileSync(
      "git",
      ["ls-files", "tests/*.ts", "e2e/*.ts", "e2e-tauri/*.ts", "e2e-sweep/*.ts", "scripts/*.mjs", "scripts/*.ts", "*.config.ts"],
      { cwd: new URL("../", import.meta.url), encoding: "utf8" },
    ).trim().split("\n");
    const bare = /(?:^|\n)\s*(?:import|export)\s[^;]*?from\s+["']([^"'./$][^"']*)["']|import\(\s*["']([^"'./$][^"']*)["']\s*\)/g;
    const undeclared = new Set<string>();
    for (const path of sources) {
      for (const match of readRepositoryFile(path).matchAll(bare)) {
        const specifier = match[1] ?? match[2];
        if (specifier.startsWith("node:") || builtinModules.includes(specifier.split("/")[0])) continue;
        const parts = specifier.split("/");
        const name = specifier.startsWith("@") ? parts.slice(0, 2).join("/") : parts[0];
        if (!declared.has(name)) undeclared.add(`${name} (${path})`);
      }
    }

    expect([...undeclared]).toEqual([]);
  });
});
