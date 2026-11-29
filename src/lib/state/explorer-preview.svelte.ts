import type { PreviewTarget } from "$lib/plugins/preview-registry.svelte";

/** A non-file preview belongs to the folder where it was selected. */
export function createExplorerPreviewTarget(directory: () => string, clearSelection: () => void) {
  let subject = $state.raw<{ owner: string; target: PreviewTarget; directory: string } | null>(null);
  function clear(owner?: string) {
    if (owner === undefined || subject?.owner === owner) subject = null;
  }
  return {
    get current(): { owner: string; target: PreviewTarget } | null {
      return subject?.directory === directory() ? subject : null;
    },
    set(owner: string, target: PreviewTarget | null) {
      if (!target) { clear(owner); return; }
      clearSelection();
      subject = { owner, target, directory: directory() };
    },
    clear,
    prune(owner: string, contains: (id: string) => boolean) {
      if (subject?.owner === owner && (subject.directory !== directory() || !contains(subject.target.id))) clear();
    },
  };
}
