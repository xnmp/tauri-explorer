# Soft Cards segmented-control track clipped at the top (#2187)

The tab strip's `.tab-viewport` has `overflow-x: auto`, which forces
`overflow-y` to clip as well. The viewport is only as tall as the tab list, and
the list is only as tall as its tabs plus their bottom margin. A list
`::before` that overhangs the list (the Soft Cards track sat 3px above it) is
therefore cut off, even though it fits inside the 34px title bar.

Draw strip decorations inside the list's box: give the list the padding the
decoration needs instead of positioning it outside. The browser spec now checks
the track against its nearest clipping ancestor, not the list's own box: the
old geometry check derived the track from the list rect and passed while the
evidence screenshot showed the clipped edge.
