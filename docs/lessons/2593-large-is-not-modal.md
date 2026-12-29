# #2593: a fix for the large card changed full screen too

`PreviewView` is `fullscreen` both in the preview pane's full screen and in the
large card (Ctrl+Enter), which is `modal` as well. #2520 was about the card, but
its changes asked for `is_fullscreen()`, so clicks stopped closing full screen
and Ctrl+W closed it instead of the pane.

**Lesson.** Ask `is_modal()` for the card and `is_fullscreen()` for both. A test
that loops over the two with one expectation says that they are the same.
