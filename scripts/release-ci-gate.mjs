#!/usr/bin/env node
// release-ci-gate.mjs — refuse a release whose tree did not pass dev CI (#1367).
//
// Usage:  node scripts/release-ci-gate.mjs [--wait-minutes N]
//   Run by release.yml before it reads the version, tags or builds. PRs into
//   main no longer run CI, so the evidence is the dev push of the same code:
//   a dev commit whose tree is byte-identical to the released commit's tree
//   (normally the merge base, the second parent of the dev->main merge).
//   It passes only when such a commit has
//     - a ci.yml push run on dev whose latest attempt concluded success, and
//     - an e2e-tauri.yml push run on dev whose `smoke (ubuntu-latest)` job
//       succeeded (the required native context; Windows remains advisory), and
//     - a gpui-platforms.yml push run on dev that concluded success: the
//       released app's suites on Linux, macOS and Windows (ADR 0032). A macOS
//       job GitHub never gave a machine does not refuse the release (#2304);
//       rerun it when machines are free.
//   While a matching run is still queued or in progress it waits, polling
//   every minute, for up to --wait-minutes (default 180). Anything else fails.
//   A newer dev push cancels an older commit's runs (#1798), so a tree that
//   is no longer dev's newest can fail here; any other candidate commit with
//   the same tree that passed still wins (combine).
//
// Environment: GITHUB_SHA (released commit), GITHUB_REPOSITORY, GH_TOKEN,
// GITHUB_API_URL. Needs the dev history fetched as origin/dev.

import { execFileSync } from "node:child_process";
import { appendFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";

export const CI_WORKFLOW = ".github/workflows/ci.yml";
export const NATIVE_WORKFLOW = ".github/workflows/e2e-tauri.yml";
export const APP_WORKFLOW = ".github/workflows/gpui-platforms.yml";
export const NATIVE_REQUIRED_JOB = "smoke (ubuntu-latest)";

/** @typedef {{ id: number, path: string, event: string, head_branch: string, head_sha: string, status: string, conclusion: string | null, run_attempt?: number, html_url?: string }} Run */
/** @typedef {{ name: string, status: string, conclusion: string | null, runner_id?: number | null }} Job */
/** @typedef {{ verdict: "pass" | "pending" | "fail", reason: string }} GateResult */

/**
 * Dev commits carrying exactly the released tree, most recent first.
 * @param {string} releaseTree
 * @param {{ sha: string, tree: string }[]} devCommits newest first
 */
export const candidateCommits = (releaseTree, devCommits) =>
  devCommits.filter((c) => c.tree === releaseTree).map((c) => c.sha);

/**
 * A macOS job GitHub cancelled for want of a machine: it tested nothing, so
 * it is no evidence against the tree.
 * @param {Job} j
 */
const neverGotAMac = (j) => j.name.includes("(macos-") && j.conclusion === "cancelled" && !j.runner_id;

/**
 * Judge one candidate commit from its dev push runs.
 * @param {Run[]} runs workflow runs for the commit (any event or branch)
 * @param {(run: Run) => Job[]} jobsOf jobs of a run's latest attempt
 * @param {string} repository owner/name the runs must come from
 * @returns {GateResult}
 */
export function judgeCommit(runs, jobsOf, repository) {
  const devPush = (/** @type {Run} */ r) => r.event === "push" && r.head_branch === "dev" &&
    (/** @type {any} */ (r).head_repository?.full_name ?? repository) === repository;
  const ofWorkflow = (/** @type {string} */ path) => runs.filter((r) => devPush(r) && r.path === path);
  const succeeded = (/** @type {Run} */ r) => r.status === "completed" && r.conclusion === "success";
  const allButMacs = (/** @type {Run} */ r) => {
    const jobs = r.status === "completed" ? jobsOf(r) : [];
    const ran = jobs.filter((j) => !neverGotAMac(j));
    return ran.length > 0 && ran.every((j) => j.conclusion === "success");
  };
  const checks = [
    { name: "CI", runs: ofWorkflow(CI_WORKFLOW), passes: succeeded },
    {
      name: NATIVE_REQUIRED_JOB,
      runs: ofWorkflow(NATIVE_WORKFLOW),
      passes: (/** @type {Run} */ r) => r.status === "completed" &&
        jobsOf(r).some((j) => j.name === NATIVE_REQUIRED_JOB && j.status === "completed" && j.conclusion === "success"),
    },
    { name: "GPUI platforms", runs: ofWorkflow(APP_WORKFLOW), passes: (/** @type {Run} */ r) => succeeded(r) || allButMacs(r) },
  ];
  const absent = checks.find((c) => c.runs.length === 0);
  if (absent) return { verdict: "fail", reason: `no dev push run for ${absent.name}` };

  const open = checks.filter((c) => !c.runs.some(c.passes));
  if (open.length === 0) {
    const app = checks[2].runs;
    const untested = app.some(succeeded) ? [] : app.filter(allButMacs).slice(0, 1).flatMap(jobsOf).filter(neverGotAMac);
    const note = untested.length ? ` (not run, no macOS machine: ${untested.map((j) => j.name).join(", ")})` : "";
    return { verdict: "pass", reason: `dev push CI, native smoke and GPUI platforms passed${note}` };
  }
  const running = open.filter((c) => c.runs.some((r) => r.status !== "completed"));
  if (running.length > 0) {
    return { verdict: "pending", reason: `still running: ${running.map((c) => c.name).join(", ")}` };
  }
  // Dev pushes cancel superseded runs (#1798): a cancelled commit's tree was
  // never verified, and only a newer candidate with the same tree can pass.
  const superseded = (/** @type {Run[]} */ rs) => rs.every((r) => r.conclusion === "cancelled") ?
    " (cancelled: a newer dev push superseded it; release dev's newest tree once its CI passes)" : "";
  return { verdict: "fail", reason: open.map((c) => `${c.name} did not succeed${superseded(c.runs)}`).join("; ") };
}

/**
 * Combine per-candidate results: any pass wins, then any pending.
 * @param {{ sha: string, result: GateResult }[]} results
 * @returns {GateResult}
 */
export function combine(results) {
  if (results.length === 0) {
    return { verdict: "fail", reason: "no dev commit has the released tree; release only code that passed dev CI" };
  }
  const pass = results.find((r) => r.result.verdict === "pass");
  if (pass) return { verdict: "pass", reason: `${pass.sha}: ${pass.result.reason}` };
  const pending = results.find((r) => r.result.verdict === "pending");
  if (pending) return { verdict: "pending", reason: `${pending.sha}: ${pending.result.reason}` };
  return { verdict: "fail", reason: results.map((r) => `${r.sha}: ${r.result.reason}`).join("; ") };
}

/** @param {string[]} args */
const git = (...args) => execFileSync("git", args, { encoding: "utf8" }).trim();

/**
 * Fetch JSON, retrying transient failures: a 5xx response or a network error
 * (including a timeout) is retried up to `attempts` times in all. Any other
 * non-OK response, or the last transient failure, throws, so the gate still
 * fails closed.
 * @param {string} url
 * @param {RequestInit} init
 * @param {{ fetchApi?: typeof fetch, attempts?: number, delayMs?: number, timeoutMs?: number,
 *   wait?: (ms: number) => Promise<unknown> }} [options] each attempt gets its own timeoutMs
 */
export async function fetchJsonWithRetry(url, init,
  { fetchApi = fetch, attempts = 3, delayMs = 5_000, timeoutMs = 30_000, wait = sleep } = {}) {
  /** @type {unknown} */
  let lastError;
  for (let attempt = 1; attempt <= attempts; attempt++) {
    let response;
    try {
      response = await fetchApi(url, { ...init, signal: AbortSignal.timeout(timeoutMs) });
    } catch (error) {
      lastError = error;
      if (attempt < attempts) await wait(delayMs * attempt);
      continue;
    }
    if (response.ok) return response.json();
    lastError = new Error(`GitHub API ${url} failed (${response.status})`);
    if (response.status < 500) throw lastError;
    if (attempt < attempts) await wait(delayMs * attempt);
  }
  throw lastError instanceof Error ? lastError : new Error(String(lastError));
}

/** @param {string} path */
async function github(path) {
  const token = process.env.GH_TOKEN || process.env.GITHUB_TOKEN;
  if (!token || !process.env.GITHUB_REPOSITORY) throw new Error("GH_TOKEN and GITHUB_REPOSITORY are required");
  const api = process.env.GITHUB_API_URL || "https://api.github.com";
  return fetchJsonWithRetry(`${api}/repos/${process.env.GITHUB_REPOSITORY}${path}`, {
    headers: { Authorization: `Bearer ${token}`, Accept: "application/vnd.github+json" },
  });
}

async function evaluate(/** @type {string} */ releaseSha) {
  const releaseTree = git("rev-parse", `${releaseSha}^{tree}`);
  const commits = git("log", "--format=%H %T", "-n", "200", "origin/dev").split("\n").filter(Boolean)
    .map((line) => { const [sha, tree] = line.split(" "); return { sha, tree }; });
  const candidates = candidateCommits(releaseTree, commits).slice(0, 5);
  const repository = /** @type {string} */ (process.env.GITHUB_REPOSITORY);
  const results = [];
  for (const sha of candidates) {
    const { workflow_runs: runs } = await github(`/actions/runs?head_sha=${sha}&event=push&branch=dev&per_page=100`);
    /** @type {Map<number, Job[]>} */
    const jobs = new Map();
    for (const run of runs) {
      if ([NATIVE_WORKFLOW, APP_WORKFLOW].includes(run.path) && run.status === "completed") {
        jobs.set(run.id, (await github(`/actions/runs/${run.id}/jobs?per_page=100`)).jobs);
      }
    }
    results.push({ sha, result: judgeCommit(runs, (r) => jobs.get(r.id) ?? [], repository) });
  }
  return { releaseTree, result: combine(results) };
}

async function main() {
  const at = process.argv.indexOf("--wait-minutes");
  const waitMinutes = at >= 0 ? Number(process.argv[at + 1]) : 180;
  if (!Number.isFinite(waitMinutes) || waitMinutes < 0) throw new Error("--wait-minutes needs a non-negative number");
  const releaseSha = process.env.GITHUB_SHA || git("rev-parse", "HEAD");
  const deadline = Date.now() + waitMinutes * 60_000;
  for (;;) {
    const { releaseTree, result } = await evaluate(releaseSha);
    console.log(`Release ${releaseSha} (tree ${releaseTree}): ${result.verdict} — ${result.reason}`);
    if (result.verdict === "pass") {
      if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `Dev CI gate passed: ${result.reason}\n`);
      return;
    }
    if (result.verdict === "fail" || Date.now() >= deadline) {
      console.log(`::error title=Release refused::No successful dev push CI for tree ${releaseTree}: ${result.reason}`);
      process.exit(1);
    }
    await sleep(60_000);
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  main().catch((error) => {
    console.log(`::error title=Release refused::${error instanceof Error ? error.message : String(error)}`);
    process.exit(1);
  });
}
