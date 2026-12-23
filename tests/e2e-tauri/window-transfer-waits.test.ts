import { afterEach, describe, expect, it, vi } from "vitest";
import {
  waitForListingEntry,
  waitForWindowOperation,
  type WindowOperationWaitRequest,
} from "../../e2e-tauri/window-transfer-waits";

type ObserverCallback = (records: MutationRecord[], observer: MutationObserver) => void;

function installMutationObserver() {
  const observers = new Set<FakeMutationObserver>();
  class FakeMutationObserver {
    constructor(private readonly callback: ObserverCallback) {
      observers.add(this);
    }

    observe(): void {}

    disconnect(): void {
      observers.delete(this);
    }

    takeRecords(): MutationRecord[] {
      return [];
    }

    notify(): void {
      this.callback([], this as unknown as MutationObserver);
    }
  }
  vi.stubGlobal("MutationObserver", FakeMutationObserver);
  return () => {
    for (const observer of [...observers]) observer.notify();
  };
}

class FakeCustomEvent {
  constructor(
    readonly type: string,
    readonly init: { detail: unknown },
  ) {}

  get detail(): unknown {
    return this.init.detail;
  }
}

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("native transfer renderer waits", () => {
  it("ignores a stale operation result and resolves the matching result with one driver call", async () => {
    vi.useFakeTimers();
    const notifyMutation = installMutationObserver();
    const root = {
      dataset: {
        e2eWindowResult: JSON.stringify({ token: "previous", result: { moved: true } }),
      },
    };
    const dispatchEvent = vi.fn((event: FakeCustomEvent) => {
      const request = event.detail as WindowOperationWaitRequest;
      setTimeout(() => {
        root.dataset.e2eWindowResult = JSON.stringify({
          token: request.token,
          result: { moved: true, target: "explorer-child" },
        });
        notifyMutation();
      }, 50);
      return true;
    });
    vi.stubGlobal("document", { documentElement: root });
    vi.stubGlobal("window", { dispatchEvent });
    vi.stubGlobal("CustomEvent", FakeCustomEvent);
    const waiting = waitForWindowOperation({
      token: "current",
      op: "tear-off",
      timeoutMs: 1_000,
    });
    await vi.advanceTimersByTimeAsync(50);

    await expect(waiting).resolves.toEqual({
      ok: true,
      value: {
        token: "current",
        result: { moved: true, target: "explorer-child" },
      },
    });
    expect(dispatchEvent).toHaveBeenCalledOnce();
  });

  it("resolves a delayed listing mutation with one driver call", async () => {
    vi.useFakeTimers();
    const notifyMutation = installMutationObserver();
    const entries: Array<{ textContent: string }> = [{ textContent: "source.txt" }];
    vi.stubGlobal("document", {
      documentElement: {},
      querySelectorAll: vi.fn(() => entries),
    });
    const waiting = waitForListingEntry({
      name: "after-transfer.txt",
      timeoutMs: 1_000,
    });
    setTimeout(() => {
      entries.push({ textContent: "after-transfer.txt" });
      notifyMutation();
    }, 50);
    await vi.advanceTimersByTimeAsync(50);

    await expect(waiting).resolves.toEqual({ ok: true, value: true });
  });

  it("disconnects a timed-out listing observer and completes only once", async () => {
    vi.useFakeTimers();
    const notifyMutation = installMutationObserver();
    vi.stubGlobal("document", {
      documentElement: {},
      querySelectorAll: vi.fn(() => []),
    });
    const completed = vi.fn();

    void waitForListingEntry({ name: "absent.txt", timeoutMs: 100 }).then(completed);
    await vi.advanceTimersByTimeAsync(100);
    expect(completed).toHaveBeenCalledExactlyOnceWith({
      ok: false,
      reason: "native listing did not contain absent.txt",
    });
    // WebDriver treats these top-level keys as protocol failures even on HTTP 200.
    expect(Object.keys(completed.mock.calls[0][0])).not.toContain("error");
    expect(Object.keys(completed.mock.calls[0][0])).not.toContain("stackTrace");
    expect(Object.keys(completed.mock.calls[0][0])).not.toContain("stacktrace");

    notifyMutation();
    await vi.advanceTimersByTimeAsync(1_000);
    expect(completed).toHaveBeenCalledOnce();
  });

  it("waits for the requested number of substring matches", async () => {
    vi.useFakeTimers();
    const notifyMutation = installMutationObserver();
    const entries: Array<{ textContent: string }> = [{ textContent: "original.txt" }];
    vi.stubGlobal("document", {
      documentElement: {},
      querySelectorAll: vi.fn(() => entries),
    });

    const waiting = waitForListingEntry({
      name: "original", match: "contains", minCount: 2, timeoutMs: 1_000,
    });
    await vi.advanceTimersByTimeAsync(50);
    let settled = false;
    void waiting.then(() => { settled = true; });
    await Promise.resolve();
    expect(settled).toBe(false);

    entries.push({ textContent: "original copy.txt" });
    notifyMutation();
    await expect(waiting).resolves.toEqual({ ok: true, value: true });
  });
});
