import { execFile, spawn } from 'node:child_process';
import { once } from 'node:events';
import { createHash } from 'node:crypto';
import { copyFile, mkdir, mkdtemp, readFile, rm, utimes, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { promisify } from 'node:util';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

const execFileAsync = promisify(execFile);

describe.skipIf(process.platform !== 'linux')('Arch source build', () => {
  it('stages the GPUI executable as the packaged app', async () => {
    const root = await mkdtemp(join(tmpdir(), 'arch installer '));
    try {
      await mkdir(join(root, 'bin'));
      await mkdir(join(root, 'scripts'));
      await mkdir(join(root, 'src-tauri/crates/explorer-gpui'), { recursive: true });
      for (const file of ['PKGBUILD', 'scripts/build-app.sh']) {
        await copyFile(new URL(`../${file}`, import.meta.url), join(root, file));
      }
      await writeFile(join(root, 'bin/cargo'), `#!/usr/bin/env bash
set -eu
[[ "$PWD" == */src-tauri/crates/explorer-gpui && "$*" == *--release* ]]
mkdir -p target/release
echo 'gpui executable' > target/release/explorer-gpui
`, { mode: 0o755 });
      const { CARGO_TARGET_DIR: _, ...env } = process.env;
      await execFileAsync('bash', ['-c', 'set -e; source PKGBUILD; build'], {
        cwd: root,
        env: { ...env, PATH: `${join(root, 'bin')}:${process.env.PATH}`, _srcdir: root } as unknown as NodeJS.ProcessEnv,
      });
      expect(await readFile(join(root, 'src-tauri/target/release/tauri-explorer'), 'utf8')).toBe('gpui executable\n');
    } finally {
      await rm(root, { recursive: true, force: true });
    }
  });
});

describe.skipIf(process.platform !== 'linux')('Arch installer wrapper', () => {
  it('authenticates before building and installs the produced package', async () => withInstaller(async ({ invoke, calls }) => {
    await invoke([]);
    const events = await calls();
    expect(events[0]).toBe('sudo -v');
    expect(events[1]).toBe('makepkg');
    expect(events[2]).toMatch(/^sudo -n pacman -U tauri-explorer-1\.0\.0-1-.*\.pkg\.tar\.zst --noconfirm --ask=4$/);
  }));

  it('builds ahead without credentials, then installs that package without rebuilding', async () => withInstaller(async ({ invoke, calls }) => {
    const built = await invoke(['--build-only']) as { stdout: string };
    expect(await calls()).toEqual(['makepkg']);
    expect(built.stdout).toContain('--install-only');

    const installed = await invoke(['--install-only']) as { stdout: string; stderr: string };
    const events = await calls();
    expect(events.slice(1, 2)).toEqual(['sudo -v']);
    expect(events[2]).toMatch(/^sudo -n pacman -U tauri-explorer-1\.0\.0-1-.*\.pkg\.tar\.zst --noconfirm --ask=4$/);
    expect(events).toHaveLength(3);
    expect(installed.stdout).toContain('Done.');
  }));

  it('refuses to install before any package was built, without asking for credentials', async () => withInstaller(async ({ invoke, calls }) => {
    await expect(invoke(['--install-only'])).rejects.toThrow('No built package recorded');
    expect(await calls()).toEqual([]);
  }));

  it('refuses when the recorded package has since been removed', async () => withInstaller(async ({ root, invoke, calls }) => {
    await invoke(['--build-only']);
    await rm(join(root, `tauri-explorer-1.0.0-1-${await machine()}.pkg.tar.zst`));
    await expect(invoke(['--install-only'])).rejects.toThrow('is missing');
    expect(await calls()).toEqual(['makepkg']);
  }));

  it('rejects combining build-only and install-only before authentication', async () => withInstaller(async ({ invoke, calls }) => {
    await expect(invoke(['--build-only', '--install-only'])).rejects.toThrow('mutually exclusive');
    expect(await calls()).toEqual([]);
  }));

  it('warns when the checkout moved after the build, but not for the same uncommitted edits', async () => withInstaller(async ({ root, invoke }) => {
    const git = (...args: string[]) => execFileAsync('git', ['-C', root, '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.com', ...args], { env: { ...process.env, GIT_CONFIG_GLOBAL: '/dev/null', GIT_CONFIG_NOSYSTEM: '1' } });
    await git('init', '--quiet', '--template=');
    await writeFile(join(root, '.gitignore'), 'calls\nepochs\n.arch-build/\n*.pkg.tar.zst\n');
    await git('add', '-A');
    await git('commit', '--quiet', '-m', 'built');
    await writeFile(join(root, 'package.json'), '{"version":"1.0.0","edited":true}');

    await invoke(['--build-only']);
    const same = await invoke(['--install-only']) as { stderr: string };
    expect(same.stderr).not.toMatch(/was built from|cannot confirm/);

    await git('commit', '--quiet', '-am', 'moved on');
    const moved = await invoke(['--install-only']) as { stderr: string };
    expect(moved.stderr).toMatch(/Warning: .* was built from [0-9a-f]{40}\+[0-9a-f]{12}, but this checkout is now at [0-9a-f]{40};/);
  }));

  it('stops before building when authentication fails', async () => withInstaller(async ({ invoke, calls }) => {
    await expect(invoke([], { AUTH_FAIL: '1' })).rejects.toThrow();
    expect(await calls()).toEqual(['sudo -v']);
  }));

  it('reports unknown options before authentication', async () => withInstaller(async ({ invoke, calls }) => {
    await expect(invoke(['--unknown'])).rejects.toThrow('Unknown option: --unknown');
    expect(await calls()).toEqual([]);
  }));

  it.each([{ args: ['--plugin-path'] }, { args: ['--plugin-path', '--source'] }])('rejects a missing plugin path before authentication: %j', async ({ args }) => withInstaller(async ({ invoke, calls }) => {
    await expect(invoke(args)).rejects.toThrow('--plugin-path requires a file or directory');
    expect(await calls()).toEqual([]);
  }));

  it('queues the newest matching package from the default repo location, as the invoking user', async () => withInstaller(async ({ sandbox, invoke }) => {
    const directory = join(sandbox, 'home/Repos/TraceExplorer/package');
    const architecture = process.arch === 'arm64' ? 'aarch64' : 'x86_64';
    const other = architecture === 'x86_64' ? 'aarch64' : 'x86_64';
    await mkdir(directory, { recursive: true });
    await writeFile(join(directory, `TraceExplorer-0.9.0-${architecture}-unknown-linux-gnu.teplugin`), 'old');
    await writeFile(join(directory, `TraceExplorer-0.10.0-${architecture}-unknown-linux-gnu.teplugin`), 'latest');
    await writeFile(join(directory, `TraceExplorer-9.0.0-${other}-unknown-linux-gnu.teplugin`), 'wrong architecture');
    await invoke();
    const digest = createHash('sha256').update('latest').digest('hex');
    expect(await readFile(join(sandbox, `config/tauri-explorer/pending-plugins/${digest}.teplugin`), 'utf8')).toBe('latest');
    // Repeating the script publishes the same content request rather than another copy.
    await invoke();
    const { readdir } = await import('node:fs/promises');
    expect(await readdir(join(sandbox, 'config/tauri-explorer/pending-plugins'))).toEqual([`${digest}.teplugin`]);
  }));

  it('supports environment and command-line locations, including spaces and a relative file', async () => withInstaller(async ({ root, sandbox, invoke }) => {
    const configured = join(root, 'configured plugin.teplugin');
    const selected = join(root, 'selected plugin.TEPLUGIN');
    await writeFile(configured, 'configured'); await writeFile(selected, 'selected');
    await invoke([], { TRACE_EXPLORER_PLUGIN_PATH: configured });
    await invoke(['--plugin-path', selected.slice(tmpdir().length + 1)], { TRACE_EXPLORER_PLUGIN_PATH: configured });
    for (const content of ['configured', 'selected']) {
      const digest = createHash('sha256').update(content).digest('hex');
      expect(await readFile(join(sandbox, `config/tauri-explorer/pending-plugins/${digest}.teplugin`), 'utf8')).toBe(content);
    }
  }));

  it('skips an absent optional plugin and never queues after a failed host install', async () => withInstaller(async ({ root, sandbox, invoke }) => {
    const missing = join(root, 'missing.teplugin');
    const result = await invoke(['--plugin-path', missing]) as { stdout: string };
    expect(result.stdout).toContain('skipping plugin installation');
    const plugin = join(root, 'plugin.teplugin'); await writeFile(plugin, 'fixture');
    await expect(invoke(['--plugin-path', plugin], { INSTALL_FAIL: '1' })).rejects.toThrow();
    const { access } = await import('node:fs/promises');
    await expect(access(join(sandbox, 'config/tauri-explorer/pending-plugins'))).rejects.toThrow();
  }));

  it('moves per-user copies that shadow the package aside after installing it', async () => withInstaller(async ({ sandbox, invoke }) => {
    const { access, readdir, symlink } = await import('node:fs/promises');
    const launcher = join(sandbox, 'home/.local/bin/tauri-explorer');
    const desktop = join(sandbox, 'data/applications/tauri-explorer.desktop');
    const portal = join(sandbox, 'data/dbus-1/services/org.freedesktop.impl.portal.desktop.tauri_explorer.service');
    const unrelated = join(sandbox, 'data/applications/other.desktop');
    for (const file of [desktop, portal, unrelated]) await mkdir(join(file, '..'), { recursive: true });
    await mkdir(join(launcher, '..'), { recursive: true });
    await symlink('/nonexistent/old-build/tauri-explorer', launcher);
    await writeFile(desktop, 'Exec=/old/tauri-explorer');
    await writeFile(portal, 'Exec=/old/tauri-explorer --file-chooser-portal');
    await writeFile(unrelated, 'kept');

    const { stdout } = await invoke() as { stdout: string };

    for (const file of [launcher, desktop, portal]) {
      await expect(access(file)).rejects.toThrow();
      expect(stdout).toContain(`Moved per-user override ${file}`);
    }
    expect(await readFile(unrelated, 'utf8')).toBe('kept');
    const [batch] = await readdir(join(sandbox, 'state/tauri-explorer/retired-overrides'));
    const retired = join(sandbox, 'state/tauri-explorer/retired-overrides', batch);
    expect((await readdir(retired)).sort()).toEqual(['org.freedesktop.impl.portal.desktop.tauri_explorer.service', 'tauri-explorer', 'tauri-explorer.desktop']);
    expect(await readFile(join(retired, 'tauri-explorer.desktop'), 'utf8')).toBe('Exec=/old/tauri-explorer');
  }));

  it('keeps per-user copies when the package fails to install', async () => withInstaller(async ({ sandbox, invoke }) => {
    const desktop = join(sandbox, 'data/applications/tauri-explorer.desktop');
    await mkdir(join(desktop, '..'), { recursive: true });
    await writeFile(desktop, 'Exec=/old/tauri-explorer');
    await expect(invoke([], { INSTALL_FAIL: '1' })).rejects.toThrow();
    expect(await readFile(desktop, 'utf8')).toBe('Exec=/old/tauri-explorer');
  }));

  it('says when a running instance still holds the previous build', async () => withInstaller(async ({ invoke }) => {
    const running = await invoke([], { RUNNING_PIDS: '101 202' }) as { stdout: string };
    expect(running.stdout).toContain('still running the previous build (PID 101 202)');
    const idle = await invoke() as { stdout: string };
    expect(idle.stdout).not.toContain('still running');
  }));

  it('uses a stable source epoch and preserves an explicit caller epoch', async () => withInstaller(async ({ invoke, epochs }) => {
    await invoke();
    await invoke();
    const generated = await epochs();
    expect(generated).toHaveLength(2);
    expect(generated[0]).toMatch(/^\d+$/);
    expect(generated[1]).toBe(generated[0]);
    await invoke([], { SOURCE_DATE_EPOCH: '1700000000' });
    expect((await epochs()).at(-1)).toBe('1700000000');
  }));

  it('uses the archive timestamp when extracted beneath an unrelated Git repository', async () => withInstaller(async ({ root, sandbox, invoke, epochs }) => {
    const gitEnvironment = { ...process.env, GIT_CONFIG_GLOBAL: '/dev/null', GIT_CONFIG_NOSYSTEM: '1', GIT_AUTHOR_DATE: '1700000004 +0000', GIT_COMMITTER_DATE: '1700000004 +0000' };
    await execFileAsync('git', ['init', '--quiet', '--template=', sandbox], { env: gitEnvironment });
    await execFileAsync('git', ['-C', sandbox, '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.com', 'commit', '--quiet', '--allow-empty', '-m', 'unrelated parent'], { env: gitEnvironment });
    await utimes(join(root, 'package.json'), 1700000001, 1700000001);
    await invoke();
    expect(await epochs()).toEqual(['1700000001']);
  }));
});

describe.skipIf(process.platform !== 'linux')('Arch installer release route', () => {
  const releasedBytes = createHash('sha256').update('release bytes').digest('hex');
  const releaseJson = (digest = `sha256:${releasedBytes}`, version = '1.17.0') => JSON.stringify({
    tag_name: `v${version}`,
    assets: [
      { name: `tauri-explorer_${version}_amd64.AppImage`, digest: 'sha256:other' },
      { name: `tauri-explorer_${version}_amd64.deb`, digest },
    ],
  });
  const expectedPackage = /^sudo -n pacman -U .*\/\.arch-build\/release\/tauri-explorer-bin-1:1\.17\.0-1-x86_64\.pkg\.tar\.zst --noconfirm --ask=4$/;

  it('installs the latest release through pacman without compiling or asking', async () => withInstaller(async ({ invokeDefault, calls }) => {
    const { stdout } = await invokeDefault([], { RELEASE_JSON: releaseJson(), INSTALLED: 'tauri-explorer 1.15.1-1' });
    const events = await calls();
    expect(events[0]).toBe('sudo -v');
    expect(events[1]).toBe('makepkg release pkgver=1.17.0 sums=1 recipe=1');
    expect(events[2]).toMatch(expectedPackage);
    expect(events).toHaveLength(3);
    expect(stdout).toContain('Done.');
  }));

  it.each(['1:1.17.0-1', '1:1.18.0-1'])('leaves an installed %s alone', async (version) => withInstaller(async ({ invokeDefault, calls }) => {
    const { stdout } = await invokeDefault([], { RELEASE_JSON: releaseJson(), INSTALLED: `tauri-explorer-bin ${version}` });
    expect(await calls()).toEqual(['sudo -v']);
    expect(stdout).toContain('already up to date');
  }));

  it('installs the channel release over an installed legacy 1.x package', async () => withInstaller(async ({ invokeDefault, calls }) => {
    const { stdout } = await invokeDefault([], { CHANNEL_JSON: '{"version":"0.28.0"}', RELEASE_JSON: releaseJson(undefined, '0.28.0'), INSTALLED: 'tauri-explorer-bin 1.28.2-1' });
    const events = await calls();
    expect(events[1]).toBe('makepkg release pkgver=0.28.0 sums=1 recipe=1');
    expect(events[2]).toMatch(/^sudo -n pacman -U .*\/tauri-explorer-bin-1:0\.28\.0-1-x86_64\.pkg\.tar\.zst --noconfirm --ask=4$/);
    expect(stdout).not.toContain('already up to date');
  }));

  it.each(['1:0.28.0-1', '1:0.29.0-1'])('leaves an installed %s alone', async (version) => withInstaller(async ({ invokeDefault, calls }) => {
    const { stdout } = await invokeDefault([], { CHANNEL_JSON: '{"version":"0.28.0"}', RELEASE_JSON: releaseJson(undefined, '0.28.0'), INSTALLED: `tauri-explorer-bin ${version}` });
    expect(await calls()).toEqual(['sudo -v']);
    expect(stdout).toContain('already up to date');
  }));

  it('offers to build a checkout newer than both the installed package and the release', async () => withInstaller(async ({ root, invokeDefault, calls }) => {
    await writeFile(join(root, 'PKGBUILD'), 'pkgver=1.18.0\npkgrel=1\nepoch=1\n');
    const environment = { RELEASE_JSON: releaseJson(), INSTALLED: 'tauri-explorer-bin 1:1.17.0-1' };
    await expect(invokeDefault([], environment)).rejects.toThrow('this checkout is 1.18.0, newer than the latest release 1.17.0');
    expect(await calls()).not.toContain('makepkg');

    const { stdout } = await invokeDefault(['--yes'], environment);
    expect(await calls()).toContain('makepkg');
    expect(stdout).not.toContain('already up to date');
  }));

  it.each(['1:1.18.0-1', '1:1.19.0-1'])('leaves an installed %s alone when the checkout is 1.18.0', async (version) => withInstaller(async ({ root, invokeDefault, calls }) => {
    await writeFile(join(root, 'PKGBUILD'), 'pkgver=1.18.0\npkgrel=1\nepoch=1\n');
    const { stdout } = await invokeDefault(['--yes'], { RELEASE_JSON: releaseJson(), INSTALLED: `tauri-explorer ${version}` });
    expect(await calls()).toEqual(['sudo -v']);
    expect(stdout).toContain('already up to date');
  }));

  it('refuses a release whose bytes differ from the published digest, and never offers a build', async () => withInstaller(async ({ invokeDefault, calls }) => {
    await expect(invokeDefault(['--yes'], { RELEASE_JSON: releaseJson(`sha256:${'0'.repeat(64)}`) })).rejects.toThrow('nothing was installed');
    expect(await calls()).toEqual(['sudo -v']);
  }));

  it.each([
    ['no network', {}, 'could not reach'],
    ['an unreachable channel', { CHANNEL_JSON: 'UNREACHABLE', RELEASE_JSON: releaseJson() }, 'could not reach'],
    ['an unreadable channel', { CHANNEL_JSON: 'not json', RELEASE_JSON: releaseJson() }, 'unreadable'],
    ['a channel without a version', { CHANNEL_JSON: '{}', RELEASE_JSON: releaseJson() }, 'unusable version'],
    ['a tag that differs from the channel version', { CHANNEL_JSON: '{"version":"0.28.0"}', RELEASE_JSON: releaseJson() }, 'not v0.28.0'],
    ['no matching asset', { RELEASE_JSON: JSON.stringify({ tag_name: 'v1.17.0', assets: [] }) }, 'no verifiable'],
    ['no asset digest', { RELEASE_JSON: JSON.stringify({ tag_name: 'v1.17.0', assets: [{ name: 'tauri-explorer_1.17.0_amd64.deb' }] }) }, 'no verifiable'],
    ['a malformed response', { RELEASE_JSON: 'not json' }, 'unreadable'],
    ['an unusable channel version', { CHANNEL_JSON: '{"version":"1.17.0;rm"}', RELEASE_JSON: releaseJson() }, 'unusable version'],
    ['a failed download', { RELEASE_JSON: releaseJson(), DOWNLOAD_FAIL: '1' }, 'could not download'],
    ['a package with no application', { RELEASE_JSON: releaseJson(), EMPTY_PACKAGE: '1' }, 'produced no application'],
    ['an unsupported architecture', { RELEASE_JSON: releaseJson(), FAKE_ARCH: 'aarch64' }, 'no prebuilt aarch64'],
  ])('with %s, notifies and refuses to build when it cannot ask', async (_case, environment, reason) => withInstaller(async ({ invokeDefault, calls }) => {
    await expect(invokeDefault([], environment)).rejects.toThrow(reason);
    const events = await calls();
    const notifications = events.filter((event) => event.startsWith('notify'));
    expect(notifications).toHaveLength(1);
    expect(notifications[0]).toContain(reason);
    expect(events.some((event) => event.startsWith('sudo -n') || event === 'makepkg')).toBe(false);
  }));

  it('asks for credentials before any release work, and stops there when they fail', async () => withInstaller(async ({ invokeDefault, calls }) => {
    await expect(invokeDefault([], { RELEASE_JSON: releaseJson(), AUTH_FAIL: '1' })).rejects.toThrow();
    expect(await calls()).toEqual(['sudo -v']);
  }));

  it('names the source package with the recipe epoch', async () => withInstaller(async ({ invoke, calls, root }) => {
    await writeFile(join(root, 'PKGBUILD'), 'pkgver=1.0.0\npkgrel=1\nepoch=1\n');
    await invoke();
    expect((await calls()).some((event) => /^sudo -n pacman -U tauri-explorer-1:1\.0\.0-1-/.test(event))).toBe(true);
  }));

  it('builds only after --yes accepts the notified fallback', async () => withInstaller(async ({ invokeDefault, calls }) => {
    await invokeDefault(['--yes']);
    const events = await calls();
    expect(events[0]).toBe('sudo -v');
    expect(events[1]).toContain('notify');
    expect(events[2]).toBe('makepkg');
    expect(events[3]).toMatch(/^sudo -n pacman -U tauri-explorer-1\.0\.0-1-/);
  }));

  it('builds on a yes at the prompt and stops on anything else', async () => withInstaller(async ({ invokeAnswering, calls }) => {
    await invokeAnswering('n').catch(() => undefined);
    expect((await calls()).filter((event) => !event.startsWith('notify'))).toEqual(['sudo -v']);
    await invokeAnswering('y');
    expect(await calls()).toContain('makepkg');
  }));

  it.each([['--source'], ['--build-only']])('%s compiles this checkout without consulting the release', async (flag) => withInstaller(async ({ invokeDefault, calls }) => {
    await invokeDefault([flag], { RELEASE_JSON: releaseJson() });
    const events = await calls();
    expect(events.some((event) => event === 'makepkg')).toBe(true);
    expect(events.some((event) => event.includes('release'))).toBe(false);
    expect(events.some((event) => event.startsWith('notify'))).toBe(false);
  }));

  it('still retires per-user copies and queues plugins after a release install', async () => withInstaller(async ({ sandbox, invokeDefault }) => {
    await mkdir(join(sandbox, 'home/.local/bin'), { recursive: true });
    await writeFile(join(sandbox, 'home/.local/bin/tauri-explorer'), 'old launcher');
    const { stdout } = await invokeDefault([], { RELEASE_JSON: releaseJson() });
    expect(stdout).toContain('Moved per-user override');
    expect(stdout).toContain('skipping plugin installation');
  }));
});

async function withInstaller(test: (fixture: {
  invoke: (args?: string[], environment?: NodeJS.ProcessEnv) => Promise<unknown>;
  invokeDefault: (args?: string[], environment?: NodeJS.ProcessEnv) => Promise<{ stdout: string; stderr: string }>;
  invokeAnswering: (answer: string, environment?: NodeJS.ProcessEnv) => Promise<{ stdout: string; stderr: string }>;
  calls: () => Promise<string[]>;
  epochs: () => Promise<string[]>;
  root: string;
  sandbox: string;
}) => Promise<void>) {
  const sandbox = await mkdtemp(join(tmpdir(), 'arch wrapper '));
  const root = join(sandbox, 'checkout');
  try {
    await mkdir(root);
    await mkdir(join(root, 'bin'));
    await copyFile(new URL('../arch_install.sh', import.meta.url), join(root, 'arch_install.sh'));
    await writeFile(join(root, 'PKGBUILD'), 'pkgver=1.0.0\npkgrel=1\n');
    await writeFile(join(root, 'package.json'), '{"version":"1.0.0"}');
    await writeFile(join(root, 'bin/sudo'), `#!/usr/bin/env bash
set -eu
echo "sudo $*" >> "$INSTALL_CALLS"
if [[ "$*" == '-v' && "$AUTH_FAIL" == 1 ]]; then exit 1; fi
if [[ "$*" == '-n pacman -U '* ]]; then [[ -f "$4" ]]; fi
if [[ "$*" == '-n pacman -U '* && "\${INSTALL_FAIL:-0}" == 1 ]]; then exit 1; fi
`, { mode: 0o755 });
    await mkdir(join(root, 'packaging/aur'), { recursive: true });
    for (const name of ['PKGBUILD', 'tauri-explorer-bin.install']) {
      await copyFile(new URL(`../packaging/aur/${name}`, import.meta.url), join(root, 'packaging/aur', name));
    }
    await writeFile(join(root, 'bin/curl'), `#!/usr/bin/env bash
# Serves the updater channel manifest and the tag API by URL (the last argument).
url="\${!#}"
if [[ "$url" == */update-channel/latest-alpha.json ]]; then
  if [[ "\${CHANNEL_JSON:-}" == UNREACHABLE ]]; then exit 22
  elif [[ -n "\${CHANNEL_JSON:-}" ]]; then printf '%s' "$CHANNEL_JSON"
  elif [[ -n "\${RELEASE_JSON:-}" ]]; then printf '{"version":"1.17.0"}'
  else exit 22; fi
elif [[ "$url" == */releases/tags/v* ]]; then
  [[ -n "\${RELEASE_JSON:-}" ]] || exit 22
  printf '%s' "$RELEASE_JSON"
else
  exit 22
fi
`, { mode: 0o755 });
    await writeFile(join(root, 'bin/pacman'), `#!/usr/bin/env bash
[[ -n "\${INSTALLED:-}" ]] || exit 1
echo "$INSTALLED"
`, { mode: 0o755 });
    // CI's Ubuntu has no vercmp; these fixtures only compare dotted versions.
    await writeFile(join(root, 'bin/vercmp'), `#!/usr/bin/env bash
epoch_of() { [[ "$1" == *:* ]] && echo "\${1%%:*}" || echo 0; }
rest_of() { echo "\${1#*:}"; }
a_epoch=$(epoch_of "$1"); b_epoch=$(epoch_of "$2")
if (( a_epoch != b_epoch )); then (( a_epoch > b_epoch )) && echo 1 || echo -1; exit; fi
a=$(rest_of "$1"); b=$(rest_of "$2")
[[ "$a" == "$b" ]] && { echo 0; exit; }
[[ "$(printf '%s\\n' "$a" "$b" | sort -V | tail -1)" == "$a" ]] && echo 1 || echo -1
`, { mode: 0o755 });
    await writeFile(join(root, 'bin/bsdtar'), `#!/usr/bin/env bash
[[ "\${EMPTY_PACKAGE:-0}" == 0 ]]
`, { mode: 0o755 });
    await writeFile(join(root, 'bin/uname'), `#!/usr/bin/env bash
echo "\${FAKE_ARCH:-$(/usr/bin/env -i PATH=/usr/bin:/bin uname -m)}"
`, { mode: 0o755 });
    await writeFile(join(root, 'bin/notify-send'), `#!/usr/bin/env bash
echo "notify $*" >> "$INSTALL_CALLS"
`, { mode: 0o755 });
    await writeFile(join(root, 'bin/makepkg'), `#!/usr/bin/env bash
set -eu
if [[ "$*" == '-g' ]]; then
  [[ "\${DOWNLOAD_FAIL:-0}" == 0 ]] || exit 1
  printf 'release bytes' > "$(sed -n 's/^pkgver=//p' PKGBUILD | sed 's/.*/tauri-explorer_&_amd64.deb/')"
  echo "sha256sums=('stub')"
  exit
fi
if [[ "$*" == '-f --nodeps --noconfirm' ]]; then
  version=$(sed -n 's/^pkgver=//p' PKGBUILD)
  epoch=$(sed -n 's/^epoch=//p' PKGBUILD)
  echo "makepkg release pkgver=$version sums=$(grep -c "^sha256sums=('stub')$" PKGBUILD) recipe=$(grep -c '^package()' PKGBUILD)" >> "$INSTALL_CALLS"
  touch "$PKGDEST/tauri-explorer-bin-\${epoch:+$epoch:}$version-1-x86_64.pkg.tar.zst"
  exit
fi
echo makepkg >> "$INSTALL_CALLS"
echo "$SOURCE_DATE_EPOCH" >> "$INSTALL_EPOCHS"
epoch=$(sed -n 's/^epoch=//p' PKGBUILD)
touch "tauri-explorer-\${epoch:+$epoch:}$(sed -n 's/^pkgver=//p' PKGBUILD)-1-$(uname -m).pkg.tar.zst"
`, { mode: 0o755 });
    await writeFile(join(root, 'bin/pgrep'), `#!/usr/bin/env bash
[[ -n "\${RUNNING_PIDS:-}" ]] || exit 1
printf '%s\\n' $RUNNING_PIDS
`, { mode: 0o755 });
    const environmentFor = (environment: NodeJS.ProcessEnv): NodeJS.ProcessEnv => ({ ...process.env, HOME: join(sandbox, 'home'), XDG_CONFIG_HOME: join(sandbox, 'config'), XDG_DATA_HOME: join(sandbox, 'data'), XDG_STATE_HOME: join(sandbox, 'state'), RUNNING_PIDS: undefined, TRACE_EXPLORER_PLUGIN_PATH: undefined, SOURCE_DATE_EPOCH: undefined, PATH: `${join(root, 'bin')}:${process.env.PATH}`, AUTH_FAIL: '0', INSTALL_CALLS: join(root, 'calls'), INSTALL_EPOCHS: join(root, 'epochs'), ...environment });
    const run = (args: string[], environment: NodeJS.ProcessEnv) => execFileAsync('bash', [join(root, 'arch_install.sh'), ...args], { cwd: tmpdir(), env: environmentFor(environment) });
    // Most contracts here concern the source route; release tests use invokeDefault.
    const invoke = (args: string[] = [], environment: NodeJS.ProcessEnv = {}) => run(['--source', ...args], environment);
    const invokeDefault = (args: string[] = [], environment: NodeJS.ProcessEnv = {}) => run(args, { FAKE_ARCH: 'x86_64', ...environment });
    // Runs the installer on a real pseudo-terminal, answering its prompt.
    const invokeAnswering = (answer: string, environment: NodeJS.ProcessEnv = {}) => {
      const command = `printf '${answer}\\n' | script -qec ${JSON.stringify(`bash '${join(root, 'arch_install.sh')}'`)} /dev/null`;
      return execFileAsync('bash', ['-c', command], { cwd: tmpdir(), env: environmentFor({ FAKE_ARCH: 'x86_64', ...environment }) });
    };
    const calls = () => readFile(join(root, 'calls'), 'utf8').then(
      (contents) => contents.trim().split('\n'),
      (error) => { if (error.code === 'ENOENT') return []; throw error; },
    );
    const epochs = () => readFile(join(root, 'epochs'), 'utf8').then((contents) => contents.trim().split('\n'));
    await test({ invoke, invokeDefault, invokeAnswering, calls, epochs, root, sandbox });
  } finally { await rm(sandbox, { recursive: true, force: true }); }
}

async function machine() {
  const { stdout } = await execFileAsync('uname', ['-m']);
  return stdout.trim();
}
