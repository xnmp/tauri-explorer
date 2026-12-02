/**
 * Where the user colour themes stylesheet is served (#1996).
 *
 * In the app it is the `usertheme:` scheme (`src-tauri/src/user_theme_protocol.rs`);
 * `app.html` builds the same URL for its pre-paint link. Outside Tauri the
 * browser mock stands in with a blob URL over its in-memory config files.
 */

import { convertFileSrc } from "@tauri-apps/api/core";
import { isTauri } from "./common";

/** Must match `SCHEME` in `src-tauri/src/user_theme_protocol.rs`. */
const USER_THEME_SCHEME = "usertheme";

/** URL of the index stylesheet; `generation` makes each load a fresh fetch. */
export async function userThemesStylesheetUrl(generation: number): Promise<string> {
  if (isTauri()) return `${convertFileSrc("", USER_THEME_SCHEME)}?v=${generation}`;
  const { mockUserThemesStylesheetUrl } = await import("./mock-system");
  return mockUserThemesStylesheetUrl();
}
