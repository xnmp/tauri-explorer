# #2703 — A large web page previewed as one cut-off line of red text

- **Symptom:** an HTML file over 512 KB showed "File too large: 2049920 bytes (limit: 5242…", running off the pane.
- **Root cause:** every other text file over the limit shows its start (#2231). HTML was left out, because a page cut short loses its structure.
- **Fix:** a cut page shows its source instead, as a cut code file does, with the same note. The error and its path are gone. Other preview errors wrap in the middle of the pane, as "No preview available" does.
- **Regression tests:** `model::preview::tests::text_over_the_read_limit_shows_its_start`, `tests/ui/preview.rs::a_preview_error_wraps_inside_the_pane`.
