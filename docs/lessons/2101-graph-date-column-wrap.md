# #2101 — Git graph Date column wrapped its year into the next row

**Symptom.** Dates that show a year ("17 Nov 2026", "Sept" in en-GB) wrapped
inside the Date cell; the second line ("2026") painted over the next commit
row's date.

**Root cause.** The column defaulted to a fixed 84px, narrower than the
`Intl` short date with its year at the 14px row font, and `.date` was the only
row text cell without `white-space: nowrap`. Rows are absolutely positioned
at fixed 28px offsets (#256), so a wrapped line does not push anything down; it
overflows into the neighbour.

**Fix.** `.date` clips like `.author` (nowrap + ellipsis), and the default
width comes from `graphDateColumnDefault()` in `domain/git-graph-view.ts`: the
longest formatter output across all months × a monospaced 0.6em advance at
14px, so it holds for the Hacker theme and wider locales (de-DE "28. Sept.
2026"). Root CSS zoom scales the font and the px column together, so one
default covers 80/100/150%. The column stays resizable (min 56, max 220).

**Guard.** `tests/domain/git-graph-view.test.ts` (default fits the widest date
per locale) and `e2e/git-graph-date-column.spec.ts` (every date cell on one
line inside its row at 80/100/150% in en-GB and en-US; a narrowed column
ellipsizes).

**Gotcha.** Browser E2E and Vitest fail with Vite's "Tsconfig not found"
optimizer error under `.claude/worktrees/` (#1553); run them from a copy at a
non-hidden path.
