# #2525, #2527: Alt shortcuts did nothing on the home screen

`keybindings::types_in_fields` kept every key without Ctrl or Cmd for text
fields. Outside macOS, Alt with a character types nothing, so the rule only
turned those shortcuts off, and a chord's second key was typed. Nobody saw it
until the home screen gave every new tab a focused field.

- What a key does in a field differs by platform: Option types on macOS, and
  Ctrl+Alt is AltGr on Windows. Decide it there, not per screen.
- A dialog's own Alt keys (Search in Files' Alt+C) are `key_down` handlers. A
  binding that matches is taken first, so bindings stay out of modal layers.
