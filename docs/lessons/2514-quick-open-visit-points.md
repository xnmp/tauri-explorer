# A folder just visited came before one whose name matched

Quick Open and the home screen listed `Repos/app` before `Documents/Reports` for
"rep", once `Repos/app` had been opened about four times within a few minutes.

- A score is fuzzy + filename bonus (100 to 200) + visits, and visits were 50 points
  each without a limit. The bonus was added to put filename matches first (A:126), but
  its tests had no visits, so they passed with the rule broken.
- Any sum of a bonus and an unbounded term has this fault. Bound the term below the
  bonus, and test the bonus with the other term at its largest.
- A hard cap at the smallest bonus (100) was not enough: over 287 three to five letter
  pieces from the middle of a name it was still wrong for 110, because the fuzzy part
  favours a match at the start of a path segment. `50 × (1 − 1/(visits + 1))` was wrong
  for 1, and unlike a cap it still orders folders by their visits.

triggers: quick open wrong order, recent folder on top, filename match second, frecency
