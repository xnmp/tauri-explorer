/**
 * The user colour themes stylesheet: one `<link>` that the webview loads
 * like any other stylesheet (#1996).
 *
 * Rust serves `<config>/themes/*.css` over the `usertheme:` scheme
 * (`src-tauri/src/user_theme_protocol.rs`). `app.html` links it before first
 * paint as generation 0; every load here (startup, a `themes/` change, a theme
 * created from an image) inserts a fresh link with a newer generation and
 * retires the older ones only once it has loaded. A failed load is reported
 * and leaves the previous sheet in place, so the user themes a window already
 * has are never dropped by a later failure.
 *
 * Loads can overlap (a file change during startup). The newest successful
 * load wins; an older one that finishes later removes itself. A link that is
 * still loading is never removed by another load: its load would then never
 * settle and its caller would wait forever.
 */

/** The DOM operations the sheet needs, so its rules run without a DOM in tests. */
export interface UserThemeSheetDom {
  /** Insert a stylesheet link for `href`, tagged `generation`, after every
   *  other stylesheet. Resolves true once it loaded, false if it failed. */
  insert(href: string, generation: number): Promise<boolean>;
  /** Remove the link tagged `generation`. */
  remove(generation: number): void;
  /** Remove every tagged link older than `generation` that is not in `keep`. */
  removeOlder(generation: number, keep: ReadonlySet<number>): void;
}

export interface UserThemeSheet {
  /** Load the current user themes. Resolves true when this load's sheet is
   *  the one applied (or a newer load already is), false when it failed. */
  load(): Promise<boolean>;
}

export function createUserThemeSheet(
  dom: UserThemeSheetDom,
  stylesheetUrl: (generation: number) => Promise<string>,
  report: (error: string) => void,
): UserThemeSheet {
  let latestStarted = 0;
  let applied = 0;
  const pending = new Set<number>();

  async function load(): Promise<boolean> {
    const generation = ++latestStarted;
    pending.add(generation);
    let loaded = false;
    let error = "the stylesheet did not load";
    try {
      loaded = await dom.insert(await stylesheetUrl(generation), generation);
    } catch (cause) {
      error = cause instanceof Error ? cause.message : String(cause);
    } finally {
      pending.delete(generation);
    }
    if (!loaded) {
      dom.remove(generation);
      report(error);
      return false;
    }
    if (generation < applied) {
      dom.remove(generation);
      return true;
    }
    applied = generation;
    dom.removeOlder(generation, pending);
    return true;
  }

  return { load };
}

const GENERATION_ATTRIBUTE = "data-user-themes";

/** `UserThemeSheetDom` over a real document. */
export function documentUserThemeSheetDom(doc: Document): UserThemeSheetDom {
  const tagged = () => [...doc.querySelectorAll<HTMLLinkElement>(`link[${GENERATION_ATTRIBUTE}]`)];
  const generationOf = (link: HTMLLinkElement) => Number(link.getAttribute(GENERATION_ATTRIBUTE));
  return {
    insert(href, generation) {
      return new Promise((resolve) => {
        const link = doc.createElement("link");
        link.rel = "stylesheet";
        // Discovery reads the sheet's rules, which a cross-origin sheet only
        // exposes when loaded with CORS.
        link.crossOrigin = "anonymous";
        link.setAttribute(GENERATION_ATTRIBUTE, String(generation));
        link.addEventListener("load", () => resolve(true), { once: true });
        link.addEventListener("error", () => resolve(false), { once: true });
        link.href = href;
        // Last in <head>: a user theme reusing a built-in id must win the
        // cascade over the bundle's stylesheets (#585).
        doc.head.appendChild(link);
      });
    },
    remove(generation) {
      for (const link of tagged()) if (generationOf(link) === generation) link.remove();
    },
    removeOlder(generation, keep) {
      for (const link of tagged()) {
        const linkGeneration = generationOf(link);
        if (linkGeneration < generation && !keep.has(linkGeneration)) link.remove();
      }
    },
  };
}
