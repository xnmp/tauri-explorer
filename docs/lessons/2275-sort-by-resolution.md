# #2275: The Resolution column in Details could not be sorted

The GPUI shell copied the WebView, whose Resolution header is a plain label.
Resolution is read after the folder is listed, like Length and Date opened, so
it needed no sort of its own: it is a third `MetaField`
(`domain::meta_sort`), and the header button, the saved per-folder sort
(`"resolution"`), the reorder as answers land and the lazy header reads all
came with that.

- The order is the pixel count, not the cell's text ("900 × 10" would sort
  after "1000 × 40") and not the width (a tall picture is not a small one).
- Entries without a resolution stay last in both directions, as for Date
  opened. Length reverses them to the top, which in a mixed folder hides the
  largest picture that a descending sort is asked for.
- The per-folder sort is saved in this shell's own store, so the WebView never
  meets the new key.

Test: `ui_details_metadata::clicking_resolution_orders_images_by_pixel_count`.
