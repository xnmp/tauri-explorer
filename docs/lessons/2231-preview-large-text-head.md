# #2231: a text file over the preview limit showed only an error

**Symptom:** selecting a 740 KB CSV showed "File too large: 744601 bytes
(limit: 524288)" instead of a preview.

**Cause:** `read_text_file` refused any file over its limit, but the text
previews only ever show the first 200 lines or rows, so the whole file was
never needed.

**Fix:** `read_text_file` takes `head`: a larger file returns its first
`max_bytes`, cut back to the last whole line, with a UTF-8 sequence split by
the cut dropped. Invalid UTF-8 before the cut still fails, so binaries stay
refused. CSV, Markdown, code and plain text previews read with `head`; HTML
does not, because a cut document loses its structure. The preview notes a cut
file ("Showing first 200 of more than N rows", or "Showing the first 512 KB").

**Lesson:** a bound on how much to read is not a reason to refuse: when the
consumer only shows a prefix, read the prefix.
