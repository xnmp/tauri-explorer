# #2138: platform watch and decode hardening

Two shared-backend defects hid behind APIs that looked safe.

**Aliased watch roots (PLAT-2).** `watch_observation::Observation` keyed roots
by the caller's spelling, but inotify keeps one watch descriptor per inode in an
instance, and `notify` maps that descriptor to the path added last. A folder and
a symlink to it (or a root and another root's parent reached through a symlink)
therefore shared one watch: only one spelling heard changes, and unwatching
either removed the kernel watch the other relied on. The WebView's leases are
lexical (`directory_identity::resolve`), so the app had the bug. The
observation now registers the canonical path on Linux, keeps the requested
spellings per key, and names every spelling in its notices; a key's native
watch goes only when its last spelling is removed. Canonicalising alone moved
the parent watch to the target's parent, so deleting a symlink you browse
through went unreported: each spelling's own parent (its `entry`) is watched
too. Bind mounts are distinct
canonical paths and still alias. Fake watchers cannot show this: the test uses
the real `notify` watcher.

**Untrusted JPEG decode (PLAT-1).** `turbojpeg::Decompressor` hides two
settings that matter for hostile input. TurboJPEG saves every APP2 marker by
default (to assemble an ICC profile) outside libjpeg's memory limit, so a file
of APP2 segments cost its own size again; and any libjpeg warning (a truncated
download, junk bytes between markers) makes `tj3Decompress8` return -1 even
though the output is complete. The thumbnail path now drives the raw API:
marker saving off, warnings accepted when `tj3GetErrorCode` says
`TJERR_WARNING` (as `tjdecomp` does), a 500-scan limit and the decode budget as
`TJPARAM_MAXMEMORY`. A caveat inherited from TurboJPEG: a fatal error after a
warning also reports `TJERR_WARNING` (the scan limit excepted), which yields a partly black thumbnail
rather than a fallback decode.
