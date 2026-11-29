/**
 * "Reload App" palette command (#1965): stores the tab session, then loads the
 * recovery document so the window restores its own tabs instead of replaying
 * one-shot launch requests or re-parking as a warm window.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ save: vi.fn() }));

vi.mock("$lib/state/window-tabs.svelte", () => ({ windowTabsManager: { save: h.save } }));

import { generalDialogCommands } from "$lib/state/commands/general-commands";
import { planWindowLaunch, launchRequest, reloadDocumentUrl } from "$lib/domain/window-launch-plan";

const reload = () => generalDialogCommands.find((c) => c.id === "window.reload")!;

describe("reloadDocumentUrl (#1965)", () => {
  it("marks the document as a recovery and drops warm parking", () => {
    const next = new URL(reloadDocumentUrl("http://localhost:1420/?warm=1&focusAddress=1&path=%2Ftmp"));
    expect(next.searchParams.get("warm")).toBeNull();
    expect(next.searchParams.get("rendererRecovery")).toBe("1");
    expect(next.pathname).toBe("/");
  });

  it("restores the persisted session instead of the launch path", () => {
    const search = new URL(reloadDocumentUrl("http://localhost:1420/?path=%2Ftmp&viewMode=tiles")).search;
    expect(planWindowLaunch(search, undefined, "/home/u").skipRestore).toBe(false);
    expect(planWindowLaunch(search, undefined, "/home/u").viewMode).toBeUndefined();
    expect(launchRequest(search, "focusAddress")).toBeNull();
  });

  it("is stable across repeated reloads", () => {
    const once = reloadDocumentUrl("http://localhost:1420/?a=1");
    expect(reloadDocumentUrl(once)).toBe(once);
  });
});

describe("window.reload command (#1965)", () => {
  const replace = vi.fn();
  beforeEach(() => {
    h.save.mockClear();
    replace.mockClear();
    vi.stubGlobal("location", { href: "http://localhost:1420/?warm=1", replace });
    vi.stubGlobal("window", { location: globalThis.location });
  });
  afterEach(() => vi.unstubAllGlobals());

  it("is a palette command labelled for search", () => {
    expect(reload().label).toBe("Reload App");
  });

  it("saves the tab session before loading the recovery document", async () => {
    replace.mockImplementation(() => expect(h.save).toHaveBeenCalledTimes(1));
    await reload().handler();
    expect(replace).toHaveBeenCalledWith("http://localhost:1420/?rendererRecovery=1");
  });
});
