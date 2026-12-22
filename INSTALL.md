# Install and usage details

The [README](README.md) has the short version. This page has every install route, the command-line flags, the Linux file-picker setup and plugin installation.

## Install

Grab the newest release from the [releases page](https://github.com/xnmp/tauri-explorer/releases) — AppImage/deb/rpm, MSI, or dmg. On Linux it can also [replace your system file picker](#use-as-system-file-picker).

```bash
# macOS (Apple Silicon): the signed release via Homebrew. The app then
# updates itself.
brew install --cask xnmp/tap/tauri-explorer

# macOS (Apple Silicon or Intel) — one command; builds from source (checks
# for git/rustup/bun/Xcode CLT, clones, builds via the Tauri CLI), installs
# to /Applications, and clears the quarantine flag (sudo only if needed).
# Takes a few minutes since it compiles Rust — see "Building" below for a
# manual walkthrough of the same steps.
curl -fsSL https://raw.githubusercontent.com/xnmp/tauri-explorer/main/mac_install.sh | bash

```

The macOS DMG (Apple Silicon) is signed with a Developer ID and notarized, so it opens without any quarantine workaround. Windows binaries aren't code-signed yet and show a SmartScreen warning on first launch. The release page and, on macOS, the Homebrew cask (updated by every release, #1876) are the supported binary install routes; the repository-root `PKGBUILD` provides an Arch source build. The winget manifests have been removed, and the `packaging/aur` binary recipe is published to the AUR as `tauri-explorer-bin` only once the maintainer has [switched that on](docs/linux-repos.md).

Packages from a release built with the [package repositories](docs/linux-repos.md) switched on register an APT or DNF repository when installed, and new versions then arrive with `apt upgrade` or `dnf upgrade`. To stop that, set `Enabled: no` in `/etc/apt/sources.list.d/tauri-explorer.sources` or `enabled=0` in `/etc/yum.repos.d/tauri-explorer.repo`. Removing the package removes the repository. Earlier packages register nothing, so install one newer package by hand first.

On Arch, run `./arch_install.sh` from a checkout to install the latest release through pacman without compiling: it asks for your sudo password first, then repackages the release `.deb`, verifies it against GitHub's published digest, and replaces any earlier source or binary package. It does nothing if that version is already installed. When no prebuilt package can be used (for example on aarch64 or offline), it sends a desktop notification and asks before building from source; `--yes` accepts that build for unattended runs. The release binary has no AVIF thumbnails, which only source builds enable.

Use `./arch_install.sh --source` to build and install the current checkout instead. Repeated source builds reuse frontend assets when their inputs and output contents are unchanged, avoiding an unnecessary Rust release relink. Dependencies are still prepared and Cargo checks native changes each time. Use `./arch_install.sh --rebuild` to force fresh frontend assets; source changes and missing or modified outputs rebuild automatically. Cold builds and builds after frontend or native changes still compile the optimized release. After generating new embedded assets, Cargo can require one additional native compile before its cache settles. The package under `/usr` is the only install: per-user copies of the launcher (`~/.local/bin/tauri-explorer`), desktop entry, or file-chooser portal files would shadow it, so the script moves them to `~/.local/state/tauri-explorer/retired-overrides/` and reports any still-running instance that needs to quit. Both routes retire these copies. To keep the slow build off the critical path, run `./arch_install.sh --build-only` ahead of time (no sudo), then `./arch_install.sh --install-only` installs that package in seconds; it warns if the checkout has changed since the build.

If a matching TraceExplorer `.teplugin` exists in `$HOME/Repos/TraceExplorer/package`, the Arch script queues the latest version for validated installation on the next app launch. Override its file or directory with `--plugin-path PATH` or `TRACE_EXPLORER_PLUGIN_PATH`. Missing packages are optional; plugin installation runs as the invoking user, after the host package succeeds. Startup uses the ordinary package validator and rollback flow. Failed requests move to `pending-plugins/failed` under the user config directory and surface as an error; rerun the script to retry a corrected package.

The default Arch package build timestamp follows the latest Git commit, or `package.json` modification time for source archives. Set `SOURCE_DATE_EPOCH` explicitly to override it.

File Cut verifies native clipboard ownership before moving the source, on X11, Wayland (with `wl-clipboard`, on compositors that support the clipboard data-control protocol, such as Sway, Hyprland and KDE Plasma), Windows, and macOS. On Wayland compositors without data-control, Cut is refused and Copy remains available. If another program changes the clipboard between Cut and Paste, Paste copies instead of moving. Where ownership cannot be proven (for example, a remote-desktop session that re-renders every clipboard change), Cut reports it and Copy remains available.

### Windows: build and install from source

In PowerShell, one command downloads, builds, and installs the latest source:

```powershell
irm https://raw.githubusercontent.com/xnmp/tauri-explorer/main/windows_install.ps1 | Invoke-Expression
```

The script identifies any missing Git, Rust, Bun, or Visual Studio C++ Build Tools and prints the corresponding `winget` command. To build an existing checkout instead, run `./windows_install.ps1` from its root.

## Command line

```bash
tauri-explorer [--new-tab] [PATH]
```

`PATH` (absolute or relative to the current directory) is the folder to open; without it, Explorer opens the directory it was launched from. On Linux, launching again while Explorer is running hands the location to that instance, which opens it in a new window. Add `--new-tab` (before or after the path) to open it as a new tab in the most recently focused Explorer window instead, and bring that window to the front. When no instance is running, `--new-tab` opens a window as usual. Use `--` before a path that begins with `--`. On macOS and Windows each launch currently starts its own window, so `--new-tab` has no effect there.

### If the app won't start

```bash
tauri-explorer --diagnostics
```

prints the app version, environment summary (OS, webview, session, install method), the log folder, the newest crash report and the last 50 warning/error log lines, then exits without opening a window. Paste the output into a [bug report](https://github.com/xnmp/tauri-explorer/issues/new?template=bug_report.yml). On macOS run the binary inside the bundle (`/Applications/tauri-explorer.app/Contents/MacOS/tauri-explorer --diagnostics`); on Windows pipe or redirect it (`tauri-explorer.exe --diagnostics | more`, or `> diagnostics.txt`) so the prompt waits for the output.

## Use as system file picker

On Linux, Tauri Explorer provides an `xdg-desktop-portal` FileChooser backend.
Portal backends are selected by your desktop portal configuration; installing the
package alone does not replace an existing GTK or desktop-specific file picker.

To select Tauri Explorer for file-picker requests, create
`~/.config/xdg-desktop-portal/portals.conf` with:

```ini
[preferred]
org.freedesktop.impl.portal.FileChooser=tauri-explorer
```

Restart `xdg-desktop-portal` or sign out and back in after changing the file.
The picker uses the requesting application's exported parent window when available.
On Hyprland, floating rules may be used, but omit monitor `center` rules for the
picker to let the compositor place it over its parent.

Inside the picker, type a name prefix to select an entry and press Enter to open
a folder or confirm a file. Ctrl+F filters the active column; Escape clears the
filter before cancelling the dialog. Ctrl+P opens recent files and frequently
used folders, with fuzzy search as you type.

## Building

Requires [Rust](https://rustup.rs/), [Bun](https://bun.sh/), and [Tauri v2 prerequisites](https://v2.tauri.app/start/prerequisites/).

```bash
bun install
bun run start     # dev server
bun run build     # production build
bun run test      # unit tests
bun run test:e2e  # browser e2e
```

### Nix

On Linux with [Nix](https://nixos.org/download) (flakes enabled), no manual dependency install needed:

```bash
nix run github:xnmp/tauri-explorer          # build + launch, no install
nix profile install github:xnmp/tauri-explorer  # install to your profile
```

`nix build github:xnmp/tauri-explorer` produces the same release binary at `./result/bin/tauri-explorer`, built via nixpkgs' `cargo-tauri.hook` (same `--profile release` + `tauri/custom-protocol` path the Tauri CLI itself uses — not a bare `cargo build --release`, which yields a dev-mode binary).

For local development, `nix develop` (or `.envrc` + [direnv](https://direnv.net/)) drops you into a shell with the Rust toolchain, Bun, Node, and every WebKitGTK/GTK system dependency Tauri v2 needs already on `PKG_CONFIG_PATH` — no distro package install required:

```bash
nix develop
bun install
bun run start
```

## Install a plugin from the command line

Run `tauri-explorer --install-plugin "/path/to/package.teplugin"`.
If Explorer is open, the CLI copies the package into its restart queue and reports that it
was queued. Explorer validates and installs it on the next launch and shows a toast with the installed version. If the profile is idle
and has no pending requests, the CLI installs it immediately. On Windows, use `Start-Process -Wait -PassThru` from
PowerShell when a script needs the exit code.

## Performance

Measured on Linux (release build, warm cache): a flat 100,000-entry folder opens in a median 266 ms and a 500,000-entry one in 1.65 s. Method and reproduction steps: [docs/performance.md](docs/performance.md).
