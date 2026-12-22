/**
 * System/window plumbing — talks to the OS or the window shell, not the
 * filesystem.
 * Issue: refactor/finish-api-files-split-into-open-and-system-modules (#282)
 *
 * Feature consumers import this module directly.
 */

import { invoke, extractError, type ApiResult } from "./common";

/** File-picker portal window → backend: deliver the user's choice.
 *  `paths` are absolute wire paths; `cancelled` aborts the request. Rejects
 *  when the backend refuses a name it cannot hand to the requester (#1592). */
export async function pickerRespond(
  token: string,
  paths: string[],
  cancelled: boolean,
): Promise<void> {
  await invoke("picker_respond", { token, paths, cancelled });
}

export async function setWindowTheme(theme: "light" | "dark"): Promise<void> {
  try {
    await invoke<void>("set_window_theme", { theme });
  } catch {
    // Non-critical — only affects vibrancy appearance
  }
}

/** Turn this window's native material on or off while it is open (Windows
 *  only, #1923). `background` is the opaque theme colour to go back to. */
export async function setWindowTranslucent(
  translucent: boolean,
  background: readonly [number, number, number, number] | null,
): Promise<void> {
  await invoke<void>("set_window_translucent", { translucent, background });
}

/**
 * Set an explicit ffmpeg binary path for video/audio thumbnails (empty string
 * clears it and reverts to auto-detection). Best-effort; ignores errors.
 */
export async function setFfmpegPath(path: string): Promise<void> {
  try {
    await invoke("set_ffmpeg_path", { path });
  } catch {
    // Not in Tauri runtime or command unavailable — ignore.
  }
}

/** Backend `WallpaperOutcome`: `notice` says what a successful change could
 *  not do (e.g. macOS changed only the current Space, #1441). */
interface WallpaperOutcome {
  notice?: string | null;
}

/** Set the desktop wallpaper. Resolves to a notice describing a partial
 *  result, or null when every display/Space was changed. */
export async function setAsWallpaper(path: string): Promise<ApiResult<string | null>> {
  try {
    const outcome = await invoke<WallpaperOutcome | undefined>("set_as_wallpaper", { path });
    return { ok: true, data: outcome?.notice ?? null };
  } catch (err) {
    return { ok: false, error: extractError(err) };
  }
}
