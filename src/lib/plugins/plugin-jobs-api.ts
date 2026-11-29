/**
 * Plugin-facing background job types (`ctx.jobs`), re-exported from
 * `plugins/api.ts`. Type-only: split out to keep `api.ts` under the file-size
 * limit without touching the runtime module graph.
 */
import type { ApiResult } from "$lib/api/common";
import type { PluginJobKind } from "$lib/state/plugin-jobs";

/** The money one AI operation cost. */
export interface JobCost {
  /** Non-negative decimal in major units, at most 6 fractional digits, e.g. "0.045". Never a float. */
  amount: string;
  /** ISO 4217 code; "USD" today. */
  currency: string;
  /** True when computed from reported usage × a dated published rate card; false when the provider reported the charge itself. */
  estimated: boolean;
  /** Bounded (≤ 64 chars) identifier of the origin, e.g. "bfl.credits" or "ratecard:openai-images:2026-10-11". */
  source: string;
}
/** Where a finished job's output can be shown. */
export type JobReveal =
  | { kind: "file"; path: string }
  | { kind: "view"; viewId: string; directory: string; targetId: string };

/** Window-owned background jobs survive plugin activation changes. */
export interface PluginJobs {
  accept(
    registration: {
      kind: PluginJobKind; label: string; detail: string; presentation?: "image";
      /**
       * Hosts with the "jobRetry" capability show a Retry action on this job's
       * entry in Background Operations (e.g. the Image generation panel) when
       * the job fails. Calling it should start a fresh job (the plugin calls
       * `accept` again); the host then removes the failed entry. Rejections
       * or a returned `{ ok: false }` are shown as the entry's error and keep
       * it.
       */
      retry?: () => Promise<ApiResult<number>>;
    },
    start: () => Promise<ApiResult<number>>,
  ): Promise<ApiResult<number>>;
}
