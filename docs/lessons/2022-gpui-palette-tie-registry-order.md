# GPUI: palette ties go to registry order (#2022)

Symptom: the parity harness's `terminal` scene (Ctrl+Shift+P, type
"Toggle Terminal", Enter) showed no terminal in the GPUI shell from
2026-12-10; the first file row had a focus ring instead. The WebView still
opened its terminal.

Cause: the palette score (`commands::score_command`, a copy of the
WebView's `scoreCommand`) gives "Toggle Terminal" and "Toggle Terminal
Follows Explorer" the same score for that query: both labels contain and
start with it, and both match every token. Ties keep registry order, in the
WebView (stable sort over `getAllCommands()`) and here
(`commands::search_all`). The WebView registers its hand-written view
commands first and spreads `generateToggleCommands()` last in
`viewCommands`, so "Toggle Terminal" wins. Batch ST (`3ffbf1a38`) added the
generated setting toggles to `COMMANDS` before `ToggleTerminal`, which sat in
a later "Terminal" section, so Enter flipped the `terminalFollowsExplorer`
setting and the palette returned focus to the file list. The registry
already carried a comment claiming the WebView order, checked by one example
("toggle theme"), so nothing caught the other commands placed on the wrong
side.

Rule: registry order is behaviour, not layout. In `COMMANDS`, every
hand-written WebView view command precedes every generated setting toggle,
and the toggles follow `TOGGLE_SETTINGS` order. Do not fix a tie by adding a
private tie-break to the score: that diverges from the WebView everywhere
else a tie occurs.

Tests:
`tests/webview_settings_drift.rs::the_registry_lists_hand_written_view_commands_before_generated_toggles`
reads `view-commands.ts` and `settings-toggles.ts` and checks the order;
`tests/ui_terminal.rs::toggle_terminal_typed_into_the_palette_opens_and_focuses_the_panel`
replays the harness's keys and asserts the panel is shown and focused;
`domain::commands::tests::a_generated_setting_toggle_loses_palette_ties_to_hand_written_commands`
checks the ranking. All three fail with the old registry order.
