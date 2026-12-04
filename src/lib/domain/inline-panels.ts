/**
 * Panels a pane shows beside its main view (the file list or Git graph):
 * Miller columns and the SCM panel. Panes shrink to fit the window (#2005),
 * so a pane can be too narrow for its panels' preferred widths. Space then
 * gives way in this order:
 *
 * 1. Panels keep their preference while the main view keeps min(240px, half).
 * 2. Panels shrink toward their own minimum, the narrowest they stay usable
 *    (below 200px an SCM row's hover actions cover its name).
 * 3. The main view gives way, down to its reserve of min(96px, half).
 * 4. Panels go below their minimums, in proportion to them.
 *
 * Panes render this as CSS minimums over flex-shrinking panels, so the
 * order holds in the same layout pass as any resize.
 */
import type { ResizeSizeOptions } from "./resize-size";

export const MILLER_WIDTH = { min: 120, max: 600, default: 200 } as const satisfies ResizeSizeOptions;
export const SCM_PANEL_WIDTH = { min: 200, max: 500, default: 280 } as const satisfies ResizeSizeOptions;

export interface InlinePanelFloors {
  /** Sum of the shown panels' minimums, in CSS pixels. */
  minimum: number;
  /** Each shown panel's share of what is left after the main view's reserve. */
  millerShare: number;
  scmShare: number;
}

export function inlinePanelFloors(shown: { miller: boolean; scm: boolean }): InlinePanelFloors {
  const miller = shown.miller ? MILLER_WIDTH.min : 0;
  const scm = shown.scm ? SCM_PANEL_WIDTH.min : 0;
  const minimum = miller + scm;
  return { minimum, millerShare: minimum > 0 ? miller / minimum : 0, scmShare: minimum > 0 ? scm / minimum : 0 };
}
