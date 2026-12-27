# Install and usage details

The [README](README.md) has the short version. This page has every install route, the command-line flags, the Linux file-picker setup and plugin installation.

## Install

Grab the newest release from the [releases page](https://github.com/xnmp/tauri-explorer/releases) — AppImage/deb/rpm, MSI, or dmg. On Linux it can also [replace your system file picker](#use-as-system-file-picker).

```bash
# macOS (Apple Silicon): the signed release via Homebrew. The app then
# updates itself.
brew install --cask xnmp/tap/tauri-explorer

# macOS (Apple Silicon or Intel) — one command; builds from source (checks
# for git/rustup/bun/cmake/nasm/Xcode CLT, clones, builds), installs
# to /Applications, and clears the quarantine flag (sudo only if needed).
# Takes a few minutes since it compiles Rust — see "Building" below for a
# manual walkthrough of the same steps.
curl -fsSL https://raw.githubusercontent.com/xnmp/tauri-explorer/main/mac_install.sh | bash

```

The macOS DMG (Apple Silicon) is signed with a Developer ID and notarized, so it opens without any quarantine workaround. Windows binaries aren't code-signed yet and show a SmartScreen warning on first launch. The release page, the Homebrew cask on macOS (updated by every release, #1876) and the [Scoop bucket](#windows-scoop) on Windows are the supported binary install routes; the repository-root `PKGBUILD` provides an Arch source build. The winget manifests have been removed, and the `packaging/aur` binary recipe is published to the AUR as `tauri-explorer-bin` only once the maintainer has [switched that on](docs/linux-repos.md).

Packages from a release built with the [package repositories](docs/linux-repos.md) switched on register an APT or DNF repository when installed, and new versions then arrive with `apt upgrade` or `dnf upgrade`. To stop that, set `Enabled: no` in `/etc/apt/sources.list.d/tauri-explorer.sources` or `enabled=0` in `/etc/yum.repos.d/tauri-explorer.repo`. Removing the package removes the repository. Earlier packages register nothing, so install one newer package by hand first.

On Arch, run `./arch_install.sh` from a checkout to install the latest release through pacman without compiling: it asks for your sudo password first, then repackages the release `.deb`, verifies it against GitHub's published digest, and replaces any earlier source or binary package. If that version is already installed, it does nothing, unless the checkout itself is newer (a version whose release is not published yet). In that case, or when no prebuilt package can be used (for example on aarch64 or offline), it sends a desktop notification and asks before building from source; `--yes` accepts that build for unattended runs. The release binary has no AVIF thumbnails, which only source builds enable.

Use `./arch_install.sh --source` to build and install the current checkout instead. Cargo recompiles only what changed since the last build. The package under `/usr` is the only install: per-user copies of the launcher (`~/.local/bin/tauri-explorer`), desktop entry, or file-chooser portal files would shadow it, so the script moves them to `~/.local/state/tauri-explorer/retired-overrides/` and reports any still-running instance that needs to quit. Both routes retire these copies. To keep the slow build off the critical path, run `./arch_install.sh --build-only` ahead of time (no sudo), then `./arch_install.sh --install-only` installs that package in seconds; it warns if the checkout has changed since the build.

If a matching TraceExplorer `.teplugin` exists in `$HOME/Repos/TraceExplorer/package`, the Arch script queues the latest version for validated installation on the next app launch. Override its file or directory with `--plugin-path PATH` or `TRACE_EXPLORER_PLUGIN_PATH`. Missing packages are optional; plugin installation runs as the invoking user, after the host package succeeds. Startup uses the ordinary package validator and rollback flow. Failed requests move to `pending-plugins/failed` under the user config directory and surface as an error; rerun the script to retry a corrected package.

The default Arch package build timestamp follows the latest Git commit, or `package.json` modification time for source archives. Set `SOURCE_DATE_EPOCH` explicitly to override it.

File Cut verifies native clipboard ownership before moving the source, on X11, Wayland (with `wl-clipboard`, on compositors that support the clipboard data-control protocol, such as Sway, Hyprland and KDE Plasma), Windows, and macOS. On Wayland compositors without data-control, Cut is refused and Copy remains available. If another program changes the clipboard between Cut and Paste, Paste copies instead of moving. Where ownership cannot be proven (for example, a remote-desktop session that re-renders every clipboard change), Cut reports it and Copy remains available.

### Windows: Scoop

```powershell
scoop bucket add xnmp https://github.com/xnmp/scoop-bucket
scoop install xnmp/tauri-explorer
```

Update with `scoop update tauri-explorer`, not the app's own updater, which runs the regular installer. The [bucket](https://github.com/xnmp/scoop-bucket) picks up new releases on a schedule, so it can be a few hours behind.

### Windows: build and install from source

In PowerShell, one command downloads, builds, and installs the latest source:

```powershell
irm https://raw.githubusercontent.com/xnmp/tauri-explorer/main/windows_install.ps1 | Invoke-Expression
```

The script identifies any missing Git, Rust, Bun, CMake, NASM, or Visual Studio C++ Build Tools and prints the corresponding `winget` command. To build an existing checkout instead, run `./windows_install.ps1` from its root.

## Command line

```bash
tauri-explorer [--new-tab] [PATH]
```

`PATH` (absolute or relative to the current directory) is the folder to open; without it, Explorer opens the directory it was launched from. On Linux, launching again while Explorer is running hands the location to that instance, which opens it in a new window. Add `--new-tab` (before or after the path) to open it as a new tab in the most recently focused Explorer window instead, and bring that window to the front. When no instance is running, `--new-tab` opens a window as usual. Use `--` before a path that begins with `--`. On macOS and Windows each launch currently starts its own window, so `--new-tab` has no effect there.

### If the app won't start

```bash
tauri-explorer --diagnostics
```

prints the app version, environment summary (OS, session, install method), the log folder, the newest crash report and the last 50 warning/error log lines, then exits without opening a window. Paste the output into a [bug report](https://github.com/xnmp/tauri-explorer/issues/new?template=bug_report.yml). On macOS run the binary inside the bundle (`/Applications/tauri-explorer.app/Contents/MacOS/tauri-explorer --diagnostics`); on Windows pipe or redirect it (`tauri-explorer.exe --diagnostics | more`, or `> diagnostics.txt`) so the prompt waits for the output.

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

Requires [Rust](https://rustup.rs/), CMake and NASM, plus:

- **Debian/Ubuntu:** `sudo apt install build-essential pkg-config cmake nasm libasound2-dev libdbus-1-dev libglib2.0-dev libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libwayland-dev libfontconfig-dev libvulkan-dev`
- **Fedora:** `sudo dnf install gcc-c++ cmake nasm alsa-lib-devel dbus-devel glib2-devel libxkbcommon-devel libxkbcommon-x11-devel libxcb-devel wayland-devel fontconfig-devel vulkan-loader-devel`
- **macOS:** Xcode's command line tools (`xcode-select --install`)
- **Windows:** Visual Studio C++ Build Tools

```bash
scripts/build-app.sh   # the release executable: src-tauri/target/release/tauri-explorer
```

On Linux the app draws through Vulkan, so it needs a Vulkan driver (Mesa's works, its software renderer included). [CONTRIBUTING.md](CONTRIBUTING.md) covers development builds and tests.

### Nix

On Linux with [Nix](https://nixos.org/download) (flakes enabled), no manual dependency install needed:

```bash
nix run github:xnmp/tauri-explorer          # build + launch, no install
nix profile install github:xnmp/tauri-explorer  # install to your profile
```

`nix build github:xnmp/tauri-explorer` produces the same app at `./result/bin/tauri-explorer`. Nix compiles it from source, so the first build takes a while.

In a NixOS or Home Manager flake, make it follow your system's nixpkgs. The app loads your system's graphics drivers, and a copy built with an older glibc than theirs cannot open a window:

```nix
inputs.tauri-explorer = {
  url = "github:xnmp/tauri-explorer";
  inputs.nixpkgs.follows = "nixpkgs";
};
# then add to environment.systemPackages or home.packages:
#   inputs.tauri-explorer.packages.${system}.default
```

To update, run one of these. The app tells you when there is a new version.

```bash
nix profile upgrade tauri-explorer   # installed to your profile
nix flake update tauri-explorer      # in your flake; then rebuild as usual
```

For local development, `nix develop` (or `.envrc` + [direnv](https://direnv.net/)) drops you into a shell with the Rust toolchain and every system library the app needs — no distro package install required:

```bash
nix develop
cd src-tauri/crates/explorer-gpui && cargo run
```

## Install a plugin from the command line

Run `tauri-explorer --install-plugin "/path/to/package.teplugin"`.
If Explorer is open, the CLI copies the package into its restart queue and reports that it
was queued. Explorer validates and installs it on the next launch and shows a toast with the installed version. If the profile is idle
and has no pending requests, the CLI installs it immediately. On Windows, use `Start-Process -Wait -PassThru` from
PowerShell when a script needs the exit code.

## Performance

Measured on Linux (release build, warm cache): a flat 100,000-entry folder opens in a median 266 ms and a 500,000-entry one in 1.65 s. Method and reproduction steps: [docs/performance.md](docs/performance.md).
