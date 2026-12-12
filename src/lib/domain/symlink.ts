/**
 * Symlink presentation (#2127, #2128): a link's name and icon follow what it
 * points at, so a new link is recognisable as one instead of looking like a
 * copy of its target.
 */
import type { FileEntry } from "./file";
import { basename } from "./path";

/** Name for a new link to `name`: "report - Link.pdf", keeping a file's
 *  extension so the link gets its target's icon and opens with the same app.
 *  Folders and dotfiles keep their whole name: "docs - Link", ".bashrc - Link". */
export function symlinkName(name: string, kind: FileEntry["kind"]): string {
  const dot = kind === "file" ? name.lastIndexOf(".") : -1;
  if (dot <= 0) return `${name} - Link`;
  return `${name.slice(0, dot)} - Link${name.slice(dot)}`;
}

/** The entry whose name picks a file's icon: a file link shows the icon of
 *  the file it points at (`config` → `config.yaml` shows YAML). Folders and
 *  links without a target keep their own entry. */
export function iconEntry(entry: FileEntry): FileEntry {
  if (!entry.is_symlink || entry.kind !== "file" || !entry.symlink_target) return entry;
  const target = basename(entry.symlink_target);
  return target && target !== entry.name ? { ...entry, name: target } : entry;
}
