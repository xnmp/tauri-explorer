# #2706 — Left and Right did something different in each preview

- **Symptom:** Left and Right turned a fullscreen PDF's pages and skipped through a video, so stepping through a folder's files stopped at the first PDF or video.
- **Root cause:** each viewer took the keys before the preview did: PDF pages by #1010, video seeking from the WebView player.
- **Fix:** both viewers hand Left and Right to the preview as a step to another file. PageUp and PageDown turn pages, J and L seek five seconds. A zoomed picture or page still pans, and a focused slider keeps its arrows.
- **Regression tests:** `tests/ui/pdf_preview.rs::arrows_step_to_the_next_file_not_page`, `tests/ui/video_preview.rs::arrows_step_to_the_next_file_not_through_the_video`.
