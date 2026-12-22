// WCAG AA text contrast for every built-in theme (#785).
//
// The browser axe scan measures the surfaces the main window renders. This
// contract covers the token level for every theme, including tokens that only
// dialogs and panels paint, and keeps components from colouring text with a
// fill token that a theme cannot make legible.
import { readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const THEMES_DIR = new URL("../../src/lib/themes/", import.meta.url);
const SOURCE_DIR = new URL("../../src/", import.meta.url);
const NON_THEME_FILES = new Set(["index.css", "syntax.css", "git-status.css", "selection.css"]);
const AA_TEXT = 4.5;
/** WCAG 1.4.11 non-text contrast, which a focus indicator must meet. */
const NON_TEXT = 3;

/** Fill tokens that themes may pair with a darker/lighter `-text` variant. */
const FILL_TOKENS = ["accent", "system-success", "system-caution", "system-critical"] as const;
const TEXT_TOKENS = ["text-primary", "text-secondary", "text-tertiary"] as const;

type Rgb = readonly [number, number, number];

function parseHex(value: string): Rgb | null {
  const match = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(value.trim());
  if (!match) return null;
  const digits = match[1].length === 3 ? [...match[1]].map((d) => d + d).join("") : match[1];
  return [0, 2, 4].map((i) => parseInt(digits.slice(i, i + 2), 16) / 255) as unknown as Rgb;
}

function relativeLuminance([r, g, b]: Rgb): number {
  const channel = (c: number) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
  return 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
}

function contrastRatio(a: Rgb, b: Rgb): number {
  const [lighter, darker] = [relativeLuminance(a), relativeLuminance(b)].sort((x, y) => y - x);
  return (lighter + 0.05) / (darker + 0.05);
}

/** Custom properties of a theme's primary `[data-theme="id"] { … }` block. */
function themeTokens(css: string, id: string): Map<string, string> {
  const block = new RegExp(`\\[data-theme="${id}"\\]\\s*\\{([^}]*)\\}`).exec(css);
  if (!block) throw new Error(`no [data-theme="${id}"] block`);
  return new Map([...block[1].matchAll(/--([a-z0-9-]+):\s*([^;]+);/g)].map((m) => [m[1], m[2].trim()]));
}

const themes = readdirSync(THEMES_DIR)
  .filter((file) => file.endsWith(".css") && !NON_THEME_FILES.has(file))
  .map((file) => {
    const id = file.replace(/\.css$/, "");
    return { id, tokens: themeTokens(readFileSync(new URL(file, THEMES_DIR), "utf8"), id) };
  });

function color(tokens: Map<string, string>, name: string): Rgb {
  const value = tokens.get(name);
  const rgb = value === undefined ? null : parseHex(value);
  if (!rgb) throw new Error(`--${name} must be an opaque hex colour, got ${value}`);
  return rgb;
}

function sourceFiles(dir: URL): URL[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const url = new URL(entry.name + (entry.isDirectory() ? "/" : ""), dir);
    if (entry.isDirectory()) return sourceFiles(url);
    return /\.(svelte|css)$/.test(entry.name) ? [url] : [];
  });
}

describe("built-in theme text tokens", () => {
  it("finds every built-in theme", () => {
    expect(themes.length).toBeGreaterThanOrEqual(12);
  });

  describe.each(themes)("$id", ({ tokens }) => {
    const surface = () => color(tokens, "background-solid");

    it.each(TEXT_TOKENS)("--%s meets AA against the window surface", (token) => {
      expect(contrastRatio(color(tokens, token), surface())).toBeGreaterThanOrEqual(AA_TEXT);
    });

    it.each(FILL_TOKENS)("text drawn in --%s meets AA against the window surface", (token) => {
      const textToken = tokens.has(`${token}-text`) ? `${token}-text` : token;
      expect(contrastRatio(color(tokens, textToken), surface())).toBeGreaterThanOrEqual(AA_TEXT);
    });

    it("--focus-stroke-outer meets 3:1 against the window surface", () => {
      expect(contrastRatio(color(tokens, "focus-stroke-outer"), surface())).toBeGreaterThanOrEqual(NON_TEXT);
    });

    it("keeps secondary text distinguishable from tertiary text", () => {
      const ratio = (token: string) => contrastRatio(color(tokens, token), surface());
      expect(ratio("text-primary")).toBeGreaterThan(ratio("text-secondary"));
      expect(ratio("text-secondary")).toBeGreaterThan(ratio("text-tertiary"));
    });
  });
});

// File-list Git status tints (#1852): `git-status.css` holds light-dark()
// defaults; a theme may override any `--git-*` in its own block.
const GIT_DEFAULTS = new Map(
  [...readFileSync(new URL("git-status.css", THEMES_DIR), "utf8")
    .matchAll(/--(git-[a-z]+):\s*light-dark\((#[0-9a-f]{6}),\s*(#[0-9a-f]{6})\)/g)]
    .map((m) => [m[1], { light: m[2], dark: m[3] }]),
);

describe("Git status name tints (#1852)", () => {
  it("has light and dark defaults for every tinted status", () => {
    expect([...GIT_DEFAULTS.keys()].sort()).toEqual(
      ["git-added", "git-conflicted", "git-deleted", "git-modified", "git-renamed", "git-typechange", "git-untracked"],
    );
  });

  describe.each(themes)("$id", ({ id, tokens }) => {
    const css = readFileSync(new URL(`${id}.css`, THEMES_DIR), "utf8");
    const light = /color-scheme:\s*light\b/.test(css);
    it.each([...GIT_DEFAULTS.keys()])("--%s meets AA against the window surface", (token) => {
      const fallback = GIT_DEFAULTS.get(token)!;
      const value = tokens.get(token) ?? (light ? fallback.light : fallback.dark);
      const rgb = parseHex(value);
      expect(rgb, `--${token} = ${value}`).not.toBeNull();
      expect(contrastRatio(rgb!, color(tokens, "background-solid"))).toBeGreaterThanOrEqual(AA_TEXT);
    });
  });
});

// Selected entries (#2261): the fills in `selection.css` are stronger than text
// tokens are tuned for, so the inks drawn on them have their own contract.
describe("selected entries", () => {
  const css = readFileSync(new URL("selection.css", THEMES_DIR), "utf8");
  const share = (pattern: RegExp): number => {
    const match = pattern.exec(css);
    if (!match) throw new Error(`selection.css has no ${pattern}`);
    return Number(match[1]) / 100;
  };
  const fills = {
    selected: share(/--selected-fill:\s*(\d+)%/),
    focused: share(/--selected-focus-fill:\s*(\d+)%/),
  };
  const mutedInk = share(/--selected-muted:[^;]*var\(--text-primary\) (\d+)%/);
  const gitInk = share(/--selected-git-ink:\s*(\d+)%/);
  const edgeAccent = share(/--entry-focus-edge:[^;]*var\(--accent\) (\d+)%/);
  const mix = (a: Rgb, b: Rgb, amount: number): Rgb =>
    a.map((c, i) => c * amount + b[i] * (1 - amount)) as unknown as Rgb;

  it("fills more strongly under the keyboard cursor", () => {
    expect(fills.focused).toBeGreaterThan(fills.selected);
  });

  describe.each(themes)("$id", ({ id, tokens }) => {
    const ink = color(tokens, "text-primary");
    const light = /color-scheme:\s*light\b/.test(readFileSync(new URL(`${id}.css`, THEMES_DIR), "utf8"));

    it.each(Object.entries(fills))("%s: names, muted cells and Git tints meet AA", (_, amount) => {
      const fill = mix(color(tokens, "accent"), color(tokens, "background-solid"), amount);
      expect(contrastRatio(ink, fill)).toBeGreaterThanOrEqual(AA_TEXT);
      expect(contrastRatio(mix(ink, fill, mutedInk), fill)).toBeGreaterThanOrEqual(AA_TEXT);
      for (const [name, fallback] of GIT_DEFAULTS) {
        const tint = parseHex(tokens.get(name) ?? (light ? fallback.light : fallback.dark))!;
        expect(contrastRatio(mix(ink, tint, gitInk), fill), name).toBeGreaterThanOrEqual(AA_TEXT);
      }
    });

    it("the focus edge meets 3:1 on the window surface and on the focused fill", () => {
      const surface = color(tokens, "background-solid");
      const edge = mix(color(tokens, "accent"), ink, edgeAccent);
      expect(contrastRatio(edge, surface)).toBeGreaterThanOrEqual(NON_TEXT);
      expect(contrastRatio(edge, mix(color(tokens, "accent"), surface, fills.focused))).toBeGreaterThanOrEqual(NON_TEXT);
    });
  });
});

describe("component text colours", () => {
  it("draw fill tokens as text only through their -text variant", () => {
    const direct = new RegExp(
      String.raw`(?<![-a-z])color:\s*var\(--(${FILL_TOKENS.join("|")})[,)]`,
    );
    const offenders = sourceFiles(SOURCE_DIR)
      .filter((file) => !file.pathname.includes("/lib/themes/"))
      .flatMap((file) =>
        readFileSync(file, "utf8")
          .split("\n")
          .flatMap((line, index) =>
            direct.test(line) ? [`${file.pathname.split("/src/").pop()}:${index + 1}`] : [],
          ),
      );
    expect(offenders).toEqual([]);
  });
});

describe("component focus rings", () => {
  it("draw focus outlines with the focus token, not a fill token", () => {
    // A fill token is tuned for its surface, not for 3:1 against every
    // background a focused control sits on (#797).
    const focusRule = /([^{}]*:focus[^{}]*)\{([^{}]*)\}/g;
    const fillOutline = new RegExp(String.raw`outline[^;]*var\(--(${FILL_TOKENS.join("|")})[,)]`);
    const offenders = sourceFiles(SOURCE_DIR)
      .filter((file) => !file.pathname.includes("/lib/themes/"))
      .flatMap((file) =>
        [...readFileSync(file, "utf8").matchAll(focusRule)]
          .filter((rule) => fillOutline.test(rule[2]))
          .map((rule) => `${file.pathname.split("/src/").pop()}: ${rule[1].trim()}`),
      );
    expect(offenders).toEqual([]);
  });
});

describe("contrast helpers", () => {
  it("rejects malformed and translucent colours rather than guessing", () => {
    for (const value of ["", "#", "#12", "#12345", "#1234567", "red", "rgba(0,0,0,0.5)", "#ggg"]) {
      expect(parseHex(value)).toBeNull();
    }
  });

  it("matches the WCAG reference ratios", () => {
    expect(contrastRatio(parseHex("#000")!, parseHex("#fff")!)).toBeCloseTo(21, 5);
    expect(contrastRatio(parseHex("#777777")!, parseHex("#ffffff")!)).toBeCloseTo(4.48, 2);
    expect(contrastRatio(parseHex("#abc")!, parseHex("#abc")!)).toBe(1);
  });
});
