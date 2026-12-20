# #2200 — scrollbar thumb cut off by a rounded card corner

**Symptom:** In Floating Islands, the sidebar's scrollbar thumb ran into the
card's 14px rounded top corner and looked clipped.

**Cause:** Only Soft Cards inset the scrollbar track (by `--layout-gap`, 6px).
Floating Islands had no inset, so the thumb started at the card's top edge.

**Fix:** One global rule in `+page.svelte` insets the track by
`--layout-radius` (unset → 0 for Default/Hairline). The Soft Cards rule was
deleted. A layout with rounded cards gets the inset for free by setting
`--layout-radius`; don't add per-layout track rules.

**Test:** `e2e/themed-scrollbars.spec.ts` "the track clears a rounded card's
corner" scans painted pixels down the gutter; scrollbar pseudo-elements have no
readable computed style.
