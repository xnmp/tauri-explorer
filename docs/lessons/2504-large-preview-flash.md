# Large preview flashes before it opens (#2504)

**Symptom.** Ctrl+Enter on a picture showed a small empty card, then a
full-size empty card, then the picture: about 230 ms of flashing.

**Cause.** The card is sized by its content (#2479) but was drawn from the
first frame. While the preview loads it has the smallest size; once the file is
read it has the picture's size, but the decode is still running.

**Fix.** The card is laid out and kept at zero opacity until its content is
there, since painting the picture is what starts its decode. The dimmed ground
shows at once, with a spinner that fades in after 400 ms. A decode that fails
counts as done, so the "cannot preview" message shows.

**Rule.** A surface sized by content that loads must not be seen before that
content is there. Test it frame by frame: the first frame that shows it has its
final size.
