# #2670 — No preview for files without an extension

- **Symptom:** `notes` or `.profile` said there was no preview.
- **Root cause:** `classify` only knew names and extensions.
- **Fix:** A name without an extension is read as text, and refused if it is not (a NUL byte, or invalid UTF-8). Images and PDFs without an extension are still not recognised.
- **Regression test:** `preview::files_without_an_extension_show_their_text`
