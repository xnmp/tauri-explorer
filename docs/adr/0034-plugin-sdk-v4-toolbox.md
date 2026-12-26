# ADR 0034: Plugin SDK v4, a toolbox of host-drawn controls

Status: Accepted 2026-12-23 (#2078). Settles the design question ADR 0032 and
ADR 0033 left to Stage C.

Governs: `src-tauri/crates/explorer-platform/src/installed_plugins/ui_protocol.rs`,
`src-tauri/crates/explorer-gpui/src/ui/plugin_surface.rs`,
the `uiProtocol` and `contributes` manifest fields

## Context

ADR 0033 hosts plugins as data: no web view and no package JavaScript. SDK v3
packages draw their dialogs with Svelte, so in the native shell, the released
app since v0.50.0, they had commands and jobs but no interface. They needed a
way to describe one.

## Decision

**A package's backend describes each surface as a tree of controls from a fixed
set. The shell draws the tree and sends events back.**

1. **Contributions are static.** The manifest's `contributes` lists commands,
   context-menu items, settings sections, dialogs, Preview info, image-editor
   tools, Details columns and file icons, with a selection predicate the host evaluates itself. Menus and the
   palette therefore never start a backend. One that must act by itself, such as
   connecting something the user wants connected, names a `startupMethod`, which
   the host calls once as the app starts.
2. **The control set** is the `UiNode` enum:
   - layout: column, row, split pane, card, divider;
   - content: heading, text, badge, banner, key-value list, list, spinner, empty
     state;
   - input: text input, select, menu, toggle, number input, button, file drop
     zone.

   A control says what it is for (a tone, a variant, `compact`, `searchable`),
   never a colour, font or position. The host owns theme, focus, keyboard,
   scrolling and layout.
3. **The backend owns the state.** `ui.open` returns a view, each `ui.event`
   returns the next one, and the backend can push an update. Whatever the host
   must do is one of a fixed set of effects (`UiEffect`): close, toast, open a
   dialog, settings or the image editor, reveal a file, open a folder, refresh
   folders or jobs, start jobs. A job started this way belongs to the Jobs panel,
   and outlives its dialog.
4. **Everything is validated and bounded** before it is drawn: depth, node
   count, options, text length. A secret field is write-only; its value is
   cleared on submit and never sent back.
5. **`uiProtocol` is versioned apart from `sdkVersion`.** A host accepts versions
   1 up to its own. A version only adds optional fields, controls or effects.
   Unknown fields are refused, so a package that uses an addition must declare
   its version, and an older host refuses to install that package instead of
   drawing half of it. Changing or removing something takes a new SDK version.
   Version 2 added fixed heights, header actions, composer toolbars, compact
   fields, grouped and searchable selects, menus, image tiles and job starts.
   Version 3 added right-click menus on compact selects. Version 4 added the
   `openFolder` effect, which the host refuses to a package that declares an
   older version, and `startupMethod`. Version 5 added `detailColumns` and
   `fileIcons` (`docs/plugin-detail-columns.md` § SDK v4 packages).
6. **SDK v3 packages migrate by describing their surfaces from their backend.**
   A v4 package may still carry a web frontend for the WebView shell; the native
   shell ignores it. Without `uiProtocol` a package keeps its jobs and services
   and has no interface. TraceExplorer and Image Generation have migrated.
7. **No arbitrary web content**, in either form: not embedded (ADR 0033), and no
   helper window. A package that needs a page can open the user's browser. A
   surface the controls cannot express is a reason to add a control.
8. **File views have their own description.** A folder view needs data the
   controls do not carry (tiles, thumbnails, a selection shared with the pane, a
   graph layout). Version 3 describes one kind: ADR 0035.

## Consequences

- One interface per package, in Rust next to its logic, testable as plain data.
- Every keystroke that a view depends on is a round trip to the backend. The
  host keeps the text being typed, so typing does not wait for it.
- Packages look like the app and cannot have a look of their own.
- A new control costs a node, its validation, its native drawing and tests in
  both repositories.
