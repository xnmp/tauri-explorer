# GPUI: a percentage padding resolves against width (#2022)

The Details header's column separators never painted. Each hairline sat in
an 8px resize strip padded `py(relative(0.2))`, copying the WebView's
`top: 20%; bottom: 20%`. GPUI lays out with Taffy, which follows CSS: a
percentage padding resolves against the containing block's *width*, on
every side. The strip's containing block was the whole column (300px for
Name), so the vertical padding was 60px each side in a 21px header, and the
1px line inside had zero height. Nothing failed; it simply drew nothing.

Rule: to inset by a fraction of a box's height, position the child
absolutely with `top(relative(..))` / `bottom(relative(..))`; insets resolve
against height. Do not use `p*(relative(..))` for vertical spacing.

Test: `tests/ui_details.rs::header_separators_draw_a_hairline_at_each_column_edge`
asserts each hairline is 1px wide, 60% of the header's height and on the
column edge. With the padding back, it reports a 0px-tall line.

A related trap from the same batch: GPUI's default line height is 1.618
(phi), not the browser's. Text boxes sized by their content come out about
1.6px taller per 13px line than the WebView's 1.5 body line height, which
the workspace root now sets (`details_names_are_13px_on_a_1_5_line_with_greyscale_glyphs`).
And `Input::h` sizes only multi-line inputs: a single-line field keeps its
32px size preset unless the height goes through the style refinement
(`Styled::h(input, ..)`; `picker_input_rows_match_the_webview_heights`).
