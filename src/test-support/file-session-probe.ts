/** Runs the production copy and move sessions for native specs, with the
 * conflict answers and cancellations a spec cannot give through the page. */
import { extractError } from "../lib/api/common";
import { createDomRpc } from "./dom-rpc";

interface SessionRequest {
  token: string;
  op: "move" | "copy-many" | "move-many" | "cancel-copy" | "cancel-move" | "complete-copy" | "complete-move";
  source?: string;
  sources?: string[];
  shared?: boolean;
  destination?: string;
}

export function startFileSessionProbe(signal: AbortSignal): void {
  let next = 9_000_000_000_000_000;

  const cancelSession = async (request: SessionRequest) => {
    const { runOrderedSession } = await import("../lib/api/copy-session");
    const controller = new AbortController();
    signal.addEventListener("abort", () => controller.abort(), { once: true });
    return runOrderedSession(
      request.op === "cancel-copy" ? "copy_entries" : "move_entries",
      request.sources ?? [request.source!],
      request.destination!,
      {
        signal: controller.signal,
        jobId: ++next,
        // The native conflict remains parked until cancel_copy_session
        // settles it. A conflict decision would let this test pass even
        // if abort never reached the session registry.
        onConflict: () => new Promise<never>(() => {}),
        onEvent: (sessionEvent) => {
          if (sessionEvent.type === "conflict") controller.abort();
        },
      },
    );
  };

  const completeSession = async (request: SessionRequest) => {
    const { runOrderedSession } = await import("../lib/api/copy-session");
    return runOrderedSession(
      request.op === "complete-copy" ? "copy_entries" : "move_entries",
      [request.source!],
      request.destination!,
      {
        signal,
        jobId: ++next,
        onConflict: async () => ({ choice: "overwrite", applyToAll: false }),
      },
    );
  };

  createDomRpc<SessionRequest>({
    event: "e2e-session-operation",
    resultKey: "e2eSessionResult",
    readyKey: "e2eSessionReady",
    signal,
    formatError: extractError,
    handlers: {
      "move-many": async (request) => {
        const { moveFiles } = await import("../lib/state/move-operations");
        signal.throwIfAborted();
        return moveFiles(request.sources!, request.destination!, {
          onRefresh: () => {}, broadcastToOtherWindows: request.shared,
        });
      },
      "copy-many": async (request) => {
        const { copyFiles } = await import("../lib/state/copy-operations");
        signal.throwIfAborted();
        return copyFiles(request.sources!, request.destination!, {
          onRefresh: () => {}, broadcastToOtherWindows: request.shared,
        });
      },
      "cancel-copy": cancelSession,
      "cancel-move": cancelSession,
      "complete-copy": completeSession,
      "complete-move": completeSession,
      move: async (request) => {
        const result = await completeSession({ ...request, op: "complete-move" });
        if (!result.ok) return result;
        const item = result.data.items[0];
        return item?.status === "succeeded"
          ? { ok: true }
          : { ok: false, error: item?.status === "failed" || item?.status === "uncertain" ? item.error : "Move did not complete" };
      },
    },
  });
}
