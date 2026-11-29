/**
 * Whether the window tab a component is mounted in is the shown one (#1959).
 *
 * Recently used tabs stay mounted as hidden `.pane-tree.retained` layers
 * (#1173). Anything mounted inside a pane that claims window-level input — a
 * window-scoped `Modal` above all — must consult this, or a dialog opened while
 * its tab is hidden (an async opener resolving after a tab switch) owns input
 * invisibly and every shortcut dies (#1956). Outside any tab it reads `true`.
 */
import { getContext, setContext } from "svelte";

const TAB_SHOWN = Symbol("tab shown");

export function setTabShown(shown: () => boolean): void {
  setContext(TAB_SHOWN, shown);
}

export function getTabShown(): () => boolean {
  return getContext<(() => boolean) | undefined>(TAB_SHOWN) ?? (() => true);
}
