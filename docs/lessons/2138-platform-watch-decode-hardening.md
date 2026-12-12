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

## #2140: three of those claims were wrong

- **libjpeg ignores the scaling factor for lossless JPEGs.** `master_selection`
  forces 1:1 when the file is lossless (SOF3), so TurboJPEG writes full-size
  rows whatever `tj3SetScalingFactor` says. A buffer sized from the factor
  (`TJSCALED`) overflowed by 64× at 1/8: a heap overflow from any `.jpg` in a
  browsed folder. `turbojpeg::Decompressor` had refused it
  (`CannotScaleLossless`); the raw path must refuse `TJPARAM_LOSSLESS` (and
  any precision but 8) before sizing a buffer. Size the buffer from what
  libjpeg will write, not from what you asked for.
- **A fatal error after a warning is reported as a warning.**
  `tj3GetErrorCode` returns `TJERR_WARNING` whenever a warning was raised
  during the call, even if a fatal error followed, so "accept warnings, as
  `tjdecomp` does" returned Ok with a partly or wholly black image, which the
  thumbnail cache then kept. The fast path now treats any nonzero status as
  failure (and stops on the first warning); damaged files take the
  whole-image fallback.
- **libjpeg's memory limit covers coefficient buffers, not just hostile
  input.** Progressive and multi-scan files hold every coefficient
  (width × height × components × 2 bytes) at any scale, so a 256 MiB limit
  refused real photos above about 89 MP. The dimension cap already bounds
  those buffers, so the limit is off again.
- **A canonical key frozen at registration stops following a symlink.** The
  observation now resolves every spelling again at each rebuild, which every
  fault (including the link's own entry changing) triggers: a retargeted link
  watches its new target, and a deleted one is missing, not still covered.
