/**
 * Classic pack paint data, kept separate from selection policy. The data lives
 * in `classic/languages.json` and the glyphs in `classic/*.svg`, which both the
 * WebView (through `classic-sprite.svg`) and the native shell read.
 */
import artwork from './classic/languages.json';

export interface ClassicLanguageIcon { readonly id: string; readonly color: string; }
export interface ClassicBadge { readonly text: string; readonly ink: string; }

/** Extension → language id and colour. */
export const CLASSIC_LANGUAGE_ICONS: Readonly<Record<string, ClassicLanguageIcon>> = artwork.languages;
/** Language ids drawn with their own 128-unit brand glyph, `classic/<id>.svg`. */
export const CLASSIC_BRANDS: readonly string[] = artwork.brands;
/** Language ids drawn as a lettered badge (`classic/badge.svg`) in their colour. */
export const CLASSIC_BADGES: Readonly<Record<string, ClassicBadge>> = artwork.badges;
