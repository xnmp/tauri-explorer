# A cache smaller than what one view asks for never comes to rest

Sorting by Length or Date opened asks for every row's value on each draw, and
each value that lands redraws. `LazyCache` evicted the oldest answer past 4,096
entries, so in a larger folder each new answer pushed out one the next draw
needed: read, redraw and evict without end. With a capacity of 50 and 100 videos
the old cache never settled; the fixed one settles in half a second.

A size limit must not evict what a live view is still asking for. The cache now
keeps answers asked for in the last minute whatever their number, and lets the
others go once it outgrows its capacity.

The PDF viewer had the opposite fault: it released a page when it drew the next
one, but not when the viewer itself went. A view that paints its own
`RenderImage` must also drop it from the atlas in `on_release`.
