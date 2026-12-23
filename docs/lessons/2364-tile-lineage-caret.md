# Tiles hid grouped edits with no arrow (#2364)

**Symptom.** With Show traces on, an edited image is grouped under its
original. In Tiles the original had no arrow, so a finished AI edit looked as
if it had never been saved.

**Cause.** `tile_caret` had its own "folders only" rule. List and Details ask
the peek tree (`PeekRow::Entry::can_peek`), which is also true for a file with
grouped edits.

**Fix.** Tiles asks the tree too. With folder carets off the arrow stays on
such files, since a click on an image selects it (#1448). A video tile's badge
sits in the same corner as the arrow, so it moves to the left while there is one.

**Rule.** Whether a row can open is the tree's answer in every view. Do not
derive it again from `is_dir`.
`tests/ui/entry_lineage.rs::a_tile_with_grouped_edits_has_an_arrow_that_opens_them`.
