# Linux package repositories (#2001)

The release `.deb` and `.rpm` can register a signed repository, so `apt upgrade`
and `dnf upgrade` install new versions. The AUR package `tauri-explorer-bin` does
the same for Arch. Each is **off until the maintainer switches it on** (below);
until then releases ship as before and the job logs a warning.

## How it works

- `scripts/linux-repos.sh prepare` runs before the Linux release build. With the
  repository variable `LINUX_REPO_KEY` set, it checks the signing key and exports
  its public half; the build then adds `src-tauri/tauri.linux-repos.conf.json`, which
  bundles that key and the maintainer scripts in `packaging/linux-repos/`, and the
  bundler signs the `.rpm`.
- After the release exists, `release.yml`'s `linux-repos` job runs
  `scripts/linux-repos.sh build` and deploys the result to GitHub Pages:
  `https://xnmp.github.io/tauri-explorer/apt` and `…/rpm`. Each release replaces the
  whole site, so the repositories hold only the newest version.
- Installing the package writes `/etc/apt/sources.list.d/tauri-explorer.sources` or
  `/etc/yum.repos.d/tauri-explorer.repo`, without asking, as Chrome does. An existing
  file is never rewritten, so `Enabled: no` / `enabled=0` sticks. Removing the package
  removes the file and the key together: a source without its key breaks `apt update`.
- The update notice names apt or dnf when `update_check/system_updater.rs` finds the
  matching repository enabled, and `arch_install.sh` on Arch. It does not mention the
  AUR: change that only once `tauri-explorer-bin` is published there.

Someone who installed a package from before this was switched on has no
repository. They install one newer package by hand, once. The RPM side covers
Fedora and other systems with `/etc/yum.repos.d`; openSUSE is not covered.

## Switching it on

APT and RPM, in this order:

1. Create the key. It must be RSA (every supported rpm verifies it), have no
   passphrase and never expire: an expired key stops updates for every install.

   ```bash
   export GNUPGHOME=$(mktemp -d)
   gpg --batch --passphrase '' --quick-generate-key "Tauri Explorer packages" rsa4096 sign never
   gpg --list-secret-keys   # the 40-digit fingerprint
   gpg --armor --export-secret-keys > tauri-explorer-packages.asc
   ```

   Back `tauri-explorer-packages.asc` up offline. It is separate from the updater key.
2. In the repository settings, set **Pages → Source** to "GitHub Actions", and check
   that the `github-pages` environment allows deployments from `main`.
3. `gh secret set LINUX_REPO_PRIVATE_KEY < tauri-explorer-packages.asc`
4. `gh variable set LINUX_REPO_KEY --body <fingerprint>`. This is the switch.

**Do not unset `LINUX_REPO_KEY` after a release has shipped with it.** The next
package would lack the key while the registered source remains, and `apt update`
would then report an error on those machines.

AUR:

1. Create an [AUR account](https://aur.archlinux.org/register) and an SSH key for it
   (`ssh-keygen -t ed25519 -N '' -f aur`), and add `aur.pub` to the account.
2. `gh secret set AUR_SSH_KEY < aur`. The next release's `aur` job creates
   `tauri-explorer-bin` and every later one updates it (`scripts/publish-aur.sh`).
   Installs made by `arch_install.sh` have the same package name, so yay and paru
   then update those too.

## When a publish fails

The release itself is complete; use "Re-run failed jobs". Until the first
`linux-repos` deployment succeeds, machines that installed the new package see an
error for this source in `apt update`, so re-run it promptly.

## Replacing the key

Installed machines trust only the key their package carries. To rotate:

1. Append the new public key to both exported files in `prepare`, still signing
   with the old one, and release. Machines that update now trust both.
2. After enough time, change the secret and the variable to the new key.

If the old key is lost, step 1 is impossible: apt and dnf users must install one
package by hand.

## Testing

- `scripts/test-linux-repos.sh` installs, upgrades and removes stand-in packages
  carrying the real scripts, through real apt and dnf. `linux-repos.yml` runs it on
  clean Debian, Ubuntu and Fedora containers after merges that touch these files,
  and nightly.
- `bunx vitest run tests/linux-repos.test.ts` covers the key checks and that the scripts,
  the bundle configuration and the notice agree on paths.
