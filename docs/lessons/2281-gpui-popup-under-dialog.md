# A dialog's own dropdown list opened underneath it (#2281)

**Symptom.** In a plugin dialog only the default connection seemed selectable: the dropdown took focus, but no list appeared over the dialog.

**Cause.** GPUI sorts every deferred draw in the window by priority, including one deferred from inside another. The dialog is drawn at priority 2 and its lists asked for 1, so a list was painted before the dialog that opened it. Hitboxes follow prepaint order, which does nest, so click tests passed.

**Fix.** In `Window::defer_draw` (vendored `gpui-pre`) a nested draw never gets a lower priority than the draw it is nested in. No call site has to know how high its dialog is.

**Lesson.** A click test does not show that something is visible. Check paint order (`tests/ui/popup_layers.rs`) or look at a rendered picture for anything drawn in layers.
