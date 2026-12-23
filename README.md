# Tauri Explorer

[![CI](https://github.com/xnmp/tauri-explorer/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/xnmp/tauri-explorer/actions/workflows/ci.yml)
[![Release](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fgithub.com%2Fxnmp%2Ftauri-explorer%2Freleases%2Fdownload%2Fupdate-channel%2Flatest-alpha.json&query=%24.version&prefix=v&label=release)](https://github.com/xnmp/tauri-explorer/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

**A file manager with Ctrl+P, Ctrl+Shift+F, and a command palette.** Linux, Windows and macOS. No telemetry ([privacy policy](docs/code-signing-policy.md#privacy-policy)).

### → [Try it in your browser: tauri-explorer.vercel.app](https://tauri-explorer.vercel.app)

The site runs the app's earlier web version, which looks and works much the same. Press `Ctrl+P`.

⭐ **If it's useful to you, please star the repo.** It's how other people find it.

![Ctrl+P quick-open, Ctrl+Shift+F content search, and the command palette switching to Tiles view](screenshots/readme/demo.gif)

> **Early alpha.** It's the author's daily file manager, but expect rough edges, especially outside Linux. **[Join the alpha](https://github.com/xnmp/tauri-explorer/discussions/2150)**: testers are invited in small batches, one platform at a time.

## Install

Download from the [releases page](https://github.com/xnmp/tauri-explorer/releases): AppImage/deb/rpm, MSI, or dmg.

```bash
# macOS (Apple Silicon), signed and self-updating
brew install --cask xnmp/tap/tauri-explorer

# Arch: installs the latest release through pacman
git clone https://github.com/xnmp/tauri-explorer && cd tauri-explorer && ./arch_install.sh

# Nix (Linux, flakes)
nix run github:xnmp/tauri-explorer
```

```powershell
# Windows, through Scoop
scoop bucket add xnmp https://github.com/xnmp/scoop-bucket
scoop install xnmp/tauri-explorer

# Windows: build and install from source
irm https://raw.githubusercontent.com/xnmp/tauri-explorer/main/windows_install.ps1 | Invoke-Expression
```

With Scoop, update with `scoop update tauri-explorer`, not the app's own updater, which runs the regular installer. The bucket can be a few hours behind a new release.

Windows binaries aren't code-signed yet, so SmartScreen warns on first launch ([Code signing policy](docs/code-signing-policy.md)).

[INSTALL.md](INSTALL.md) covers the other install routes, command-line flags, using the app as the Linux system file picker, and installing plugins.

## Bugs and feedback

Command Palette → **Report Issue**, or [open an issue](https://github.com/xnmp/tauri-explorer/issues/new/choose). If the app won't start, attach the output of `tauri-explorer --diagnostics`.

## Develop

The app is native: Rust drawing through [GPUI](https://www.gpui.rs/). Requires [Rust](https://rustup.rs/) and the [build packages](INSTALL.md#building).

```bash
cd src-tauri/crates/explorer-gpui
cargo run -- [FOLDER]   # run the app
cargo test              # its tests
```

The browser demo and the app up to v0.43 are the older Tauri and Svelte shell in `src/` and `src-tauri/src/`, which shares its backend crates with the app.

See [CONTRIBUTING.md](CONTRIBUTING.md) and the [changelog](CHANGELOG.md).
