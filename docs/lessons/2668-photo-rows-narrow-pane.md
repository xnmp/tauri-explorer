# #2668 — Image view: photos too large in a small pane

- **Symptom:** A narrow pane showed one photo per row.
- **Root cause:** The row height was the chosen size whatever the pane's width.
- **Fix:** `photo_rows::row_height` lowers it until two 16:9 photos fit side by side. A wide pane is unchanged.
- **Regression test:** `domain::photo_rows::tests::two_wide_photos_fit_side_by_side_in_a_narrow_pane`
