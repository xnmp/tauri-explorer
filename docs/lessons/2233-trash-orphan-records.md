# #2233: orphaned trash records were reported as unreadable

**Symptom:** every Trash listing showed an error toast: "/tmp/.Trash-1000:
126 items could not be read; the first failed with:
zeta.md.tauri-….trashinfo has no matching file in the trash".

**Cause:** the Freedesktop inventory treated a `.trashinfo` record whose
payload in `files/` was gone as a read failure. Such a record is left behind
when another tool or a cleanup removes payloads without their records (here a
temporary-directory trash used by test runs). It holds nothing to restore or
delete, and other Freedesktop clients ignore it.

**Fix:** `read_item` returns `Ok(None)` for a missing payload and `scan` skips
it. Malformed records and payloads that exist but can't be read are still
reported.

**Lesson:** report only failures the user can do something about. An
orphaned record is not a failure, and a warning repeated on every listing
teaches people to ignore real errors.
