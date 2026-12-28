# The sidebar's icons looked uneven

The glyphs were ported one by one from the WebView, each with its own margins.
Beside a label nobody noticed. In the icons-only sidebar (#2446) they stand in
one column, where an off-centre or doubled line shows at once: Documents was
centred on x = 9.5 of 16 and had a 15px slot of its own, Pictures drew its
frame twice, and the drive had two stray ticks.

- Sidebar glyphs in `assets/ui-glyphs.svg` share one grid: 16 units, a 1.25
  stroke, rounded joins, centred on (8, 8) and 12 to 14 units on the longer
  side, stroke included.
- `ui::sidebar::tests::every_glyph_is_centred_in_its_slot_and_fills_it_alike`
  measures the drawn ink. Add a new sidebar glyph to its list.
- Correct a glyph's margins in its art, not with a slot size of its own.
- Judge a glyph at the size it is drawn (22px at 140% zoom), not only enlarged:
  lines closer than about 2 units merge there.
