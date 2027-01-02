"""The surfaces the parity harness compares, and how to reach each one.

A scene is a dict:

  name        file stem of the captures
  title       report heading
  size        (w, h) of the headless output, so of the maximized window
  path        start folder, relative to the fixture root
  settings    settings.json overrides on top of the user's settings + BASE
  trash       names of files seeded into the sandbox's home trash (empty
              otherwise), each with a .trashinfo naming the fixture root
  steps       input for both apps, or per-app lists under "webview"/"gpui";
              None for an app means "not reachable" (why_<app> says why)
  notes       what to look at
  dom_probes  [(name, "boot"|"capture")]: WebView DOM reads (`domprobe.py`),
              recorded in runs.json as dom[when][name]; the GPUI run ignores them

Steps: ("key", chord...) through wtype ("ctrl+shift+p", "Return");
("type", text); ("wait", s); ("settle", timeout) waits for two identical
captures; ("park",) moves the pointer back to the bottom-right pixel;
("pointer", op...) on the scene's one held pointer (`parityctl
hold`: move X Y, click left|right, dblclick, scroll DY, sleep MS), in output
pixels, starting from the bottom-right pixel where it is parked; ("click_selected", button)
and ("click_preview", button) click a target found in a probe capture of the
app itself (`locate.py`). `verify="selected-row"` fails the scene if the
click moved the selection.

Both apps read the same settings.json; keys only exist in one app are
harmless in the other. Palette commands are reached by typing their label,
which both shells share.
"""

from __future__ import annotations

from sandbox import HOST_GH_TOKEN, ONLINE_ENV

# Pinned for every scene: no update checks or warm windows (fewer processes,
# nothing that can pop up), plain type-ahead (yazi keys would eat typing),
# and the status bar on, since it is one of the compared surfaces.
BASE_OVERRIDES = {
    "autoUpdate": False,
    "warmWindow": False,
    "yaziNavigation": False,
    "layoutTheme": "default",
    "showStatusBar": True,
    "showPreviewPane": False,
    "folderPeek": False,
    "folderPeekCarets": False,
    "millerLayers": 0,
    "showScmPanel": False,
    "viewMode": "details",
    "autoEnterSingleSubdir": False,
}

NARROW = (900, 700)
WIDE = (1600, 1000)


def palette(label: str) -> list[tuple]:
    """Run a command by label through the command palette."""
    return [("key", "ctrl+shift+p"), ("wait", 0.8), ("type", label), ("wait", 0.8), ("key", "Return"), ("wait", 1.0)]


def select(name: str) -> list[tuple]:
    """Select an entry by type-ahead."""
    return [("type", name), ("wait", 1.0)]


def select_clicked(name: str) -> list[tuple]:
    """Select by type-ahead after clicking the selected row, so both apps'
    lists hold focus. The WebView's list misses type-ahead when the keys
    come straight after launch with the keyboard held from launch (a race:
    17 first-pass losses in run 2026-12-13-143452, PIX-2(v)), with the
    preview docked top or bottom (keyboard focus starts off the list), and
    after a palette view switch to List or Tiles (PIX-2(b)). Not for scenes
    about a keyboard start (`miller-focus`) or where a click on the
    selected folder acts (caret-less Folder Peek). The pointer is parked
    again after the click: once type-ahead scrolls the list, the clicked y
    can fall on a row boundary, and the apps' 1px row offset then hovered
    different rows (run 8, preview-pdf-bottom)."""
    return [("click_selected", "left"), ("wait", 0.8), ("park",)] + select(name)


def focus_list() -> list[tuple]:
    """Give both apps' lists the keyboard before a scene's first palette
    command. The palette hands focus back to what held it when it opened;
    the WebView's list does not reliably hold it from launch (the race in
    `select_clicked`), and with focus back on the page rather than the list
    its selected row draws no ring while GPUI's does (run 4: main-details/
    list, narrow-details/list, scm, scm-tree, git-repo-details,
    git-status-details, git-repo-list, images-tiles-narrow; in run 3,
    main-details had the ring in both apps from the same steps). A click on
    the selected row, as `select_clicked` makes. The pointer stays on that
    row in both apps."""
    return [("click_selected", "left"), ("wait", 0.8)]


SCENES: list[dict] = []


def scene(name: str, title: str, **kw) -> None:
    SCENES.append({"name": name, "title": title, "size": WIDE, "path": ".", **kw})


def view(mode: str) -> list[tuple]:
    """Switch the pane's view. The WebView seeds a fresh pane's view before
    settings.json loads (its private profile has no localStorage copy), so
    the viewMode setting alone does not reach it: both apps start in Details
    (`BASE_OVERRIDES`) and switch through the palette, so the switch, and
    what it does to the focus ring, is the same in both."""
    return palette(f"{mode.title()} View")


for mode in ("details", "list", "tiles"):
    scene(f"main-{mode}", f"Main window, {mode.title()} view", steps=focus_list() + view(mode),
          notes="Sidebar, address bar, tab strip (as the user's settings show it), status bar, the fixture root.")
    scene(f"narrow-{mode}", f"Narrow window (900x700), {mode.title()} view", size=NARROW,
          steps=focus_list() + view(mode), notes="Overflow and clipping at a small window.",
          dom_probes=[("nav-pill", "capture")] + ([("tile-track", "capture")] if mode == "tiles" else []))

scene("images-tiles", "Tiles over an images folder", path="Photography Archive 2026",
      steps=focus_list() + view("tiles"), final_wait=3.0,
      notes="Real thumbnails of varied aspect ratios; the grid must fit inside its pane.")
scene("images-tiles-narrow", "Tiles over an images folder, narrow", size=NARROW, path="Photography Archive 2026",
      steps=focus_list() + view("tiles"), final_wait=3.0)
scene("images-list", "List over an images folder", path="Photography Archive 2026",
      steps=focus_list() + view("list"))

scene("miller", "Miller columns (2 layers)", path="explorer-demo-repo/src",
      settings={"millerLayers": 2, "millerLayersPreferred": 2},
      notes="Ancestor columns left of the list, the path's entries highlighted.")

PEEK = {"folderPeek": True, "folderPeekCarets": True}
for mode in ("details", "list", "tiles"):
    scene(f"peek-{mode}", f"Folder Peek, {mode.title()} view", settings=PEEK,
          steps=select_clicked("explorer") + view(mode) + palette("Peek into Folder"),
          final_wait=2.0,
          notes="explorer-demo-repo peeked open in place (2s wait lets async peek git status land, FP-P1).")

# Batch FP (FP-R2): the root's first three folders (columns 0, 1, 2) peeked
# in Tiles: the first takes the band below the row, the second the band
# above, so explorer-demo-repo's panel is stacked under the row and its label
# joins the tile's highlight through a ribbon round the first panel.
scene("peek-tiles-stacked", "Folder Peek, Tiles, a stacked panel's ribbon", settings=PEEK,
      steps=focus_list() + view("tiles")
      + select("An even") + palette("Peek into Folder")
      + select("Empty folder") + palette("Peek into Folder")
      + select("explorer") + palette("Peek into Folder")
      + [("pointer", "move", 5, 5), ("wait", 1.0)],
      final_wait=2.0,
      notes="Below and above bands, the stacked label, the ribbon bending past the below panel into its channel, "
            "and the parent highlight round explorer-demo-repo's tile.")

# Batch FP. Caret-less List: a click on the selected folder opens its card
# and leaves the pointer on the row, so its hover Open action shows; it sits
# at the name's end in List (no 4px margin as in Details, #1359).
# PIX-4(q): the launch type-ahead went to the page in the WebView (run 4
# peeked the first folder). A left click on the selected row, as
# `select_clicked` gives the list the keyboard, would peek that folder here.
# Run 6's probe showed the old right click + Escape left no row selected in
# the WebView, so the keyboard comes from an arrow key after the view switch
# (VIS1; pixel check pending: coordinator).
scene("peek-list-caretless", "Folder Peek without carets, List view, hovered open folder",
      settings={"folderPeek": True, "folderPeekCarets": False},
      steps=view("list") + [("key", "Down"), ("wait", 0.6)]
      + select("explorer") + [("click_selected", "left"), ("wait", 1.5)],
      notes="The card under the header and the Open action right after the folder's name.")
scene("peek-list-overflow-bar", "Folder Peek, List view: a peeked folder's card overflowing",
      settings={"folderPeek": True, "folderPeekCarets": False}, final_wait=3.0,
      steps=view("list") + [("key", "Down"), ("wait", 0.6)]
      + select("Photography") + [("click_selected", "left"), ("wait", 2.0)],
      notes="PS-23: Photography Archive 2026 holds 36 images, more than its List card shows, so the card's thin "
            "bar and its 8px gutter draw (`.list-card-scroll`).")
scene("tabs-3", "Tab strip with three tabs", steps=[("key", "ctrl+t"), ("wait", 1.0), ("key", "ctrl+t"), ("wait", 1.0)],
      notes="Three tabs, the last active, and the New-tab button.")
# Batch W2 (PS-1b): the strip's start gives its aligned 16px back to the
# 12px floor as tabs crowd (`tabStripStart`), and the strip shade's colour.
scene("tabs-crowded", "Tab strip crowded in a narrow window", size=NARROW,
      steps=[("key", "ctrl+t"), ("wait", 0.6)] * 9 + [("wait", 0.6)],
      notes="Ten tabs at 900px: the first tab's start (12px once crowded) and the strip shade.")
# Batch NV2 (LB:tab-overflow): an overflowing strip fades its tabs out under
# each end with more tabs past it (`.fade-start`/`.fade-end`).
OVERFLOW = [("key", "ctrl+t"), ("wait", 0.4)] * 39 + [("wait", 0.8)]
scene("tabs-overflow-fade-start", "Overflowing tab strip scrolled to its newest tab", size=NARROW,
      steps=OVERFLOW,
      notes="Forty tabs at 900px, the last active: the start fades under the left arrow and the "
            "24px after it; the end does not fade.")
scene("tabs-overflow-fade-end", "Overflowing tab strip back at its first tab", size=NARROW,
      steps=OVERFLOW + [("key", "ctrl+Tab"), ("wait", 0.8)],
      notes="Ctrl+Tab wraps to the first tab: the end fades under the right arrow; the start "
            "does not.")

# The dock sizes are pinned to the WebView's defaults (settings-types.ts: 0 means 280 wide, 240 tall):
# the user's settings.json carries whatever they last dragged the dock to, and a 562px bottom dock
# left a one-row list that no scene could select from (run 2026-12-19-174145).
PREVIEW = {"showPreviewPane": True, "previewPanePosition": "right", "previewPaneWidth": 280, "previewPaneHeight": 240}
scene("preview-image", "Preview pane: image", settings=PREVIEW, steps=select_clicked("landscape"), final_wait=2.0,
             dom_probes=[("checker-origin", "capture")], expect={"regions": ["sidebar", "pane", "preview"]})
scene("preview-markdown", "Preview pane: Markdown", settings=PREVIEW, steps=select_clicked("notes"), final_wait=2.0)
scene("preview-markdown-math", "Preview pane: Markdown math", settings=PREVIEW, steps=select_clicked("math"), final_wait=3.0,
      notes="markdown-math.spec.ts: KaTeX inline and display formulas; prices and code stay text.")
scene("preview-html", "Preview pane: HTML at Fit", settings=PREVIEW, steps=select_clicked("page"), final_wait=2.0,
      notes="html-preview.spec.ts: the zoom bar over the page laid out 1280px wide with its "
            "stylesheet (slate body, white card, teal h1, three cards a row) and scaled to fit; "
            "the script never turns it red (LB:html-preview-r1).")
scene("preview-code", "Preview pane: code", settings=PREVIEW, steps=select_clicked("word_c"), final_wait=2.0)
scene("preview-csv", "Preview pane: CSV", settings=PREVIEW, steps=select_clicked("sales"), final_wait=2.0)

# PR1-R1: the Demo plugin's Preview-info section under the host's info, in
# the right dock, the bottom dock, and the bottom dock at its 240px default.
DEMO = {"pluginsEnabled": {"demo": True}, "showPreviewInfo": True}
scene("preview-plugin-info-right", "Preview info with the Demo plugin, right dock",
      settings={**PREVIEW, **DEMO}, steps=select_clicked("landscape"), final_wait=2.5,
      notes="PR1-R1: the plugin section at the host inset, in its own scroll region under the picture.")
scene("preview-plugin-info-bottom", "Preview info with the Demo plugin, bottom dock",
      settings={**PREVIEW, **DEMO, "previewPanePosition": "bottom", "previewPaneHeight": 480},
      steps=select_clicked("landscape"), final_wait=2.5,
      notes="PR1-R1: the section on its own full-width row; the picture right after it.")
scene("preview-plugin-info-bottom-240", "Preview info with the Demo plugin, bottom dock at 240px",
      settings={**PREVIEW, **DEMO, "previewPanePosition": "bottom"},
      steps=select_clicked("landscape"), final_wait=2.5,
      notes="PR1-R1: a short dock scrolls only the section and keeps a usable picture.")

# AUD-1b (6): a wallpaper under the app, its blur and the Background Opacity
# letting it through, in a light and a dark theme.
for _theme in ("light", "dark"):
    scene(f"wallpaper-{_theme}", f"Wallpaper behind the {_theme} theme",
          settings={"theme": _theme, "backgroundImage": "{fixture}/landscape.jpg",
                    "backgroundBlur": 8, "backgroundOpacity": 70},
          final_wait=2.5,
          notes="AUD-1b (6): backgroundImage (the parity landscape) blurred 8px at 70% opacity; the "
                "app root's saturate() filter applies over it.")
# Batch PR1 (preview pane and dock): the dock at each edge, a restored tall
# vertical dock at 150% in a 1280x900 window (#699), the minimum right dock
# (frontmatter stacks) and Tiles beside an image preview.
PR1_SIZE = (1280, 900)
scene("preview-bottom", "Preview docked bottom: Markdown",
      settings={**PREVIEW, "previewPanePosition": "bottom"}, steps=select_clicked("notes"), final_wait=2.0,
      notes="Header and info share one row above the content; the separator on the dock's top edge.")
scene("preview-top", "Preview docked top: image",
      settings={**PREVIEW, "previewPanePosition": "top"}, steps=select_clicked("landscape"), final_wait=2.0,
      notes="The image follows the header row and fits the dock.")
scene("preview-bottom-zoom150", "Preview docked bottom, 600px at 150% (#699)", size=PR1_SIZE,
      settings={**PREVIEW, "previewPanePosition": "bottom", "previewPaneHeight": 600, "zoomLevel": 150},
      steps=select_clicked("notes"), final_wait=2.0,
      notes="The dock yields to a 120px file-list floor; the list stays usable. The dock's ground "
            "outweighs the list's, so the probe judges the selected row's fill against the ground "
            "above and below it (`locate._row_fill_beside`; first captured 2026-12-20-144547, 0.938).")
scene("preview-right-minimum", "Preview docked right at its minimum (160px)",
      settings={**PREVIEW, "previewPaneWidth": 160}, steps=select_clicked("notes"), final_wait=2.0,
      notes="Name, badge and info rows truncate inside the pane; frontmatter keys stack over values.")
scene("preview-right-minimum-zoom150", "Preview docked right at its minimum, 150%",
      settings={**PREVIEW, "previewPaneWidth": 160, "zoomLevel": 150}, steps=select_clicked("notes"), final_wait=2.0,
      notes="preview-containment.spec.ts: frontmatter keys stack over values; name and info stay inside.")
scene("preview-bottom-minimum-zoom150", "Preview docked bottom at its minimum (120px), 150%",
      settings={**PREVIEW, "previewPanePosition": "bottom", "previewPaneHeight": 120, "zoomLevel": 150},
      steps=select_clicked("word_c"), final_wait=2.0,
      notes="preview-containment.spec.ts: the header row and at least two lines of content fit.")
scene("preview-tiles-image", "Tiles beside an image preview", path="Photography Archive 2026",
      settings=PREVIEW, steps=view("tiles") + [("wait", 1.0), ("key", "Right"), ("wait", 1.5)],
      final_wait=3.0, notes="Tile tracks fill the narrowed surface; the image fits the dock.",
      dom_probes=[("tile-track", "capture"), ("checker-origin", "capture")])

# Batch PV-a: the PDF viewer (fixtures.py's one-page report.pdf). Its
# toolbar at the regular, compact (#1583: under 331px) and minimal (under
# 270px) densities, docked right and bottom, at 100% and 130%.
scene("preview-pdf", "Preview pane: PDF", settings=PREVIEW, steps=select_clicked("report"), final_wait=3.0,
      notes="The toolbar (page count, zoom group, Fit, fullscreen) over the fitted white page and its shadow.")
scene("preview-pdf-compact", "Preview pane: PDF at the 280px default (compact toolbar)",
      settings={**PREVIEW, "previewPaneWidth": 280}, steps=select_clicked("report"), final_wait=3.0,
      notes="pdf-preview-narrow-controls.spec.ts: one row, tighter spacing, every control.")
scene("preview-pdf-minimal", "Preview pane: PDF at the 160px minimum (minimal toolbar)",
      settings={**PREVIEW, "previewPaneWidth": 160, "zoomLevel": 130}, steps=select_clicked("report"), final_wait=3.0,
      notes="Page navigation and fullscreen only, on one row inside the pane.")
scene("preview-pdf-bottom", "Preview docked bottom: PDF",
      settings={**PREVIEW, "previewPanePosition": "bottom"}, steps=select_clicked("report"), final_wait=3.0,
      notes="The page fits the short dock, centred under the toolbar.")

# Batch PV-b: the video player, in fixtures.py's video folder. Each scene
# stays paused on the first frame (nothing plays, so captures are stable):
# docked right, fullscreen by a click on the frame (#1058: a docked click
# enters fullscreen without playing), at the 160px minimum at 150% (#972:
# play and seek stay reachable), the unsupported message with Download and
# Open externally, and Tiles with the clip's frame, the video badges and
# the cover art.
VIDEO = "Parity video clips"  # fixtures.VIDEO_NAME
scene("preview-video", "Preview pane: video, paused on its first frame", path=VIDEO,
      settings=PREVIEW, steps=select_clicked("clip"), final_wait=3.0,
      notes="video-preview.spec.ts: the red first frame fitted in the stage, the badge, "
            "the controls row (play, time, seek bar, speaker, fullscreen); the seek bar's "
            "20px white thumb on a 4px track (PV-b-P2).")
scene("preview-video-fullscreen", "Video preview, fullscreen", path=VIDEO, settings=PREVIEW,
      steps=select_clicked("clip") + [("wait", 2.0), ("click_preview", "left"), ("wait", 2.0)],
      final_wait=3.0,
      notes="video-click-fullscreen.spec.ts: still paused on the first frame, decoded at the "
            "larger size, the badge 52/12px from the top right.")
scene("preview-video-narrow", "Video preview at the 160px minimum, 150%", path=VIDEO,
      settings={**PREVIEW, "previewPaneWidth": 160, "zoomLevel": 150}, steps=select_clicked("clip"),
      final_wait=3.0,
      notes="preview-containment.spec.ts (#972): the controls wrap; play and seek stay inside.")
scene("preview-video-unsupported", "Video preview: a file it cannot play", path=VIDEO,
      settings=PREVIEW, steps=select_clicked("broken"), final_wait=3.0,
      notes="The unsupported message with borderless Download and Open externally, centred "
            "in the full-height stage over the controls (PV-b-P1), and the badge.")
scene("tiles-video", "Tiles over videos and audio", path=VIDEO, steps=view("tiles"), final_wait=4.0,
      notes="video-indicators.spec.ts (#823): the clip's frame with the video badge, the broken "
            "video's icon with the badge, the FLAC's cover art without one.")

# Pointer scenes. Neither app opens these by keyboard. The click target is
# found in each app's own probe capture (`locate`): the row the type-ahead
# selected, by its selection bar, and the preview image, as the largest
# saturated region of the preview pane. No coordinates are measured by hand.
# `verify` checks after the click that the selection bar did not move, so
# both apps right-clicked the file the type-ahead chose.
scene("image-fullscreen", "Image preview, fullscreen", settings=PREVIEW,
      steps=select_clicked("landscape") + [("wait", 1.5), ("click_preview", "left"), ("wait", 1.5)],
      final_wait=2.0, notes="Clicking the preview image opens it fullscreen.")
scene("image-fullscreen-bottom", "Image preview fullscreen from the bottom dock",
      settings={**PREVIEW, "previewPanePosition": "bottom"},
      steps=select_clicked("landscape") + [("wait", 1.5), ("click_preview", "left"), ("wait", 1.5)],
      final_wait=2.0, notes="Fullscreen covers the window whatever the docked height (#592).")
scene("context-menu", "File context menu",
      steps=select_clicked("notes") + [("click_selected", "right"), ("wait", 1.0)], verify="selected-row",
      notes="Right-click on notes.md (selected by type-ahead) in Details.")

# Confirmation dialogs (batch DLG; `Modal.svelte` + `modal.css`, GPUI
# `ui::modal`). Each scene only opens its dialog: none is ever confirmed (the
# fixture is a private copy, but a scene must not change it).
scene("dialog-delete", "Delete confirmation",
      steps=select_clicked("notes") + [("key", "Delete"), ("wait", 1.0)], final_wait=1.0,
      notes="DeleteDialog.svelte for notes.md: centred warning circle, title and message with the "
            "name in bold, centred Cancel and red Delete, no close button.")
scene("dialog-delete-permanent", "Permanent delete confirmation",
      steps=select_clicked("notes") + [("key", "shift+Delete"), ("wait", 1.0)], final_wait=1.0,
      notes="Shift+Delete: \"Permanently delete file?\", \"permanently deleted\" in bold.")
scene("dialog-delete-multi", "Multiple delete confirmation",
      steps=select_clicked("notes") + [("key", "shift+Down"), ("key", "shift+Down"), ("wait", 0.6),
                               ("key", "Delete"), ("wait", 1.0)], final_wait=1.0,
      notes="Three files: the count in the title and on Delete (3), the entry list.")
# Copy summary.md from one long-named folder and paste it into the other,
# which has its own summary.md: the paste stops at the conflict prompt.
scene("dialog-conflict", "Paste conflict prompt",
      steps=select_clicked("An even") + [("key", "Return"), ("wait", 1.5)] + select("summary")
      + [("key", "ctrl+c"), ("wait", 0.5), ("key", "ctrl+alt+Up"), ("wait", 1.5)]
      + select("Quarterly") + [("key", "Return"), ("wait", 1.5), ("key", "ctrl+v"), ("wait", 2.0),
                               # The modal's entrance animation and any hover state under the
                               # pointer must be over before the stability probe: park the
                               # pointer on the empty top edge, then wait the animation out.
                               ("pointer", "move", 5, 5), ("wait", 2.0)],
      final_wait=3.0, mask=[(1070, 780, 520, 220)],  # the job card's spinner, bottom right
      notes="ConflictDialog.svelte: caution triangle beside the title, the name in bold, the "
            "Source/Existing comparison, Replace and Skip, Cancel focused on its own row.")

# The image editor (batch IE): Crop Image… on the selected landscape.jpg,
# full width and in a narrow window (the footer wraps under 700px).
CROP = select_clicked("landscape") + palette("Crop Image") + [("wait", 2.0)]
scene("crop-editor", "Image editor (Crop Image\u2026)", steps=CROP, final_wait=2.0,
      notes="Header, the fitted image with its shade, outline, edge bars and corner marks, "
            "the hint and zoom buttons, the pixel fields, Selected size, the footer.")
scene("crop-editor-narrow", "Image editor, narrow window", size=NARROW, steps=CROP, final_wait=2.0,
      notes="The stage at its short-window height; the copy name on its own line.")

scene("palette", "Command palette", steps=[("key", "ctrl+shift+p"), ("wait", 1.0)])
scene("quick-open", "Quick Open", steps=[("key", "ctrl+p"), ("wait", 0.8), ("type", "notes"), ("wait", 2.0)])
scene("quick-open-empty", "Quick Open, empty prompt", steps=[("key", "ctrl+p"), ("wait", 1.5)],
      notes="PX2-N19 / TXT-R3: nothing typed: the 'Search files...' placeholder in --text-tertiary, "
            "the magnifier, the 51.375px header, and the RECENT rows or the "
            "'Start typing to search files...' hint (.no-results.hint, --text-tertiary).")
# Batch PICK2: the recent list cleared through the palette's "Clear Recent
# Files" (KEYS-R2) so the empty prompt's hint shows (PQO-R3), and the
# palette's ON/OFF toggle badges (PQO-R2).
scene("quick-open-no-recents", "Quick Open, no recent entries",
      steps=palette("Clear Recent Files") + [("key", "ctrl+p"), ("wait", 1.5)],
      notes="PQO-R3: nothing typed and no recents: the 'Start typing to search files...' hint "
            "(.no-results.hint) in --text-tertiary, not --text-secondary.")
scene("palette-toggles", "Command palette, toggle commands",
      steps=[("key", "ctrl+shift+p"), ("wait", 0.8), ("type", "toggle"), ("wait", 1.0)],
      notes="PQO-R2: each toggle's ON/OFF pill after its label (10px bold, pill radius; ON accent-tinted, "
            "OFF on --subtle-fill-tertiary with a --control-stroke edge; translucent white on the selected row).")
# Run 7 caught the WebView on "Loading language model settings..." (the AI
# section loads over IPC after the dialog opens): wait out the load, then
# for a stable frame, as `settings-language-models` does not need to.
scene("settings", "Settings dialog", steps=[("key", "ctrl+comma"), ("wait", 4.0), ("settle", 8)],
      notes="The AI section's connections list has loaded (no 'Loading language model settings...' line).")
scene("cheatsheet", "Shortcut cheatsheet", steps=[("key", "ctrl+slash"), ("wait", 1.0)])
SCM_OPEN = palette("Toggle Source Control Panel") + [("wait", 2.0)]
scene("scm", "Source Control panel", path="explorer-demo-repo", steps=focus_list() + SCM_OPEN)
scene("scm-setting", "Source Control panel from the showScmPanel setting", path="explorer-demo-repo",
      settings={"showGitStatus": True, "showScmPanel": True}, final_wait=2.0,
      notes="activity-bar.spec.ts: the panel shown at launch from settings.json, beside the sidebar's Bookmarks.")
scene("scm-tree", "Source Control panel, tree view", path="explorer-demo-repo",
      steps=focus_list() + SCM_OPEN + palette("Toggle SCM Tree View") + [("wait", 1.5)],
      notes="Rows grouped under collapsible folders; the palette's Toggle SCM Tree View (polish #42b).")
scene("scm-not-repo", "Source Control panel outside a repository", path=".",
      steps=SCM_OPEN,
      notes="Not a git repository: the hint and the accent Initialize Repository button (RM-12).")
scene("git-graph", "Git graph", path="explorer-demo-repo",
      steps=palette("Git: Toggle Commit Graph") + [("wait", 2.5)])
GG_OPEN = palette("Git: Toggle Commit Graph") + [("wait", 2.5)]
# The WebView graph has no arrow-key row navigation (GitGraphView.svelte's only
# window key handler is Escape), so the GG scenes click rows. Row centres were
# measured on both apps' captures (2026-12-08); they agree at the user's zoom.
def gg_click(x: int, y: int) -> list:
    return [("pointer", "move", x, y, "click", "left"), ("wait", 1.5)]


scene("git-graph-uncommitted", "Git graph: uncommitted commit panel", path="explorer-demo-repo",
      settings={"enableGitGraph": True},
      steps=GG_OPEN + gg_click(480, 56),
      notes="Inline commit panel on Uncommitted Changes: message box, Commit (1), Staged/Changes/Untracked groups.")
scene("git-graph-detail", "Git graph: inline commit detail", path="explorer-demo-repo",
      settings={"enableGitGraph": True},
      steps=GG_OPEN + gg_click(480, 94),
      notes="Expanded inline commit detail on merge commit: stretched lanes, app-font changed files, branch status badge.")
scene("git-graph-narrow", "Git graph, narrow window", size=NARROW, path="explorer-demo-repo",
      settings={"enableGitGraph": True},
      steps=GG_OPEN + gg_click(450, 95),
      notes="Narrow 900x700 layout: header alignment, horizontal scroll, single-line changed-file names.")
# Batch GG2: the header's column menu with Avatars and the separate "Use
# Gravatar" consent row and its caption. Offline: the fixture's author is
# parity@example.invalid and Gravatar stays off, so neither app looks anything
# up. The header centre sits one row pitch (38px) above the first row's (56).
scene("git-graph-column-menu", "Git graph: column menu with avatar and Gravatar options",
      path="explorer-demo-repo", settings={"enableGitGraph": True},
      steps=GG_OPEN + [("pointer", "move", 480, 20, "click", "right"), ("wait", 1.0)],
      notes="Column menu: Author/Date/Commit/Parent, Avatars (checked), Use Gravatar (unchecked) with its 11px "
            "tertiary caption, then the detail/merge-muting/tracing toggles (PS-43a, R:gg-12).")
# Batch SC2: status chips and tinted names in the demo repository, and the
# repository folder (Git colour, branch glyph knocked out in the window
# background) beside ordinary folders, in every view. Carets are on in the
# repository scenes so Tiles shows the glyph clear of the peek caret.
GIT_STATUS = {"showGitStatus": True}
for mode in ("details", "list", "tiles"):
    scene(f"git-status-{mode}", f"Git status chips and names, {mode.title()} view", path="explorer-demo-repo",
          settings=GIT_STATUS, steps=focus_list() + view(mode), final_wait=2.0,
          notes="README.md M and notes-untracked.txt U: tinted names and chips; docs/src roll up; clean names in the text colour.")
    scene(f"git-repo-{mode}", f"Repository folder icon, {mode.title()} view",
          settings={**GIT_STATUS, **PEEK}, steps=focus_list() + view(mode), final_wait=2.0,
          notes="explorer-demo-repo: the Git-coloured folder with its centred branch glyph; ordinary folders keep theirs.")
scene("terminal", "Terminal panel", steps=palette("Toggle Terminal") + [("wait", 2.5)])
# Batch TM (RM-2): Settings filtered to the Terminal section's line-editing
# recorders: eight rows, a 160px recorder each, "unbound" on Linux.
# "terminal editing readline" matches sectionRows.terminal (terminalFollowsExplorer)
# and TerminalShortcutSettings with only 2 rows above it, landing Line-Editing Shortcuts on screen (PX-S3).
scene("settings-terminal-shortcuts", "Settings: terminal line-editing shortcuts",
      steps=[("key", "ctrl+comma"), ("wait", 1.5), ("type", "terminal editing readline"), ("wait", 1.5)],
      notes="TerminalShortcutSettings.svelte: label, recorder button (mono, centred), no reset without a user entry.")

# The git lab (`fixtures._make_git_lab`): repositories that sit in a hidden
# folder beside the fixture root, so the demo repository and every capture of
# it stay as they were. Every remote is a bare repository on disk (file://),
# nothing reaches the network.
#   explorer-git-lab       rows (newest first): Uncommitted, the stash, "Release
#                          candidate" (HEAD: 14 branches and 24 tags on one row),
#                          "Import 30 generated modules", merges of feature/alpha
#                          and feature/beta, experiment, hotfix; origin/legacy-import
#                          forks from the initial commit; 14 changed paths for SCM
#   explorer-git-conflict  `git merge topic` stopped on settings.conf
#   explorer-git-net       origin's upload-pack never answers: a fetch or pull
#                          stays at its running banner
#   explorer-git-sync      origin answers; `behind` is one commit behind origin/behind
LAB = "../.parity-git-lab/"
GG_ROW = 39.2  # one graph row pitch (28px at 140%); row 0 (Uncommitted Changes) is centred at y=57
GG = {"enableGitGraph": True}


def gg_row(n: int) -> int:
    return round(57 + GG_ROW * n)


scene("git-lab-graph", "Git graph over the git lab: stash row, merges, a long reference list",
      path=LAB + "explorer-git-lab", settings=GG, steps=GG_OPEN,
      notes="GG3-9: the stash row's mark (2px ring round an r=2 dot). Also the lanes of two merged feature "
            "branches, and LB:git-graph-reference-scroll's state: the HEAD row carries 14 branches and 24 tags "
            "(the '+N' overflow chip; the menu itself needs a pointer target, not driven). "
            "Scene git-lab-graph added (capture pending: coordinator).")
scene("git-lab-changed-files", "Git graph: a commit that changed 30 files",
      path=LAB + "explorer-git-lab", settings=GG, steps=GG_OPEN + gg_click(480, gg_row(3)),
      notes="LB:git-graph-changed-files-overflow: row 3 is 'Import 30 generated modules' (rows: Uncommitted, "
            "stash, Release candidate, this). Its inline detail lists 30 files: the list stays bounded and scrolls. "
            "Scene git-lab-changed-files added (capture pending: coordinator).")
scene("git-lab-branch-line-jump", "Git graph: Ctrl+Down along the selected branch line",
      path=LAB + "explorer-git-lab", settings=GG,
      steps=GG_OPEN + gg_click(480, gg_row(3)) + [("key", "ctrl+Down"), ("wait", 1.0), ("key", "ctrl+Down"), ("wait", 1.5)],
      notes="LB:git-graph-branch-line-jump: select the 30-file commit (row 3), then two Ctrl+Down jumps "
            "(first-parent line to the older commit). Scene git-lab-branch-line-jump added (capture pending: coordinator).")
# The branch filter button is the branch glyph in the header's graph column: (359, 19) in both apps'
# 2026-12-19-084345 captures. The first guess, (272, 20), landed in the sidebar and collapsed Bookmarks.
FILTER_BTN = (359, 19)
scene("git-lab-filter-popover", "Git graph: branch filter popover (merge-base pickers, authors)",
      path=LAB + "explorer-git-lab", settings=GG, steps=GG_OPEN + gg_click(*FILTER_BTN),
      notes="RM-7 and LB:git-graph-merge-base: the popover with branch search, authors, file-path filter and the "
            "two merge-base selects (origin/legacy-import and experiment fork from different commits). "
            "Click at (359, 19), the header's branch glyph. Choosing the selects and Jump needs more "
            "targets (not driven). Scene git-lab-filter-popover added (capture pending: coordinator).")
scene("git-lab-scm", "Source Control panel over the git lab: staged, unstaged, untracked, deleted",
      path=LAB + "explorer-git-lab", settings={"showGitStatus": True}, steps=focus_list() + SCM_OPEN,
      notes="State for LB:scm-diff-view, LB:scm-filter, PS-42c, RM-9, RM-10, DLG-4: 14 changed paths, so the filter "
            "field shows; 3 staged, modified, one deleted, 2 untracked. Selecting a row, opening a diff, typing "
            "a filter and the discard dialog need pointer targets on SCM rows (not driven). "
            "Scene git-lab-scm added (capture pending: coordinator).")
scene("git-lab-scm-conflict", "Source Control panel mid-merge with a conflict",
      path=LAB + "explorer-git-conflict", settings={"showGitStatus": True}, steps=focus_list() + SCM_OPEN,
      notes="LB:scm-merge-conflict: the merge banner (Abort; no Continue for a merge) above settings.conf marked "
            "conflicted. Scene git-lab-scm-conflict added (capture pending: coordinator).")
# SCM row targets, measured on both apps' 2026-12-19-084345 `git-lab-scm` captures (1600x1000, panel
# expanded, no tree): the apps' rows differ by 6px in y (webview/gpui: module-01.rs 392/398, module-04.rs
# 623/630) and the panel's right edge by 11px (706/717), so each point sits inside both rows (30px pitch)
# and, for the Discard button, inside both apps' 25px button (webview 624-650, gpui 636-661).
# Row buttons are hover/selected only: the pointer arrives first, then clicks.
SCM_STAGED_ROW = (450, 395)    # Staged Changes > modules/module-01.rs
SCM_CHANGES_ROW = (450, 626)   # Changes > modules/module-04.rs (unstaged: hunk Stage + Discard)
SCM_CHANGES_DISCARD = (643, 626)  # that row's Discard button (left to right: Show history, Discard, Stage)
scene("git-lab-scm-diff", "Source Control: an unstaged row selected, its diff open in the preview",
      path=LAB + "explorer-git-lab", settings={"showGitStatus": True}, final_wait=1.5,
      steps=focus_list() + SCM_OPEN + [("pointer", "move", *SCM_CHANGES_ROW, "click", "left"), ("wait", 2.0)],
      notes="LB:scm-diff-view, RM-10, PS-42c: a click on Changes > module-04.rs selects it (fill, Show history / "
            "Discard / Stage kept visible) and opens its diff in the preview pane: gutter, sigils, the Open File / "
            "Stage / Discard / Close bar and each hunk's Stage / Discard buttons.")
scene("git-lab-scm-diff-staged", "Source Control: a staged row selected, its diff open in the preview",
      path=LAB + "explorer-git-lab", settings={"showGitStatus": True}, final_wait=1.5,
      steps=focus_list() + SCM_OPEN + [("pointer", "move", *SCM_STAGED_ROW, "click", "left"), ("wait", 2.0)],
      notes="LB:scm-diff-view, RM-10: the staged file's diff: Unstage in the bar and on each hunk.")
scene("git-lab-scm-discard", "Source Control: the discard confirmation",
      path=LAB + "explorer-git-lab", settings={"showGitStatus": True}, final_wait=1.0,
      steps=focus_list() + SCM_OPEN + [("pointer", "move", *SCM_CHANGES_ROW), ("wait", 0.6),
                                        ("pointer", "move", *SCM_CHANGES_DISCARD, "click", "left"), ("wait", 1.0)],
      notes="RM-9, DLG-4, PS-15: the Discard button of Changes > module-04.rs opens the 420px card (Cancel first "
            "and focused, bold subject, danger Discard) over the blurred window.")
scene("git-lab-changed-files-preview", "Git graph: a commit's detail with the preview pane open",
      path=LAB + "explorer-git-lab", settings={**GG, "showPreviewPane": True},
      steps=GG_OPEN + gg_click(480, gg_row(3)),
      notes="RM-11 (state only): the graph beside the preview pane with the 30-file commit expanded. A committed "
            "file's click (read-only diff in the preview, commit badge, Close only) needs its row position in "
            "this narrower layout: measure it from this capture, then add the click.")
scene("git-lab-committed-file-preview", "Git graph: a committed file's diff opens in the preview pane",
      path=LAB + "explorer-git-lab", settings={**GG, "showPreviewPane": True},
      steps=GG_OPEN + gg_click(480, gg_row(3)) + gg_click(870, 304),
      notes="RM-11: with the preview pane open, clicking modules/module-03.rs in the expanded 30-file commit "
            "(measured from git-lab-changed-files-preview: (870, 304) in both apps) shows its read-only diff "
            "in the preview: commit badge, Close only.")
# RM-8, LN:git-graph-pull: a branch chip's menu (right-click): the local
# branch behind its upstream offers Pull; the remote-only chip offers its
# remote delete. Chip places measured from git-lab-fetch-banner's capture.
for _tag, _x, _y, _what in (("pull", 458, 230, "the behind branch: Pull"),
                            ("remote", 490, 152, "origin/behind: delete on the remote")):
    scene(f"git-lab-chip-menu-{_tag}", f"Git graph: branch chip menu, {_what}",
          path=LAB + "explorer-git-net", settings=GG,
          steps=GG_OPEN + [("pointer", "move", _x, _y, "click", "right"), ("wait", 1.5)],
          notes=f"RM-8 / LN:git-graph-pull: right-click on {_what}.")
scene("git-lab-fetch-banner", "Git graph: a fetch that never finishes",
      path=LAB + "explorer-git-net", settings=GG,
      steps=GG_OPEN + palette("Git Graph: Refresh (fetch from remotes)") + [("wait", 2.5)],
      notes="GG2-R3, LB:git-network-cancellation, RM-8, LN:git-graph-pull: origin's upload-pack sleeps, so the "
            "graph shows its running banner with Cancel. The pull banner and the Delete + remote "
            "confirmation need a branch-chip menu (not driven). Scene git-lab-fetch-banner added "
            "(capture pending: coordinator).")
scene("git-lab-f5-sync", "Git graph: F5 fetch with local-branch sync",
      path=LAB + "explorer-git-sync", settings={**GG, "f5SyncsLocalBranches": True},
      steps=GG_OPEN + palette("Git Graph: Refresh (fetch from remotes)") + [("wait", 4.0)],
      notes="RM-5: origin answers; `behind` is fast-forwarded to origin/behind after the fetch (its chip moves "
            "level with origin/behind). Scene git-lab-f5-sync added (capture pending: coordinator).")



# Layout themes (#2022). Each scene forces the layout through settings.json's
# `layoutTheme` key in both apps' private profiles. Island mode comes in the
# user's theme, built-in light and dark with Premium Theme Effects on and
# off, at 100% zoom, in a narrow window, and with split panes, the preview,
# the terminal, three tabs and a context menu. `geometry` names the layout
# whose island geometry compare.py checks region by region (--geometry), and
# `expect` declares what geometry.py must find in each capture: `regions`
# (the islands left to right, rows top to bottom), `stacks` (pairs [upper,
# lower] whose vertical gap is checked) and `rules` (lines of a flush layout).
# A scene whose declared regions are not all found FAILS; so does one with
# nothing declared.
ISLANDS = {"layoutTheme": "floating-islands"}
SIDEBAR_PANE = {"regions": ["sidebar", "pane"]}


def layout_scene(name: str, title: str, layout: dict, expect: dict | None = None, **kw) -> None:
    settings = {**layout, **kw.pop("settings", {})}
    scene(name, title, settings=settings, geometry=layout.get("layoutTheme", "default"),
          expect=expect or SIDEBAR_PANE, **kw)


layout_scene("islands-main", "Floating Islands, the user's theme", ISLANDS,
             notes="Sidebar and pane islands over the window body, the tab owning the window.")
layout_scene("islands-light", "Floating Islands, Light, premium on", ISLANDS,
             settings={"theme": "light", "premiumTheme": True})
layout_scene("islands-light-flat", "Floating Islands, Light, premium off", ISLANDS,
             settings={"theme": "light", "premiumTheme": False})
layout_scene("islands-dark", "Floating Islands, Dark, premium on", ISLANDS,
             settings={"theme": "dark", "premiumTheme": True})
layout_scene("islands-dark-flat", "Floating Islands, Dark, premium off", ISLANDS,
             settings={"theme": "dark", "premiumTheme": False})
layout_scene("islands-zoom100", "Floating Islands at 100% zoom", ISLANDS, settings={"zoomLevel": 100})
layout_scene("islands-narrow", "Floating Islands, narrow window", ISLANDS, size=NARROW)
layout_scene("islands-narrow-dark", "Floating Islands, narrow window, Dark", ISLANDS, size=NARROW,
             settings={"theme": "dark"})
layout_scene("islands-tabs-3", "Floating Islands, three tabs", ISLANDS,
             steps=[("key", "ctrl+t"), ("wait", 1.0), ("key", "ctrl+t"), ("wait", 1.0)],
             notes="The active tab's hole, rounded top corners, shadows and outline.")
layout_scene("islands-split", "Floating Islands, split panes", ISLANDS,
             expect={"regions": ["sidebar", "pane 1", "pane 2"]},
             steps=palette("Split Pane Right"), notes="Each pane its own island, the active one in the accent.")
layout_scene("islands-miller", "Floating Islands, Miller columns hoisted", ISLANDS,
             path="explorer-demo-repo/src",
             settings={"showSidebar": False, "millerLayers": 2, "millerLayersPreferred": 2},
             # The Miller island has a fill and shadow but no border, so the
             # outline detector finds only the pane in either capture.
             expect={"regions": ["pane"]},
             notes="Without the sidebar, the Miller columns are an island of their own left of the pane.")
layout_scene("islands-preview", "Floating Islands, preview island", ISLANDS,
             settings=PREVIEW, steps=select_clicked("landscape"), final_wait=2.0,
             expect={"regions": ["sidebar", "pane", "preview"]})
layout_scene("islands-terminal", "Floating Islands, terminal island", ISLANDS,
             expect={"regions": ["sidebar", "pane", "terminal"],
                     "stacks": [["sidebar", "terminal"], ["pane", "terminal"]]},
             steps=palette("Toggle Terminal") + [("wait", 2.5)])
layout_scene("islands-context-menu", "Floating Islands, context menu", ISLANDS,
             steps=select_clicked("notes") + [("click_selected", "right"), ("wait", 1.0)], verify="selected-row",
             notes="The menu opens at the pointer, above the islands (geometry.py ignores it: it overlaps the pane).")
# Bevel (#2388) is the native app's alone, so there is no WebView capture to
# compare: run it with `run_parity.py --apps gpui`.
BEVEL = {"layoutTheme": "bevel", "theme": "classic", "iconTheme": "default", "zoomLevel": 100, "showSidebar": True,
         "showWindowControls": True,
         "columnVisibility": {"size": True, "date": True, "type": True, "resolution": False}}
BEVEL_SIZE = (1240, 760)
layout_scene("bevel-details", "Bevel, Classic", BEVEL, size=BEVEL_SIZE, path="explorer-demo-repo",
             steps=select("src"), notes="Raised panels with title bars; the sidebar's tree and the files in wells.")
layout_scene("bevel-split", "Bevel, split panes and terminal", BEVEL, size=BEVEL_SIZE,
             steps=palette("Split Pane Right") + palette("Toggle Terminal") + [("wait", 2.5)],
             notes="Only the focused pane's title bar is in the accent.")
layout_scene("bevel-tiles", "Bevel, Tiles and preview", BEVEL, size=BEVEL_SIZE, settings=PREVIEW,
             steps=view("tiles") + select("landscape"), final_wait=2.0)
layout_scene("bevel-dark", "Bevel, Nord", BEVEL, size=BEVEL_SIZE, settings={"theme": "nord"},
             steps=select("notes"), notes="The edges and title bars take the theme's own colours.")
layout_scene("bevel-menu", "Bevel, context menu", BEVEL, size=BEVEL_SIZE,
             steps=select("notes") + [("pointer", "move", 330, 330, "click", "right"), ("wait", 1.0),
                                      ("pointer", "move", 400, 430), ("wait", 0.8)])
layout_scene("bevel-palette", "Bevel, command palette", BEVEL, size=BEVEL_SIZE,
             steps=[("key", "ctrl+shift+p"), ("wait", 1.2)])
layout_scene("bevel-tabs", "Bevel, two tabs and List", BEVEL, size=BEVEL_SIZE,
             steps=[("key", "ctrl+t"), ("wait", 1.0)] + view("list"))
layout_scene("bevel-settings", "Bevel, Settings", BEVEL, size=BEVEL_SIZE,
             steps=[("key", "ctrl+comma"), ("wait", 1.5)])
layout_scene("bevel-dialog", "Bevel, a dialog", BEVEL, size=BEVEL_SIZE,
             steps=palette("Workspaces: Manage...") + [("wait", 1.0)])
# Frame (#2628) is the native app's alone: run with `--apps gpui --only frame-...`.
FRAME_LIGHT = {"layoutTheme": "frame", "theme": "light", "iconTheme": "default", "zoomLevel": 100,
               "showSidebar": True, "sidebarStyle": "icons", "showWindowControls": True,
               "showStatusBar": True, "showAddressBar": True, "newTabHome": False,
               "columnVisibility": {"size": True, "date": True, "type": True, "resolution": False}}
FRAME_SIZE = (1280, 780)
layout_scene("frame-details", "Frame, one tab, one pane, light", FRAME_LIGHT, size=FRAME_SIZE,
             settings={"showWindowControls": False}, path="explorer-demo-repo",
             steps=select("README.md"))
layout_scene("frame-one-tab-controls", "Frame, one tab, window controls on", FRAME_LIGHT, size=FRAME_SIZE,
             path="explorer-demo-repo", steps=select("README.md"))
layout_scene("frame-tabs-controls", "Frame, several tabs, window controls on", FRAME_LIGHT, size=FRAME_SIZE,
             path="explorer-demo-repo",
             steps=[("key", "ctrl+t"), ("wait", 0.8),
                    ("key", "ctrl+t"), ("wait", 0.8),
                    ("key", "ctrl+shift+Tab"), ("wait", 0.8)] + select("README.md"))
layout_scene("frame-tabs-no-controls", "Frame, several tabs, window controls off", FRAME_LIGHT, size=FRAME_SIZE,
             settings={"showWindowControls": False}, path="explorer-demo-repo",
             steps=[("key", "ctrl+t"), ("wait", 0.8),
                    ("key", "ctrl+t"), ("wait", 0.8),
                    ("key", "ctrl+shift+Tab"), ("wait", 0.8)] + select("README.md"))
layout_scene("frame-first-tab", "Frame, first tab open", FRAME_LIGHT, size=FRAME_SIZE,
             path="explorer-demo-repo",
             steps=[("key", "ctrl+t"), ("wait", 0.8),
                    ("key", "ctrl+t"), ("wait", 0.8),
                    ("key", "ctrl+Tab"), ("wait", 0.8)] + select("README.md"))
layout_scene("frame-split-dark", "Frame, split panes, dark", FRAME_LIGHT, size=FRAME_SIZE,
             settings={"theme": "dark"}, path="explorer-demo-repo",
             steps=[("key", "ctrl+t"), ("wait", 0.8),
                    ("key", "ctrl+Tab"), ("wait", 0.8)]
                   + palette("Split Pane Right") + [("wait", 0.8)] + select("README.md"))
layout_scene("frame-everything", "Frame, wide sidebar, Miller, preview and terminal", FRAME_LIGHT, size=FRAME_SIZE,
             settings={"sidebarStyle": "full", "millerLayers": 1, "showPreviewPane": True,
                       "previewPaneWidth": 280},
             path="explorer-demo-repo",
             steps=[("key", "ctrl+t"), ("wait", 0.8)]
                   + select("README.md") + [("wait", 1.5)]
                   + palette("Toggle Terminal") + [("wait", 2.0)])
layout_scene("frame-list", "Frame, List view", FRAME_LIGHT, size=FRAME_SIZE,
             settings={"showWindowControls": False}, path="explorer-demo-repo",
             steps=view("list") + select("README.md"))
layout_scene("frame-tiles", "Frame, Tiles view", FRAME_LIGHT, size=FRAME_SIZE,
             settings={"showWindowControls": False}, path="explorer-demo-repo",
             steps=view("tiles") + select("README.md"))
# Compact is flush: the checks are the rules.
FLUSH_RULES = {"rules": ["sidebar|pane", "status bar top"]}
layout_scene("compact-main", "Default layout, Compact density", {"layoutTheme": "default"},
             settings={"compact": True}, expect=FLUSH_RULES,
             notes="30px title bar, 32px toolbar, 22px rows, a 20px status bar.")
# The Default layout is one flush surface: no islands, so the checks are the
# rule between sidebar and pane and the status bar's top edge.
layout_scene("default-main", "Default layout (geometry reference)", {"layoutTheme": "default"},
             expect={"rules": ["sidebar|pane", "status bar top"]})


# Batch DV (Details, List and Tiles residuals). The background menu opens
# with a right-click in the empty folder (the same spot in both apps); WebView
# opens submenus on hover (`ContextMenu.svelte` `onmouseenter`), not ArrowRight
# (DV-P5), so hovering the List / Tiles row centers opens the submenu in both.
BACKGROUND_MENU = [("pointer", "move", 900, 420, "click", "right"), ("wait", 1.0)]
scene("menu-list-columns", "Background menu: List's Columns submenu (Folder Peek off)",
      path="Empty folder",
      steps=BACKGROUND_MENU + [("pointer", "move", 1053, 750), ("wait", 0.8)],
      notes="RM-34: View section rows with their submenu arrows; COLUMNS, Auto (checked), 1, 2, 3 beside List.")
scene("menu-tile-size", "Background menu: Tiles' Icon Size submenu",
      path="Empty folder",
      steps=BACKGROUND_MENU + [("pointer", "move", 1053, 798), ("wait", 0.8)],
      notes="RM-34: ICON SIZE, Small (checked), Medium, Large, Extra Large beside Tiles.")
scene("picker-tile-size", "Tile View: Set Size option picker",
      steps=palette("Tile View: Set Size"),
      notes="LB:palette-icon-view: the option picker (450px, accent '>' prefix, the current size tagged CURRENT).")
scene("picker-list-columns", "Set List View Column Count option picker",
      steps=palette("Set List View Column Count"),
      notes="The option picker over Auto and 1-4 columns, Auto tagged CURRENT.")
scene("details-hscroll-end", "Details wider than a narrow pane, scrolled to the end (130%)",
      size=NARROW,
      # The user's columns (Name, Resolution) fit 900px at 130%: add Size and
      # Modified so the table overflows sideways and the bar exists.
      settings={"zoomLevel": 130, "columnVisibility": {"size": True, "date": True, "type": True,
                                                       "resolution": True, "length": True}},
      steps=[("key", "ctrl+End"), ("wait", 1.0)],
      notes="PS-35c: the last row ends above the horizontal scrollbar, never half under it.")
for _mode in ("details", "list", "tiles"):
    scene(f"copied-{_mode}", f"A copied entry's mark, {_mode.title()} view",
          steps=view(_mode) + select_clicked("notes") + [("key", "ctrl+c"), ("key", "Escape"), ("wait", 0.6)],
          notes="LB:filelist: .in-clipboard: Details a faint blue wash and 20% blue border, "
                "List and Tiles a 1px dashed accent outline inside the entry.")
# Batch DV2. DV-P2: a cut entry's badge (caution colour, cut glyph) in
# Details; DV-P1: the option picker at 125%, where the WebView's CSS zoom
# scales its 15vh top (DV-P3's file menu is the existing `context-menu`
# scene); DV-P4: the empty folder's state alone.
scene("cut-details", "A cut entry's badge, Details view",
      steps=None, why_webview="Cut needs Wayland clipboard data-control, which cage lacks: both apps refuse with "
                              "'Could not verify native Cut clipboard ownership' (a toast, no badge, no dimming)",
      why_gpui="Same refusal as the WebView (the shared clipboard worker's cage fallback); the badge and the "
               "dimming are covered by tests/ui/clipboard.rs",
      notes="DV-P2: the 16px .clipboard-badge at the end of the name cell, --system-caution with the cut glyph; "
            "the row dimmed. Unreachable in the cage (PIX-H1 4).")
scene("picker-tile-size-zoomed", "Tile View: Set Size option picker at 125%",
      settings={"zoomLevel": 125}, steps=palette("Tile View: Set Size"),
      notes="DV-P1: the picker's top at the palette's offset (15vh scaled by the zoom); the CURRENT pill.")
scene("empty-folder", "Empty folder state", path="Empty folder",
      steps=[("wait", 0.8)], dom_probes=[("focus", "boot"), ("focus", "capture")],
      notes="DV-P4: the 48px folder-with-dash glyph, 'This folder is empty', the Go back pill with its chevron.")
# RM-17: Shift+Tab from the list's selected row reaches the last Miller
# column's last folder, which shows the 2px inset focus-stroke ring.
scene("miller-focus", "Miller column entry with keyboard focus", path="explorer-demo-repo/src",
      settings={"millerLayers": 2, "millerLayersPreferred": 2},
      steps=select("main") + [("key", "shift+Tab"), ("wait", 0.6)],
      notes="RM-17: the focused .col-entry's :focus-visible outline (2px --focus-stroke-outer, -2px offset).")
for _mode in ("details", "list"):
    for _peek in (True, False):
        _tag = "peek" if _peek else "classic"
        scene(f"new-folder-{_mode}-{_tag}",
              f"Inline new folder, {_mode.title()} view, row thumbnails, Folder Peek {'on' if _peek else 'off'}",
              settings={"rowThumbnails": True, "folderPeek": _peek},
              steps=view(_mode) + [("key", "ctrl+shift+n"), ("wait", 0.8)],
              notes="LB:inline-new-folder-row-layout: the editor row has a real row's height, 48px icon "
                    "box and name start; the typed text starts where a row's name does.")
# A:181 (batch PV-a2): the rename box in every view, as F2 opens it on a
# short name, then with a long draft typed over the selected stem. DV-P5:
# after the palette's view switch the WebView's type-ahead misses List and
# Tiles, so the selected row is clicked first (`select_clicked`), or the
# WebView renames the first entry and GPUI notes.md.
for _mode in ("details", "list", "tiles"):
    scene(f"rename-{_mode}", f"Inline rename, {_mode.title()} view",
          steps=view(_mode) + select_clicked("notes") + [("key", "F2"), ("wait", 0.8)],
          notes="A:181: Details/List an opaque box hugging the name (32-340px), its text where the "
                "name's was; Tiles a box centred 2px above the name, 64-200px.")
    scene(f"rename-long-{_mode}", f"Inline rename with a long draft, {_mode.title()} view",
          steps=view(_mode) + select_clicked("notes") + [("key", "F2"), ("wait", 0.6),
                 ("type", "a renamed draft long enough to run past the name column and wrap"),
                 ("wait", 0.8)],
          notes="A:181: Details/List the box capped at 340px over the next columns, rows unmoved; "
                "Tiles 200px wide, wrapped and grown in height over the tiles below, which keep "
                "their places, each wrapped line centred (RN-R1).")
# Batch RN (the user's recording: hylian-crest.png renamed in Tiles): the
# box mid-edit, typed over the selected stem of notes.md, then the whole
# name, in Tiles at 100% and at 150%, and in List.
for _typed, _tag in (("hyl", "typing"), ("hylian-crest", "typed")):
    scene(f"rename-tiles-{_tag}", f"Tiles rename mid-edit, '{_typed}.md'",
          steps=view("tiles") + select_clicked("notes") + [("key", "F2"), ("wait", 0.6),
                 ("type", _typed), ("wait", 0.8)],
          notes=f"RN: the box centred on the notes.md tile, one line ('{_typed}.md', never broken "
                "inside a word or '.md'), 64px wide for 'hyl.md' and about 8px wider than the text for "
                "'hylian-crest.md'; no scrollbar; the text centred in the box (RN-R1, polish spec "
                "item 57).")
scene("rename-tiles-typed-zoomed", "Tiles rename mid-edit at 150%",
      settings={"zoomLevel": 150},
      steps=view("tiles") + select_clicked("notes") + [("key", "F2"), ("wait", 0.6),
             ("type", "hylian-crest"), ("wait", 0.8)],
      notes="RN: as rename-tiles-typed, scaled: one line, a box about 36px tall, centred on the tile.")
# TXT-R1: a run of spaces where the first row fills hangs past the box's
# edge (`<textarea>` `white-space: pre-wrap`); 'from' starts the second row.
scene("rename-tiles-hanging-spaces", "Tiles rename with spaces at a full row",
      steps=view("tiles") + select_clicked("notes") + [("key", "F2"), ("wait", 0.6),
             ("type", "summer holiday photos" + " " * 20 + "from the lake"), ("wait", 0.8)],
      notes="TXT-R1: two rows, 'summer holiday photos' (the spaces hang past the right edge, "
            "the row centred by its glyphs) and 'from the lake.md'; no row starts with spaces "
            "and 'photos' is not taken down.")
scene("rename-list-typed", "List rename mid-edit",
      steps=view("list") + select_clicked("notes") + [("key", "F2"), ("wait", 0.6),
             ("type", "hylian-crest"), ("wait", 0.8)],
      notes="RN: the one-line box starts where the name did and hugs 'hylian-crest.md'.")
scene("new-folder-tiles", "Inline new folder, Tiles view",
      steps=view("tiles") + [("key", "ctrl+shift+n"), ("wait", 0.8)],
      notes="DV-TC-1: the create tile in the first cell, untinted (the tile surface's .tile-item "
            "background: transparent outranks .tile-inline-new-folder's 15% accent), a 1px transparent "
            "border with a 3px bottom, so the box is 13px shorter than a tile at 100% (the 37px name "
            "block less the 24px editor) and ends 13px under the editor; the next tiles keep the row pitch.")


# Batch NV: a split tab (each pane named in the tab, the focused one full
# strength), the inactive pane under the pointer, and the tab's own menu.
SPLIT = palette("Split Pane Right") + [("wait", 1.0)]
scene("split-panes", "Split panes: per-pane bars, split tab title, active pane",
      steps=SPLIT,
      notes="LB:split-tab-title, PS-35a/b: the tab reads both folders (the inactive one at 50%) with "
            "the split glyph; each pane its own navigation bar; the active pane's accent edge and "
            "glow, the other at 0.7 opacity with a divider edge.")
scene("split-pane-hover", "Split panes: the pointer over the inactive pane",
      steps=SPLIT + [("pointer", "move", "520", "600"), ("wait", 0.6)],
      notes="PS-35b: .explorer-pane.inactive:hover lifts the left pane to 0.9 with a text-tertiary edge.")
scene("tab-menu", "Tab context menu",
      steps=[("key", "ctrl+t"), ("wait", 1.0), ("pointer", "move", "150", "30", "click", "right"),
             ("wait", 0.8)],
      notes="LB:pane-tabs: right-click on the first tab: Close Tab, Close Other Tabs, Close Tabs to "
            "the Right, Duplicate Tab, Reopen Closed Tab (WindowTabMenu.svelte), at the pointer.")

# Batch NV2: the file menu under zoom (LB:context-menu-zoom-placement,
# LB:zoom-positioning): at the pointer, clamped 12px inside the window, and
# its submenus flipped on the WebView's 200px/280px allowances.
ZOOM120 = {"zoomLevel": 120}
scene("context-menu-zoom120", "Background menu at the pointer, Tiles at 120%",
      settings=ZOOM120, steps=view("tiles") + [("pointer", "move", "800", "420", "click", "right"),
                                               ("wait", 1.0)],
      notes="context-menu-zoom-placement.spec.ts: the menu's top-left corner on the pointer (800, 420).")
scene("context-menu-zoom-edge", "Menu clamped at the bottom-right edge, 120%",
      settings=ZOOM120, steps=view("tiles") + [("pointer", "move", "1560", "900", "click", "right"),
                                               ("wait", 1.0)],
      notes="The menu kept 12px inside the right and bottom edges of the window.")
# NV2-P1: the hover targets are measured from GPUI's layout of this menu at
# this size and zoom (`tests/ui/file_views.rs`
# `the_submenu_flip_scenes_hover_lands_on_the_list_row`: the menu opens with
# its corner on (1200, 520), List spans y 781.5..822.5 and x 1208..1456, Details
# the 41px above). The pointer first lands on Details, then moves to List's
# middle, so both apps see the pointer enter the row from a sibling
# (`.submenu-wrapper` `mouseenter`, GPUI `on_hover`), and dwells there.
scene("context-menu-submenu-flip", "View submenu flipped left and up, 120%",
      settings=ZOOM120, steps=view("tiles") + [("pointer", "move", "1200", "520", "click", "right"),
                                               ("wait", 1.0),
                                               ("pointer", "move", "1300", "761", "sleep", "300",
                                                "move", "1300", "802"),
                                               ("wait", 1.5)],
      notes="NV2-P1: the List row (unchecked in Tiles) ends in its 8px chevron 14px inside the row; Tiles "
            "ends 'check, chevron', 12px apart, in both apps. Its Columns submenu (Auto checked) opens left "
            "of its row (1200 + menu + 200*1.2 passes 8*1.2 inside the right edge) and upward, its bottom "
            "6px below the row's (the menu's bottom + 280*1.2 passes the window).")

# Batch NV2/PX2, PS-47: the row focus ring on Tab into the list (none after a click's
# Shift+Tab, WebKit's start point is the clicked node) and
# after a keyboard pane switch (no row holds focus, so no ring in either pane).
scene("focus-ring-tab-in", "Focus ring after Tab into the list",
      steps=select_clicked("notes") + [("click_selected", "left"), ("wait", 0.6), ("key", "shift+Tab"),
                               ("wait", 0.4), ("key", "Tab"), ("wait", 0.8)],
      notes="PS-47: after a click, Shift+Tab then Tab leaves notes.md selected with NO ring in the WebView "
            "(WebKit starts from the clicked node, so Tab goes on past the list); GPUI matches.")
scene("focus-ring-pane-switch", "Focus ring after a keyboard pane switch",
      steps=SPLIT + [("key", "Down"), ("wait", 0.4), ("key", "alt+l"), ("wait", 0.8)],
      notes="PS-47: after Down lit the right pane's row, Focus Pane Left (Alt+L) makes the left "
            "pane active with no ring in either pane.")

# Batch KIT-A: text fields drawn from the WebView's input CSS (`ui::field`).
# The filter pill focused with text, the address bar being edited, a dialog
# form field focused (Report Issue's title, `autofocus` in both apps), and
# the Settings language-model section. None is submitted.
scene("filter-focused", "Pane filter focused with text",
      steps=[("key", "ctrl+f"), ("wait", 0.8), ("type", "notes"), ("wait", 1.0)],
      notes="KIT-2: FilterBar.svelte's 220x30 pill after the address bar (which stays): tertiary search "
            "glyph, transparent 13px input, the 18px clear button, :focus-within accent edge, "
            "control-fill-secondary and the 2px accent glow. The address bar beside it, at rest, "
            "draws its 1px inset top highlight (KIT-A-R4).")
scene("address-edit", "Address bar in edit mode",
      steps=[("key", "ctrl+l"), ("wait", 1.0)],
      notes="KIT-2: the address bar's own pill (30px, full radius) around the transparent 13px path "
            "input, accent edge, secondary fill and glow (which replaces the inset top highlight, "
            "KIT-A-R4); not a 24px box.")
scene("report-field-focused", "Report Issue: the focused title field",
      steps=palette("Report Issue") + [("wait", 1.0)],
      notes="KIT-1: UserReportDialog.svelte's fields: 9px/10px padding, 13px, --surface-stroke edge, "
            "--control-fill, the page's inset 2px --focus-stroke-outer ring on the focused title; the "
            "8-row description below, with its resize grip in the corner (KIT-A-R1); empty fields' "
            "placeholders in WebKit's darkGray (KIT-A-R2).")
scene("settings-language-models", "Settings: language models section",
      steps=[("key", "ctrl+comma"), ("wait", 1.5), ("type", "language model"), ("wait", 1.5)],
      notes="KIT-1: .settings-input fields (32px, 6px/10px, 13px). The Name/Model fields show only with "
            "a profile in the private config; without one, Add profile needs a pointer target "
            "measured from this capture.")
scene("new-folder-details", "Inline new folder, Details view",
      steps=[("key", "ctrl+shift+n"), ("wait", 0.8)],
      notes="KIT-3: .new-folder-input: 24px, 3px radius, 1px accent edge, --control-fill, 13px, pulled 7px "
            "left so the typed text starts where a row's name does.")
scene("tab-rename", "Window tab being renamed",
      steps=[("key", "ctrl+t"), ("wait", 1.0), ("pointer", "move", "150", "30", "dblclick"), ("wait", 0.8)],
      notes="KIT-3: .tab-rename-input on the first tab: 2px/6px padding, 1px accent edge, 4px radius, "
            "--control-fill, 12px, at most 130px wide.")
# KIT-4 (PR description textarea) has no scene: the create dialog needs a
# GitHub remote and a pointer target on a branch chip (as DLG-4).

# KIT-B. Pointer targets are measured from the GPUI suite's layout at 100%
# (`tests/ui/workspace.rs`: Bookmarks header centre (120, 56), first
# Bookmarks row (122, 87), the Up button (325, 58), at the default 240px
# sidebar), so these scenes pin the zoom; recheck them against a probe
# capture of each app.
# KIT-B scenes aim at sidebar and toolbar points measured with the sidebar
# shown; the user's settings may hide it.
KIT_B = {"zoomLevel": 100, "showSidebar": True}
scene("sidebar-menu", "Sidebar: Bookmarks header menu", settings=KIT_B,
      steps=[("pointer", "move", "65", "17", "click", "right"), ("wait", 1.0)],
      notes="KIT-5: SidebarSectionMenu.svelte's .section-menu at the pointer: min 180px, 4px padding, "
            "--background-card, 1px --divider, 12px radius, 0 4px 16px shadow; Restore default folders "
            "6px/10px at 13px, disabled (tertiary) while no folder is hidden.")
scene("sidebar-row-menu", "Sidebar: a Bookmarks row's menu", settings=KIT_B,
      steps=[("pointer", "move", "122", "87", "click", "right"), ("wait", 1.0)],
      notes="KIT-5: the row's one action in the file menu's chrome. The WebView's sidebar rows have no "
            "context menu (hover x buttons), so its capture shows the plain sidebar: the delta is the menu.")
# The bin's trash is the sandbox's home trash (XDG_DATA_HOME/Trash), reset
# for every launch; a scene's `trash` names entries seeded into it (never
# the fixture's files, which stay where they are). The apps run in the
# harness's bwrap jail (HARNESS-T1), so no topdir trash of the user's
# (/tmp/.Trash-$UID, a cloud mount's) is visible: before the jail both apps
# listed the user's real trashed files here.
scene("bin-background-menu", "Recycle Bin: background menu", settings=KIT_B,
      steps=palette("Open Recycle Bin") + [("wait", 1.0),
                                           ("pointer", "move", "1000", "600", "click", "right"),
                                           ("wait", 1.0)],
      notes="KIT-B-R1: a right press in the empty bin opens the file menu's card with only 'Open in "
            "System File Manager' and its external-link glyph (trash.open-system), at the pointer.")
scene("bin-row-shift-f10", "Recycle Bin: Shift+F10 on a row", settings=KIT_B,
      trash=["old-draft.txt"],
      steps=palette("Open Recycle Bin") + [("wait", 1.0), ("key", "Down"), ("wait", 0.6),
                                           ("key", "Menu"), ("wait", 1.0)],
      notes="KIT-B-R3: one seeded entry; Down puts the cursor on it and the keyboard menu key opens its "
            "menu at WebKit's keyboard anchor for the focused row (its left edge, 1px above its bottom). "
            "PIX-4(q): the Menu key, GTK's other `popup-menu` binding: Shift+F10 opened nothing in "
            "WebKitGTK in the cage (runs 3 and 4).")
scene("dialog-empty-bin", "Recycle Bin: permanent delete confirmation", settings=KIT_B,
      trash=["old-draft.txt"],
      steps=palette("Open Recycle Bin") + [("wait", 1.0), ("key", "Down"), ("wait", 0.5),
                                           ("key", "Delete"), ("wait", 1.0)],
      notes="DLG-11: private XDG_DATA_HOME/Trash seeded with one fixture file; selects it and presses Delete to open the purge confirmation without confirming.")
scene("settings-slider", "Settings: Preview font size slider",
      steps=[("key", "ctrl+comma"), ("wait", 1.5), ("type", "preview font"), ("wait", 1.5)],
      notes="KIT-8: the 140px .range-input as WebKitGTK draws it: 20px white thumb with a 1px ring, "
            "4px track, --accent fill to the thumb.")
# TXT-R3: the empty prompt of each bare input in its CSS ::placeholder colour.
for _cmd, _tag, _colour in (("Search in Files", "content-search", "--text-tertiary (query and result filter)"),
                            ("Keyboard Shortcuts", "keybindings", "--text-tertiary"),
                            ("Plugins", "plugins-dialog", "WebKit's darkGray #a9a9a9 (.plugins-search sets none)"),
                            ("Switch Theme...", "theme-picker", "WebKit's darkGray #a9a9a9 (.search-input sets none)")):
    scene(f"placeholder-{_tag}", f"{_cmd}: the empty prompt",
          steps=palette(_cmd) + [("wait", 1.0)],
          notes=f"TXT-R3: the empty field's placeholder in {_colour}.")
scene("tooltip-hover", "Toolbar tooltip on the Up button", settings=KIT_B,
      steps=[("pointer", "move", "295", "21"), ("wait", 1.2)],
      notes="KIT-9: GTK 3 Adwaita tooltip (libgtk-3 3.24.32): rgba(0,0,0,.8) fill, 1px rgba(255,255,255,.1) "
            "edge, 5px radius, 10px padding, white 11pt text, after 500ms. GPUI draws it below the "
            "pointer, GTK centres it under the cursor (KIT-B-R2).")
# KIT-7's Go back pill is the existing `empty-folder` scene.

# USER-3: a live drag in Tiles over the images folder, the button held so
# the ghost is drawn. (420, 230) aims at the first tile at WIDE; adjust if
# the first capture shows the press landing elsewhere. The WebView's Linux
# drag image is a GTK drag icon (HTML5 setDragImage), which a capture of the
# output may or may not include. Both apps get these same pointer steps. The
# ghost's place differs by the WebView's drag icon, not the pointer (run 4,
# at 140%): GPUI's ghost corner is the pointer less the (30, 30) hotspot,
# (478, 258) for (520, 300), as `setDragImage(ghost, 30, 30)` asks; the
# GTK drag icon's corner sits at about (541, 300), the compositor placing
# the icon by GTK's Wayland surface offset rather than at the hotspot.
_DRAG = [("pointer", "move", "420", "230"), ("pointer", "down", "left"),
         ("pointer", "move", "450", "250"), ("pointer", "move", "520", "300"), ("wait", 1.0)]
scene("drag-ghost-single", "Drag ghost: one image tile", path="Photography Archive 2026",
      steps=view("tiles") + [("wait", 2.0)] + _DRAG, final_wait=1.0,
      notes="USER-3: the tile's thumbnail over its name, 13px, the whole ghost at 0.6 opacity, "
            "the pointer on its (30, 30).")
scene("drag-ghost-multi", "Drag ghost: every image tile", path="Photography Archive 2026",
      steps=view("tiles") + [("wait", 2.0), ("key", "ctrl+a"), ("wait", 0.6)] + _DRAG, final_wait=1.0,
      notes="USER-3: three copies of the thumbnail fanned at -6/0/+6 degrees (opacity 1/.75/.5), the "
            "18px accent count badge, 'N items'.")

# Parity run 3 (2026-12-14): scenes for rows no scene covered.
_TABS_3 = [("key", "ctrl+t"), ("wait", 1.0), ("key", "ctrl+t"), ("wait", 1.0)]
layout_scene("default-tabs-3", "Default layout, three tabs", {"layoutTheme": "default"},
             expect=FLUSH_RULES, steps=_TABS_3,
             notes="RN-15: the Default layout's tab outline and fillets at rest with three tabs.")
layout_scene("compact-tabs-3", "Default layout, Compact density, three tabs", {"layoutTheme": "default"},
             settings={"compact": True}, expect=FLUSH_RULES, steps=_TABS_3,
             notes="RN-14: the Compact tab outline at rest with three tabs.")
scene("context-menu-shift-f10", "File context menu from the keyboard (Menu key)",
      steps=select_clicked("notes") + [("key", "Menu"), ("wait", 1.0)],
      notes="KIT-C1-R2: the keyboard menu opens at WebKit's anchor for the focused row (its left "
            "edge, 1px above its bottom). PIX-4(q): the Menu key, GTK's other `popup-menu` binding "
            "(GPUI binds both): Shift+F10 opened nothing in WebKitGTK in the cage (runs 3 and 4).")
scene("details-header-menu", "Details column header menu",
      steps=[("pointer", "move", "60", "107", "click", "right"), ("wait", 1.0)],
      notes="KIT-B-R10: the header menu's columns, then the plugins' AI column actions under a "
            "separator (Refresh disabled without a column). (60, 107) is the NAME header at the "
            "user's zoom; adjust if the capture shows the press elsewhere.")
scene("workspaces-dialog", "Workspaces: Manage...",
      steps=palette("Workspaces: Manage...") + [("wait", 1.0)],
      notes="NV-R1 / DLG-9: WorkspaceDialog.svelte's list (empty in a fresh profile), the save "
            "form, 400px card.")
scene("report-small-zoom125", "Report Issue in a 480x360 window at 125%", size=(480, 360),
      settings={"zoomLevel": 125}, steps=palette("Report Issue") + [("wait", 1.0)],
      notes="PX-2: the dialog's header and footer stay inside the window.")
scene("sidebar-zoom150", "Sidebar at 150% zoom", settings={**KIT_B, "zoomLevel": 150},
      notes="PX-H11: sidebar rows step 35px (CSS) at 150%, no drift down to Recycle Bin.")
# PIX-4(q): scenes for rows no scene covered.
# PS-23: a short window overflows the sidebar, the Miller column of the
# fixture root's 19 entries and the folder preview's 36 rows, so each
# draws the thin bar in its 8px gutter.
SHORT = (1200, 520)
scene("short-sidebar-miller", "Short window: sidebar and Miller column overflowing", size=SHORT,
      path="Photography Archive 2026",
      settings={"showSidebar": True, "millerLayers": 2, "millerLayersPreferred": 2},
      notes="PS-23: the sidebar (.sidebar-view) and the root's Miller column (.col-entries) overflow: "
            "the thin bar in an 8px gutter, rows stopping short of it.")
scene("short-folder-preview", "Short window: a folder preview overflowing", size=SHORT,
      settings=PREVIEW, steps=select_clicked("Photography"), final_wait=2.0,
      notes="PS-23: the folder preview's 36 rows (VirtualList) overflow: the thin bar in its 8px gutter.")
# DLG-8: a copy into the home's read-only folder (`fixtures.READ_ONLY_NAME`)
# fails, and a failed job opens the progress panel at once and keeps it
# until cleared. As `dialog-conflict` reaches its folder: notes.md copied,
# Go Up (Ctrl+Alt+Up) to the home, the folder opened by type-ahead, then the
# pointer parked on the empty top edge.
scene("progress-failed-copy", "Progress panel with a failed copy",
      steps=select_clicked("notes") + [("key", "ctrl+c"), ("wait", 0.5), ("key", "ctrl+alt+Up"), ("wait", 1.5)]
      + select("Read-only") + [("key", "Return"), ("wait", 1.5), ("key", "ctrl+v"), ("wait", 2.5),
                               ("pointer", "move", 5, 5), ("wait", 1.0)],
      notes="DLG-8: the panel (min(360px, 100vw - 32px) wide), its 13px/600 title, Clear and the 22px "
            "close cross with nothing running, the failed row's name and its one-line ellipsized error.")
# LB:clipboard-image-progress, LN:clipboard-image-progress, PS-14a: the paste
# card while an image paste is in flight. Held in both apps: GPUI by its
# parity-hold build (`model::parity_hold`, EXPLORER_GPUI_PARITY_HOLD=1, until
# killed); the WebView by the e2e-hooks delay that run.sh builds in
# (TAURI_EXPLORER_E2E_CLIPBOARD_IMAGE_DELAY_MS, capped at 10 s by the app, so
# the capture must settle inside that: no wait after the command).
HOLD_PASTE = {"gpui": {"EXPLORER_GPUI_PARITY_HOLD": "1"},
              "webview": {"TAURI_EXPLORER_E2E_CLIPBOARD_IMAGE_DELAY_MS": "10000"}}
scene("paste-image-progress", "Clipboard image paste in flight", env=HOLD_PASTE,
      clipboard_image="portrait.png", mask=[(1145, 950, 420, 22)],  # the moving stripes
      steps=focus_list() + palette("Paste Image from Clipboard"), final_wait=0.3,
      notes="LB:clipboard-image-progress: the pending card (\"Pasting clipboard image into ...\", the full path, "
            "the striped bar). The bar's stripes move: expect residual diff there.")
scene("paste-image-progress-narrow", "Clipboard image paste in flight, narrow window", size=NARROW, env=HOLD_PASTE,
      clipboard_image="portrait.png", mask=[(445, 648, 420, 24)],  # the moving stripes
      steps=focus_list() + palette("Paste Image from Clipboard"), final_wait=0.3,
      notes="The card at 900x700.")
# LB:image-generation-progress: a Nano Banana job in flight. GPUI only: the
# WebView's job needs a provider and a key, and its build has no hold for it
# (a product change), so its run fails fast instead of staying in flight.
scene("image-generation-progress", "Image generation job in flight", settings={"pluginsEnabled": {"nano-banana": True}},
      env={"gpui": {"EXPLORER_GPUI_PARITY_HOLD": "1"}}, webview=None,
      mask=[(1000, 600, 600, 400)],  # the panel's elapsed time and bar (bottom right)
      why_webview="no hold for a provider job in the WebView build",
      steps=select_clicked("landscape") + palette("Nano Banana: Edit Image") + [("wait", 1.0)]
      + [("type", "Make it daytime"), ("key", "Return"), ("wait", 2.0)],
      notes="LB:image-generation-progress: the bottom-right panel with \"Image generation\", elapsed time, the "
            "estimate and bar (GPUI capture only; compare to e2e/image-generation-progress.spec.ts).")
# PS-14b (a toast's link) is left out: the only toast with a link is the
# Report Issue success, which needs a report submitted to GitHub, and the
# harness runs offline.


def describe() -> list[dict]:
    keep = ("name", "title", "notes", "size", "path", "geometry", "expect")
    out = []
    for s in SCENES:
        d = {k: v for k, v in s.items() if k in keep}
        # A scene's own zoom, for compare.py's geometry (else the user's).
        if "zoomLevel" in (s.get("settings") or {}):
            d["zoom"] = s["settings"]["zoomLevel"]
        out.append(d)
    return out

# GG2-R2, LB:git-graph-pr-actions, LB:git-graph-pr-conversation: the graph's
# GitHub PR UI, READ-ONLY, against the public repo xnmp/tauri-explorer. The
# fixture repo `explorer-git-pr` has origin = that repo and a local branch named
# after one open PR's head (`fixtures.open_pr_head`). Both apps read the open
# PRs through `explorer_platform::github` (GraphQL with GITHUB_TOKEN/GH_TOKEN,
# else REST): these scenes alone get the host's `gh auth token` in the child
# env (never on disk) and empty proxy variables (the harness's offline
# switch; the jail itself shares the host network). The scenes only look: no
# PR is created, merged, approved or commented on. The mutation-repair rows
# (LB:git-graph-pr-mutation-repair) are mutations with no read state, so there
# is no scene for them. Needs `gh` logged in on the host and an open PR; without
# one the graph shows no badge.
PR_REPO = "explorer-git-pr"
GH_READ = {app: {"GH_TOKEN": HOST_GH_TOKEN, "GH_PROMPT_DISABLED": "1", **ONLINE_ENV} for app in ("gpui", "webview")}
GH_BADGE_ROW = gg_row(2)  # the PR branch's commit: row 0 Uncommitted, row 1 main's tip
scene("gh-pr-badge", "Git graph: a PR badge on its branch chip", path=LAB + PR_REPO, settings=GG, env=GH_READ,
      steps=GG_OPEN + [("wait", 2.0)],
      notes="LB:git-graph-pr-actions, GG2-R2: row 2 carries the open PR's head-branch chip with its badge "
            "(number, state). Needs gh logged in on the host. Scene added (capture pending: coordinator).")
# The badge's x depends on the head branch's name (chosen at run time):
# measured on run12, it starts at x≈824 in both apps. Recheck if the PR changes.
PR_BADGE_X = 850
scene("gh-pr-conversation", "Git graph: the PR dropdown with its conversation", path=LAB + PR_REPO, settings=GG,
      env=GH_READ, steps=GG_OPEN + [("wait", 2.0), ("pointer", "move", PR_BADGE_X, GH_BADGE_ROW, "click", "left"),
                                    ("wait", 2.5)],
      notes="LB:git-graph-pr-conversation, GG2-R2: a click on the badge opens the inline PR dropdown (title, "
            "description, review threads, checks). READ only; the Merge/Approve buttons are not clicked. "
            "PR_BADGE_X measured on run12.")
