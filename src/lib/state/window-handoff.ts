/** Application-level acknowledgement for moving a tab between webviews.
 * Native event delivery/window construction does not establish tab adoption. */
import { listen, emitTo } from "@tauri-apps/api/event";
import { isRecord, isWindowPath } from "$lib/domain/window-input";
import { beginTabTransfer, cancelTabTransfer } from "$lib/api/tab-transfer";
import { isTauri } from "$lib/api/common";
import { traceError, traceWindowFailure, traceWindowProgress } from "./window-trace";

export const TAB_ADOPT_EVENT = "explorer://adopt-tab";
const ADOPTED_EVENT = "explorer://tab-adopted";
/** 50 ms polls of a claimed transfer after the sender's timeout: 10 s. */
const CLAIM_SETTLE_POLLS = 200;

export interface WindowHandoff {
  sourceWindow: string;
  requestId: string;
}

export function normalizeWindowHandoff(raw: unknown): WindowHandoff | null {
  return isRecord(raw) && isWindowPath(raw.sourceWindow) && isWindowPath(raw.requestId)
    ? { sourceWindow: raw.sourceWindow, requestId: raw.requestId } : null;
}

/** The receiver calls this only after creating the destination tab. */
export async function acknowledgeWindowHandoff(raw: unknown, targetWindow: string): Promise<void> {
  await acknowledgeWindowRequest(raw, targetWindow, ADOPTED_EVENT);
}

export async function acknowledgeWindowRequest(raw: unknown, targetWindow: string, event: string, accepted = true): Promise<void> {
  const handoff = normalizeWindowHandoff(raw);
  if (handoff) await emitTo(handoff.sourceWindow, event, { requestId: handoff.requestId, targetWindow, ...(!accepted ? { accepted: false } : {}) });
}

/** Attach before dispatch, and retire late acquisitions after timeout. False
 * means the sender must retain its tab; only the target's matching ACK (or
 * Rust's atomic `already_adopted` confirmation on a lost ACK, #2007) allows
 * removal. In native builds, `tab_transfer_begin`/`tab_transfer_cancel` make
 * sender timeout and target adoption mutually exclusive so duplicates cannot form. */
export function requestWindowHandoff(
  sourceWindow: string,
  targetWindow: string,
  dispatch: (handoff: WindowHandoff) => Promise<void>,
  timeoutMs = 10_000,
  signal?: AbortSignal,
): Promise<boolean> {
  return requestWindowAcknowledgement(sourceWindow, targetWindow, dispatch, {
    event: ADOPTED_EVENT,
    timeoutMs,
    signal,
    atomicTransferRegistry: isTauri(),
  });
}

/** A new window adopts its tab from a launch seed, not through
 * `explorer://adopt-tab`, so it never claims or confirms a registry transfer.
 * Registering one would leave a `Pending` entry that is never pruned, and
 * would promise a mutual exclusion that this path cannot provide. */
export function requestSeededWindowHandoff(
  sourceWindow: string,
  targetWindow: string,
  dispatch: (handoff: WindowHandoff) => Promise<void>,
  timeoutMs = 10_000,
  signal?: AbortSignal,
): Promise<boolean> {
  return requestWindowAcknowledgement(sourceWindow, targetWindow, dispatch, { event: ADOPTED_EVENT, timeoutMs, signal });
}

/** Shared correlated request/acknowledgement transport. A successful native
 * emit alone never establishes that the destination completed the operation. */
export function requestWindowAcknowledgement(
  sourceWindow: string,
  targetWindow: string,
  dispatch: (request: WindowHandoff) => Promise<void>,
  {
    event,
    timeoutMs = 10_000,
    signal,
    atomicTransferRegistry = false,
  }: { event: string; timeoutMs?: number; signal?: AbortSignal; atomicTransferRegistry?: boolean },
): Promise<boolean> {
  const handoff = { sourceWindow, requestId: crypto.randomUUID() };
  return new Promise<boolean>((resolve) => {
    const startedAt = Date.now();
    let listeningAt: number | null = null;
    let dispatchedAt: number | null = null;
    let settled = false;
    let registered = false;
    let unlisten: (() => void) | undefined;
    const stopListening = (stop: () => void) => {
      const report = (error: unknown) => console.error("Window acknowledgement cleanup failed:", error);
      try { void Promise.resolve(stop()).catch(report); }
      catch (error) { report(error); }
    };
    const commit = (adopted: boolean, phase: string, error?: unknown) => {
      const context = {
        event, sourceWindow, targetWindow, requestId: handoff.requestId, phase, adopted,
        elapsedMs: Date.now() - startedAt,
        listenMs: listeningAt === null ? null : listeningAt - startedAt,
        dispatchMs: dispatchedAt === null || listeningAt === null ? null : dispatchedAt - listeningAt,
      };
      resolve(adopted);
      // Timeouts, rejections and dispatch errors are the failures users hit.
      const traced = { ...context, error: traceError(error) };
      if (adopted) traceWindowProgress("window handoff acknowledged", traced);
      else traceWindowFailure("window handoff failed", traced);
    };
    const finish = (adopted: boolean, phase: string, error?: unknown) => {
      if (settled) return;
      settled = true;
      // Settle timers/listeners before tracing or registry cancel.
      clearTimeout(timer);
      signal?.removeEventListener("abort", abort);
      if (unlisten) stopListening(unlisten);
      unlisten = undefined;
      if (!adopted && atomicTransferRegistry && registered) {
        // Atomically fence out any late target claim, or recover a lost ACK if
        // the target already confirmed adoption before our timeout/abort fired.
        // If the target is mid-`adoptTab` (`claim_in_progress`), re-check briefly
        // until it confirms or rolls back so we neither duplicate nor drop the tab.
        const settleCancel = async () => {
          // A claim lasts only as long as the target's adoptTab: wait for it
          // to confirm or roll back. Giving up after a few polls kept the tab
          // while the target went on to adopt it, the duplicate this registry
          // exists to prevent. The bound only covers a target that died
          // mid-claim.
          let outcome = await cancelTabTransfer(handoff.requestId, sourceWindow);
          for (let attempt = 0; attempt < CLAIM_SETTLE_POLLS && outcome === "claim_in_progress"; attempt++) {
            await new Promise((r) => setTimeout(r, 50));
            outcome = await cancelTabTransfer(handoff.requestId, sourceWindow);
          }
          if (outcome === "already_adopted") commit(true, `${phase}-already-adopted`, error);
          else commit(false, phase, error);
        };
        void settleCancel().catch(() => commit(false, phase, error));
        return;
      }
      commit(adopted, phase, error);
    };
    const abort = () => finish(false, "abort");
    const timer = setTimeout(() => finish(false, "timeout"), timeoutMs);
    signal?.addEventListener("abort", abort, { once: true });
    if (signal?.aborted) { finish(false, "abort"); return; }
    void listen<unknown>(event, ({ payload }) => {
      if (isRecord(payload) && payload.requestId === handoff.requestId && payload.targetWindow === targetWindow
        && (payload.accepted === undefined || typeof payload.accepted === "boolean")) {
        finish(payload.accepted !== false, "acknowledgement");
      }
    }, { target: sourceWindow }).then(async (stop) => {
      if (settled) { stopListening(stop); return; }
      unlisten = stop;
      listeningAt = Date.now();
      try {
        if (atomicTransferRegistry) {
          registered = await beginTabTransfer(sourceWindow, targetWindow, handoff.requestId);
          if (!registered) {
            finish(false, "registry-rejected");
            return;
          }
          if (settled) {
            void cancelTabTransfer(handoff.requestId, sourceWindow);
            return;
          }
        }
        await dispatch(handoff);
        dispatchedAt = Date.now();
      } catch (error) {
        finish(false, "dispatch-error", error);
      }
    }).catch((error) => finish(false, "listener-error", error));
  });
}
