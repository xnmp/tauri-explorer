# Non-Google rclone mounts crowded their own name in the sidebar

`parse_linux_rclone_mount` copied the raw rclone mount source (`host:/home/user`,
`dropbox`, `remote`) into `Drive::detail` for every mount except a Google Drive
remote named after the service (#2206). Because sidebar rows lay out `detail` as
`flex_none` next to the truncating label, a remote spec with a host and path
squeezed the row's own mount name down to `…`, and shorter names repeated the
directory name already shown.

- Non-Google rclone mounts already use their mount directory name as `Drive::name`;
  leave `Drive::detail` as `None` for them rather than showing the rclone source
  spec or special-casing any transport/host.
- Google Drive rclone mounts normalize `name` to `"Google Drive"`, so keep only
  the remote name before `:` (stripping any `:subpath` suffix) when it
  distinguishes accounts (`work:` → `Some("work")`, `gdrive:` → `None`).
