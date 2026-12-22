# Parity Run 6 Review (`2026-12-15-224703`)

- **Apps**: `explorer-gpui` release vs `tauri-explorer v0.40.0` release (`target-parity/`), dark theme (`rapture`), offline proxy (`HTTP_PROXY`/`HTTPS_PROXY`/`ALL_PROXY=http://127.0.0.1:1`, `NO_PROXY=localhost,127.0.0.1,.localhost`) with `"layoutTheme": "default"` pinned in `BASE_OVERRIDES`.
- **Committed summary**: `screenshots/feat/gpui-migration/parity/2026-12-15-run6/scores.json`.
- **HN parity card**: regenerated from this run into untracked `docs/handoffs/hn-prep/parity-card.png` and `parity-summary.md`.

## Headline Numbers

| Metric | Run 3 (`2026-12-14`, 152 shared) | Run 6 (`2026-12-15-224703`, 159 scored) | Delta (152 shared) |
| --- | --- | --- | --- |
| Mean SSIM | 0.9397 | **0.9545** (shared: **0.9548**) | **+0.0151** |
| Median SSIM | 0.9478 | **0.9625** (shared: **0.9628**) | **+0.0150** |
| Mean diff % | — | **1.95%** | — |
| Median diff % | — | **1.69%** | — |
| Scenes >= 0.95 SSIM | — | **110 / 159 (69.2%)** | — |
| Scenes >= 0.90 SSIM | — | **156 / 159 (98.1%)** | — |
| Scenes < 0.85 SSIM | — | **2 / 159** (`images-tiles-narrow` 0.763, `peek-tiles-stacked` 0.807) | unchanged |

## Biggest Wins vs Run 3

- `report-small-zoom125`: 0.764 -> **0.903** (`+0.139`, diff 8.12% -> 2.97%)
- `git-graph-uncommitted`: 0.863 -> **0.976** (`+0.113`, diff 4.88% -> 1.55%)
- `settings` / `settings-language-models`: 0.878 -> **0.969** (`+0.090`)
- `git-graph-narrow`: 0.853 -> **0.920** (`+0.068`)
- `crop-editor-narrow`: 0.865 -> **0.921** (`+0.057`)
- `git-graph`: 0.918 -> **0.974** (`+0.055`)
- `git-graph-detail`: 0.897 -> **0.949** (`+0.051`)
- `details-hscroll-end`: 0.872 -> **0.920** (`+0.048`)
- `default-main`: 0.927 -> **0.971** (`+0.044`)
- `preview-pdf`: 0.923 -> **0.964** (`+0.041`)
- `context-menu`: 0.938 -> **0.974** (`+0.035`)
- `preview-video`: 0.975 -> **0.990** (`+0.015`, diff 1.08% -> 0.55%)

## Backlog Checks Closed / Verified

1. **`PX5-N3` (`placeholder-plugins-dialog`) — Closed**: scrollbar thumb at `x=1269` is `y=124..481` (`358 px`) in WebView vs `y=124..477` (`354 px`) in GPUI (`4 px` / 1.1% delta, down from the old `40 px` / 11% gap). SSIM **0.9439**, diff **2.11%**.
2. **`DLG-11` (`dialog-empty-bin`) — Confirmed**: **0.9897 SSIM**, 0.34% diff.
3. **`PX-S3` (`settings-terminal-shortcuts`) — Confirmed**: **0.9336 SSIM**, 2.50% diff.
4. **Offline confounder eliminated**: `image-fullscreen` returned to **0.9995 SSIM** (0.02% diff). Initial Run 6 caught `NO_PROXY=""` blocking WebView's local `stream.localhost` video server; setting `NO_PROXY=localhost,127.0.0.1,.localhost` (+ lowercase `no_proxy`) in `scripts/parity/sandbox.py` restored `preview-video` (**0.9902**), `preview-video-narrow` (**0.9827**), and `preview-video-fullscreen` (**0.9878**).
5. **`DV-P5` — Closed**: `copied-list` (**0.9756**), `rename-list` (**0.9772**), and `rename-tiles` (**0.9653**) compare like-for-like (`notes.md`), and updating `menu-list-columns` / `menu-tile-size` in `scenes.py` to hover the shared `List` `(1053, 750)` and `Tiles` `(1053, 798)` row centers brought both apps to open `COLUMNS` (**0.985 SSIM**, 0.60% diff) and `ICON SIZE` (**0.983 SSIM**, 0.70% diff) identically.
6. **1 harness probe miss**: `peek-list-caretless` failed on WebView only (`no selected row to click` in List view under `rapture` theme); GPUI captured cleanly.
