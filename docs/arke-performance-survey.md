# Arke's performance techniques, and what we took (#2433)

[Arke](https://github.com/Koimsurai/Arke) is a file manager in Rust on GPUI, as
our app is. This is every performance technique its README and commit history
claim (77 `perf` commits up to v0.15.1, and the copy engine), with what we
did about each.

Arke is AGPL-3.0 and we are MIT: its source was read for mechanisms and limits,
and nothing here is copied or translated from it. The one patch taken as code is
the X11 change, from its Apache-2.0 upstream pull request to Zed.

Statuses: **adopted** (in #2433), **had it**, **not taken** (it applies, with the
reason), **n/a** (a feature or platform mechanism we do not have).

## Listing a folder

| Technique | Arke | Here |
| --- | --- | --- |
| Sort and prepare a listing off the UI thread | README, `0b1ac30f` | **adopted**: `ListingView::prepare` sorts and indexes on the reading thread; the UI thread compares and swaps |
| Smaller lists, freed off the UI thread | `52921dec`, `832ab7c0` | **adopted** another way: rows are found through `NameIndex`, one table of indices, instead of a `HashMap<String, u32>`. Freeing a list is now a few large frees, so it needs no thread |
| Find children by a hash of the name | `382dab02` | **adopted**: the same `NameIndex`; pruning open peeks uses it instead of a set of every path |
| List the folder before its window exists | `9e0fb41a` | not taken: tried and removed. It gains a frame or two on a fast disk, and reads a folder on a slow one twice at once |
| Merge partial snapshots of a long listing | `0b1ac30f` | n/a: a listing is shown once, complete |
| Read folders by handle, a buffer at a time; no spare allocations; convert on threads | `984df9cd`, `244ac88d`, `d66239f9` | had it: `getdents64` into an arena with parallel `fstatat` |
| Cheap collation keys | `11124158` | had it: cached ICU keys, compared as integers first |
| Read the clock less while listing | `4c2cffa9` | had it: listing does not read the clock per entry |
| Stat big folders in inode order | `2b912541` | not taken: it helps a cold spinning disk only and costs a sort on a warm one; we could not drop the disk cache to measure it |
| Read a file's head without readahead | `1f19f5c7` | not taken: the head we read is Linux's default readahead window |
| Log where opening time went | `6e45c81e` | had it: the `Startup:` line, `navigation … completed`, slow-load reports |

## Drawing

| Technique | Arke | Here |
| --- | --- | --- |
| Add up the selection once, not every frame | `c4678191` | **adopted**: totals are kept until the selection or the rows change |
| Let an idle X11 window sleep | `cdf98f18`, `ee0ebb14` | **adopted**: [zed#67766](https://github.com/zed-industries/zed/pull/67766). Wayland, macOS and Windows already slept. Known gap, also upstream: a sleeping window that is uncovered just as the GPU is lost stays blank until its next event |
| Stop copying paths, places, tab names and dates every frame | `d7f5dd8c`, `8ad16525`, `eb41a210`, `310e5323`, `072de09b`, `a63358d1`, `b71b5e22` | not taken: only visible rows are built, and a frame costs the same at 1,000 and 50,000 entries |
| Share pipelines between windows | `00ea17f9` | had it |
| Resize the swap chain once per frame | `3f08fc6a` | had it on Linux; not taken on Windows, see below |
| Two-buffer waitable swap chains | `e235b5bd` | not taken: Windows' DirectX renderer, which we could not measure here |
| Image atlas pages apart from glyphs | `1bc1d2f8` | not taken: merged upstream (zed#67659), so it comes with the next GPUI update |
| Reuse path upload buffers | `e64f1e39` | not taken: three allocations a frame, against another vendored patch to carry |
| Copy the accessibility tree for debugging only when asked | `e77f3852` | not taken: one copy a frame, and only while a screen reader is attached |
| Keep the background picture at screen size | `37b1f9a4` | had it |
| Release GPU devices, swap chains and caches when idle or short of memory | `dd178d85`, `8c039d5d`, `e657da77`, `fac0529a`, `2931bdaf`, `66c0dc94`, `8bf21813` | n/a: they serve Arke's resident background process. Our caches are bounded, and big listings already return their memory (#1416) |

## Thumbnails

| Technique | Arke | Here |
| --- | --- | --- |
| Use the preview a camera stores in the photo | `5154b215` | **adopted**: `exif_preview.rs`, for tiles no larger than the preview. One of another shape or recorded size is refused, and black bars are cut off. A tool that edits a photo and keeps both, and the old preview, leaves the old picture on small tiles |
| Read whole files at once; cheaper decode | `7afd8255`, `4fd08ce9`, `a3bd256e` | had it: one read, scaled DCT decode, a decode limit, memory and disk caches |
| Share system icons that look alike | `65f346cb` | n/a: our icons are SVG packs |

## Copying, deleting, searching

| Technique | Arke | Here |
| --- | --- | --- |
| Copy many small files at once | README, `a0b72780` | **adopted** on Linux and Windows, on solid-state storage: `parallel_io.rs`. On Windows each file goes through `CopyFileExW` (`windows_copy.rs`), which keeps its modified time and alternate streams. macOS still copies one file at a time |
| Empty folders side by side on an SSD | `acf71169` | **adopted** for permanent deletion on Linux, where each entry keeps its mount and identity checks, and on Windows, where each is removed relative to its open folder (`windows_removal.rs`) |
| As many delete threads as the drive keeps up with | `8e4fba1f` | not taken: a fixed 8, and one thread where storage is not known to be solid state |
| Windows' background delete mode | `49eddd90` | n/a |
| Ask about the Recycle Bin once per drive | `f3808922` | n/a: we never ask before deleting |
| Read a big delete's bin records on threads; leave records being written alone | `53cb35f2`, `89374091` | n/a: they parse Windows' `$I` records |
| Compact search results | `f17400e3` | **adopted** in part: a cached Quick Open entry keeps one string, not two |
| Match without allocating | `5ce04a1e`, `0074eccc` | **adopted**: Quick Open compares ASCII paths in place |
| The search index service: merges, checkpoints, disk order, memory peaks | `3363422a`, `22ed1302`, `d5a66da5`, `b8c7cb29`, `4a584d13`, `b188ebe8`, `20616d97`, `883f8b25`, `2c6a7892` | n/a: we have no index of whole drives |

## Everything else

| Technique | Arke | Here |
| --- | --- | --- |
| Write the session on events and only when it changed | `5ca1febd`, `d7b2326e` | had it: compared first, written off the UI thread once per batch of changes |
| Event-driven watchers; drives read once when one changes | `600aca9f`, `36e01926` | had it |
| Folder sizes take disk turns | `d2dacca4` | n/a: we show no folder sizes |
| Menu threads, packaged commands by type | `310394a6`, `36ede04b` | n/a: Windows shell menus |
| Shelf keys, network list, Win+E, phone and remote storage, root helper | `d89fafa0`, `2ee395bf`, `e4c45e06`, `834af7a7`, `22130a6f`, `124f4b31`, `b4038307`, `a841c7f5` | n/a |
| Smaller program: one archive reader, one decoder, packed texts | `9030f9f2`, `40400003` | n/a: they remove Arke's own duplicates |

## Results

Measured 2026-12-27 on Linux 7.3 (Ryzen 9 5900X, NVMe, ext4), warm caches,
median ms, lower is better. **Before** is `d6913f633` (v0.55.0), **after** is
#2433, **Arke** is v0.15.1 (`cbfdc017`), all built with fat LTO, each round
running all three in turn. Arke's column is its own code on the same files,
called from a local harness that is not in this repository.

| | Before | After | Arke |
| --- | ---: | ---: | ---: |
| Copy a folder of 20,000 small files | 631 | **102** | 733 |
| Copy one 1 GiB file | 243 | 251 | 241 |
| Permanently delete a tree of 20,000 files | 306 | **46** | 266 |
| Permanently delete one folder of 20,000 files | 189 | **101** | 193 |
| Read a folder of 100,000 files | 34 | 33 | 148 |
| Sort it | 6.8 | 6.6 | 51 |
| 96 px thumbnail of a 24 MP camera photo | 113 | 0.7 | **0.3** |
| 320 px thumbnail of it | 116 | 113 | 167 |
| Quick Open keystroke over 90,000 files, `f1` | 7.0 | 4.0 | **2.9** |
| … `cjs/f7` | 5.6 | 2.7 | **2.1** |
| … `zzzz` (nothing found) | 6.4 | 3.2 | **1.6** |

The apps themselves on a private X11 display with software rendering, by what
is on the screen (9 starts each):

| | Before | After | Arke |
| --- | ---: | ---: | ---: |
| Start to the list drawn, 100,000 files | 284 | **263** | 293 |
| Start to the list drawn, 2,000 files | 222 | **212** | 243 |
| Idle context switches a second | 90 | 28 | **4.5** |
| Idle processor use, % of one core | 0.2–0.4 | 0.2 | **0.0** |
| Memory with 100,000 files open, MiB | 207 | **200** | 213 |

Work on the UI thread, which has no counterpart to call in Arke except where
given (100,000 entries; frames are headless, at 50,000):

| | Before | After | Arke |
| --- | ---: | ---: | ---: |
| A folder's listing arrives | 25 | **0.1** | |
| A refresh arrives, one new file | 75 | **0.1** | 0.2 (its model only) |
| A refresh arrives, nothing changed | 30 | **2.7** | |
| Leave a big folder | 2.6 | **0** | handed to a thread |
| Type a filter letter | 6.8 | **3.4** | |
| Select all | **10.6** | 13.8 | |
| Frame, all selected: Details | 13.2 | **4.4** | |
| … List | 16.6 | **7.5** | |
| … Tiles | 17.5 | **6.7** | |
| Frame, nothing selected: Details | 4.3 | 4.3 | |

How to read them:

- Arke's copy and delete with several threads are Windows only; on Linux it
  uses one.
- Its thumbnail figure is the decode; ours also writes the thumbnail to the disk
  cache. Its search returns up to 5,000 results and ours 50.
- "Select all" is 3 ms slower at 100,000 entries: a name lookup is now one more
  step.
- What still wakes us when idle is not the window (70 switches a second before,
  1 now) but the plugin host, which looks at its files every two seconds.
- Not from Arke, but found by measuring against it: file icons with letters in
  them made the window wait while every system font was found. That is now done
  on another thread at launch.

### Windows

Measured 2026-12-27 on GitHub's `windows-latest` (2 cores, 4 threads, NTFS on a
virtual disk, real-time virus scanning off), median ms of three rounds, five
runs each. **Before** is v0.55.1, **after** is #2444, **Arke** is v0.15.1 with
its fast copy on, as it is by default.

| | Before | After | Arke |
| --- | ---: | ---: | ---: |
| Copy a folder of 20,000 small files | 23,157 | **12,461** | 25,956 |
| Copy one 1 GiB file | 678 | **456** | 6,311 |
| Permanently delete a tree of 20,000 files | 3,271 | 2,198 | **1,721** |
| Permanently delete one folder of 20,000 files | 3,707 | 4,871 | 4,730 |
| Permanently delete 60 files | 5 | 5 | 8 |

- The job ran out of time in its third round: after and Arke have two rounds in
  some rows.
- These machines call their disks spinning ones in some runs, so the check for
  a solid-state disk was bypassed in both apps.
- Rounds differ by up to half for deletes. One folder of 20,000 files took 1.7 s
  before and 1.5 to 2.2 s after in an earlier run, and another build with the
  same delete code took 3,257 in this one, so threads gain nothing sure there. Eight threads on these four were no faster than four.
- Reading and writing the small files ourselves took 10,816, a little less than
  `CopyFileExW`, but 686 for the 1 GiB file, and lost dates and streams.
- A PC with more cores and a real SSD was not measured, nor one with virus
  scanning on.

To repeat them: `cargo run --release --example perf_ops -- [FOLDER] [FILTER]`
in `explorer-platform`, and `cargo run --release --example pane_bench` and
`cargo test --release --test perf_scaling -- --ignored --nocapture` in
`explorer-gpui`. Give each checkout its own target directory: a shared one mixed
the two builds' crates and hid the X11 result.
