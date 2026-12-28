# #2491: a delete lost the user's place in the folder

A reload dropped the deleted file from the selection and left nothing in its
place. The fix is in the reload, not in Delete: when a newer read of a folder
has none of the selection any more, the row after it is selected, or the one
before (`PaneState::selections_heir`). It is found in the old rows before they
are replaced, so cut and paste, a move to the other pane and a deletion from
outside get it too, and a selection changed meanwhile is not touched.

The large preview follows the selection, so it only needed Delete to be bound
in its key context, and to close when the next row is a folder.
