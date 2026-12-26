# Names waited for a closing animation (#2424)

A pane that closes stays in the workspace model for the 220ms it takes to be
covered, so whatever counted the tab's panes still saw a split: the tab went on
naming two folders and the pane left kept its title until the animation ended.

Keeping something in the model for an exit animation makes every reader of the
model late. Ask what each reader means: drawing wants the pane that is still
sliding, names want the panes that are staying (`WorkspaceView::staying`).

A recording settles "it feels slow" quickly: step through its frames and note
when each part changes. Here the files moved at 6.36s and the names at 6.59s.
