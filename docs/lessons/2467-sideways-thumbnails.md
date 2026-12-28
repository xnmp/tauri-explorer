# Thumbnails of portrait phone photos lay on their side

A camera held upright stores its pixels sideways and says so in the EXIF
orientation tag. The preview pane, the display-sized renditions and the crop
editor all applied that tag. Thumbnails never did: neither the TurboJPEG fast
path nor `image`'s `decode()` turns a picture, and square tiles hid it, since
a picture cropped to a square has no visible shape. The Images view drew
photos in their own proportions (#2467) and would have shown it at once.

- `image` applies no orientation in `decode()` for any format. Whoever decodes
  must call `apply_orientation`, once: `thumbnails::decode_image_timed` does
  it for thumbnails and `preview_rendition::generate` for renditions, so the
  shared `decode_image_ungated` below both stays unturned.
- A size read from the header is the stored size. Anything that lays out
  pictures wants the shown one (`files::photo_info`), with width and height
  swapped for the quarter turns.
- A change to what a thumbnail shows needs a `CACHE_VERSION` bump, or the old
  ones stay on disk until the photo changes.
