# #2074: a pair of letters can be one unit and still sort in place

The ASCII rank table (#2073) was dropped whole for a locale with any two-letter
unit (Danish "aa", Czech "ch") or ignored punctuation (Thai), and every sort
rebuilt every collation key.

- The table now leaves out only the characters a locale ignores, and lists the
  units. A name with one of those near the deciding byte goes to the collator.
- Keys live on the `DirArena` (`NameKeys`, by entry index), so a filter
  keystroke or another sort order builds none again. Cost: 24 bytes per entry
  plus the keys, for as long as the arena, and only once a sort needs a key.

**Lesson.** Checking that all two-letter names sort in rank order does not find
every unit. Hungarian "dz" is one, but "z" is the last letter, so "dz" sorts
last among the names in "d" either way; only "ddz" (dz + dz) showed it, sorting
after "dw". Ask the collator directly: a unit sorts after `x` + U+FFFF, the
highest weight there is. `three_character_names_agree_with_every_tailored_locale`
compares all three-character names with the collator in every tailored locale.

Medians on a 4-core Linux VM, 100k rows, old → new (ms):

| locale, names | Name sort | first 100 |
| --- | ---: | ---: |
| en, ASCII | 16.5 → 17.1 | 4.2 → 4.3 |
| en, one in five accented | 45.7 → 23.3 | 34.0 → 6.7 |
| da, ASCII | 56.6 → 20.7 | 32.0 → 5.7 |
| cs, ASCII | 55.4 → 20.7 | 32.2 → 5.7 |
| th, ASCII with "_" | 57.1 → 35.2 | 31.6 → 6.7 |

The medians are repeated sorts of one arena. The first sort of a listing still
builds the keys it needs (en, mixed: 46.1 → 45.7). Probing a locale at start
takes 0.5 → 0.6 ms (en) and 0.4 → 0.7 ms (da).
