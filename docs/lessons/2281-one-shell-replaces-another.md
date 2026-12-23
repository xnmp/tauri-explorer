# #2281 — Replacing the released shell: what the parity ledger missed

The GPUI shell passed its parity ledger, yet four things that only show in an
installed copy were missing, because each lived in the old shell's `main` or
in its packaging, not in a feature:

- **Entry modes.** `--diagnostics` and the process supervisor's own
  executable mode (Linux and macOS) were not served, so each streaming plugin
  job would have opened another window. `tests/cli_modes.rs` runs the real
  executable.
- **Self-update.** The updater library and the notice both existed and were
  tested, each against a double, but the app's checker only ever announced.
  Test the wiring, not only its two ends.
- **CI on the other systems.** The macOS and Windows runs had failed for
  twenty pushes unnoticed: a test import was gated to Linux. A suite nobody
  gates on is a suite nobody reads; `gpui-platforms.yml` now gates releases.
- **Tauri's bundler assumes a webview on Linux.** It adds WebKitGTK and GTK to
  every package whatever the executable links, so Linux packages need another
  packer. On Windows and macOS `cargo tauri bundle` packs any executable
  staged under the app's name.

An update that ends in `std::process::exit` skips the quit hooks, and the next
start then reports a crash. Use GPUI's `restart`, which waits for this process
to end before it starts the new one, so single-instance hand-off cannot reach
the dying one.

## The bundler was also a build configuration

`cargo tauri build` sets `STATIC_VCRUNTIME` for the build it starts, so the
WebView app never needed the VC++ runtime. Building the app with `cargo build`
and only bundling with Tauri lost that: the exe would import
`VCRUNTIME140.dll`, which the installers do not ship and CI runners do have.
The crate's `.cargo/config.toml` now links the runtime statically, and the
Windows package job reads the exe's import table. When a tool stops doing a
build step, list what else it set for that step.

- **C code built by CMake picks its own VC++ runtime.** With `crt-static` on,
  the Rust and `cc` objects moved to the static runtime, but the vendored AVIF
  library kept CMake's default (the DLL one), and tests failed to link with
  `unresolved external symbol __imp_log1p`. Its `build.rs` now sets
  `CMAKE_MSVC_RUNTIME_LIBRARY` to match. `cargo xwin check` never links, so only
  a Windows build shows this.
