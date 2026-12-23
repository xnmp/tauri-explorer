# ADR 0035: Plugin file views as grouped, linked tiles

Status: Accepted 2026-12-23 (#2307). Settles point 8 of ADR 0034.

Governs: `src-tauri/crates/explorer-platform/src/installed_plugins/file_view.rs`,
`src-tauri/crates/explorer-gpui/src/domain/file_view.rs`,
`src-tauri/crates/explorer-gpui/src/domain/linked_tiles.rs`,
`src-tauri/crates/explorer-gpui/src/ui/pane/file_view.rs`,
version 3 of the `uiProtocol` manifest field

## Context

ADR 0034 left folder views out because its controls carry no tiles, thumbnails,
shared selection or graph. TraceExplorer's Trace view needs all four, and the
native shell runs no package JavaScript (ADR 0033), so its Svelte view and its
TypeScript layout engine cannot run there.

## Decision

**A file view is the pane's own Tiles grid in which a package gathers some files
into groups. An open group shows its items as tiles joined by "made from"
connectors. The package says what the groups are; the host lays them out.**

1. **No geometry crosses the boundary.** The backend sends groups, items, their
   parents, labels, states and actions. A layout depends on the pane's width,
   zoom, tile size and sort order, which only the host has; one made in the
   backend would need a round trip for every resize.
2. **The layout is safe by construction** (`domain::linked_tiles`). Items sit in
   rows and columns. Connectors run only in the channels between rows and the
   gutters between columns, each source on a track of its own. So tiles cannot
   overlap, a connector cannot cross a tile, and two sources cannot share a line
   (the inputs of one junction join just above its dot).
   An item already shown keeps its slot when others appear. The WebView engine
   reaches the same guarantees by searching free positions and certifying the
   result, so the two shells place tiles differently.
3. **Selection stays the pane's.** An item that is a listed file *is* the pane's
   entry: it is selected, renamed, dragged, opened and given a menu as in any
   view. A file shown from elsewhere can be selected, previewed, opened and
   passed to plugins, but no file operation touches it.
4. **The backend owns what is open.** A click selects and sends `expand`; a click
   on the only selected item, its caret, or Ctrl+Enter on the tile at the cursor
   sends `toggle` (`openGroup` on a cover). Files selected some other way send
   `reveal`, so a selection is never hidden.
5. **Content is only pushed.** `fileView.open` and `fileView.event` answer with
   effects at most; groups arrive as `plugin:file-view-update`. Replies and
   pushes therefore cannot overtake each other. A change larger than a message
   comes in several frames, applied together. Each group is sent whole, and only
   when it changed. A session is closed only once its open has been answered, and
   is opened again when its package is updated.
6. **A view never leaves a pane empty.** Until the first content, for at most
   400 ms, the pane stays blank; without groups, or after an invalid update or a
   dead backend, it shows its ordinary view.
7. **The choice belongs to the pane** and is kept with its tab. The default for
   new panes is a setting.

Version 3 of `uiProtocol` also adds, all optional: files that can be reordered in
a drop zone, the `pickSaveFile` effect, the entries picked in every pane
(`context.picks`), `toggleEntryLineage`, the command a context-menu item stands
for (its shortcut is shown), files in Preview info, and up to 1,024 options in a
select. A dialog with `scope: "pane"` now covers only its pane in a split tab.

## Consequences

- Any package can group a folder's files this way without layout code.
- A view that is not grouped tiles (a timeline, a map) needs a description of its
  own.
- The layout exists once in each shell, with different positions. What an
  expansion shows is the same: TraceExplorer checks its Rust rules against the
  WebView's on generated histories.
