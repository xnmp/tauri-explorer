/**
 * Persistent panel preferences for the portal file picker (#2103).
 * Stored independently from main Explorer settings so picker toggles never
 * alter the user's regular workspace layout.
 */
import { loadPersisted, savePersisted } from "./persisted";

export const FILE_PICKER_PREFS_KEY = "explorer-file-picker-prefs";

export interface FilePickerPrefs {
  showSidebar: boolean;
  showMiller: boolean;
}

export const DEFAULT_FILE_PICKER_PREFS: Readonly<FilePickerPrefs> = {
  showSidebar: true,
  showMiller: false,
};

export function loadFilePickerPrefs(): FilePickerPrefs {
  const raw = loadPersisted<unknown>(FILE_PICKER_PREFS_KEY, null);
  if (!raw || typeof raw !== "object") return { ...DEFAULT_FILE_PICKER_PREFS };
  const record = raw as Record<string, unknown>;
  return {
    showSidebar: typeof record.showSidebar === "boolean" ? record.showSidebar : DEFAULT_FILE_PICKER_PREFS.showSidebar,
    showMiller: typeof record.showMiller === "boolean" ? record.showMiller : DEFAULT_FILE_PICKER_PREFS.showMiller,
  };
}

export function saveFilePickerPrefs(prefs: FilePickerPrefs): void {
  savePersisted(FILE_PICKER_PREFS_KEY, {
    showSidebar: Boolean(prefs.showSidebar),
    showMiller: Boolean(prefs.showMiller),
  });
}
