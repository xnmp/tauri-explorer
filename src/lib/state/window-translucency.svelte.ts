/**
 * This window's translucency (#1757). The platform's material comes from the
 * native side (`window.__TRANSLUCENCY_MATERIAL__`, see `domain/translucency.ts`);
 * whether this window shows it was decided when the window was created and
 * cannot change while it lives.
 *
 * Its creator says which: the Rust main window injects `__WINDOW_MATERIAL__`
 * and JS-created windows carry `material=` in their URL, which a reload or a
 * renderer recovery keeps. Only a page with neither (the browser build)
 * infers it: it follows the Translucency setting until its settings have
 * loaded, then keeps that answer. Turning the setting on or off later reaches
 * new windows and the next launch; restyling this one would put a transparent
 * page on an opaque window, or the reverse.
 */

import { isMac, isWindows } from "$lib/domain/platform";
import {
  activeMaterial,
  builtWindowMaterial,
  platformMaterial,
  type TranslucencyMaterial,
} from "$lib/domain/translucency";
import { settingsStore } from "./settings.svelte";
import { toastStore } from "./toast.svelte";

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
  if (isWindows) toastStore.show("Translucency changes apply to new windows.");
}
