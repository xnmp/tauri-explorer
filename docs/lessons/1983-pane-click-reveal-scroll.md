# #1983 — clicking a pane scrolled an overflowing workspace

**Symptom.** With several panes in a cramped window, the pane minima (240px
each) make `.pane-container` overflow and scroll. Clicking a partly visible
pane made it active, and `PaneContainer`'s reveal effect then scrolled the
workspace to show the whole pane: the clicked pane jumped away from the
pointer and its neighbours shifted.

**Cause.** The reveal effect keyed only on `activePaneId` and geometry, so it
could not tell a click from keyboard focus. Every activation revealed.

**Fix.** `createActivationReveal` (`domain/pane-viewport.ts`) tracks input
modality the way `:focus-visible` does. A window-level capture `pointerdown`
records the pane under the press, and any non-modifier keydown clears it. An
activation of the pressed pane skips the reveal, because that pane is already
on screen under the pointer. Keyboard and command activations (directional
focus, switch pane, a new split, restore) still reveal. So does any later
geometry change for the active pane.

**Gotchas.**
- Held modifiers auto-repeat keydown during additive clicks, so they must not
  end the pointer's claim.
- Activation happens either on `mousedown`/`focusin` (ExplorerPane) or on
  `click` (peek buttons, List cards). The press is only cleared by the next
  pointer press or key, never by `pointerup`, so both paths are covered.
- After editing a domain module, the browser specs' dynamic
  `import('/src/lib/state/window-tabs.svelte.ts')` can resolve to a different
  module instance than the HMR-updated app. Every restore then fails with a
  single pane. Restart Vite before treating a mass failure as a regression.

**Tests.** `tests/domain/pane-viewport.test.ts` (activation reveal policy) and
`e2e/pane-viewport.spec.ts` ("clicking a partly visible pane's entry/background
does not scroll an overflowing workspace"), which also checks that keyboard
focus still reveals the pane.
