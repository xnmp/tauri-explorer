# #2547: a failed Git operation could pass for a cancelled one

Fetch, pull and remote delete told a cancel from a failure by looking for "git
network operation cancelled" in the message. Git's own messages hold paths and
remote names, so a remote whose path has those words made a failed fetch show
"Git fetch cancelled", and the real error was never seen.

**Cause.** The platform reported its cancel as `AppError::Other(text)`, and the
shell turned every error into text before it decided.

**Fix.** The platform returns `AppError::Cancelled` wherever it stops a child on
request, and `model::git_network` hands the error over as it is. The text match
is gone.

**Lesson.** One of the two places in `process_ext::supervise` that end a child
shared its error with the output limit, so it kept returning `Other` after the
rest had changed. Only the tests that cancel a real `git` child found it. When
a variant replaces a text, follow every constant with that text to where the
error is made.
