# #2592: a wide picture in the Images view was a blur

A strip of text 4 times as wide as high, alone in its day, filled the pane.

**Causes.** Two, and either alone still looks wrong:

- The layout stretched any row that could fill the width, whatever size its
  pictures were.
- A thumbnail is made by its *longer* side. Sizes chosen for 3:2 photos gave a
  4:1 one 384px for the 860 it was drawn at.

**Fix.** A row is no higher than its tallest picture is itself, a picture never
fills more than its own size, and one drawn wider than its thumbnail asks for a
larger one (`photo_rows::own_height`, `TileSize::sharp_at`).

**Lesson.** "Blurred" has two sizes to compare with the drawn one: the file's and
the thumbnail's. Look at both before choosing which to fix.
