# Subsequence matching against descriptions matches almost anything (#2273)

Settings search fell back to "the letters appear in order" over a row's label,
description and keywords joined together. In a sentence-long text nearly every
short word passes, so "git status" listed 15 rows and "ai" 47 of about 50.

Subsequence matching suits short candidates that are then ranked by score
(Quick Open paths). A filter that only shows or hides needs a strict test: each
query word must start a word of the text. Cover synonyms and plurals with
keywords in `SETTINGS_ROWS`.
