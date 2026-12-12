/**
 * API client for JSON config persistence and user theme CSS files.
 * Issue: refactor/audit-tier4-splits (#212)
 */

import { invoke, extractError, type ApiResult } from "./common";
import type { ConfigChanges } from "$lib/domain/config-changes";

/**
 * Read a JSON config file from the app config directory.
 * Returns empty string if file doesn't exist.
 */
export async function readConfigFile(filename: string): Promise<ApiResult<string>> {
  try {
    const data = await invoke<string>("read_config_file", { filename });
    return { ok: true, data };
  } catch (err) {
    return { ok: false, error: extractError(err) };
  }
}

/**
 * Write a JSON config file to the app config directory.
 */
export async function writeConfigFile(filename: string, data: string): Promise<ApiResult<void>> {
  try {
    await invoke("write_config_file", { filename, data });
    return { ok: true, data: undefined };
  } catch (err) {
    return { ok: false, error: extractError(err) };
  }
}

/**
 * Apply one writer's key changes to a JSON config object file (#2093): the
 * backend re-reads the file, applies only these keys, and renames the result
 * into place, retrying if another writer changed the file meanwhile. Resolves
 * with the file's resulting text. A file that is not a JSON object is
 * refused, never replaced.
 */
export async function mergeConfigFile(filename: string, changes: ConfigChanges): Promise<ApiResult<string>> {
  try {
    const data = await invoke<string>("merge_config_file", { filename, changes });
    return { ok: true, data };
  } catch (err) {
    return { ok: false, error: extractError(err) };
  }
}

/**
 * Write a user theme CSS file to ~/.config/tauri-explorer/themes/.
 * Rejects if the write fails so callers can surface the error.
 */
export async function writeThemeFile(filename: string, data: string): Promise<void> {
  await invoke("write_theme_file", { filename, data });
}
