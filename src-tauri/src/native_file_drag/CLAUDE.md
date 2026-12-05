# Native file drag rules

GNOME Wayland native drags consume keyboard events in Mutter. In-app copy intent
comes from the source connection's first `wl_keyboard` Enter/Modifiers pair after
the grab releases (`native_file_drag/wayland_intent.rs`), frozen by focus serial;
querying GTK or tracking DOM keys during the grab is stale. Keep this channel
independent of OS action negotiation and retain the result through source
completion. Missing restoration cancels the in-app drop rather than guessing a
destructive move (#1100).

On Linux Tauri, JS never writes `file://` into `text/uri-list` (WebKitGTK
2.54.4+ omits `text/uri-list` from `gtk_drag_begin_with_coordinates` for
web-authored `file://` URIs, #2020). JS writes `urn:tauri-explorer:file-drag:<session>`,
and `linux_html5.rs` swaps it for verified `file://` URIs in GTK `drag-data-get`
(or blanks it so internal URNs never leak). If `drag-begin` reports a non-empty
target list without `text/uri-list`, fall back to DOM (`FallbackToDom` /
`domFallback`) instead of swallowing DOM drops.
