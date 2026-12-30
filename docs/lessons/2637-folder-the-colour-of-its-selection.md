# #2637: selected folders disappeared in the Terminal layout

A selected tile is a solid bar in the accent colour. The layout's own stylesheet draws
folder icons in the text colour on it, but only while the layout chooses the icons
(`--icon-file-tint`). With an icon pack of the user's own, a folder kept the theme's
folder colour, which in many themes is the accent.

**Fix.** `Tokens::on_accent` gives a folder the bar's ink when its own colour does not
stand out from the bar, and the same for a repository's folder. Any other folder keeps
its colour.

**Lesson.** Two theme colours that are free to be equal will be, in somebody's theme.
Where one is drawn on the other, compare them there instead of trusting the pair.
