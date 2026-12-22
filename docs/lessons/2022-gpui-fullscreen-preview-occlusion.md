# GPUI fullscreen preview: the overlay must occlude the list (#2022)

The fullscreen preview is drawn over the workspace as a deferred,
absolutely positioned layer. GPUI delivers a mouse press to every hitbox
under the pointer unless a layer above calls `occlude()`, so a press on the
fullscreen picture also reached the file-list row hidden underneath and
selected it. The preview then followed that selection: starting a drag-pan
on a zoomed image swapped the picture for whatever file sat under the
cursor. Clicks only looked right because the picture's own click handler
ran too.

The WebView never had this bug: a DOM overlay receives the event and the
list under it does not.

The rule: every full-window overlay in the shell (fullscreen preview,
pickers, dialogs) is an occluding layer. `ui/workspace.rs` wraps the
fullscreen preview in an `occlude()`d div. `tests/ui_preview.rs`
`a_fullscreen_image_zooms_and_pans` presses on the zoomed picture and
asserts the selection is unchanged; it fails without the occlusion.
