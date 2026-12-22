# Stop a plugin's whole process tree, and name the phase a transition leaves (#1643)

- Killing a backend does not close its pipes. A helper it started inherits
  them, so a reader waiting for end-of-file hangs until the helper exits too.
  A backend is therefore spawned as an `OwnedTree` (process group, or a job
  object on Windows) and only ever stopped as one.
- Separate `alive`, `phase` and `tree_stopped` flags let a crash during
  activation be overwritten by "active". There is one atomic phase now, and a
  transition says which phase it leaves (`advance(from, to)`), so a late one
  fails instead of winning.
- A secret file must be created with its final mode. Creating it and then
  calling chmod leaves it readable in between.
