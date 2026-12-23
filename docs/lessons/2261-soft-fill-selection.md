# #2261 — selection bars and the focus ring doubled each other

A selected entry had a 3px accent bar, and the keyboard ring was a 2px outline
of the same colour. On Details tree rows the bar sat at the row's indent, so
the two read as parallel lines; the ring also took the bar's square corners.

Selection is now a fill (`--selected-fill`), stronger under the keyboard
cursor (`--selected-focus-fill`), with a 1px edge (`themes/selection.css`).
The entry's own rule paints the fill and FileList only raises the variable, so
drop targets and layout themes keep winning without specificity fights.

- **A stronger fill costs text contrast.** Text tokens were tuned on the old 8%
  wash. At 17–24% muted cells and Git tints fall below 4.5:1 in most themes, so
  selected entries redefine them toward the ink.
- **`--focus-stroke-outer` is black or white in several themes without Premium
  effects.** The entry's edge mixes the accent with the ink instead.
- **A frame drawn as an inset shadow starts inside the border.** Beside a 3px
  border it sat 3px in from the focus outline. Entries now have an even 1px
  border, layout themes colour that border, and the outline covers it exactly.
