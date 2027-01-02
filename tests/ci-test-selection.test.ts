import { execFileSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { parse } from "yaml";

// Runs ci.yml's own step scripts under bash with recording stubs for the test
// runners, so the PR/dev wiring and log lines are checked as CI executes them.
const ci = parse(readFileSync(new URL("../.github/workflows/ci.yml", import.meta.url), "utf8"));
type Step = { id?: string; name?: string; run?: string; if?: string; env?: Record<string, unknown> };
const step = (job: string, pick: (s: Step) => boolean): Step => {
  const found = (ci.jobs[job].steps as Step[]).find(pick);
  if (!found?.run) throw new Error(`no run step in ${job}`);
  return found;
};

let dir: string;
beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "ci-test-selection-"));
  for (const tool of ["bun", "bunx", "cargo", "npx", "xvfb-run", "node"]) {
    writeFileSync(join(dir, tool), `#!/bin/sh\necho "${tool} $*" >> "${dir}/calls"\n`);
    chmodSync(join(dir, tool), 0o755);
  }
});
afterEach(() => rmSync(dir, { recursive: true, force: true }));

const calls = () => {
  try { return readFileSync(join(dir, "calls"), "utf8").trim().split("\n"); } catch { return []; }
};

/** Run a repository script under bash with the same recording stubs. */
function runScript(script: string, env: Record<string, string>) {
  return execFileSync("bash", [new URL(`../${script}`, import.meta.url).pathname], {
    encoding: "utf8",
    env: { PATH: `${dir}:${process.env.PATH}`, ...env },
  });
}

/** Run a step's script with GitHub expressions replaced by fixed values. */
function runStep(script: string, env: Record<string, string>, expressions: Record<string, string> = {}) {
  const resolved = script.replace(/\$\{\{\s*([^}]+?)\s*\}\}/g, (_m, expr: string) => {
    if (!(expr in expressions)) throw new Error(`unresolved expression ${expr}`);
    return expressions[expr];
  });
  return execFileSync("bash", ["-e", "-c", resolved], {
    encoding: "utf8",
    env: { PATH: `${dir}:${process.env.PATH}`, RUNNER_TEMP: dir, GITHUB_OUTPUT: join(dir, "out"), GITHUB_STEP_SUMMARY: join(dir, "summary"), ...env },
  });
}

describe("changes job selection", () => {
  const select = step("changes", (s) => s.id === "select");

  it("caps selection at a documented number of changed files", () => {
    expect(ci.jobs.changes.env.TEST_SELECTION_MAX_FILES).toBe(50);
    expect(select.run).toContain('--max-files "$TEST_SELECTION_MAX_FILES"');
    expect(select.if).toBe("github.event_name == 'pull_request'");
  });

  it.each(["unit", "rust"])("runs every %s test outside pull requests", (tier) => {
    const outputs = ci.jobs.changes.outputs;
    expect(outputs[tier]).toBe(`\${{ github.event_name == 'pull_request' && steps.select.outputs.${tier} || 'ALL' }}`);
    expect(outputs[`${tier}-reason`]).toContain("format('{0} event runs every test', github.event_name)");
  });

  it("publishes each selector's verdict and reason computed from the PR merge diff", () => {
    const outputs: Record<string, string> = {
      "unit-affected": '{"mode":"none","reason":"none of 3 changed file(s) reaches a unit test","items":[]}',
      "rust-affected": '{"mode":"all","reason":"workspace-wide Cargo change: src-tauri/Cargo.lock","items":[]}',
    };
    const node = Object.entries(outputs)
      .map(([name, json]) => `"scripts/${name}"*) echo '${json}' ;;`)
      .join("\n");
    writeFileSync(join(dir, "node"), `#!/bin/bash\necho "node $*" >> "${dir}/calls"\ncase "$*" in\n${node}\nesac\n`);
    chmodSync(join(dir, "node"), 0o755);

    runStep(select.run as string, { TEST_SELECTION_MAX_FILES: "50" });

    expect(readFileSync(join(dir, "out"), "utf8").trim().split("\n")).toEqual([
      "unit=NONE",
      "unit-reason=none of 3 changed file(s) reaches a unit test",
      "rust=ALL",
      "rust-reason=workspace-wide Cargo change: src-tauri/Cargo.lock",
    ]);
    expect(calls()).toEqual([
      "node scripts/unit-affected.mjs --json --max-files 50 HEAD^1 HEAD",
      "node scripts/rust-affected.mjs --json --max-files 50 HEAD^1 HEAD",
    ]);
  });

  it("selects the full tier when a selector fails or prints garbage", () => {
    writeFileSync(join(dir, "node"), `#!/bin/bash\ncase "$1" in *unit*) echo 'not json' ;; *) exit 3 ;; esac\n`);
    chmodSync(join(dir, "node"), 0o755);

    runStep(select.run as string, { TEST_SELECTION_MAX_FILES: "50" });

    const out = readFileSync(join(dir, "out"), "utf8");
    for (const tier of ["unit", "rust"]) {
      expect(out).toContain(`${tier}=ALL\n${tier}-reason=selection failed\n`);
    }
  });
});

describe("unit test step", () => {
  const unit = step("frontend-checks", (s) => s.name === "Unit tests");

  it("reads the selection from the changes job", () => {
    // Restore and execution both need the selection before hashing inputs.
    expect(ci.jobs["frontend-checks"].env).toEqual({
      UNIT_SELECTION: "${{ needs.changes.outputs.unit }}",
      UNIT_REASON: "${{ needs.changes.outputs.unit-reason }}",
    });
  });

  // The step says why, then runs scripts/ci-test-unit.sh through the cache.
  const cached = "node scripts/test-cache.mjs run --task ci:unit --target unit";

  it("runs the full suite for ALL and says why", () => {
    const log = runStep(unit.run as string, { UNIT_SELECTION: "ALL", UNIT_REASON: "push event runs every test" });
    expect(log).toContain("Unit tests: full suite (push event runs every test)");
    expect(calls()).toEqual([cached]);
    runScript("scripts/ci-test-unit.sh", { UNIT_SELECTION: "ALL" });
    expect(calls()).toEqual([cached, "bun run test"]);
  });

  it("runs only tests related to the selected inputs, in every Vitest config", () => {
    const selection = "src/lib/domain/zoom.ts tests/domain/zoom.test.ts";
    const log = runStep(unit.run as string, {
      UNIT_SELECTION: selection,
      UNIT_REASON: "tests related to 2 input(s) from 2 changed file(s)",
    });
    expect(log).toContain("Unit tests: selected subset (tests related to 2 input(s) from 2 changed file(s))");
    expect(calls()).toEqual([cached]);
    runScript("scripts/ci-test-unit.sh", { UNIT_SELECTION: selection });
    expect(calls()).toEqual([
      cached,
      "bunx vitest related --run --passWithNoTests src/lib/domain/zoom.ts tests/domain/zoom.test.ts",
      "bunx vitest related --run --passWithNoTests -c vitest.client.config.ts src/lib/domain/zoom.ts tests/domain/zoom.test.ts",
      "bunx vitest related --run --passWithNoTests -c vitest.perf.config.ts src/lib/domain/zoom.ts tests/domain/zoom.test.ts",
    ]);
  });

  it("runs nothing for NONE and says why", () => {
    const log = runStep(unit.run as string, { UNIT_SELECTION: "NONE", UNIT_REASON: "none of 1 changed file(s) reaches a unit test" });
    expect(log).toContain("Unit tests: none selected (none of 1 changed file(s) reaches a unit test)");
    expect(calls()).toEqual([]);
  });
});

describe("Rust suites (#2324)", () => {
  const job = ci.jobs["rust-suite"];
  const manifest = "--manifest-path src-tauri/Cargo.toml";
  const fmt = `cargo fmt ${manifest} --all -- --check`;

  it("runs the suite through the cache and says why", () => {
    const rust = step("rust-suite", (s) => s.name === "Rust tests");
    const log = runStep(rust.run as string, { RUST_SUITE: "shared", RUST_REASON: "push event runs every test" }, { "matrix.suite": "shared" });
    expect(log).toContain("Rust tests: shared suite (push event runs every test)");
    expect(calls()).toEqual(["node scripts/test-cache.mjs run --task ci:rust --target rust-shared"]);
  });

  it("builds the unreleased WebView shell nightly, by hand, and on a PR that changes only it", () => {
    expect(job.strategy.matrix.suite).toBe(
      "${{ fromJSON((github.event_name == 'schedule' || github.event_name == 'workflow_dispatch') && '[\"shared\",\"default\",\"opt-in\"]' || " +
        "(needs.changes.outputs.rust == 'tauri-explorer' && '[\"default\"]' || '[\"shared\"]')) }}",
    );
  });

  it("lints and tests the released app's crates in the shared suite, never the WebView shell", () => {
    const gpuiManifest = "--manifest-path src-tauri/crates/explorer-gpui/Cargo.toml";
    runScript("scripts/ci-test-rust.sh", { RUST_SUITE: "shared" });
    expect(calls()).toEqual([
      `cargo fmt ${gpuiManifest} --all -- --check`,
      "node scripts/check-core-purity.mjs",
      ...["explorer-core", "explorer-platform"].flatMap((name) => [
        `cargo clippy ${gpuiManifest} -p ${name} --all-targets -- -D warnings`,
        `cargo test ${gpuiManifest} -p ${name}`,
      ]),
    ]);
  });

  it("lints and tests the WebView shell in the default suite", () => {
    runScript("scripts/ci-test-rust.sh", { RUST_SUITE: "default", RUST_CLIPPY_FEATURES: "avif", RUST_TEST_FEATURES: "avif" });
    expect(calls()).toEqual([
      fmt,
      `cargo clippy ${manifest} --all-targets --features avif -- -D warnings`,
      `cargo test ${manifest} --features avif -p tauri-explorer`,
    ]);
  });

  it("adds the platform's feature-gated recovery tests in the opt-in suite (#2043)", () => {
    const gpuiManifest = "--manifest-path src-tauri/crates/explorer-gpui/Cargo.toml";
    runScript("scripts/ci-test-rust.sh", { RUST_SUITE: "opt-in", RUST_CLIPPY_FEATURES: "avif,e2e-hooks", RUST_TEST_FEATURES: "avif" });
    expect(calls()).toEqual([
      `cargo clippy ${manifest} --all-targets --features avif,e2e-hooks -- -D warnings`,
      `cargo test ${manifest} --features avif -p tauri-explorer`,
      `cargo clippy ${gpuiManifest} -p explorer-platform --all-targets --features durable-recovery,e2e-renderer-recovery,e2e-hooks -- -D warnings`,
      `cargo test ${gpuiManifest} --features durable-recovery,e2e-hooks -p explorer-platform`,
    ]);
  });

  it("skips the whole job when nothing reaches Rust (#1368)", () => {
    expect(job.if).toBe("needs.changes.outputs.code == 'true' && needs.changes.outputs.rust != 'NONE'");
  });
});

const gates: Record<string, { base: Record<string, string>; job: string }> = {
  frontend: { base: { CHECKS_RESULT: "success" }, job: "CHECKS_RESULT" },
  rust: { base: { RUST_RESULT: "success", RUST: "ALL" }, job: "RUST_RESULT" },
};

describe.each([
  ["frontend", "Require frontend validation"],
  ["rust", "Require all Rust suite outcomes"],
])("%s gate", (gate, name) => {
  const check = step(gate, (s) => s.name === name);
  const { base, job } = gates[gate];
  const passes = (env: Record<string, string>) => {
    try {
      runStep(check.run as string, { CHANGES_RESULT: "success", CODE: "true", ...base, ...env });
      return true;
    } catch {
      return false;
    }
  };

  it("requires every upstream job on a code change", () => {
    expect(passes({})).toBe(true);
    for (const result of ["failure", "cancelled", "skipped"]) expect(passes({ [job]: result })).toBe(false);
  });

  it.runIf(gate === "rust")("accepts skipped suites only when the selection is NONE", () => {
    expect(passes({ RUST_RESULT: "skipped", RUST: "NONE" })).toBe(true);
    expect(passes({ RUST_RESULT: "success", RUST: "NONE" })).toBe(false);
  });

  it("requires every job skipped on a docs-only change and a successful changes job", () => {
    const skipped = Object.fromEntries(Object.keys(base).filter((k) => k.endsWith("_RESULT")).map((k) => [k, "skipped"]));
    expect(passes({ CODE: "false", ...skipped })).toBe(true);
    expect(passes({ CODE: "false" })).toBe(false);
    expect(passes({ CHANGES_RESULT: "failure" })).toBe(false);
  });

  it("names the job that failed the gate", () => {
    let log = "";
    try {
      runStep(check.run as string, { CHANGES_RESULT: "success", CODE: "true", ...base, [job]: "cancelled" });
    } catch (error) {
      log = String((error as { stdout?: string }).stdout);
    }
    expect(log).toMatch(/::error title=\S+ cancelled::\S+ is cancelled, expected success/);
  });
});
