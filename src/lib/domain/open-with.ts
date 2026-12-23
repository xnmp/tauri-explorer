import type { FileEntry } from "./file";

export interface OpenWithApplication {
  id: string;
  name: string;
}

export function openWithUnavailableReason(entries: readonly FileEntry[], platform: "linux" | "windows" | "macos"): string | null {
  if (platform === "macos") return "Open with is not available on macOS yet";
  if (entries.length !== 1 || entries[0].kind !== "file") return "Select one regular file to choose an application";
  return null;
}
