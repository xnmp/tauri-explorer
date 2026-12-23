# Handover: GPUI migration (#2022), 2026-12-05

Branch `feat/gpui-migration`, worktree `.worktrees/gpui-migration`. The user
said: **keep it on this branch. No dev merge, no PR, no release. It needs
user testing first.** Nothing is pushed.

## State

| Plan stage | Status |
|---|---|
| ADR | `docs/adr/0032-gpui-native-shell.md`, status Proposed. B.1 memory passes narrowly (145–167 MB vs 528–533 MB WebView; lavapipe 179–191 MB). B.7 passes. Remaining gates are listed in the ADR. |
| Crate layout | `explorer-core` (pure) and `explorer-platform` (Tauri-free services, 12218c206) are both purity-checked by `scripts/check-core-purity.mjs`. `explorer-gpui` is a standalone workspace, Rust 1.100.0. |
| Stage A | Done (12218c206). Platform tests pass. Some app-crate tests fail only under full-suite load and pass alone. Two fsync-heavy model tests never finish on pristine `dev` either. |
| Stage B | B.1 and B.7 measured. The others are not yet run (see the ADR). |
| Stage C | Product decisions are still open. The ADR stays Proposed until user testing. |
| Stage D | The file-manager core is ported. `docs/gpui-parity-ledger.md`: browser specs 22 Ported / 53 Partial / 210 Gap / 35 N/A; native specs 3 / 19 / 39 / 4. |
| D6 retirement | Not started. It must wait for user testing and parity. |

Ported: Details, List and Tiles; selection; type-ahead; yazi keys; inline
rename and create; trash and delete; copy, cut, paste and drag-drop with
conflict prompts; tabs; splits with directional focus; sidebar;
breadcrumbs and address bar; filter; Quick Open; palette; zoom; light and
dark; watching.

## Next steps, by value

1. **User testing:** `cd src-tauri/crates/explorer-gpui && cargo run --release -- [FOLDER]`.
2. **The ledger's biggest gaps:**
   - Previews (35 specs)
   - Git graph and status (33)
   - Plugins (16)
   - Folder Peek (15)
   - Details columns (10)
   - Settings UI (9)
   - Thumbnails (7)
   - Undo/redo (4)
3. **File ops:** route them through `explorer-platform`'s batch worker for history, undo and recovery. That would retire the shell's own `fs_ops` Replace path.
4. **Windows:** `domain/paths.rs` is Unix-only.

## How to work here

- Tests: `cargo test` (102 unit + 30 headless UI) and
  `cargo clippy --all-targets -- -D warnings`. Write the repro test first.
  The headless suite uses `ManualWatcher` and a recording launcher (see the
  crate README for GPUI gotchas).
- Run the real binary on Hyprland's headless output. Use `hyprctl output
  create headless …`, a window rule matching the class
  `^tauri-explorer-gpui$`, `hl.dsp.send_shortcut` and `grim -o`. Never
  pipe the capture script into `head`.
- Commit with `git commit -- <paths>`. Agents share this worktree.
