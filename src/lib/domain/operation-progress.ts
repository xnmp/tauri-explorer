/**
 * Presentation of a running file operation's progress: how many of its items
 * are done and roughly how long the rest will take (#2256).
 */
import { formatJobDuration } from "./image-job-progress";

/** Too little history makes the projection swing wildly; show nothing until then. */
const MIN_ELAPSED_FOR_ESTIMATE_MS = 1000;

/**
 * Remaining time projected from the average rate so far, or null while there
 * is too little history (or nothing left) to project from.
 */
export function estimateRemainingMs(startTime: number, progress: number, now: number): number | null {
  const elapsed = now - startTime;
  if (!(progress > 0) || progress >= 100 || elapsed < MIN_ELAPSED_FOR_ESTIMATE_MS) return null;
  return (elapsed * (100 - progress)) / progress;
}

/** "3 of 10 items", or null for a single-item operation where it says nothing. */
export function itemCountLabel(done: number | undefined, total: number | undefined): string | null {
  if (done === undefined || total === undefined || total <= 1) return null;
  return `${Math.min(done, total)} of ${total} items`;
}

/** "about 1m 5s left", or null when no estimate is available yet. */
export function remainingLabel(startTime: number, progress: number, now: number): string | null {
  const remaining = estimateRemainingMs(startTime, progress, now);
  if (remaining === null) return null;
  return `about ${formatJobDuration(Math.max(1000, remaining))} left`;
}
