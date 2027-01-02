# #2671 — The preview's resize strip was hard to grab

- **Symptom:** The strip between the files and the preview was only 5px deep.
- **Root cause:** The vendored `ResizeHandle` had a fixed depth; `RESIZE_HIT` (10px) applied to the other handles only.
- **Fix:** `ResizeHandle::depth`, set to `RESIZE_HIT` by the preview.
- **Regression test:** `preview::the_resize_strip_is_ten_design_pixels_deep`
