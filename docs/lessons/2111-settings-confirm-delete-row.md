# #2111 — Settings "Confirm before deleting" row lost its row styles

**Symptom.** In Settings, the Confirm before deleting toggle wrapped below its
label instead of sitting at the right edge with every other row's control, and
the row had no padding or divider.

**Cause.** When the Settings rows moved to `settings/SettingRow.svelte`, this one
row kept its old `<div class="setting-item">` markup. The `.setting-item` rule
was deleted with the migration (SettingRow owns `.setting-row` scoped to its own
component), so only the label/description font rules survived in
`SettingsDialog.svelte`, under a comment that described the leftover as intended.

**Fix.** The row uses `SettingRow` like its neighbours; the stale comment and the
now-unused `.setting-label` / `.setting-description` rules are gone.
`e2e/settings-confirm-delete-row.spec.ts` finds the row structurally (not by
class) and asserts its toggle sits beside the label, right-aligned with the
QuickOpen Debug Scores toggle, with the same computed row styles.

**Rule.** When migrating repeated markup to a shared component, migrate every
instance: Svelte scopes the component's styles, so a straggler keeps compiling
but silently loses its layout. Grep for the old class before deleting its rule.
Browser E2E from a `.claude/worktrees/` checkout still hits the #1553 Vite
"Tsconfig not found" failure; run it from a non-hidden copy.
