# A label drawn in place of a name is not the name

`RowTexts::name` held a lineage child's prompt title, and the thumbnail, the
Type column, the video badge and the hidden-file check all decide by the name.
A title has no extension, so none of them worked. The label is now its own
field (`RowTexts::label`), read only by `shown_name` where the text is drawn.

Test: `a_labelled_image_has_its_thumbnail_and_names_its_file`.
