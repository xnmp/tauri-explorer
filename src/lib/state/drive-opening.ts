import { SvelteSet } from "svelte/reactivity";
import type { Drive } from "$lib/api/drives";
import type { ApiResult } from "$lib/api/common";

/** Sidebar action boundary: a volume identity is never a navigation path.
 *  While a mount runs, `isMounting` is true for its row and a progress notice
 *  shows until it settles (#2232). */
export function createDriveOpener(deps: {
  mount: (deviceId: string) => Promise<ApiResult<string>>;
  navigate: (path: string) => void;
  error: (message: string) => void;
  refresh: () => Promise<void>;
  /** Show a notice that mounting is under way; returns its dismissal. */
  progress?: (message: string) => () => void;
}) {
  const pending = new SvelteSet<string>();
  const open = async (drive: Drive): Promise<void> => {
    if (drive.path !== null) { deps.navigate(drive.path); return; }
    const deviceId = drive.deviceId;
    if (!deviceId) { deps.error(`Cannot open ${drive.name}: no mountable volume available`); return; }
    if (pending.has(deviceId)) return;
    pending.add(deviceId);
    const settled = deps.progress?.(`Mounting ${drive.name}…`);
    try {
      const result = await deps.mount(deviceId);
      if (!result.ok) { deps.error(`Cannot open ${drive.name}: ${result.error}`); return; }
      if (!result.data.startsWith("/") || result.data.includes("\0")) {
        deps.error(`Cannot open ${drive.name}: storage service returned an invalid mount path`);
        return;
      }
      deps.navigate(result.data);
      await deps.refresh();
    } catch (error) {
      deps.error(`Cannot open ${drive.name}: ${String(error)}`);
    } finally {
      pending.delete(deviceId);
      settled?.();
    }
  };
  return Object.assign(open, {
    isMounting: (drive: Drive): boolean => !!drive.deviceId && pending.has(drive.deviceId),
  });
}
