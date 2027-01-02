# A pane's own choices last as long as the pane (#2704)

**Symptom:** hide the address bar in a folder, close the pane, open the folder in a new
pane: the bar is back.

**Cause:** #2648 stopped new panes copying the active pane's choices, which was half of
what was asked. The other half, having what the folder had last, was not built.

**Fix:** a closing pane notes its address bar and Miller columns in `folder-views.json`
where they differ from Settings, and a new pane takes them (`ui/workspace/pane_memory.rs`).

**Rule:** write on close, not on the toggle. On the toggle, a split of the pane just
toggled would copy it, which is the bug of #2648.
