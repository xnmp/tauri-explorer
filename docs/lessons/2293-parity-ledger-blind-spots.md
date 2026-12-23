# A parity ledger only finds what its sources record (#2293)

- The scar-tissue ledger was built from lessons and `fix` commits, and the
  parity ledger from end-to-end specs. Behaviour that arrived in a `feat`
  commit without a spec was in neither, so nine gaps (#2284-#2292) looked like
  full parity. To compare two shells, also compare their commands, their
  `title=` texts and their messages directly.
- "Visual styling" is not a reason to write a row off. Three address-bar icon
  commits were marked not applicable, and users reported them as #2277 and
  #2278.
