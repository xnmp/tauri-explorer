# #2671 — The preview's resize strip was hard to grab

- **Symptom:** the strip between the files and the preview was 5px deep, all of it inside the preview.
- **Root cause:** the handle was drawn inside the preview's box, which clips, so it could not reach out over the edge.
- **Fix:** the workspace lays the strip over the dock (`PreviewView::resize_strip`), 4px outside the edge and 5px inside, which is the kit handle's own straddling form.
- **Tried first:** 10px inside. At narrow widths a page is scaled down, and the strip then covered links and text at its left edge (`html_preview::a_fragment_link_scrolls_to_its_target` caught it).
- **Regression test:** `preview::the_resize_strip_can_be_grabbed_outside_the_dock`.
