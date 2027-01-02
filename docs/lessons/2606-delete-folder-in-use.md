# #2606 — Deleting a Windows folder with a file in use could end half-done

- **Symptom:** the delete took the slow way and ended as "outcome is uncertain".
- **Root cause:** Windows refuses to rename a folder while a file in it is open without leave to delete it. Every refusal went to the Shell, which goes through the folder entry by entry and fails at that file.
- **Fix:** when the rename is refused, the file is looked for (an open for deletion that is a sharing violation). If there is one, nothing is deleted and the error names it. A refusal for any other reason still goes to the Shell. A program that runs in the folder is answered the same way.
- **Regression tests** (Windows only): `windows_recycle::tests::{what_is_in_use_stays_and_leaves_no_record, a_running_program_is_left_to_the_shell, the_shell_alone_fails_on_a_folder_with_a_file_in_use}`.
