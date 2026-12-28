# #2492 — Natural sort (`file2` before `file10`)

**What differed.** Both shells previously used non-numeric collation
(`Intl.Collator()` / ICU4X default `kn=false`), so `file10` sorted before
`file2` and `chapter 10` before `chapter 2`. Enabling `numeric_ordering = True`
(`CollationNumericOrdering::True`) in `NameCollator` and `{ numeric: true }` in
`src/lib/domain/file.ts` gives natural order everywhere while keeping names
without digits unchanged.

**Why the ASCII fast path needed care.**
- **Rank-table probing (`derive_ascii_order`).** Under numeric collation,
  two-digit strings (`"00"`, `"10"`) are numbers, not pairs of independent
  characters (`"00" == "0"`, `"10" > "9"`). The original two-character
  strictly-increasing proof would have dropped the entire rank table for every
  locale. Instead, `derive_ascii_order` uses non-digit bounds for its neighbour
  check, verifies `0..=9` are consecutive and numeric (`"00" == "0"`,
  `"09" == "9"`, `"9" < "10"`), skips `(digit, digit)` pairs in the pair loop,
  and checks that 254 `'9'`s (plus the highest non-digit) still sort after `"9"`
  and before the next ranked character.
- **254-digit chunking & trailing unranked bytes.** Both ICU4X and ICU4C
  (`Intl.Collator`) strip leading zeros at the collation level (`"007"` and
  `"7"` are collator-equal, broken by the code-point tie-break) and split runs
  longer than 254 significant digits into 254-digit chunks. Non-ASCII decimal
  digits (e.g. Arabic-Indic `٢`) or combining marks right after an ASCII digit
  also change the run. `ascii_order` therefore compares runs of up to 254
  significant ASCII digits by `(sig.len(), sig)` and defers to ICU whenever a
  run exceeds 254 significant digits or is followed by an unranked byte. Equal
  numeric runs of different lengths (`"007a"` vs `"7b"`) advance independent
  cursors so trailing text still decides.
- **Packed 7-byte prefix (`prefix_key`).** Simply packing digit ranks would
  misorder `"file2"` vs `"file10"`, and marking every digit-containing prefix
  slow would force `top_k_indices` to build ICU sort keys for every row in a
  numbered folder (`IMG_0001.jpg`…). Instead, a digit run starting at byte
  `i < 7` packs `rank(b'0')` at byte `i` (keeping numbers ordered against
  adjacent non-digits) and its numeric value, saturated, into the remaining low
  bytes. Ties (equal values, saturated values, or digits at `i == 6`) fall
  through to `ascii_order`, keeping 100k numbered ASCII folders at ~5–6 ms full
  sort and ~2–3 ms top-100 with zero ICU keys allocated.
