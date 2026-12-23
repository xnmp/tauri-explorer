import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { parse } from "yaml";

// The Tiles scroll perf guard, the one Playwright job in CI (#2324), runs
// inside Microsoft's Playwright image (#1367): Playwright refuses Ubuntu 26.04
// hosts. The image's browsers are built for exactly one Playwright release, so
// the tag must equal the @playwright/test version bun.lock resolves; a drifted
// pin fails every spec at launch ("Executable doesn't exist").
const lock = readFileSync(new URL("../bun.lock", import.meta.url), "utf8");
const perf = parse(readFileSync(new URL("../.github/workflows/perf.yml", import.meta.url), "utf8"));
const job = perf.jobs["tiles-scroll-perf"];

describe("Playwright container pin", () => {
  it("runs the digest-pinned image for bun.lock's Playwright version", () => {
    const locked = /^\s*"@playwright\/test": \["@playwright\/test@(\d+\.\d+\.\d+)"/m.exec(lock)?.[1];
    const tag = /^mcr\.microsoft\.com\/playwright:v(\d+\.\d+\.\d+)-noble@sha256:[0-9a-f]{64}$/.exec(job.container.image)?.[1];
    expect(locked).toBeDefined();
    expect(tag).toBe(locked);
  });

  it("installs one exact bun version and no browsers or system packages", () => {
    expect(String(perf.env.CONTAINER_BUN_VERSION)).toMatch(/^\d+\.\d+\.\d+$/);
    const steps = job.steps as { uses?: string; run?: string }[];
    expect(steps.some((s) => s.run?.includes('test "$(bun --version)" = "$CONTAINER_BUN_VERSION"'))).toBe(true);
    for (const step of steps) {
      expect(step.run ?? "").not.toMatch(/playwright install|apt-get|install-deps/);
      expect(step.uses ?? "").not.toMatch(/setup-bun/);
    }
  });
});
