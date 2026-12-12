# #2107 — AVIF had thumbnails but no preview

**Symptom:** on Arch/GNOME Wayland (WebKitGTK), AVIF files showed thumbnails
but the Preview pane showed nothing.

**Cause:** thumbnails decode AVIF in the backend (bundled `explorer_avif`,
#1659), but the Preview pane left AVIF to the webview. Both preview paths
could fail:

1. The asset-protocol original needs the webview's own AVIF decoder, which a
   WebKitGTK build may lack.
2. The backend fallback (`read_image_data_url`) re-encodes the whole first
   frame as a lossless RGBA PNG (16-bit for 10/12-bit sources) and rejects it
   above 32 MB. A 12 MP 8-bit photo is already ~25 MB as PNG; 10-bit or larger
   photos exceed the cap, so the fallback errored too.

AVIF was excluded from preview renditions (`RENDITION_EXTENSIONS`, both sides)
because webviews disagree on its rotation/aperture — but that is an argument
*for* the backend decode, which applies both.

**Fix:** a still AVIF always gets a preview rendition
(`thumbnails/preview_rendition.rs::generate_avif`), decoded by the same bundled
decoder as its thumbnail, fitted to the requested edge (never upscaled) and
cached as JPEG/PNG with its ICC profile. `domain/preview-rendition.ts` asks for
one. Animated AVIF stays the original (a capable webview still plays it; the
first-frame PNG fallback covers the rest). Fullscreen still upgrades to the
original and keeps the rendition if that fails (`state/preview-resolution.ts`).

**Review follow-ups:** a rendition must keep what the webview honoured on the
original. Colour: an AVIF tagged by CICP alone (Display P3, BT.2020, PQ/HLG)
would become an untagged, sRGB-looking JPEG, so unless its CICP is
sRGB/unspecified it is cached as a PNG carrying the same cICP chunk
(`image_crop::encode_avif_png`, shared with the crop preview; 16-bit for
10/12-bit opaque sources). Metadata: the pane's resolution label reads
`get_image_resolution`, which knew no AVIF, so it now parses the container
(`explorer_avif::probe`, no frame decode) for the displayed size after clean
aperture and rotation. The same probe lets `generate_avif` skip decoding an
animated sequence it will not use.

**Lesson:** when a format "works" on one surface through a backend decoder,
a surface that hands the same file to the webview is untested on webviews
without that codec. A fallback whose output is a lossless re-encode is bounded
by decoded size, not file size: check its cap against realistic photo sizes.

**Testing note:** Vitest's dependency optimizer fails ("Could not resolve
'node:module' … Tsconfig not found") in an agent worktree nested under the
main checkout (`.claude/worktrees/…`): Rolldown walks up to the parent
checkout's `tsconfig.json`, which extends a `.svelte-kit/tsconfig.json` that
only exists after `svelte-kit sync` there. Run `bunx svelte-kit sync` in the
parent checkout, or run the suite from a copy elsewhere.
