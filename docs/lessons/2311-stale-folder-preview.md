# #2311 — a folder's preview went stale below the folder

A folder's preview skips a lone subfolder ("inner/ single subfolder") and
lists what is inside it. The preview reloaded only when its subject changed,
and the subject is the folder's own row: path, size, modified time. A file
added to or deleted from the skipped subfolder changes that subfolder's
modified time, not the folder's, so the preview kept the old listing.

The preview now watches every folder it read through
(`PreviewState::folder_levels`) and lists again when one changes, keeping the
old listing on screen meanwhile.

The report did not say which part was wrong. Auto-Enter Single Subfolder was
checked too (`a_lone_subfolder_deleted_or_renamed_is_not_entered_again`): it
reads the disk on each visit and has no such copy to go stale.
