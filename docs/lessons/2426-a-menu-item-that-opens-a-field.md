# A menu item that opens a field loses the keyboard (#2426)

A `MenuCommand::Dispatch` item runs its action first and then closes the menu,
which gives the focus back to what had it. A field the action focused is blurred
at once, and a rename field commits on blur. Handlers that open a field or a
dialog run in `cx.defer_in`, after the menu has closed.
