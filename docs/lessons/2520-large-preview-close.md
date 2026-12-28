# #2520: Ctrl+W closed the pane behind the large preview

The large preview is not in `modal_open`, so window commands run while it
shows. A command that closes "what is in front" has to ask for it by name:
`WorkspaceView::run` takes `CloseSurface` for the preview first.
