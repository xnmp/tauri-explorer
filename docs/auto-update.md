# Automatic updates (#1679)

Tauri Explorer replaces itself with signed releases when **Settings → Behavior →
Install Updates Automatically** is on (the default) and the install can do so
safely. Otherwise it keeps the notify-only notice from #185 ("X is available —
View release").

## What the user sees

1. About 5 s after startup, at most once a day, the app checks for a release.
2. On a self-updatable install the update is downloaded and its signature
   verified in the background; the notice then reads *"X is ready to install —
   Restart now / Later"*.
3. **Restart now** first saves the window's open tabs (a restart skips the
   close handlers that normally do), then installs and relaunches; the main
   window restores its tabs. Like quitting, it ends work in progress;
   interrupted file transfers go through the usual recovery path.
   - macOS / AppImage: the files are replaced and the app relaunches through
     the normal exit path. Every descriptor is marked close-on-exec first, so
     the relaunched copy does not inherit (and pin) the old AppImage mount.
   - Windows: the installer (`installMode: passive`, a progress window) takes
     over; the plugin exits the process directly, so the app's exit cleanup
     runs from the updater's `on_before_exit` hook. The NSIS installer is
     per-user. The MSI is per-machine: if its UAC prompt is declined after the
     app has exited, nothing is installed and the app must be reopened by hand.
4. **Later** keeps the download in memory for this session; the next daily
   check offers it again. If installation fails before the process exits, an
   error toast appears and **Restart now** stays available.

## Which installs self-update

Decided at runtime by `src-tauri/crates/explorer-platform/src/self_update.rs` (`Env::plan`) from
where the executable is, since one executable goes into every package. (The WebView shell reads
the bundle type its bundler embeds instead: `update_check/eligibility.rs`.)

| Install | Self-updates? | Why |
| --- | --- | --- |
| Windows NSIS `-setup.exe` / MSI | yes, each through its own installer | NSIS leaves `uninstall.exe` beside the executable; the MSI installs under Program Files. A copy anywhere else is notify only |
| macOS `.app` in a folder the user can write | yes | not from a mounted DMG or App Translocation |
| Linux AppImage | yes, when running from it and its directory is writable | the executable must lie in `$APPDIR` (an inherited `$APPIMAGE` alone could name another app's image) |
| Linux `.deb` / `.rpm` | no, notify only | the package manager owns them; `dpkg -i` cannot pull new dependencies and the plugin's password fallbacks end in a terminal `sudo`. Their updates come from the [package repositories](linux-repos.md) when those are on, and the notice says so |
| Arch (`PKGBUILD`, AUR `-bin`), Nix, dev builds | no, notify only | the system package manager owns the files |

The manifest still publishes `linux-x86_64-deb`/`-rpm` entries; only the app's
policy declines them, so enabling them later needs no release-format change.

## Release pipeline

`release.yml`:

- Each build job fails fast without `TAURI_SIGNING_PRIVATE_KEY`, then runs
  `scripts/build-app.sh`. On Windows and macOS `cargo tauri bundle` packs that
  executable with `--config src-tauri/tauri.updater.conf.json` (enables
  `bundle.createUpdaterArtifacts`, so every bundle gets a `.sig`, and macOS also
  gets `tauri-explorer.app.tar.gz`). The overlay keeps local and other CI bundle
  builds working without the key. On Linux `scripts/linux-packages.sh` packs and
  signs the `.deb`, `.rpm` and AppImage.
- On macOS, `scripts/macos-release-build.sh` rebuilds the updater archive after
  stapling the notarization ticket, re-signs it, and verifies the archived app.
- The release job renames the macOS archive to
  `tauri-explorer_<version>_aarch64.app.tar.gz`, runs
  `scripts/updater-manifest.mjs` to produce `latest-alpha.json`, and uploads
  it with the bundles and signatures. The script verifies every signature against
  `plugins.updater.pubkey` first: tauri-cli only warns when the signing secret
  does not match the embedded key, and such a release would be rejected by
  every install. Every release also uploads the v1.28.2 bridge's own manifest
  as `latest.json` (see "Version reset" below). The next step copies it to the
  `update-channel` release.
- Installed apps fetch
  `https://github.com/xnmp/tauri-explorer/releases/download/update-channel/latest-alpha.json`
  (`plugins.updater.endpoints` in `tauri.conf.json`, also read by the
  notify-only notice). 1.26–1.28.1 read
  `releases/latest/download/latest.json`. Platform keys are
  bundle-specific (`linux-x86_64-deb`, `windows-x86_64-nsis`, …) and the
  manifest deliberately has no generic `linux-x86_64` entry.

## Version reset (#1783)

Versions went from 1.28 back to the 0.28 alpha line. The updater only offers a
release it considers newer, and 1.28.1 and earlier compare plain versions
against `releases/latest` (both the self-update `latest.json` and the GitHub
API for the notice). Three rules keep every install moving:

- **Release order.** `update_check/release_order.rs` orders versions by era
  (0.0–0.27, then 1.0–1.28, then 0.28 onwards in version order, a pre-release
  before its release). It is the updater's `version_comparator` and the
  notice's comparison. `scripts/update-channel.mjs` mirrors it.
- **Every release carries the bridge manifest.** v1.28.2 is the first release
  with that order. Every release is GitHub "Latest" (#1972; until then 0.x
  releases were `--latest=false` and the repo page named v1.28.2) and uploads
  v1.28.2's own signed `latest.json`, unchanged, as its `latest.json`.
  `release.yml` downloads it from the bridge and refuses it unless
  `scripts/update-channel.mjs bridge` confirms version 1.28.2 and every
  platform served from the v1.28.2 release. An old self-updating install
  therefore always finds the bridge, and the bridge moves on to the 0.28
  line. An old notify-only install (deb, rpm) compares the API's 0.x
  `tag_name` in plain order and shows no notice; it updates by hand.
- **The update channel.** The `update-channel` prerelease is never "Latest". Its
  `latest-alpha.json` always describes the newest release. The bridge and
  every later build read only that file. `release.yml` checks it before
  publishing anything: a release that is older in release order, or a
  pre-release (it would reach every install), fails there. It uploads the
  new manifest last. Releases run one at a time (`concurrency: release`).

**Recovery.** If the channel upload fails, use "Re-run failed jobs". The
create step skips a release that is already published, and the check
accepts the channel's own version again. `--clobber` deletes the old asset
first, so until that re-run, installs find no manifest and offer nothing.

Links meant for new users point at the releases list or the channel, not
`releases/latest` (README, website, `arch_install.sh`): the channel is what
the release job verifies, and `releases/latest` serves the bridge's
`latest.json`, not the newest release's manifest.

Package managers need an epoch for the lower number. From 0.28.0 the
`PKGBUILD` and RPM carry `epoch=1`. Tauri cannot set a Debian epoch, so
`dpkg -i` installs the lower version with a downgrade warning. Windows MSI
and NSIS allow downgrades (`bundle.windows.allowDowngrades` defaults to true).

Releases published before this feature have no `latest.json`. The app then logs
`Update(self-update-unavailable)` and falls back to the notify-only notice.

## Signing key custody

- The updater keypair is a minisign key made with `cargo tauri signer generate`.
  Its public half is `plugins.updater.pubkey` in `src-tauri/tauri.conf.json`.
  Every installed copy trusts **only** that key.
- Repository secrets: `TAURI_SIGNING_PRIVATE_KEY` (the key file's contents) and
  `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.
- The maintainer's copy lives in `~/.tauri/tauri-explorer-updater.key`, with
  `.key.password` and `.key.pub` beside it. **Back these up offline.** If the
  private key is lost, existing installs cannot verify any future release. They
  then fall back to the notice, and users must reinstall manually once to
  pick up a new key.
- Rotation: publish one last release signed with the old key whose
  `tauri.conf.json` already carries the new public key, then switch the
  secrets to the new key.

## Known limitations

- The verified download stays in memory until restart (over 100 MB for an
  AppImage).
- A session that stays open past a newer release keeps offering the update it
  already downloaded; the next launch picks up the newer one.
- Each check runs from the window that performs it; the job itself is shared,
  so other windows wait for, and reuse, the same download.

## Testing

- Policy: `cargo test -p explorer-platform --lib update_check` (eligibility matrix, macOS bundle paths, release order, the notice); the endpoint pin to `tauri.conf.json` is `cargo test -p tauri-explorer --lib update_check`.
- Manifest and signature verification: `bunx vitest run tests/updater-manifest.test.ts`
  (fixture signed by the real tauri-cli with a throwaway key).
- Frontend contract (mock backend): `npx playwright test e2e/auto-update.spec.ts`.
- End-to-end on Linux: build an AppImage with an overlay that points
  `plugins.updater.endpoints` at `http://127.0.0.1:<port>/latest.json` with
  `dangerousInsecureTransportProtocol: true`, then build a version-bumped
  AppImage, serve a `latest.json` for it, and run the old AppImage under
  a private Xvfb display and D-Bus session with private `XDG_*` directories
  (the single-instance plugin would otherwise hand off to a running copy).
  After **Restart now**, check that the AppImage file's hash changed, the new
  version is running, and the old `/tmp/.mount_*` is gone.
