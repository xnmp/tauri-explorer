# A label drawn in place of a name is not the name

`RowTexts::name` held a lineage child's prompt title, and the thumbnail, the
Type column, the video badge and the hidden-file check all decide by the name.
A title has no extension, so none of them worked. The label is now its own
field (`RowTexts::label`), read only by `shown_name` where the text is drawn.

Tests: `a_labelled_image_shows_its_thumbnail`, `a_labelled_file_keeps_its_type`,
`a_labels_tooltip_names_the_file`.
