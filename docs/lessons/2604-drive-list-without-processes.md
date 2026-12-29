# #2604: PowerShell started every few seconds on Windows

The drive list was read with one `powershell` and one `wsl` process a round, and
polled every 1.5 s. A process that starts while Windows shuts down shows
"The application was unable to start correctly (0xc0000142)".

**Fix.** `windows_drives.rs` asks Windows itself: letters, `GetVolumeInformationW`
for labels, `IOCTL_STORAGE_QUERY_PROPERTY` for the bus (a USB hard drive is
`DRIVE_FIXED`), `WNetGetConnectionW`, and the registry for WSL. Changes come from
`WM_DEVICECHANGE`, so the poll is a 30 s backstop.

**Lessons.**

- Only top-level windows get `WM_DEVICECHANGE` broadcasts. A message-only window
  (`HWND_MESSAGE`) hears nothing.
- `CM_Register_Notification` tells of a volume before it has its letter, and not
  of a card put in a reader. The broadcast tells of both.
- One dead network drive can block a call for half a minute. Each is asked on a
  thread of its own, and never again until it has answered.
- A process on a timer is never harmless. This replaces the advice in the archive
  to shell out to PowerShell for what an API can say.
