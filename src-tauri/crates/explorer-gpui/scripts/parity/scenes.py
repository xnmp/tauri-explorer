"""The surfaces the parity harness compares, and how to reach each one.

A scene is a dict:

  name        file stem of the captures
  title       report heading
  size        (w, h) of the headless output, so of the maximized window
  path        start folder, relative to the fixture root
  settings    settings.json overrides on top of the user's settings + BASE
  steps       input for both apps, or per-app lists under "webview"/"gpui";
              None for an app means "not reachable" (why_<app> says why)
  notes       what to look at

Steps: ("key", chord...) through wtype ("ctrl+shift+p", "Return");
("type", text); ("wait", s); ("settle", timeout) waits for two identical
captures; ("pointer", op...) through parityctl (move X Y, click left|right,
dblclick, scroll DY, sleep MS), in output pixels; ("click_selected", button)
and ("click_preview", button) click a target found in a probe capture of the
app itself (`locate.py`). `verify="selected-row"` fails the scene if the
click moved the selection.

Both apps read the same settings.json; keys only exist in one app are
harmless in the other. Palette commands are reached by typing their label,
which both shells share.
"""

from __future__ import annotations

# Pinned for every scene: no update checks or warm windows (fewer processes,
# nothing that can pop up), plain type-ahead (yazi keys would eat typing),
# and the status bar on, since it is one of the compared surfaces.
BASE_OVERRIDES = {
    "autoUpdate": False,
    "warmWindow": False,
    "yaziNavigation": False,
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
    scene(f"main-{mode}", f"Main window, {mode.title()} view", steps=view(mode),
          notes="Sidebar, address bar, tab strip (as the user's settings show it), status bar, the fixture root.")
    scene(f"narrow-{mode}", f"Narrow window (900x700), {mode.title()} view", size=NARROW,
          steps=view(mode), notes="Overflow and clipping at a small window.")

scene("images-tiles", "Tiles over an images folder", path="Photography Archive 2026",
      steps=view("tiles"), final_wait=3.0,
      notes="Real thumbnails of varied aspect ratios; the grid must fit inside its pane.")
scene("images-tiles-narrow", "Tiles over an images folder, narrow", size=NARROW, path="Photography Archive 2026",
      steps=view("tiles"), final_wait=3.0)
scene("images-list", "List over an images folder", path="Photography Archive 2026",
      steps=view("list"))

scene("miller", "Miller columns (2 layers)", path="explorer-demo-repo/src",
      settings={"millerLayers": 2, "millerLayersPreferred": 2},
      notes="Ancestor columns left of the list, the path's entries highlighted.")

PEEK = {"folderPeek": True, "folderPeekCarets": True}
for mode in ("details", "list", "tiles"):
    scene(f"peek-{mode}", f"Folder Peek, {mode.title()} view", settings=PEEK,
          steps=select("explorer") + view(mode) + palette("Peek into Folder") + [("wait", 1.0)],
          notes="explorer-demo-repo peeked open in place.")

scene("tabs-3", "Tab strip with three tabs", steps=[("key", "ctrl+t"), ("wait", 1.0), ("key", "ctrl+t"), ("wait", 1.0)],
      notes="Three tabs, the last active, and the New-tab button.")

PREVIEW = {"showPreviewPane": True, "previewPanePosition": "right"}
scene("preview-image", "Preview pane: image", settings=PREVIEW, steps=select("landscape"), final_wait=2.0)
scene("preview-markdown", "Preview pane: Markdown", settings=PREVIEW, steps=select("notes"), final_wait=2.0)
scene("preview-code", "Preview pane: code", settings=PREVIEW, steps=select("word_c"), final_wait=2.0)
scene("preview-csv", "Preview pane: CSV", settings=PREVIEW, steps=select("sales"), final_wait=2.0)

# Pointer scenes. Neither app opens these by keyboard. The click target is
# found in each app's own probe capture (`locate`): the row the type-ahead
# selected, by its selection bar, and the preview image, as the largest
# saturated region of the preview pane. No coordinates are measured by hand.
# `verify` checks after the click that the selection bar did not move, so
# both apps right-clicked the file the type-ahead chose.
scene("image-fullscreen", "Image preview, fullscreen", settings=PREVIEW,
      steps=select("landscape") + [("wait", 1.5), ("click_preview", "left"), ("wait", 1.5)],
      final_wait=2.0, notes="Clicking the preview image opens it fullscreen.")
scene("context-menu", "File context menu",
      steps=select("notes") + [("click_selected", "right"), ("wait", 1.0)], verify="selected-row",
      notes="Right-click on notes.md (selected by type-ahead) in Details.")

# The image editor (batch IE): Crop Image… on the selected landscape.jpg,
# full width and in a narrow window (the footer wraps under 700px).
CROP = select("landscape") + palette("Crop Image") + [("wait", 2.0)]
scene("crop-editor", "Image editor (Crop Image\u2026)", steps=CROP, final_wait=2.0,
      notes="Header, the fitted image with its shade, outline, edge bars and corner marks, "
            "the hint and zoom buttons, the pixel fields, Selected size, the footer.")
scene("crop-editor-narrow", "Image editor, narrow window", size=NARROW, steps=CROP, final_wait=2.0,
      notes="The stage at its short-window height; the copy name on its own line.")

scene("palette", "Command palette", steps=[("key", "ctrl+shift+p"), ("wait", 1.0)])
scene("quick-open", "Quick Open", steps=[("key", "ctrl+p"), ("wait", 0.8), ("type", "notes"), ("wait", 2.0)])
scene("settings", "Settings dialog", steps=[("key", "ctrl+comma"), ("wait", 1.5)])
scene("cheatsheet", "Shortcut cheatsheet", steps=[("key", "ctrl+slash"), ("wait", 1.0)])
scene("scm", "Source Control panel", path="explorer-demo-repo",
      steps=palette("Toggle Source Control Panel") + [("wait", 2.0)])
scene("git-graph", "Git graph", path="explorer-demo-repo",
      steps=palette("Git: Toggle Commit Graph") + [("wait", 2.5)])
GG_OPEN = palette("Git: Toggle Commit Graph") + [("wait", 2.5)]
scene("git-graph-uncommitted", "Git graph: uncommitted commit panel", path="explorer-demo-repo",
      settings={"enableGitGraph": True},
      steps=GG_OPEN + [("key", "Down"), ("wait", 1.5)],
      notes="Inline commit panel on Uncommitted Changes: message box, Commit (1), Staged/Changes/Untracked groups.")
scene("git-graph-detail", "Git graph: inline commit detail", path="explorer-demo-repo",
      settings={"enableGitGraph": True},
      steps=GG_OPEN + [("key", "Down"), ("wait", 0.6), ("key", "Down"), ("wait", 1.5)],
      notes="Expanded inline commit detail on merge commit: stretched lanes, app-font changed files, branch status badge.")
scene("git-graph-narrow", "Git graph, narrow window", size=NARROW, path="explorer-demo-repo",
      settings={"enableGitGraph": True},
      steps=GG_OPEN + [("key", "Down"), ("wait", 0.6), ("key", "Down"), ("wait", 1.5)],
      notes="Narrow 900x700 layout: header alignment, horizontal scroll, single-line changed-file names.")
scene("terminal", "Terminal panel", steps=palette("Toggle Terminal") + [("wait", 2.5)])


def describe() -> list[dict]:
    keep = ("name", "title", "notes", "size", "path")
    return [{k: v for k, v in s.items() if k in keep} for s in SCENES]

