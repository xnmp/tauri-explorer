import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const state = vi.hoisted(() => ({
  isTauri: true,
  listener: undefined as ((event: { payload: unknown }) => void) | undefined,
  begin: vi.fn(async () => true),
  claim: vi.fn(async () => true),
  cancel: vi.fn(async () => "cancelled" as "cancelled" | "already_adopted" | "claim_in_progress" | "unknown"),
  unlisten: vi.fn(),
  log: vi.fn(),
}));

vi.mock("$lib/api/common", () => ({ isTauri: () => state.isTauri }));
vi.mock("$lib/api/frontend-log", () => ({ logFrontendDiagnostic: state.log }));
vi.mock("$lib/api/tab-transfer", () => ({
  beginTabTransfer: state.begin,
  claimTabTransfer: state.claim,
  cancelTabTransfer: state.cancel,
}));
vi.mock("@tauri-apps/api/event", () => ({
  emitTo: vi.fn(async () => {}),
  listen: vi.fn(async (_event: string, listener: typeof state.listener) => {
    state.listener = listener;
    return state.unlisten;
  }),
}));

import { requestSeededWindowHandoff, requestWindowHandoff } from "$lib/state/window-handoff";

beforeEach(() => {
  state.isTauri = true;
  state.listener = undefined;
  state.begin.mockReset().mockResolvedValue(true);
  state.claim.mockReset().mockResolvedValue(true);
  state.cancel.mockReset().mockResolvedValue("cancelled");
  state.unlisten.mockReset();
  state.log.mockClear();
});

afterEach(() => vi.useRealTimers());

describe("atomic Rust tab transfer registry integration (#2007)", () => {
  it("recovers a lost ACK when cancelTabTransfer reports already_adopted on timeout", async () => {
    vi.useFakeTimers();
    state.cancel.mockResolvedValue("already_adopted");
    const dispatch = vi.fn(async () => {});

    const pending = requestWindowHandoff("win-a", "win-b", dispatch, 100);
    await vi.advanceTimersByTimeAsync(100);

    expect(state.begin).toHaveBeenCalledOnce();
    expect(state.cancel).toHaveBeenCalledOnce();
    // Target had already adopted before timeout -> sender resolves true (no duplicate tab).
    expect(await pending).toBe(true);
  });

  it("cancels and retains source tab when timeout wins before target claims", async () => {
    vi.useFakeTimers();
    state.cancel.mockResolvedValue("cancelled");
    const dispatch = vi.fn(async () => {});

    const pending = requestWindowHandoff("win-a", "win-b", dispatch, 100);
    await vi.advanceTimersByTimeAsync(100);

    expect(state.begin).toHaveBeenCalledOnce();
    expect(state.cancel).toHaveBeenCalledOnce();
    expect(await pending).toBe(false);
  });

  it("aborts without dispatching if beginTabTransfer rejects registration", async () => {
    state.begin.mockResolvedValue(false);
    const dispatch = vi.fn(async () => {});

    const adopted = await requestWindowHandoff("win-a", "win-b", dispatch, 100);
    expect(adopted).toBe(false);
    expect(dispatch).not.toHaveBeenCalled();
    expect(state.cancel).not.toHaveBeenCalled();
  });

  it("a seeded new-window handoff never registers a transfer its target cannot claim (#2008 review)", async () => {
    let request: { requestId: string } | undefined;
    const pending = requestSeededWindowHandoff("win-a", "win-new", async (value) => { request = value; });
    await vi.waitFor(() => expect(request).toBeDefined());
    state.listener!({ payload: { requestId: request!.requestId, targetWindow: "win-new" } });
    expect(await pending).toBe(true);
    expect(state.begin).not.toHaveBeenCalled();
    expect(state.cancel).not.toHaveBeenCalled();
  });

  it("waits out a target's in-progress claim instead of keeping a tab the target then adopts (#2008 review)", async () => {
    vi.useFakeTimers();
    for (let i = 0; i < 10; i++) state.cancel.mockResolvedValueOnce("claim_in_progress");
    state.cancel.mockResolvedValue("already_adopted");
    const pending = requestWindowHandoff("win-a", "win-b", async () => {}, 100);
    await vi.advanceTimersByTimeAsync(100 + 11 * 50);
    expect(await pending).toBe(true);
    expect(state.cancel).toHaveBeenCalledTimes(11);
  });
});
