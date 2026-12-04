/**
 * Atomic cross-window tab transfer registry client (#2007).
 *
 * Bridges `window-handoff.ts` and `tab-transfer.ts` to Rust's single-mutex
 * 3-stage `tab_transfer.rs` registry (`Pending -> Claimed -> Adopted` vs `Cancelled`)
 * so sender timeout/cancel and receiver adoption neither duplicate nor drop tabs.
 */
import { invoke, isTauri } from "./common";

export type TabTransferCancelOutcome =
  | "cancelled"
  | "already_adopted"
  | "claim_in_progress"
  | "unknown";

/** Register a pending tab transfer before dispatching `explorer://adopt-tab`. */
export async function beginTabTransfer(
  sourceWindow: string,
  targetWindow: string,
  requestId: string,
): Promise<boolean> {
  if (!isTauri()) return true;
  try {
    return await invoke<boolean>("tab_transfer_begin", {
      sourceWindow,
      targetWindow,
      requestId,
    });
  } catch {
    return false;
  }
}

/** Atomically claim adoption rights (`Pending -> Claimed`) on the target window.
 *  False means the sender already timed out/cancelled (or another delivery claimed it). */
export async function claimTabTransfer(
  requestId: string,
  targetWindow: string,
): Promise<boolean> {
  if (!isTauri()) return true;
  try {
    return await invoke<boolean>("tab_transfer_claim", {
      requestId,
      targetWindow,
    });
  } catch {
    return false;
  }
}

/** Confirm adoption (`Claimed -> Adopted`) immediately after `adoptTab` succeeds. */
export async function confirmTabTransfer(
  requestId: string,
  targetWindow: string,
): Promise<boolean> {
  if (!isTauri()) return true;
  try {
    return await invoke<boolean>("tab_transfer_confirm", {
      requestId,
      targetWindow,
    });
  } catch {
    return false;
  }
}

/** Roll back a claim (`Claimed -> Cancelled`) if the target bails or `adoptTab` throws. */
export async function releaseClaimTabTransfer(
  requestId: string,
  targetWindow: string,
): Promise<boolean> {
  if (!isTauri()) return true;
  try {
    return await invoke<boolean>("tab_transfer_release_claim", {
      requestId,
      targetWindow,
    });
  } catch {
    return false;
  }
}

/** Atomically cancel a pending transfer on sender timeout/abort.
 *  Returns `"already_adopted"` if the target already confirmed adoption (lost ACK),
 *  or `"claim_in_progress"` if the target is currently executing `adoptTab`. */
export async function cancelTabTransfer(
  requestId: string,
  sourceWindow: string,
): Promise<TabTransferCancelOutcome> {
  if (!isTauri()) return "cancelled";
  try {
    return await invoke<TabTransferCancelOutcome>("tab_transfer_cancel", {
      requestId,
      sourceWindow,
    });
  } catch {
    return "unknown";
  }
}
