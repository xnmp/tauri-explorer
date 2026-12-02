/**
 * User colour themes stylesheet loads (#1996).
 *
 * The old path fetched every theme over IPC once and injected it; one failed
 * fetch left the window with only built-in themes for the rest of its life.
 * These pin the replacement's contract: which sheet is in the document after
 * any mix of successful, failed and overlapping loads.
 */
import { describe, expect, it, vi } from "vitest";
import { createUserThemeSheet, type UserThemeSheetDom } from "$lib/state/user-theme-sheet";

/** A document holding tagged links; each insert settles when the test says. */
function fakeDom(initial: number[] = []) {
  const links = new Set<number>(initial);
  const settle = new Map<number, (loaded: boolean) => void>();
  const dom: UserThemeSheetDom = {
    insert: (_href, generation) => {
      links.add(generation);
      return new Promise((resolve) => settle.set(generation, resolve));
    },
    remove: (generation) => void links.delete(generation),
    removeOlder: (generation, keep) => {
      for (const link of [...links]) if (link < generation && !keep.has(link)) links.delete(link);
    },
  };
  const finish = async (generation: number, loaded: boolean) => {
    await vi.waitFor(() => expect(settle.has(generation)).toBe(true));
    settle.get(generation)!(loaded);
  };
  return { dom, links, finish };
}

const url = async (generation: number) => `usertheme://localhost/?v=${generation}`;

describe("user theme stylesheet", () => {
  it("replaces the pre-paint sheet once its own load succeeds", async () => {
    const { dom, links, finish } = fakeDom([0]);
    const sheet = createUserThemeSheet(dom, url, () => {});
    const load = sheet.load();
    await finish(1, true);
    expect(await load).toBe(true);
    expect([...links]).toEqual([1]);
  });

  it("keeps the sheet the window has when a load fails, and reports it", async () => {
    const { dom, links, finish } = fakeDom([0]);
    const report = vi.fn();
    const sheet = createUserThemeSheet(dom, url, report);
    const load = sheet.load();
    await finish(1, false);
    expect(await load).toBe(false);
    expect([...links]).toEqual([0]);
    expect(report).toHaveBeenCalledOnce();
  });

  it("a load after a failure applies the themes again (no permanent loss)", async () => {
    const { dom, links, finish } = fakeDom();
    const sheet = createUserThemeSheet(dom, url, () => {});
    const first = sheet.load();
    await finish(1, false);
    await first;
    expect(links.size).toBe(0);
    const second = sheet.load();
    await finish(2, true);
    expect(await second).toBe(true);
    expect([...links]).toEqual([2]);
  });

  it("an older load finishing after a newer one does not replace it", async () => {
    const { dom, links, finish } = fakeDom([0]);
    const sheet = createUserThemeSheet(dom, url, () => {});
    const older = sheet.load();
    const newer = sheet.load();
    await finish(2, true);
    await newer;
    // Still loading: removing it would leave its load unsettled forever.
    expect([...links].sort()).toEqual([1, 2]);
    await finish(1, true);
    expect(await older).toBe(true);
    expect([...links]).toEqual([2]);
  });

  it("a failed newer load does not remove the applied older sheet", async () => {
    const { dom, links, finish } = fakeDom();
    const sheet = createUserThemeSheet(dom, url, () => {});
    const first = sheet.load();
    await finish(1, true);
    await first;
    const second = sheet.load();
    await finish(2, false);
    expect(await second).toBe(false);
    expect([...links]).toEqual([1]);
  });

  it("a URL that cannot be built is a reported failure, not a rejection", async () => {
    const { dom, links } = fakeDom([0]);
    const report = vi.fn();
    const sheet = createUserThemeSheet(dom, async () => {
      throw new Error("no scheme");
    }, report);
    expect(await sheet.load()).toBe(false);
    expect(report).toHaveBeenCalledWith("no scheme");
    expect([...links]).toEqual([0]);
  });
});
