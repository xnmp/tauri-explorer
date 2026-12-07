# #2054 — Inline new-folder editor did not match rows with thumbnails

With "Thumbnails in Details and List" on, Details rows grow to 58px and draw a
48px icon box, but `InlineNewFolder.svelte` always drew `FileIcon size="small"`.
The editor also had private geometry: `padding: 0 12px` with no row border
(rows use `padding: 4px 16px` plus a transparent border carrying the
selection-indicator edge), no Folder Peek caret gutter (22px in Details, a
24px left pad in column-flow List), and a 12px input spanning the whole row
instead of the 13px name confined to the Name column. A new folder therefore
looked unlike every row around it.

Root cause: the editor was a second, hand-copied rendering of a row that
silently diverged when rows gained thumbnails and peek carets. The icon choice
now lives in one component, `RowIcon.svelte`, used by `FileItem`, `ListView`,
`ListColumnsView` and the editor. The editor mirrors the row box it sits among:
FileItem's grid/padding/border and Name cell in Details (caret slot when
`explorer.peekCaretsShown`), ListView's `.list-item` box, and ListColumnsView's
`.list-entry` box (26px inside its 30px slot, caret pad). The input pulls left
by its border + padding (7px), like the rename box, so typed text starts at a
row name's x.

When row geometry changes (padding, gutters, icon box), change the editor with
it. `e2e/inline-new-folder-row-layout.spec.ts` compares the editor's icon box
and name x against a real row in Details and List, Folder Peek on and off; it
failed before the fix (16px icon vs 48px).
