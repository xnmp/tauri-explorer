import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { parse } from "yaml";
import { candidateCommits, combine, fetchJsonWithRetry, judgeCommit, NATIVE_REQUIRED_JOB } from "../scripts/release-ci-gate.mjs";

const REPO = "xnmp/tauri-explorer";
const run = (id: number, path: string, over: Record<string, unknown> = {}) => ({
  id, path, event: "push", head_branch: "dev", head_sha: "abc", status: "completed", conclusion: "success",
  head_repository: { full_name: REPO }, ...over,
});
const ci = (over = {}) => run(1, ".github/workflows/ci.yml", over);
const native = (over = {}) => run(2, ".github/workflows/e2e-tauri.yml", over);
const app = (over = {}) => run(4, ".github/workflows/gpui-platforms.yml", over);
const jobs = (conclusion: string | null, status = "completed") => () =>
  [{ name: NATIVE_REQUIRED_JOB, status, conclusion }, { name: "smoke (windows-latest)", status: "completed", conclusion: "failure" }];

describe("candidateCommits", () => {
  it("keeps only dev commits with the released tree, newest first", () => {
    expect(candidateCommits("t2", [{ sha: "c3", tree: "t3" }, { sha: "c2", tree: "t2" }, { sha: "c1", tree: "t2" }])).toEqual(["c2", "c1"]);
    expect(candidateCommits("t9", [{ sha: "c1", tree: "t1" }])).toEqual([]);
  });
});

describe("judgeCommit", () => {
  it("passes on successful dev push CI and Linux native smoke, Windows aside", () => {
    expect(judgeCommit([ci(), native(), app()], jobs("success"), REPO).verdict).toBe("pass");
  });

  it.each([
    ["CI failed", [ci({ conclusion: "failure" }), native(), app()], jobs("success"), "fail"],
    ["native smoke failed", [ci(), native(), app()], jobs("failure"), "fail"],
    ["no CI run", [native(), app()], jobs("success"), "fail"],
    ["no native run", [ci(), app()], jobs("success"), "fail"],
    ["the GPUI suites failed", [ci(), native(), app({ conclusion: "failure" })], jobs("success"), "fail"],
    ["no GPUI run", [ci(), native()], jobs("success"), "fail"],
    ["the GPUI suites still running", [ci(), native(), app({ status: "in_progress", conclusion: null })], jobs("success"), "pending"],
    ["CI still running", [ci({ status: "in_progress", conclusion: null }), native(), app()], jobs("success"), "pending"],
    ["only a PR run", [ci({ event: "pull_request" }), native(), app()], jobs("success"), "fail"],
    ["a run on main", [ci({ head_branch: "main" }), native(), app()], jobs("success"), "fail"],
    ["a fork's run", [ci({ head_repository: { full_name: "evil/fork" } }), native(), app()], jobs("success"), "fail"],
  ])("judges %s", (_label, runs, jobsOf, verdict) => {
    expect(judgeCommit(runs, jobsOf, REPO).verdict).toBe(verdict);
  });

  it("passes when a re-run succeeded beside an earlier failure", () => {
    expect(judgeCommit([ci({ conclusion: "failure" }), ci({ id: 3 }), native(), app()], jobs("success"), REPO).verdict).toBe("pass");
  });

  it("refuses a commit whose dev push runs a newer push cancelled, and says why (#1798)", () => {
    const result = judgeCommit([ci({ conclusion: "cancelled" }), native({ conclusion: "cancelled" }), app()], jobs("cancelled"), REPO);
    expect(result.verdict).toBe("fail");
    expect(result.reason).toMatch(/^CI did not succeed \(cancelled: a newer dev push superseded it/);
    expect(result.reason).toContain(`${NATIVE_REQUIRED_JOB} did not succeed (cancelled`);
  });

  it("does not call a genuine failure superseded", () => {
    expect(judgeCommit([ci({ conclusion: "failure" }), native(), app()], jobs("success"), REPO).reason).toBe("CI did not succeed");
  });
});

describe("macOS jobs GitHub had no machine for (#2304)", () => {
  const mac = (over = {}) => ({ name: "rust (macos-latest)", status: "completed", conclusion: "cancelled", runner_id: 0, ...over });
  const judge = (...appJobs: Record<string, unknown>[]) => judgeCommit(
    [ci(), native(), app({ conclusion: "failure" })],
    (r) => (r.id === 4 ? appJobs : jobs("success")()) as ReturnType<Parameters<typeof judgeCommit>[1]>, REPO);
  const linux = { name: "rust (ubuntu-latest)", status: "completed", conclusion: "success", runner_id: 7 };
  const windows = { ...linux, name: "rust (windows-latest)" };

  it("passes and names what was not run", () => {
    const result = judge(linux, windows, mac());
    expect(result.verdict).toBe("pass");
    expect(result.reason).toContain("rust (macos-latest)");
  });

  it.each([
    ["a macOS job that ran and failed", [linux, windows, mac({ conclusion: "failure", runner_id: 7 })]],
    ["a macOS job cancelled while running", [linux, windows, mac({ runner_id: 7 })]],
    ["a Windows failure beside it", [linux, { ...windows, conclusion: "failure" }, mac()]],
    ["a Windows job that never started", [linux, { ...windows, conclusion: "cancelled", runner_id: 0 }, mac()]],
    ["nothing that ran", [mac()]],
  ])("refuses %s", (_label, appJobs) => {
    expect(judge(...appJobs).verdict).toBe("fail");
  });
});

describe("superseded dev pushes (#1798)", () => {
  it("passes on a newer commit carrying the released tree even though an older one was cancelled", () => {
    const older = judgeCommit([ci({ conclusion: "cancelled" }), native({ conclusion: "cancelled" }), app()], jobs("cancelled"), REPO);
    const newer = judgeCommit([ci(), native(), app()], jobs("success"), REPO);
    expect(combine([{ sha: "new", result: newer }, { sha: "old", result: older }]).verdict).toBe("pass");
    expect(combine([{ sha: "old", result: older }, { sha: "new", result: newer }]).verdict).toBe("pass");
  });
});

describe("combine", () => {
  const r = (sha: string, verdict: "pass" | "pending" | "fail") => ({ sha, result: { verdict, reason: verdict } });

  it("refuses a tree no dev commit carries", () => {
    expect(combine([]).verdict).toBe("fail");
  });

  it("passes when any candidate passed, else waits on a pending one", () => {
    expect(combine([r("a", "fail"), r("b", "pass")])).toEqual({ verdict: "pass", reason: "b: pass" });
    expect(combine([r("a", "fail"), r("b", "pending")]).verdict).toBe("pending");
    expect(combine([r("a", "fail"), r("b", "fail")]).verdict).toBe("fail");
  });
});

describe("fetchJsonWithRetry", () => {
  const ok = (body: unknown) => new Response(JSON.stringify(body), { status: 200 });
  const status = (code: number) => new Response("{}", { status: code });
  const sequence = (...outcomes: (Response | Error)[]) => {
    const calls: string[] = [];
    const fetchApi = (async (url: string) => {
      calls.push(url);
      const next = outcomes.shift();
      if (!next) throw new Error("no more responses");
      if (next instanceof Error) throw next;
      return next;
    }) as unknown as typeof fetch;
    return { calls, fetchApi };
  };
  const options = (fetchApi: typeof fetch) => ({ fetchApi, delayMs: 1, wait: async () => {} });

  it("retries transient 5xx responses and network errors, then returns the data", async () => {
    const { calls, fetchApi } = sequence(status(502), new TypeError("fetch failed"), ok({ runs: 1 }));
    await expect(fetchJsonWithRetry("u", {}, options(fetchApi))).resolves.toEqual({ runs: 1 });
    expect(calls).toHaveLength(3);
  });

  it("fails closed after the last transient failure", async () => {
    const { calls, fetchApi } = sequence(status(503), status(500), status(504), ok({}));
    await expect(fetchJsonWithRetry("u", {}, options(fetchApi))).rejects.toThrow(/\(504\)/);
    expect(calls).toHaveLength(3);
  });

  it("never retries a client error such as 404 or 403", async () => {
    const { calls, fetchApi } = sequence(status(404), ok({}));
    await expect(fetchJsonWithRetry("u", {}, options(fetchApi))).rejects.toThrow(/\(404\)/);
    expect(calls).toHaveLength(1);
  });

  it("propagates a persistent network error", async () => {
    const { fetchApi } = sequence(new TypeError("a"), new TypeError("b"), new TypeError("c"));
    await expect(fetchJsonWithRetry("u", {}, options(fetchApi))).rejects.toThrow("c");
  });
});

describe("release.yml", () => {
  const release = parse(readFileSync(new URL("../.github/workflows/release.yml", import.meta.url), "utf8"));

  it("gates building and tagging on the dev CI gate, which runs only when a release would happen", () => {
    expect(release.jobs["version-check"].needs).toBeUndefined();
    const gate = release.jobs["dev-ci-gate"];
    expect(gate.needs).toBe("version-check");
    expect(gate.if).toBe("needs.version-check.outputs.tag_exists == 'false'");
    expect(release.jobs.build.needs).toEqual(["version-check", "dev-ci-gate"]);
    expect(release.jobs.release.needs).toEqual(["version-check", "dev-ci-gate", "build"]);
    expect(gate.permissions).toEqual({ contents: "read", actions: "read" });
    expect(gate.steps.at(-1).run).toContain("node scripts/release-ci-gate.mjs");
    expect(gate.steps.at(-1).run).toContain("refs/remotes/origin/dev");
  });

  it("keeps the main-push trigger and the tag/version flow", () => {
    expect(release.on).toEqual({ push: { branches: ["main"] } });
    expect(release.jobs.build.if).toBe("needs.version-check.outputs.tag_exists == 'false'");
    // No job that publishes runs without the gate: every job but the version
    // read and the gate itself depends on dev-ci-gate.
    for (const [id, job] of Object.entries(release.jobs as Record<string, { needs?: string | string[] }>)) {
      if (id === "version-check" || id === "dev-ci-gate") continue;
      expect([job.needs ?? []].flat()).toContain("dev-ci-gate");
    }
  });
});

describe("release-gate.yml", () => {
  const workflow = parse(readFileSync(new URL("../.github/workflows/release-gate.yml", import.meta.url), "utf8"));

  it("runs the same gate on PRs into main as a read-only `release-gate` check", () => {
    expect(workflow.on).toEqual({ pull_request: { branches: ["main"] } });
    expect(Object.keys(workflow.jobs)).toEqual(["release-gate"]);
    expect(workflow.permissions).toEqual({ contents: "read", actions: "read" });
    const steps = workflow.jobs["release-gate"].steps;
    expect(steps[0].with["fetch-depth"]).toBe(0);
    expect(steps.at(-1).run).toContain("refs/remotes/origin/dev");
    expect(steps.at(-1).run).toContain("node scripts/release-ci-gate.mjs");
  });
});
