# F5 did nothing while a text box had the keyboard (#2696)

**Symptom:** with something typed in the filter, F5 did not search again.

**Cause:** bindings without Ctrl or Alt get the predicate `!Input`, so that plain keys
type in fields. A function key has no modifier either, but types nothing, so the window's
F5 was dead in every field. The tests ran `CommandId::Refresh` directly and never pressed
the key from the filter. An applied AI filter also kept its old list of names after a
refresh.

**Fix:** a window command on a function key acts from any field but the rename box
(`actions::scope`), and F5 asks a settled AI filter again once the folder is read.

**Rule:** test a shortcut by its key, from the box the user would be in, not by the
command it runs.
