# #2020 — WebKitGTK 2.54.4+ strips `file://` from `text/uri-list` and non-reactive `useDropTarget` epoch

**Symptom.** On Arch Linux after upgrading `webkit2gtk-4.1` to `2.54.4-1`,
dragging files inside Explorer failed silently: the first drag highlighted the
destination folder but dropping did nothing, and subsequent drags in the same
directory stopped highlighting folders altogether. CI (`ubuntu-latest`,
`webkit2gtk-4.1 2.52.6`) stayed green.

**Causes.**
1. **WebKitGTK 2.54.4 CVE-2025-13947 hardening.** When web JS writes a
   `file://` URL to `dataTransfer.setData("text/uri-list", ...)`, WebKitGTK
   2.54.4 omits `text/uri-list` from `gtk_drag_begin_with_coordinates`
   (`targets = [text/html, org.webkitgtk.WebKit.custom-pasteboard-data]`).
   Wry's GTK drop handler only triggers on `text/uri-list`, so native
   `Enter`/`Drop` never fired — while `adopt_html5_file_drag` had already
   acknowledged native ownership, suppressing the DOM `drop` fallback.
2. **Non-reactive `epoch` in `useDropTarget`.** `src/lib/composables/use-drop-target.svelte.ts`
   declared `let epoch = feedbackEpoch;` instead of `$state(feedbackEpoch)`.
   After `retireDropFeedback()` incremented `feedbackEpoch`, Svelte 5
   short-circuited `epoch === feedbackEpoch && (dropTargets[path] ?? false)` to
   `false` and stopped tracking `dropTargets`; subsequent drags updated plain
   `epoch` without invalidating the template binding. Vitest missed it because
   SSR transform mode runs without fine-grained client signal tracking.

**Fix.**
1. **Trusted-Rust `text/uri-list` export via URN carrier.** On Linux Tauri
   filesystem drags, `html5-file-drag.svelte.ts` sets `text/uri-list` to
   `urn:tauri-explorer:file-drag:<session>` (`html5NativeFileDragUri`) instead
   of `file://...` and stages validated `PathBuf`s in `linux_html5.rs` before
   `with_webview`. WebKitGTK 2.54.4 advertises `text/uri-list` for `urn:`
   URIs; our GTK `drag-data-get` AFTER handler resolves the session (from
   adopted `Lifecycle` or staged paths) and replaces the payload with verified
   `file://` URIs via `data.set_uris(...)`, stripping the carrier on
   `_NETSCAPE_URL` or any unadopted `text/uri-list` request so internal URNs
   never leak.
2. **Defense-in-depth `list_targets()` fallback.** `connect_drag_begin` inspects
   `context.list_targets()`. If a future WebKitGTK omits `text/uri-list` even
   for the URN carrier, `linux_html5.rs` returns `Outcome::FallbackToDom` /
   `ObserveError::MissingUriList` without fencing DOM, and `use-external-drag`
   releases the native lease (`domFallback: true` -> `lease.failed()`) so DOM
   drops handle the gesture instead of swallowing it.
3. **Reactive drop-target epoch.** Changed `let epoch = $state(feedbackEpoch)`
   in `use-drop-target.svelte.ts` (matching `useBackgroundDropFeedback`).

**Tests.**
- Client-compiled Svelte 5 reactivity regression in
  `tests/composables/drop-feedback-retire.test.ts`.
- Carrier & `domFallback` unit tests in `tests/domain/file-drop.test.ts`,
  `tests/state/html5-file-drag.test.ts`, and
  `src-tauri/src/native_file_drag/linux_html5.rs`.
- Native GTK WebKitGTK 2.54.4 verification via `e2e-tauri/specs/file-drag.spec.ts`.
