import { expect, it, vi } from "vitest";

const state = vi.hoisted(() => ({ log: [] as string[] }));

vi.mock("$lib/api/common", () => ({
  isTauri: () => false,
  extractError: (error: unknown) => String(error),
  invoke: vi.fn(async (_command: string, args: { onEvent: (event: unknown) => void }) => {
    // The Channel beats the Response: a delta newer than the opened revision
    // arrives before the invoke settles.
    args.onEvent({ kind: "delta", revision: 2 });
    return {};
  }),
}));
vi.mock("$lib/api/directory-wire", () => ({
  decodeDirectoryListing: () => ({ path: "/dir", entries: [], extra: { pane_revision: 1 } }),
}));
vi.mock("$lib/api/native-resource-session", () => ({ getNativeResourceSession: async () => "s" }));

import { openPaneSession } from "$lib/api/pane-session";

it("replays a Channel-before-Response delta only after the caller has reset to the opened revision (#2008 review)", async () => {
  const result = await openPaneSession("pane-1", "/dir", {
    onEvent: (event) => state.log.push(`event ${(event as { revision: number }).revision}`),
  });
  expect(result.ok).toBe(true);
  state.log.push("reset 1");
  await vi.waitFor(() => expect(state.log).toEqual(["reset 1", "event 2"]));
});
