# GPUI folder previews: a bounded watch set must not evict what is on screen (#2022)

Large and Extra Large tiles watch each previewed folder, because a photo
rewritten in place changes nothing the parent's listing shows. The watches
were an LRU capped at 12 that every tile draw touched. With more than 12
folder tiles on screen, each frame evicted a folder still on screen to make
room for another, and that one's registration landed and ran the
watch-before-list re-read (then `watch_slot::landed`; now inline in
`ui/pane/thumbnail.rs`), which bumped the folder's
preview epoch and repainted every window. The repaint drew the tiles again,
evicted again and registered again: the window never went idle, and a
headless test of 16 picture folders never finished.

Two rules came out of it:

- A watch set follows whole frames, not single draws. Tiles record what
  they drew, and once the frame is drawn the set is reconciled
  (`ui/pane/thumbnail.rs` `follow_preview_frame`): every folder on screen
  keeps its watch and only off-screen folders are released. The same
  screen drawn again registers nothing. (The cap of 12 went in DV2-R3: the
  WebView has none, and watches share one inotify instance per filesystem,
  so a folder past a cap only stopped following its photos.)
- A landing re-read invalidates only when what it read differs from what is
  cached (the folder's own modified time, against the version its parent
  listed, and its preview images). An unchanged folder costs no repaint, so
  a landing can never feed a redraw loop.

Tests: `tests/ui/thumbnail_size.rs`
`many_folder_previews_on_screen_settle_without_registering_again` (fails
with the per-draw LRU; a watchdog ends the binary if the repaint loop never
returns to the test), `a_preview_watch_landing_on_an_unchanged_folder_starts_no_new_epoch`
(fails with an unconditional invalidation),
`a_photo_rewritten_while_its_preview_watch_registers_shows` and
`a_file_added_to_an_empty_folder_while_its_preview_watch_registers_unghosts_it`
(a change made while the watch registers is still caught),
`every_preview_on_a_crowded_screen_follows_a_rewritten_photo` (16 previews
on screen all follow a rewrite).
