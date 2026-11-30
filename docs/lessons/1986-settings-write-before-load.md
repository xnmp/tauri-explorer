# #1986 — a settings write before settings.json loaded replaced it with defaults

`createSettingsStore()` starts from `DEFAULT_SETTINGS` plus the localStorage
cache and adopts `settings.json` only when the async `init()` resolves. Any
`update()` before then wrote the whole in-memory object to `settings.json`.
A reinstall can clear the webview storage while keeping the config dir, so the
cache was empty and that early write replaced the user's file, theme included,
with defaults. It raced the read, so it happened only sometimes.

Fix: `saveSettings` writes `settings.json` only once the store has loaded.
Pre-load writes stay live and in localStorage, and are recorded as a patch.
On load the file is authoritative for every key it holds (pre-load writes were
computed against defaults: sizes clamped on mount, the legacy theme
migration); the patch fills only keys the file lacks, or all keys when there
is no file. `init()` settles in `finally`, so a failed read never leaves
settings unsaveable.

Rule: a store whose durable copy loads asynchronously must not persist its
pre-load state over that copy. Regression: `tests/state/settings-init.test.ts`
"settings writes before settings.json loads (#1986)".
