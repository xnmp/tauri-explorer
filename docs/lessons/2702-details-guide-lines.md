# A line drawn a row at a time must cross the rows' borders (#2702)

**Symptom:** the line beside a peeked folder's contents in Details had a gap at every
row, and its fade changed in steps.

**Cause:** each row draws its own piece. `top(0)`/`bottom(0)` measure from inside the
row's 1px border, so two rows left 2px between pieces, and the fade was one colour for
each piece. The line's `x` was a copied constant (30) that was not the caret's middle.

**Fix:** pieces reach `ROW_BORDER` past the padding box in unzoomed pixels (borders are
not zoomed), in the Miller tree's plain `--tree-line` colour, at an `x` worked out from
the row's inset and the caret's width.

**Rule:** a translucent piece that reaches too far darkens where two overlap, so the
reach must equal the border exactly. Rows that are not entries (status, lineage) need
the same border and row inset as entries.
