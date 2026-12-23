# ADR 0033: Plugin and AI hosting in the native GPUI shell

Status: Accepted 2026-12-07 by the maintainer (GPUI branch only, #2022). Rich plugin UI, left open here, is the plugin SDK v4 toolbox of [ADR 0034](0034-plugin-sdk-v4-toolbox.md): point 3 below describes SDK v3 packages, and point 5 is superseded by it.

Governs: `src-tauri/crates/explorer-gpui/src/domain/contributions.rs`,
`src-tauri/crates/explorer-gpui/src/model/plugins.rs`,
`src-tauri/crates/explorer-gpui/src/model/ai.rs`,
`src-tauri/crates/explorer-gpui/src/ui/plugins.rs`,
`src-tauri/crates/explorer-gpui/src/ui/ai/`

## Context

The WebView shell has two kinds of plugin:

- **Built-in plugins** (`src/lib/plugins/ai-rename`, `ai-organize`,
  `ai-columns`, `nano-banana`, `upscale`, `theme-from-image`, `demo`) are
  TypeScript modules compiled into the app. They register commands,
  context-menu items, Details columns, settings rows and dialogs through
  `PluginContext` at startup.
- **Installed packages** (`explorer-platform::installed_plugins`) carry a
  manifest, a native backend executable and a frontend: an ES module plus
  CSS compiled against Svelte 5.56.3 and the host's runtime SDK
  (`src/lib/plugins/runtime-sdk.ts`, `svelte-abi.ts`). The SDK hands the
  frontend host Svelte components (`ui/file-tile`, `ui/file-tiles`), a
  pane-scoped handle, dialogs that capture a pane, Preview targets and file
  drop targets. Everything a package shows, including its palette commands,
  is registered at run time by that JavaScript; the manifest names only the
  package, its contribution ids, its services and its payload files
  (`Manifest` in `installed_plugins/package.rs`, `deny_unknown_fields`).

The package lifecycle (install, enable, remove, the pending queue, profile
ownership), the backend brokers, the durable job bridge, the AI operations
queue and the host text service (`explorer-platform::ai`) are already
Tauri-free and shared (#2036). What a native shell cannot do on its own is run
the frontends.

Native hosts of web-based plugin UI take one of three routes:

1. **An embedded browser per surface.** JetBrains IDEs host plugin web UI in
   JCEF panels; VS Code renders extension webviews as sandboxed iframes with a
   `postMessage` bridge. For GPUI the candidate is wry. `wry` embeds a child
   webview only on Windows, macOS and X11 (`build_as_child`); on Wayland it
   needs a GTK container (`build_gtk`), and GPUI's Linux backend is its own
   Wayland client with no GTK widget tree, so there is nothing to embed into
   on the platform the maintainer uses. Off-screen rendering (CEF OSR, WPE)
   would mean shipping a browser engine and forwarding input and IME by hand.
   Either way the shell gets back the WebKitGTK/WebView2/WKWebView processes,
   memory and engine divergence that ADR 0032 exists to remove, and the
   package frontends would still fail: they import host Svelte components and
   a pane handle, so the webview would also need the WebView shell's runtime
   SDK reimplemented over IPC.
2. **Declarative contribution points rendered by the host.** VS Code renders
   commands, menus, configuration and keybindings from `package.json` without
   running the extension; Zed's extensions contribute only declarative and
   WASM-computed data and get no custom UI by design. The host owns every
   pixel, so contributions inherit theming, keyboard ownership, layout
   invariants and accessibility.
3. **A separate window owned by a helper process** (a web view outside the
   host's window tree). This keeps an escape hatch for rich custom UI without
   embedding, at the price of a second top-level window per surface.

## Decision

**The native shell hosts plugins as data, and draws every surface itself
(route 2). It never embeds a web view and never runs package JavaScript.**

1. **One native contribution registry** (`domain/contributions.rs`, pure) holds
   what a plugin contributes: palette commands, file-menu actions (grouped,
   with AI actions in the shared `AI ›` submenu, R:comp-18), Details columns
   and file icons. Every registration has an owner (a plugin id and its list
   position) and a revision; disposing an owner removes all of its
   registrations at once; surfaces read the registry each frame, so a
   registration made while the palette or a menu is open shows at once
   (#1270). A handler that fails reports a toast naming its plugin and never
   reaches another plugin's contributions (#782, #890).
2. **First-party plugins are native.** The AI filter, AI rename (with its
   rename-box suggestion) and AI organize are ported as native contributions
   over the shared text service (`explorer-platform::ai`), registered
   through the same registry an installed package's declarative
   contributions would use; AI-generated Details columns follow once the
   folder-agent service and a Details column kind are wired. AI Rename and
   AI Organize ask the default text profile, not the WebView built-ins'
   Gemini CLI key, so one connection serves every AI feature. Language Models
   settings drive the service's configuration and write-only credentials.
   Keys go from the field to `ai_connection_set_credential` and are never
   kept, logged or echoed by the shell.
3. **Installed packages use the shared lifecycle.** The Plugins dialog lists,
   installs (file picker), enables, disables and removes packages through
   `installed_plugins`; their native backends and durable jobs run as they do
   under the WebView shell, and package jobs appear in the jobs panel with
   cancel, resume and dismiss. A package's frontend is not run: its row says
   "Its interface runs in the WebView app", and its file views, dialogs,
   tiles, inspectors, Preview targets and drop targets are not offered. A
   pane whose saved file view belongs to a package shows the ordinary
   listing.
4. **AI work is owned by its window.** Requests carry the window's caller
   identity (`ai::window_caller`), an owner check that turns true when the
   window closes, and every outstanding request of a window is cancelled when
   it closes (`ai::cancel_caller`).
5. **Rich custom package UI waits for the plugin SDK v4 declarative toolbox**
   (ADR 0032's Stage C decision): forms, lists, tiles and progress described
   as data and drawn by the shell. If a package ever needs arbitrary web
   content, it gets route 3 (an out-of-process window), never an embedded
   view.

## Consequences

- Installed packages whose value is their web UI (Trace Explorer's views and
  dialogs) still need the WebView app; the parity ledger marks those specs
  N/A (WebView), citing this ADR, rather than Gap. Their services,
  jobs and AI operations work in both shells.
- The image-generation built-ins (Nano Banana, Upscale) are native
  contributions too, since their providers moved into `explorer-platform`
  (#2076): the shell starts their jobs through `start_nano_banana_job` /
  `start_upscale_job` behind `AppState::image_jobs`, reads their keys from
  the plugin storage the WebView shares, and shows their progress, Retry and
  the durable package jobs (Cancel, Resume, Dismiss) in its own job
  surfaces. The platform offers no cancel for a running built-in image job,
  as under the WebView.
- Adding a contribution kind means a registry kind plus its native renderer,
  tested headlessly and in the layout-invariant sweep. There is no generic
  escape hatch to keep working.
- The shell's AI and package entry points sit behind seams in `AppState`
  (`ai`, `packages`): the app wires the platform, tests wire scripted fakes,
  so no test can reach a real provider, the OS keyring or the user's plugin
  profile.
