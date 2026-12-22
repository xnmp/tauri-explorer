# ADR 0031: Wire paths for file names that are not valid UTF-8

Status: Accepted

Governs: `src-tauri/src/wire_path.rs`, `src-tauri/clippy.toml`,
`src/lib/domain/wire-name.ts`

## Context

Linux and macOS file names are byte strings; Windows names are UTF-16 that may
contain unpaired surrogates. Every IPC field that names a file is a JSON
string. Before #1592 the backend converted names with `to_string_lossy`, so
`bad\xff.txt` was listed as `bad\u{FFFD}.txt`. Sending that string back opened,
renamed or deleted a different file — or, when a real `bad\u{FFFD}.txt`
existed, that innocent look-alike. Two native names could also list as the
same string, merging their badges, selection and history.

## Decision

**One canonical text spelling ("wire path") for every native path.**

- Valid UTF-8 that contains no character in U+EF80–U+EFFF is unchanged and
  borrowed: ordinary names cost nothing.
- Each byte of an invalid UTF-8 sequence, and each byte of a genuine
  U+EF80–U+EFFF character, becomes `char(0xEF00 + byte)`. Escapes stand only
  for bytes ≥ 0x80, so ASCII separators, dots and prefixes are untouched and
  `Path` operations on a wire string equal the wire form of the same operation
  on the native path (`parent`, `file_name`, `join`).
- Decoding requires `encode(decode(wire)) == wire`; anything else is
  `InvalidPath("non-canonical path encoding")`. Encoding is therefore a
  bijection between native byte strings and canonical wire strings.
- Windows names go through their WTF-8 bytes (`OsStr::as_encoded_bytes`): an
  unpaired surrogate escapes its three bytes and decodes back to the same
  UTF-16. A surrogate pair spelled as two halves is refused.

**Invariants.**

- I1 — every IPC and backend `String` that names a file is a canonical wire
  path (display labels, such as a conflict prompt's `fileName`, are text).
- I2 — `wire_path` is the only module that converts between text and
  `OsStr`/`Path`. The ratchet is mechanical for the lossy direction:
  `clippy.toml` disallows `Path::to_string_lossy` and `OsStr::to_string_lossy`.
  The allows left are permanent and say why (environment values, device names,
  diagnostics text: never a path that is opened again). The text-to-path
  direction (`Path::new(&wire)`) is enforced by review: a wire string reaches
  the filesystem only through `wire_path::decode`.
- I3 — every mutating command decodes its paths before any side effect. Where
  the consumer takes text and opens it itself (a wallpaper setter's argument,
  a plugin's JSON), `wire_path::native_text` or `text_path` refuses a name
  that is not text and callers use the returned text, never the wire string.
  Order: decode, structural validation on the native value, then admission.

**Frontend.** `entry.name`/`entry.path` stay identities; `entry.path` is
`parent + "/" + name` exactly as before, and the binary listing format is
unchanged. `displayName` turns each run of escapes back into bytes and decodes
them lossily for display; `toWireText` escapes genuine reserved characters in
typed names. Inline rename edits display text, and unchanged display text is a
no-op. Text clipboard ("Copy Path") carries display text; `file://` URI
formats carry the exact bytes (`%FF`). AI rename suggestions are accepted into
the rename box as display text. Terminal "sync to folder" types the exact text
of every name that is text and skips the sync (rather than cd to a look-alike)
when the native bytes are not text; dropped paths are inserted as display
text and never run without Enter. Image previews skip the asset protocol for
escaped paths and read through the backend.

## Consequences

- Names that were unreachable become exact for listing, watching, rename,
  create, delete, copy/move, history, open, search, clipboard URIs, native
  drag and git status (#1592), and for archives, saved copies, image crops,
  plugin outputs, portal answers, app directories and git's index paths
  (#1638). Verified on Linux; the Windows encoding by its unit tests.
- Surfaces that hand a path to another program as text refuse the rest.
- Text that legitimately contains U+EF80–U+EFFF still works: it is escaped as
  its own UTF-8 bytes and decodes back to the same name. Paths persisted before #1592 that contain such a
  character (bookmarks, history) are now non-canonical and are refused rather
  than reinterpreted; no migration is provided.
- The native shell maps an edited name back onto its own bytes: the ends an
  edit left alone keep them (`domain::wire::edited_name`). The WebView shell
  still sends display text, so there the bytes become U+FFFD.
- Launch paths come from `args_os` and are encoded once; the Linux
  single-instance hand-off still receives lossy arguments from its plugin.
- Tests share `tests/fixtures/wire-path.json` between the Rust encoder and the
  TypeScript display helpers.
