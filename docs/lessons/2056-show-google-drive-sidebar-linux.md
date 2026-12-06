# #2056: Google Drive missing from the Linux sidebar

**Symptom.** A mounted Google Drive (rclone `gdrive:` at `~/GDrive`, or a GVfs
`google-drive:` mount) never appeared under **Cloud & Remote** on Linux or
macOS, even though the backend discovered it (#1657).

**Cause.** Not discovery: `sidebarCloudDrives` (`src/lib/domain/drives.ts`)
dropped `provider === "googledrive"` on every non-Windows host. That filter was
a personal preference from #731; #1894 carved out Windows only. Tests, an E2E
spec and evidence screenshots locked the omission in, so the bug looked like
"designed behaviour" to anyone reading the tests.

**Fix.** `sidebarCloudDrives` returns every `kind === "cloud"` drive on all
platforms; the `windowsHost` parameter is gone. The #731 tests now assert the
row is present.

**Lesson.** When a user report says "X doesn't show", check the frontend
filters before the backend discovery path: a deliberate UI omission elsewhere
in the stack can masquerade as a discovery bug that needs real hardware.
