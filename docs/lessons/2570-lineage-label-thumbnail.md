# #2570 — An image labelled by its prompt had no thumbnail

**Symptom.** In a Folder Peek, a file made from an image (lineage) shows its
prompt's title in place of its file name. Such an image kept the generic picture
icon for good, though the same file had a thumbnail elsewhere, and nothing said
what the file was called.

**Cause.** `PaneView::entry_texts` put the label in `RowTexts::name`, which also
decides what the file is: whether to ask for a thumbnail, the Type column, the
video badge, Resolution and Length, and whether it is hidden. A title has no
extension, so no thumbnail was ever requested. The thumbnail cache's remembered
failures (`Slot::Failed`) looked likely but were not involved: the test sees no
load started for the file at all.

**Fix.** `name` is the entry's own name, and `RowTexts::label` is what is drawn
in its place. The label's tooltip names the file and then the prompt, as the
WebView's does (#1449).

**Rule.** Text shown in place of a name is a field of its own. Never overwrite
the identity that other code reads.

Tests: `a_labelled_image_shows_its_thumbnail`, `a_labelled_file_keeps_its_type`
and `a_labels_tooltip_names_the_file` in `tests/ui/entry_lineage.rs`.
