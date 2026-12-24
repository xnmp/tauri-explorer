import picomatch from "picomatch";
import { readFileSync, readdirSync } from "node:fs";
import { dirname, join, posix, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { parse } from "yaml";

const workflows = new URL("../.github/workflows/", import.meta.url);
const load = (file: string) => parse(readFileSync(new URL(file, workflows), "utf8"));
// Non-gating suites that run on dev pushes only when their inputs change,
// plus a nightly schedule and manual dispatch (#1801).
const pathScoped = [
  "windows-installer.yml",
  "rust-platforms.yml",
  "linux-repos.yml",
  "nix.yml",
];
// The WebView shell's suites, and one that repeats others: by hand only (#2306).
const manual = [
  "macos-native-ui.yml", "macos-smoke.yml", "windows-soak.yml", "perf.yml", "native-recovery.yml", "image-crop.yml",
];

describe("CI admission policy (#1133)", () => {
  it("admits only CI, Linux native smoke and the Linux GPUI suites on pull requests", () => {
    const prWorkflows = readdirSync(workflows)
      .filter((file) => /\.ya?ml$/.test(file))
      .filter((file) => {
        const triggers = load(file).on;
        return Object.hasOwn(triggers, "pull_request") ||
          Object.hasOwn(triggers, "pull_request_target");
      });
    expect(prWorkflows.sort()).toEqual(["ci.yml", "e2e-tauri.yml", "gpui-platforms.yml", "release-gate.yml"]);
    // release-gate.yml is the lightweight pre-merge release check for PRs into main (#1367).
    expect(load("release-gate.yml").on).toEqual({ pull_request: { branches: ["main"] } });

    const ci = load("ci.yml");
    expect(ci.on.pull_request.branches).toEqual(["dev"]);
    expect(ci.on.pull_request.paths).toBeUndefined();
    expect(ci.on.pull_request["paths-ignore"]).toBeUndefined();
    expect(Object.keys(ci.jobs)).toEqual(expect.arrayContaining([
      "frontend-checks", "rust-suite", "frontend", "webkit", "rust", "code-maps",
    ]));
    // The WebView shell's browser tests never run in CI (#2324).
    expect(readFileSync(new URL("ci.yml", workflows), "utf8")).not.toMatch(/playwright|test:e2e|ci:e2e/);
    expect(ci.jobs["frontend-checks"].steps).toEqual(expect.arrayContaining([
      expect.objectContaining({ run: "bun run check" }),
      expect.objectContaining({ run: "bun run lint:arch" }),
      // Unit tests and the Rust suite run through the test-result cache (#1176).
      expect.objectContaining({ run: expect.stringContaining("test-cache.mjs run --task ci:unit") }),
    ]));
    expect(ci.jobs["rust-suite"].steps).toEqual(expect.arrayContaining([
      expect.objectContaining({ run: expect.stringContaining("test-cache.mjs run --task ci:rust") }),
    ]));
    const scripts = JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8")).scripts;
    expect(scripts["ci:unit"]).toBe("bash scripts/ci-test-unit.sh");
    expect(scripts["ci:rust"]).toBe("bash scripts/ci-test-rust.sh");
    const script = (file: string) => readFileSync(new URL(`../scripts/${file}`, import.meta.url), "utf8");
    // PRs may narrow the unit run (#1175); the full suite is still its ALL branch.
    expect(script("ci-test-unit.sh")).toContain("bun run test ;;");
    const rust = script("ci-test-rust.sh");
    expect(rust).toContain('cargo fmt --manifest-path "$manifest" --all -- --check');
    expect(rust).toContain("cargo clippy ");
    expect(rust).toContain("cargo test ");
    const native = load("e2e-tauri.yml");
    expect(native.on.pull_request.branches).toEqual(["dev"]);
    // The WebView shell is not released: its smoke does not run on dev pushes (#2306).
    expect(native.on).not.toHaveProperty("push");
    expect(Object.hasOwn(native.on, "workflow_dispatch")).toBe(true);
    // Pin the actual runner admission expression, including the full Windows
    // suite on dev and the existing scoped manual diagnostic runs.
    expect(native.jobs.smoke.strategy.matrix.os).toBe(
      "${{ fromJSON(github.event_name == 'pull_request' && '[\"ubuntu-latest\"]' || ((inputs.native_scope == 'clipboard' || inputs.native_scope == 'transfer') && '[\"windows-latest\"]' || '[\"ubuntu-latest\",\"windows-latest\"]')) }}",
    );
  });

  it("tests and packs the released app on every dev push, and only tests it on Linux for PRs", () => {
    const { on, jobs } = load("gpui-platforms.yml");
    expect(on.push.branches).toContain("dev");
    expect(on.push).not.toHaveProperty("paths");
    expect(on.pull_request.branches).toEqual(["dev"]);
    expect(jobs.rust.strategy.matrix.os).toContain(`github.event_name == 'pull_request' && '["ubuntu-latest"]'`);
    expect(jobs.package.if).toBe("github.event_name != 'pull_request'");
    // Every shard of the split suite runs, macOS' single one included (#2324).
    expect(jobs.rust.strategy.matrix.shard).toEqual([1, 2, 3]);
    expect(jobs.rust.name).toBe("rust (${{ matrix.os }}, ${{ matrix.shard }})");
    expect(jobs.rust.strategy.matrix.exclude).toEqual([
      { os: "macos-latest", shard: 2 }, { os: "macos-latest", shard: 3 },
    ]);
    expect(jobs.rust.steps.find((s: { id?: string }) => s.id === "tests").run)
      .toContain("--partition hash:${{ matrix.shard }}/${{ runner.os == 'macOS' && 1 || 3 }}");
  });

  it.each(manual)("runs %s by hand only", (file) => {
    expect(Object.keys(load(file).on)).toEqual(["workflow_dispatch"]);
  });

  it.each(pathScoped)("runs %s on dev pushes that change its inputs, nightly and on dispatch", (file) => {
    const workflow = load(file);
    expect(Object.keys(workflow.on.push).sort()).toEqual(["branches", "paths"]);
    expect(workflow.on.push.branches).toEqual(["dev"]);
    expect(workflow.on.push.paths).toContain(`.github/workflows/${file}`);
    expect(workflow.on.schedule).toEqual([{ cron: expect.stringMatching(/^\d+ \d+ \* \* \*$/) }]);
  });

  it.each(pathScoped)("admits %s only after merge: dev pushes and manual dispatch, never PRs", (file) => {
    const workflow = load(file);
    expect(Object.hasOwn(workflow.on, "workflow_dispatch")).toBe(true);
    expect(Object.hasOwn(workflow.on, "pull_request")).toBe(false);
    expect(Object.hasOwn(workflow.on, "pull_request_target")).toBe(false);
    for (const job of Object.values(workflow.jobs)) {
      expect(job).not.toHaveProperty("if");
    }
  });

  it("runs ci.yml on every dev push and on PRs into dev", () => {
    const workflow = load("ci.yml");
    expect(workflow.on.push.branches).toContain("dev");
    expect(workflow.on.push.paths).toBeUndefined();
    expect(workflow.on.pull_request.branches).toEqual(["dev"]);
  });
});

// A minimal evaluator for the `${{ }}` expressions concurrency uses: context
// paths, string literals, ==, !=, !, &&, || (GitHub's value-returning
// semantics) and parentheses.
type Context = Record<string, string>;
function evaluate(template: string, context: Context): string {
  return template.replace(/\$\{\{(.*?)\}\}/g, (_m, source: string) => {
    const tokens = source.match(/'[^']*'|==|!=|&&|\|\||[!()]|[\w.-]+/g) ?? [];
    let at = 0;
    const peek = () => tokens[at];
    const truthy = (v: string | boolean) => v !== "" && v !== false && v !== "false";
    const primary = (): string | boolean => {
      const token = tokens[at++];
      if (token === "(") { const v = or(); expect(tokens[at++]).toBe(")"); return v; }
      if (token === "!") return !truthy(primary());
      if (token.startsWith("'")) return token.slice(1, -1);
      if (!Object.hasOwn(context, token)) throw new Error(`unknown context ${token}`);
      return context[token];
    };
    const equality = () => {
      let v = primary();
      while (peek() === "==" || peek() === "!=") {
        const op = tokens[at++];
        const r = primary();
        v = op === "==" ? String(v) === String(r) : String(v) !== String(r);
      }
      return v;
    };
    const and = () => { let v = equality(); while (peek() === "&&") { at++; const r = equality(); v = truthy(v) ? r : v; } return v; };
    const or = (): string | boolean => { let v = and(); while (peek() === "||") { at++; const r = and(); v = truthy(v) ? v : r; } return v; };
    const value = or();
    expect(at).toBe(tokens.length);
    return String(value);
  });
}

describe("concurrency (#1798)", () => {
  const files = readdirSync(workflows).filter((file) => /\.ya?ml$/.test(file));
  const devPush = files.filter((file) => {
    const push = load(file).on?.push;
    return push !== undefined && (push?.branches ?? []).includes("dev");
  });
  const event = (name: string, ref: string, runId = "42"): Context =>
    ({ "github.workflow": "W", "github.event_name": name, "github.ref": ref, "github.run_id": runId });

  it("covers CI, the released app and every path-scoped suite", () => {
    expect(devPush).toEqual(expect.arrayContaining(["ci.yml", "gpui-platforms.yml", ...pathScoped]));
  });

  describe.each(devPush)("%s", (file) => {
    const { concurrency, jobs } = load(file);
    const outcome = (context: Context) => ({
      group: evaluate(concurrency.group, context),
      cancel: evaluate(String(concurrency["cancel-in-progress"]), context),
    });

    it("declares one workflow-level group and no job-level groups", () => {
      expect(concurrency.group).toMatch(/^\$\{\{ github\.workflow \}\}-/);
      for (const job of Object.values(jobs)) expect(job).not.toHaveProperty("concurrency");
    });

    it("lets a newer dev push cancel the superseded dev push run", () => {
      const older = outcome(event("push", "refs/heads/dev", "1"));
      const newer = outcome(event("push", "refs/heads/dev", "2"));
      expect(newer.group).toBe(older.group);
      expect(newer.group).toBe("W-dev-push");
      expect(newer.cancel).toBe("true");
    });

    it("keeps PRs grouped by full PR ref, cancelling in progress", () => {
      expect(outcome(event("pull_request", "refs/pull/7/merge"))).toEqual({ group: "W-refs/pull/7/merge", cancel: "true" });
      expect(outcome(event("pull_request", "refs/pull/8/merge")).group).not.toBe(outcome(event("pull_request", "refs/pull/7/merge")).group);
    });

    it.each([
      ["a main push", "push", "refs/heads/main"],
      ["a schedule run", "schedule", "refs/heads/dev"],
      ["a manual dispatch on dev", "workflow_dispatch", "refs/heads/dev"],
      ["a push to another branch", "push", "refs/heads/test/x"],
    ])("gives %s a unique run-ID group that never cancels", (_label, name, ref) => {
      expect(outcome(event(name, ref, "1"))).toEqual({ group: "W-1", cancel: "false" });
      expect(outcome(event(name, ref, "2")).group).toBe("W-2");
    });
  });

  it("leaves releases serialized, never cancelled", () => {
    expect(load("release.yml").concurrency).toEqual({ group: "release", "cancel-in-progress": false });
  });
});

describe("release and nightly coverage (#1367)", () => {
  it("runs CI on main pushes and nightly, but not on PRs into main", () => {
    const ci = load("ci.yml");
    expect(ci.on.push.branches).toEqual(["dev", "main"]);
    expect(ci.on.schedule).toHaveLength(1);
    // The nightly run executes every target rather than replaying the cache.
    expect(ci.env.TEST_CACHE_READ).toContain("github.event_name != 'schedule'");
    // A release instead requires the dev push CI of the same tree.
    expect(load("release.yml").jobs.build.needs).toContain("dev-ci-gate");
  });
});

describe("e2e-tauri.yml's WebView shell filter (#2306)", () => {
  const { changes, smoke } = load("e2e-tauri.yml").jobs;
  const patterns = parse(changes.steps.find((s: { id?: string }) => s.id === "filter").with.filters).code as string[];
  const runs = (path: string) => patterns.some((pattern) => picomatch(pattern, { dot: true })(path));

  it.each(["src/routes/+page.svelte", "src-tauri/src/lib.rs", "src-tauri/tauri.conf.json", "e2e-tauri/wdio.conf.ts", "static/favicon.png"])(
    "runs the suite for a PR changing %s", (path) => { expect(runs(path)).toBe(true); });

  it.each(["src-tauri/crates/explorer-gpui/src/main.rs", "scripts/release-ci-gate.mjs", "tests/a.test.ts", "docs/a.md", "package.json"])(
    "skips it for a PR changing only %s", (path) => { expect(runs(path)).toBe(false); });

  it("still reports the required context, with every step skipped", () => {
    expect(smoke).not.toHaveProperty("if");
    for (const step of smoke.steps) expect(step.if, step.name ?? step.uses).toContain("needs.changes.outputs.code == 'true'");
  });
});

describe.each(["ci.yml"])("%s docs-only filter", (file) => {
  const filter = () => {
    const step = load(file).jobs.changes.steps.find((s: { id?: string }) => s.id === "filter");
    return parse(step.with.filters).code as string[];
  };

  it("treats screenshots and evidence as documentation", () => {
    expect(filter()).toEqual(expect.arrayContaining(["!screenshots/**", "!evidence/**", "!docs/**", "!*.md"]));
    expect(filter()[0]).toBe("**");
  });

  // dorny/paths-filter matches with picomatch({ dot: true }); with
  // predicate-quantifier "every" a file is code when every pattern accepts it.
  const isCode = (file: string) => filter().every((pattern) => picomatch(pattern, { dot: true })(file));

  it.each(["docs/guide.md", "docs/code-map/map-feature.md", "README.md", "CHANGELOG.md", "screenshots/x/a.png", "evidence/ac-1.png"])(
    "skips heavy jobs for documentation-only %s",
    (file) => { expect(isCode(file)).toBe(false); },
  );

  it.each(["e2e/fixtures/notes.md", "src/lib/domain/help.md", "tests/fixtures/sample.md", ".github/notes/fixture.md", "src/lib/a.ts"])(
    "still treats %s as code (Markdown outside docs/ and the root can be a fixture)",
    (file) => { expect(isCode(file)).toBe(true); },
  );

  it("is safe: no test, script or build input reads screenshots/ or evidence/", () => {
    const readers = ["vite.config.ts", "playwright.config.ts", "package.json", "turbo.json"]
      .map((f) => readFileSync(new URL(`../${f}`, import.meta.url), "utf8"));
    for (const text of readers.slice(0, 3)) expect(text).not.toMatch(/(screenshots|evidence)\//);
    // Browser specs only write capture proof there; Turborepo's browser and
    // unit targets exclude both trees (tests/test-cache.test.ts).
    const turbo = JSON.parse(readers[3]);
    for (const task of ["ci:unit", "ci:e2e", "ci:rust"]) {
      expect(turbo.tasks[task].inputs).toEqual(expect.arrayContaining(["!evidence/**", "!screenshots/**"]));
    }
  });
});

describe("dev-push path filters (#1801)", () => {
  const root = fileURLToPath(new URL("..", import.meta.url));
  // GitHub matches push `paths` like picomatch: `*` stops at `/`, `**` spans
  // directories, and a dotfile directory needs no special pattern.
  const triggers = (file: string) => {
    const matchers = (load(file).on.push.paths as string[]).map((p) => picomatch(p, { dot: true }));
    return (path: string) => matchers.some((match) => match(path));
  };
  const expected: Record<string, string[]> = {
    "rust-platforms.yml": ["src-tauri/src/lib.rs", "src-tauri/build.rs", "src-tauri/Cargo.toml", "src-tauri/test_support/x.rs",
      "src-tauri/tests/fixtures/red32.avif", "package.json"],
    "windows-installer.yml": ["windows_install.ps1", "README.md", "tests/windows-install-script.test.ts", "package.json", "bun.lock"],
    "linux-repos.yml": ["packaging/linux-repos/deb-postinst.sh", "src-tauri/tauri.linux-repos.conf.json"],
    "nix.yml": ["flake.nix", "flake.lock", "src-tauri/crates/explorer-gpui/Cargo.lock"],
  };

  it("covers every path-scoped suite", () => {
    expect(Object.keys(expected).sort()).toEqual([...pathScoped].sort());
  });

  describe.each(pathScoped)("%s", (file) => {
    const matches = triggers(file);

    it.each(expected[file])("runs for a change to %s", (path) => {
      expect(matches(path)).toBe(true);
    });

    it.each(["docs/guide.md", "CHANGELOG.md", "screenshots/x/a.png", "evidence/ac-1.png", "website/api/report.js"])(
      "skips a push changing only %s",
      (path) => { expect(matches(path)).toBe(false); },
    );

    it("runs for every repository file its steps name", () => {
      const runs = (Object.values(load(file).jobs) as { steps: { run?: string }[] }[])
        .flatMap((job) => job.steps.map((step) => step.run ?? ""));
      const named = runs.join("\n").match(/\b(?:scripts|e2e-tauri|e2e|tests)\/[\w./-]*\w/g) ?? [];
      for (const path of named.filter((p) => !p.endsWith("/logs"))) expect(matches(path), path).toBe(true);
    });
  });

  // Rust tests include files from outside the crate; a suite running them
  // must re-run when one changes.
  it.each(["rust-platforms.yml"])(
    "%s runs for every file a Rust source includes from outside src-tauri",
    (file) => {
      const matches = triggers(file);
      const crate = join(root, "src-tauri");
      const rustFiles = (dir: string): string[] => readdirSync(dir, { withFileTypes: true }).flatMap((entry) =>
        entry.isDirectory() ? rustFiles(join(dir, entry.name)) : entry.name.endsWith(".rs") ? [join(dir, entry.name)] : []);
      const outside = ["src", "tests", "test_support"].flatMap((d) => rustFiles(join(crate, d))).flatMap((source) =>
        [...readFileSync(source, "utf8").matchAll(/include_(?:str|bytes)!\("([^"]+)"\)/g)]
          .map((m) => relative(root, join(dirname(source), m[1])).split("\\").join(posix.sep))
          .filter((path) => !path.startsWith("src-tauri/")));
      expect(outside.length).toBeGreaterThan(0);
      for (const path of outside) expect(matches(path), path).toBe(true);
    },
  );
});
