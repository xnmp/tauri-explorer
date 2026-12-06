# Clipboard rules

The worker, coordinator and per-OS backends live here in the platform crate
(#2027); the app's `src-tauri/src/clipboard/mod.rs` only wraps them as Tauri
commands and emits `app://clipboard-sync` from the accepted job's `notify`.

File clipboard writes are accepted by the process-wide Rust worker. Publish
its revision invalidation from the accepted native job too: the originating
renderer can close before its IPC response and otherwise leave surviving
windows with stale clipboard state. Controlled ordering tests belong around
`spawn_worker`'s backend, not only a serialized frontend mock. Another
shell's tests start a production worker over the in-memory OS clipboard with
`fake_backend::FakeOs::file_clipboard` and can serve the in-process Wayland
data-control compositor with `serve_wayland_test_compositor`; both exist only
under `cfg(test)` or the `test-support` feature (#2046). Native hook builds
can hold a write with a hidden `.<filename>.clipboard-hold` sidecar (30-second
failure guard); `.queued` and `.started` sidecars acknowledge native progress.

Clipboard routing and availability share the app's
`src-tauri/src/clipboard/report.rs` (built on `content::read_report_image`
here); test mixed image/file clipboard owners. Report attachments read copied
files through it (ordered file snapshot, one copied video file, image-data
fallback): see `website/api/CLAUDE.md`. The real-clipboard Cut ownership test
(`native_clipboard_ownership`, `rust-platforms.yml`) runs with
`-p explorer-platform`. Native Windows clipboard probes: `e2e-tauri/CLAUDE.md`.
