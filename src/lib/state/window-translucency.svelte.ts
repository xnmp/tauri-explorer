/**
 * This window's translucency (#1757). The platform's material comes from the
 * native side (`window.__TRANSLUCENCY_MATERIAL__`, see `domain/translucency.ts`);
 * whether this window shows it was decided when the window was created.
 *
 * Its creator says which: the Rust main window injects `__WINDOW_MATERIAL__`
 * and JS-created windows carry `material=` in their URL, which a reload or a
 * renderer recovery keeps. Only a page with neither (the browser build)
 * infers it: it follows the Translucency setting until its settings have
 * loaded, then keeps that answer.
 *
 * An open Windows window then follows the setting ({@link
 * followMaterialSetting}): the native window changes with the page, so a
 * transparent page is never on an opaque window or the reverse. A macOS
 * window keeps what it was built with.
 */

import { isMac, isWindows } from "$lib/domain/platform";
import { tick, untrack } from "svelte";
import { extractError } from "$lib/api/common";
import { logFrontendDiagnostic } from "$lib/api/frontend-log";
import { setWindowTranslucent } from "$lib/api/system";
import {
  activeMaterial,
  builtWindowMaterial,
  changesWhileOpen,
  platformMaterial,
  type TranslucencyMaterial,
} from "$lib/domain/translucency";
import { saveOpaqueBackground } from "./opaque-background";
import { settingsStore } from "./settings.svelte";

type MaterialWindow = Window & { __TRANSLUCENCY_MATERIAL__?: unknown; __WINDOW_MATERIAL__?: unknown };
const page = typeof window === "undefined" ? undefined : (window as MaterialWindow);

/** The material this platform offers; null when it has none (the setting is
 *  hidden there). */
export const availableMaterial: TranslucencyMaterial | null = platformMaterial(
  page?.__TRANSLUCENCY_MATERIAL__,
  { isMac, isWindows },
);

const built = page ? builtWindowMaterial(page.__WINDOW_MATERIAL__, page.location?.search ?? "") : undefined;

let settled = $state<{ material: TranslucencyMaterial | null } | null>(
  built === undefined ? null : { material: built },
);
/** Set by {@link followTranslucencySetting}: the material is never fixed. */
let following = false;

/** The material behind this window, or null for an opaque window. */
export function windowMaterial(): TranslucencyMaterial | null {
  return settled ? settled.material : activeMaterial(availableMaterial, settingsStore.translucency);
}

/** Fix an inferred material once this window's settings have loaded: they are
 *  the settings the native window was created with. Changes nothing for a
 *  window whose creator said, nor on later calls. */
export function settleWindowMaterial(): void {
  if (following) return;
  settled ??= { material: activeMaterial(availableMaterial, settingsStore.translucency) };
}

/**
 * Follow the Translucency setting for this page's whole life, for a page
 * whose "window" is not a native one and can change its backdrop at any time
 * (the marketing site's embedded demo, where the backdrop is the host page
 * behind a transparent frame). Call before the window settles.
 */
export function followTranslucencySetting(): void {
  following = true;
  settled = null;
}

/**
 * Keep this open window's material in step with the Translucency setting,
 * whichever window changed it (#1923). Call once its settings have loaded.
 * Returns a stop function; does nothing where a material is fixed for life.
 */
export function followMaterialSetting(): () => void {
  if (following || !changesWhileOpen(availableMaterial)) return () => {};
  // A native window whose creator named no material (the file picker) is opaque.
  if (built === undefined) settled = { material: null };
  return $effect.root(() => {
    $effect(() => {
      void newWindowMaterial();
      untrack(() => void catchUp());
    });
  });
}

let catchingUp = false;

/** One change at a time, until the window matches the setting as it is by
 *  then. The page is opaque whenever the two could differ: it goes translucent
 *  after its window and opaque before it. */
async function catchUp(): Promise<void> {
  if (catchingUp) return;
  catchingUp = true;
  try {
    for (let wanted = newWindowMaterial(); wanted !== windowMaterial(); wanted = newWindowMaterial()) {
      if (wanted) {
        await setWindowTranslucent(true, null);
        settled = { material: wanted };
      } else {
        settled = { material: null };
        await tick();
        await setWindowTranslucent(false, saveOpaqueBackground());
      }
    }
  } catch (error) {
    logFrontendDiagnostic("window translucency change failed", { error: extractError(error) });
  } finally {
    catchingUp = false;
  }
}

/** The material a window created now gets (none while the setting is off). */
export function newWindowMaterial(): TranslucencyMaterial | null {
  return activeMaterial(availableMaterial, settingsStore.translucency);
}

/** The opaque boot background (`app.html` paints the cached theme colour
 *  inline) set aside while a material shows, to put back when it goes. */
let setAsideBackground: string | null = null;

/**
 * Keep the root's inline opaque background in step with the material: a
 * translucent window must not have it (it would cover the material), and a
 * page whose material can go away again (the site demo) gets it back.
 */
export function syncOpaqueBackground(style: Pick<CSSStyleDeclaration, "background" | "removeProperty">, translucent: boolean): void {
  if (translucent) {
    if (style.background) setAsideBackground = style.background;
    style.removeProperty("background");
  } else if (setAsideBackground !== null) {
    if (!style.background) style.background = setAsideBackground;
    setAsideBackground = null;
  }
}

export function toggleTranslucency(): void {
  settingsStore.update({ translucency: !settingsStore.translucency });
}
