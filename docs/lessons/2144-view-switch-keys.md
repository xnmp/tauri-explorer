# #2144 — list ignores keys after a palette view switch

The palette returns focus to the row that had it, then runs the command. Switching to List or Tiles unmounts that row, so focus falls to `body`. Type-ahead and Ctrl+C are handled on `.file-list`'s keydown, so `body` never reaches them.

`handleViewLayoutChange` could not help. `cursorReveal` is cleared on a mode change, and it only restores a reveal that already exists.

Fix: before the DOM swap, an `$effect.pre` in `FileList.svelte` notes that a row had focus and re-seats focus on the cursor entry through `scrollToSelected`. Details was unaffected because its rows survive the palette round trip.

Test: `e2e/view-switch-keys.spec.ts` waits for focus to land in the list, then asserts type-ahead and the Ctrl+C toast. Do not type before focus returns: restoration is asynchronous.
