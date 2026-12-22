# #2022 — GPUI shell: Open with… headless test gotchas

Two things cost time while porting Open with… (#822) to the GPUI shell.

**GIO finds a type's handlers through `mimeinfo.cache`, not the entries.**
A private `$XDG_DATA_HOME/applications/x.desktop` with `MimeType=text/plain;`
is listed by `g_app_info_get_all()` but not by `get_all_for_type("text/plain")`
until the folder also has the index `update-desktop-database` writes:

```
[MIME Cache]
text/plain=x.desktop;
```

`tests/ui_open_with.rs` writes both, sets `XDG_DATA_HOME`, `XDG_CONFIG_HOME`
and `GIO_USE_VFS=local` once per test binary before the first GIO call (GIO
reads the XDG folders once per process), and keeps the system data dirs for
the shared MIME database. Launches go through the recording
`AppState::open_with.launch` seam; no application is ever started.

**A key bound anywhere on the focus path never reaches `capture_key_down`.**
GPUI dispatches a keystroke's bindings before any key listener, capture phase
included, and gpui-component's Root binds Tab / Shift+Tab (`root::Tab`,
`root::TabPrev`, not exported). A modal that moves its own focus on Tab must
bind Tab in its own key context (`ui/open_with.rs::bind`, the deeper context
wins); a capture listener sees only unbound keys (Escape, Enter, arrows). The
same ordering is why the chooser swallows `actions::Run` with an `on_action`
on its card: window shortcuts (the palette) are bindings, so they would run
under the modal otherwise.
