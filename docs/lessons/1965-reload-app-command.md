# #1965 — Reload App palette command

A user-requested reload must load the same document the native layer loads
after a renderer loss (`renderer_owner/reload.rs`): add `rendererRecovery=1` and
drop `warm`. A plain `location.reload()` keeps the launch URL, so it would
replay one-shot launch requests (`focusAddress`, a `path` that skips session
restore) and, in an activated warm window, park a visible window again. Build
the URL with `reloadDocumentUrl` in `domain/window-launch-plan.ts`, and save the
tab session (`windowTabsManager.save()`) before navigating.
