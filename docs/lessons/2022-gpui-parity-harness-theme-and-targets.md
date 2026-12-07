# #2022 — Parity harness: the "wrong theme" was the user's, and clicks drifted

**Symptoms.** The second parity run captured both apps in a light beige
theme, though the first run (and the harness docs) had Everforest dark. The
context-menu scene right-clicked notes.md in the WebView and portrait.png in
GPUI. The WebView's Settings scene failed with "capture unstable".

**Causes.**

1. The harness copied `settings.json` correctly. The user had switched
   their theme to `flexoki-light` (`settings.json` mtime 09:47, between the
   first run at ~09:30 and the rerun at 13:57). Both captures were faithful;
   nothing checked them against the settings, so the change read as a bug.
2. Click coordinates were measured by hand from captures taken while GPUI
   still drew its title row on every window; once that row became
   conditional the rows moved up ~55px and the GPUI click hit a different
   file.
3. The Settings dialog focuses its search field; the caret blinks, so two
   consecutive grabs were never byte-identical.

**Fixes.** `locate.check_theme` compares the first capture after launch
(before any overlay dims it) with the theme the settings name (its
`color-scheme` and `--background*` colours), and fails the scene on a
mismatch; `runs.json` records the result. Click targets come from each
app's own probe capture: the selected row by its selection bar, the preview
image as the largest saturated region; `context-menu` checks the selection
bar did not move, so both apps right-clicked the type-ahead's file. Settling
accepts two grabs that differ only inside one caret-sized box.

**Rule.** A visual harness checks its own preconditions (theme, target) in
the captures it takes; never hand-measure coordinates.
