# GPUI dialogs: port the CSS card, not the kit's dialog (#2022)

The shell's confirmations were gpui-component `Dialog`s with the WebView's
words. They looked and behaved like the kit, not like `modal.css`: a close
button the WebView has no use for, the kit's shadow and a fixed width that ran
past a 360px window, left-aligned text with no bold names, an outlined danger
button, and an Enter that always confirmed even with Cancel focused. The
conflict prompt also had its own logic drift: the "Replace All / Skip All"
pair appeared only when more than one item followed and counted `remaining`,
where `ConflictDialog.svelte` shows it when any item follows and counts
`remaining + 1` (this item too).

What came out of it:

- One modal for every dialog (`ui/modal.rs`). The kit's `Dialog` forces its
  own shadow and width, so the shell draws its own host: a confirmation is a
  `modal::Dialog` spec (title, blocks, rows of actions, initial focus, Enter
  target, backdrop rule) opened with `modal::open`; overlay dialogs take
  `modal::card(id, width, Card::…, tk)`. Dialogs whose CSS replaces
  `.modal-card` (Conflict, SCM confirm, Settings, Progress) are `Card`
  presets, not private styles, so a theme token change reaches all of them.
- Theme tokens the cards and buttons use (`--shadow-dialog`, `--surface-stroke-flyout`,
  `--control-fill-tertiary`, `--accent-dark`) are read from the theme CSS
  (`theme_css::shadows` parses up to two box-shadow layers), not hard-coded.
- A card is `min(width, 90% of the window)`. The CSS's `min-width: 380px`
  is a desktop assumption: at 360px it painted outside the window.
- Keys follow `Modal.svelte` plus each dialog's own rule: Escape dismisses,
  Tab and Shift+Tab wrap inside (`tab_keys::modal`), Enter on a focused
  button presses that button, Enter with none focused presses the dialog's
  default (Delete for the delete dialog, nothing for Cancel-first prompts).
  The conflict prompt focuses Cancel and ignores the backdrop.
- Confirmations stack per window and only the top one draws and takes keys;
  closing one restores the focus it took only if it was on top, so a
  re-ask underneath does not steal focus back. `modal_open` includes them,
  so window commands wait while one is open.

Not drawn: the 250ms clip-path entrance and the .98 press scale (GPUI clips
to rectangles and has no element transform), and the backdrop blur
(`PS-15`).

Tests: `tests/ui_dialogs.rs`. Each was checked by reverting its code:
`dialogs_keep_long_names_inside_the_card_at_every_width_and_zoom` (fails
without the width clamp: the conflict card is 380px in a 360px window; and
with the message forced onto one line), `the_conflict_prompt_offers_all_when_another_item_follows`
(fails with `remaining > 1`, and without the Source/Existing comparison),
`enter_confirms_the_delete_dialog_unless_a_button_has_focus` (fails when
Enter ignores the focused button, and without the Tab trap),
`the_conflict_prompt_defaults_to_cancel` (initial focus, backdrop),
`escape_and_the_backdrop_dismiss_and_focus_returns` (focus restore),
`window_commands_wait_while_a_dialog_is_open`,
`stacked_confirmations_answer_top_first` (top-only restore). Wording:
`domain::dialog` unit tests.
