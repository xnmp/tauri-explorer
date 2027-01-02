# Changelog

All notable changes to Tauri Explorer.

## Unreleased

### Added

- Saved pane layouts have a **Layouts** section in the sidebar: click one to open it in a new
  tab, right-click it to rename or delete it. **Save Pane Layout…** and **Load Pane Layout…**
  are in the command palette; they were called Workspaces, and loading one replaced your
  tabs (#2656).
- Details' Size column says how much each folder holds. The folders on screen are measured one
  at a time in the background; **Folder Sizes** in Settings turns it off (#2635).
- **Address Bar Style: Minimal** in Settings leaves only the folder's path, as the title on each
  pane. Click the last folder to type a path where it stands (#2678).

### Fixed

- When Windows cannot delete a link, the error says why (#2673).
- Miller Folder Peek could go on showing a folder that was deleted inside the one you are in.

## v0.62.1 — 2027-01-03

File icons in your theme's colours, and arrow keys that go through a folder's files whatever
the preview shows.

### Changed

- In Frame, the focused pane of a split is outlined in the accent colour, as in Floating
  Islands (#2708).
- Linux: **Open with…** shows each application's icon and what it is, and lists one with two
  entries once (#2709).
- Material and Classic file icons, and the badges on special folders, take the colour
  theme's hues: an all-red theme no longer has blue icons (#2711).
- Left and Right go to the previous and next file in every preview, also for PDFs and videos.
  PageUp and PageDown turn a PDF's pages, and `J` and `L` skip through a video (#2706).

### Fixed

- A web page over 512 KB shows the start of its source instead of an error (#2703).
- With Auto-Enter Single Subfolder on, a folder dragged into a new pane opens past its lone
  subfolder, as it does when opened (#2669).
- Windows: deleting a folder while a program uses something in it deletes nothing and names
  the file, instead of stopping halfway (#2606).

## v0.62.0 — 2027-01-02

A new layout, Frame, and fixes for most of the problems reported on v0.61.0.

### Added

- **Frame**, a new layout: one solid window frame with the files, sidebar, preview and
  tabs cut into it. Choose it with **Switch Layout…** (#2628).
- Miller Folder Peek is a setting of its own, apart from Folder Peek, and a palette
  command turns it on and off. Right-click a folder in the tree and choose
  **What's This?** to learn what it is (#2645, #2667).
- `Ctrl+Enter` in the filter (`Ctrl+F`) shows only the matches, from this folder and the ones
  inside it, in one list. Details shows where each one is. `Esc` goes back (#2684).
- JSON, YAML, XML and TOML previews have a caret beside each section that closes it
  (#2676).

### Changed

- The sidebar's icons take their colours from the colour theme and their style from the
  icon theme (#2650).
- Floating Islands: in a split view the unfocused pane has a clearer outline, and the
  focused one a sharper edge (#2675).
- Clicking an open folder in the Miller tree closes it again, and the tree's top folder
  is highlighted (#2646, #2647).
- In a narrow pane, the Images view fits at least two wide photos side by side (#2668).
- The strips that resize the sidebar, split panes, the preview and the terminal are
  easier to grab. In Frame and Floating Islands the whole gap works, and its marker sits
  in the middle (#2671, #2694).
- When the address bar is too narrow for the whole path, it keeps the folder you are in
  and drops the ones before it (#2628).
- In Frame, the address tab grows smoothly into the field for typing a path, and back
  (#2692).
- `Ctrl+Shift+T` opens a closed pane with the animation a new one has (#2701).
- Details starts nearer the pane's left edge, and the line beside an open folder's contents
  is unbroken and sits under its caret (#2702).
- A new pane or tab shows a folder with the address bar and Miller columns it had when a
  pane there was last closed (#2704).
- The Minimal icon theme draws folders with a bolder, rounded outline and a faint fill
  (#2707).
- Windows: the pointer turns into a hand over what can be dragged (#2672).

### Fixed

- `Ctrl+F` shows the filter when the address bar is hidden. It floats at the pane's top
  right (#2677).
- Opening a folder in place far down a list no longer scrolls back to the selected item
  (#2680).
- `F5` works while the keyboard is in the filter or another text box, and searches again
  (#2696).
- A text file without an extension has a preview (#2670).
- Linux: a removable drive that is not mounted yet can be dragged into a pane (#2679).
- New tabs and splits follow Settings for Miller columns and the address bar instead of
  copying the pane they came from (#2648).
- The large preview keeps the keyboard when it opens and closes (#2644).
- Floating Islands: photos in the Images view stop short of the pane's round corners
  (#2674).
- The address bar's suggestions open below the field instead of over what you are typing
  (#2628).
- Hyprland: a wallpaper set from the app is stretched to the screen (#2627).

## v0.61.0 — 2026-12-31

A folder tree in the Miller columns, a preview that shows the file's details, and folders
drawn in your theme's colours.

### Added

- The last Miller column is a folder tree that stays put while you move around in it.
  Folders open in place, the arrow keys walk it, and Back returns to the tree you had.
  Right-click a folder there and choose **Open as Root** to start the tree from it.
  Turn Folder Peek off to keep plain columns (#2625).
- **Double-Click a File** in Settings can show the large preview instead of opening the
  file (#2626).
- Right-click a pane's title to copy its folder's path (#2630).
- Themes can colour the tree's lines with `--tree-line` and `--tree-line-active` (#2625).

### Changed

- The large preview shows the file's details beside its name. Click to fill the window
  with it, and `Escape` to go back (#2616, #2619).
- Keyboard Shortcuts has a new look and opens with `?`, which replaces `Ctrl+/`
  (#2618).
- Folders have new artwork in shades of the theme's folder colour. A repository's folder
  takes that colour too, unless the theme gives it one of its own (#2623, #2624).
- Floating Islands: the sidebar lies on the window instead of on an island, and a single
  pane's Miller columns always have an island of their own (#2634).
- A folder that holds nothing but one other folder previews that folder's pictures (#2631).
- The Images view and the maximize button have rounded corners (#2633, #2636).

### Removed

- The Soft Cards layout. If you used it, you now have Floating Islands (#2629).

### Fixed

- Dragging a folder within a list no longer offers a new pane until you are close to the
  pane's edge (#2638).
- Terminal layout: a selected folder no longer disappears into its highlight (#2637).
- The drive and Recycle Bin icons on the home screen follow the theme (#2617).
- Hyprland: a wallpaper set from the app fills the screen (#2627).
- "Open" on a Miller column folder's right-click menu opens it.

## v0.60.0 — 2026-12-30

Panes that move into other tabs, drives by name on their tabs, and an app that rests when
you do.

### Added

- Drop a pane on another tab's title and it goes into that tab, beside the pane that is
  active there. Near the title's edges, between tabs or on the empty strip it still
  becomes a tab of its own. This works on another window's tabs too (#2594).
- The shortcut that opens the large preview (`Ctrl+Enter`) also closes it (#2602).

### Changed

- The tab, pane title and window title of a removable drive show its name, as the
  sidebar does (#2595).
- Windows: in the narrow sidebar, each drive's icon has its letter (#2597).
- The large preview opens at once on a picture it showed before (#2598).
- The app wakes the processor far less while idle. With a terminal, a repository and one
  search open, it woke about 13 times a second instead of 96 in our test on Linux (#2605).
- Windows: large folders are removed from the Recycle Bin by the app itself on a local
  NTFS drive, about five times faster in our tests. Windows still removes anything
  else (#2599).

### Fixed

- Windows: the app no longer starts PowerShell every few seconds to list the drives, which
  could also show an error while Windows was shutting down (#2604).
- A click on the picture or beside it closes the full screen preview again, and `Ctrl+W`
  there closes the pane or tab (#2593).
- The Images view no longer enlarges small pictures, and wide pictures are sharp (#2592).

## v0.59.0 — 2026-12-29

Panes that move between windows, a calmer command palette, and large folders that go
to the Windows Recycle Bin at once.

### Added

- Drag a pane into another window of the app: it lands beside the pane you drop it on,
  or as a tab on the tab strip. It keeps its history, filter, selection and open peeks.
  A window's only pane can be dragged too, by its title or address bar (#2591).
- For plugins: a file column can sort its folder, and can fill in the Length column.
  This needs `uiProtocol` 6 (#2279).

### Changed

- The command palette, Quick Open, the theme, layout and option pickers and Search in
  Files are quieter. The selected row is a light tint, the letters that matched stand
  out, and the bars of key hints at the bottom are gone (#2567).
- In the command palette, icons replace the category names, switches show what is on, and
  commands that open a picker show the current choice. With nothing typed, the commands
  you use most come first, then the rest by category (#2567).
- Quick Open shows each result on one line. Its own keys, `Alt+D` and `Ctrl+Delete`, are
  listed in the shortcuts cheatsheet (#2567).
- Windows: deleting a large folder on a local NTFS drive is many times faster. In our
  tests, a folder of 17,000 files took about 0.1 seconds instead of 1.5. Explorer's Recycle Bin lists and restores it as usual. Network, removable
  and cloud folders, and anything in use, are still deleted by Windows itself (#2578).

### Fixed

- A fetch, pull or remote branch delete that failed is no longer shown as cancelled when
  Git's message happens to contain those words (#2547).

## v0.58.1 — 2026-12-29

Fixes for previews, the Images view and dragging.

### Changed

- PDF pages are drawn in the theme's colours: its text on its background. Pictures on a
  page keep their own colours (#2566).
- Code previews no longer wrap. They scroll sideways, with `Shift` and the wheel or the
  new scrollbar. Plain text still wraps (#2572).
- `Enter` in the large preview closes it and opens the file (#2573).
- In the Images view, a folder without pictures takes the theme's folder colour (#2559).

### Fixed

- Choosing the Images view in one folder no longer makes later folders open in it. The
  choice stays with that folder (#2579).
- The first drag after opening or closing a group in a plugin's view draws a selection
  box (#2569).
- Pressing a List card's grip or "+N more" no longer selects the row under it (#2571).
- An image labelled by its prompt has its thumbnail and type again, and its tooltip gives
  the file name (#2570).
- A plugin dialog's title bar is lower, with its contents centred (#2568).
- A failed extract is no longer reported as cancelled when a file's name contains
  "cancelled" (#2547).

## v0.58.0 — 2026-12-28

Clearing out a folder without losing your place, folders of photos that open as
photos, and the history keys other apps use.

### Added

- A folder of photos opens in the Images view: at least 4 images, and at least 90% of
  its files. Change the view there by hand and that folder keeps your choice (#2493).
- "Move Pane to New Tab" and "Move Pane to New Window" are in the palette. You can also
  drag a pane by its title or address bar onto a tab strip, or out of the window
  (#2536).
- Hold `Alt` (`Cmd+Option` on macOS) as you let go of a drag to leave a symlink
  instead of moving anything. It works for files, folders, sidebar places, tabs and
  pane titles (#2505).
- Back returns to the home screen a tab or pane started on (#2516).
- The mouse's Back and Forward buttons go through the history of the pane under the
  pointer (#2494).
- Reopening Search in Files brings back the last search, its results and the row you
  were on (#2498).

### Changed

- Linux and Windows: Back, Forward and Up are `Alt+Left`, `Alt+Right` and `Alt+Up`.
  `Alt+Right` was Focus Next Pane (#2495).
- `Ctrl+1` to `Ctrl+8` focus a pane by number, and `Ctrl+K` then `Ctrl` and an arrow
  focuses the pane in that direction (`Cmd` on macOS). The old keys still work where no
  new one needs them, and your own shortcuts win over the new defaults (#2495).
- After a delete the next file is selected, also in the large preview (#2491).
- Delete moves files to the Recycle Bin without asking, and Undo brings them back.
  Permanent delete still asks. If the app has saved "Confirm before deleting" as on,
  it keeps asking until you turn that off in Settings (#2497).
- Names with numbers sort by the number: `file2` comes before `file10` (#2492).
- A long name that starts like its neighbours is cut where they are the same, so what
  tells them apart shows (#2496).
- Floating Islands and Soft Cards: the sidebar has the same surface as the panes, and
  its icons are lightly filled. The layout variable `--island-structural-coverage` no
  longer has an effect (#2503).

### Fixed

- `Ctrl+W` with the large preview open closes the preview, not the pane or tab behind
  it, and a click on the picture no longer closes it (#2520).
- The large preview opens with its picture in it, instead of small and empty first
  (#2504).
- A click on a pane's title activates that pane, and the pointer over it is an open
  hand (#2517, #2523).
- The home screen scrolls when the window is short (#2526).
- `Alt` shortcuts work while the home screen's search or another field in the window has
  the keyboard (#2525, #2527).
- Dragging a tab into a window with one tab shows the place it will land (#2536).

## v0.57.0 — 2026-12-28

Whole photos in the Images view, panes and the preview that move by dragging, and
copied files one click from being pasted. Replace no longer deletes what it replaces.

### Added

- New tabs and panes open on a home screen: a folder search ready to type in, the
  sidebar's entries, Recent and Recently closed. `Enter` on an empty search opens the
  folder you came from. Settings: New Tabs and Panes Show Home Screen, on by default
  (#2488).
- Images view: photos show whole, in rows under the day they were taken. Tick one, or
  a day's heading, to select it. Sorted by name or size, they fill the rows without
  headings (#2467).
- Images view: subfolders show above the photos (#2476), each as pictures from inside
  it in the shape of a folder, with its name and how many it has. More than one row of
  them wait behind "N more" (#2509).
- Drag a split pane by its address bar or title to move it (#2466). It goes to the
  nearest edge of the pane under the pointer, and that half lights. The middle of the
  pane next to it swaps the two; the middle of its own box leaves it there (#2477).
- Drag a pane, folder, bookmark or tab to the very edge of several panes to put it
  beside all of them, along their whole side (#2486).
- Drag the preview pane to the right, bottom or top, by any empty space on it
  (#2469, #2473).
- After copying files, the focused pane shows a small paste icon in its corner when it
  is on another folder. Click it to paste; point at it to see the files and where they
  came from (#2470, #2478).
- Settings: Dim Unfocused Panes (#2480).
- Copying or moving a folder onto one with the same name offers Merge, which adds to
  the existing folder and asks about files in both. Every conflict also offers Keep
  Both (#2485).

### Changed

- Replace sends the old file or folder to the Recycle Bin, and one Undo brings it back.
  Where there is no Recycle Bin, the dialog says that Replace deletes for good (#2485).
- Copies and moves that partly fail stay in the File Operations panel until dismissed,
  with each failed item, why it failed, and a retry for just those. One waiting its
  turn shows as Waiting and can be cancelled (#2485).
- Context menu: Open, Open with, Cut, Copy, Rename, Hide and Delete are a grid of icons
  at the top, always in the same places (#2501).
- The sidebar's icons are one even set (#2484).
- The other panes of a split are no longer dimmed, unless Dim Unfocused Panes is on
  (#2480).
- The large preview (`Ctrl+Enter`) is as large as what it shows, and nearly fills the
  window only when it needs to (#2479).

### Fixed

- Quick Open: a folder whose name matches comes before one that only has the letters in
  its path, however often you just opened the other (#2514).
- Tiles: peeking into a folder no longer moves its row or shifts the columns (#2508).
- Narrow sidebar: the Recent card and a bookmark folder's card close as soon as what
  you dragged out of them is dropped (#2481).
- rclone mounts show their name in the sidebar instead of `…` (#2499).

## v0.56.1 — 2026-12-28

The narrow sidebar names its icons at once, and dragging its edge always shows
what it does.

### Changed

- Narrow sidebar: an icon's tooltip appears as soon as the pointer is on it, beside
  the icon, with the name over the path (#2461).
- Narrow sidebar, icons only: removable drives show the drive icon instead of two
  initials (#2461).
- Dragging the sidebar's edge in stops at the smallest width, and collapses the
  sidebar only past halfway from there to the narrow one. Dragging a narrow sidebar
  out opens it from the same point (#2461).

### Fixed

- While such a drag has not gone far enough to switch, a faint outline follows the
  pointer. Before, dragging a narrow sidebar out showed nothing for most of the
  way (#2461).
- Arch: `./arch_install.sh` offers to build the checkout when it is newer than the
  latest release, instead of saying the installed version is up to date (#2459).

## v0.56.0 — 2026-12-28

A narrow sidebar, bookmark folders inside bookmark folders, and a view for photos.

### Added

- Two narrow sidebar styles: icons with names, and icons only. Right-click the
  sidebar to choose, or drag its edge in past the smallest width; drag it back out
  for the full sidebar. Recent and bookmark folders open in a card beside it (#2446).
- Bookmark folders can hold other bookmark folders. Drag one into another, or
  right-click it and choose New Folder Inside (#2445).
- Images view: only the pictures in a folder, without names (#2442).
- `Ctrl+Enter` opens a large preview of the selected file over the window. `Esc`
  closes it (#2435).
- In Quick Open, `Ctrl+Enter` opens the result in a new tab and `Alt+Enter` in a
  new pane (#2440).
- Settings has the number of Miller columns, and a number you choose in a pane is
  remembered (#2436).

### Changed

- Panes and tabs that show different folders of the same name add the parent folder
  that tells them apart (#2443).
- Bookmark folders have their own icon, so they no longer look like folders (#2432).
- Windows, on solid-state drives: copying a folder of many small files takes about
  half the time, and permanently deleting a tree of them about two thirds. Copied
  files keep their modified time (#2444).
- The plugin host no longer looks at its files every two seconds while it has
  nothing to do (#2437).

### Fixed

- When one file cannot be copied, the copy stops at once and says so, also while
  other folders are still being copied (#2444).

## v0.55.1 — 2026-12-27

Faster copies and deletes of many files, and big folders that no longer hold up
the window.

### Changed

- Linux, on solid-state disks: copying a folder of many small files is about six
  times faster, and deleting one permanently two to six times (#2433).
- Folders of tens of thousands of files no longer pause the window when they
  load, when a file in them changes, or while many of them are selected (#2433).
- Small tiles of camera photos appear at once: they use the preview the camera
  stored in the photo (#2433).
- Quick Open answers each key about twice as fast in big folders (#2433).
- The app opens its first folder a little sooner (#2433).
- Linux on X11: an idle window no longer wakes the processor 60 times a second
  (#2433).

### Fixed

- In a folder where you have hidden files yourself, a new dot-file no longer
  brings one of them back and pushes another file out of the list (#2433).

## v0.55.0 — 2026-12-27

Folders for your bookmarks, and a flatter Default layout for split panes.

### Added

- Bookmark folders. Right-click the sidebar and choose New Bookmark Folder, then
  drag bookmarks, recent folders or folders from a pane into it. Click a folder to
  open or close it, and right-click it to rename or delete it (#2426).
- Plugins can add Details columns and file icons for their own file types (#2279).

### Changed

- Split panes in the Default layout are one flat surface divided by a line, not
  cards with borders. The folder title is the first line inside each pane, and stays
  readable in a pane without the focus. Where panes have no title, a line along the
  top marks the focused one (#2425).

### Fixed

- Closing a pane changes the tab's name and the folder title at once, not after the
  pane has slid away (#2424).

## v0.54.1 — 2026-12-26

Tidier folder titles, and no waiting for Google Drive when you copy a small file
to it.

### Changed

- Folder titles show only when they add something: in a split, or while the tab
  strip is hidden. A lone pane whose tab is visible has none (#2409).

### Fixed

- Default's folder titles look finished: the focused pane's glow runs on round
  the name, the name has one even background, and the edge fades out beside it.
  Pointing at another pane no longer makes its edge stand out more than the
  focused one's (#2411).
- Floating Islands and Soft Cards leave a little more room above a folder title
  (#2414).
- Copying a file to an rclone or GVfs mount no longer waits for a temporary folder
  to be made and removed there, which could take half a minute on a busy Google
  Drive (#2415).
- Linux: App Icon set to Classic also shows in docks built on Qt (#2408).

## v0.54.0 — 2026-12-25

A small folder title for each pane, more things to drag to a pane's edge, and a
more thorough Bevel.

### Added

- Show Folder Title, on by default. While the address bar is hidden, each pane
  has its folder's name on its top edge. In Terminal and Bevel it shows or hides
  the title they already draw. It is in Settings and the command palette (#2402).
- Drag the tab you are on to a pane's edge: it lifts off and shows the tab
  behind it, so you can drop it there (#2401).
- System folders such as Documents, Google Drive and other cloud and remote
  places, mounted drives and the Recycle Bin can be dragged from the sidebar to
  a pane, as bookmarks and recent folders can (#2401).
- Folders on a remote mount (rclone or GVfs) show changes made on the other
  machine within a few seconds (#2413).
- Plugins can open a folder in the active pane, run a method as the app starts,
  and be installed without a web frontend (#2413).

### Changed

- Bevel: folders you peek into and the preview pane have the same 3D edges as the
  rest of the window, with dotted tree lines, plus and minus boxes and real
  buttons (#2403).
- Terminal: the "1 of 8" count shows only while the status bar is on (#2402).
- Git status and Source Control are not read automatically on a remote mount,
  where they could take minutes (#2413).

### Fixed

- A long preview could be missing its scrollbar's track until you moved the
  pointer over it (#2403).
- Tall CSV previews have a vertical scrollbar (#2403).
- Copies installed with Nix are told to update with Nix, and the flake builds
  again (#2126).

## v0.53.0 — 2026-12-25

Bevel, a 90s layout, and an address bar you can hide in one pane.

### Added

- The Bevel layout: raised panels with title bars, sunken lists, and scrollbars
  with arrow buttons. It works with any colour theme (#2388).
- The Classic colour theme, grey and navy, and the Pixel icon pack, which Bevel
  suggests while Icon Theme follows the colour theme (#2388).

### Changed

- Toggle Address Bar shows or hides it in the pane you are in, not in every pane.
  The app remembers it for each pane. The switch in Settings is for the panes
  you have not changed (#2387).
- Large folders sort by name two to three times faster in Danish, Norwegian,
  Czech, Hungarian, Thai and other languages with their own letter order, and
  filtering or re-sorting folders with accented names is faster in every
  language (#2074).

### Fixed

- Windows: permanently deleting items from the Recycle Bin no longer stops
  partway because a finished deletion was reported as uncertain (#2303).
- Windows: helper programs can no longer be left suspended when security
  software adds a thread to them (#2095).

## v0.52.1 — 2026-12-24

Drag something to the edge of a pane to open it beside what you have.

### Added

- Dragging a bookmark, a folder or an unfocused tab to a pane's edge opens it in
  a new pane there. A highlight shows the half the new pane will take (#2369).

## v0.52.0 — 2026-12-24

A new Terminal layout, panels that belong to each window, and copying to Google
Drive on Linux.

### Added

- The Terminal layout: framed panels with their titles in the border, monospace
  text, solid selection bars, and key hints in the status bar (#2362).

### Changed

- Terminal replaces the Hairline Ledger layout. If you used Hairline Ledger, or a
  layout of your own based on it, the app opens with Terminal (#2362).
- Showing or hiding the sidebar changes only the window you do it in (#2372).
- A drive that is not mounted shows a small plug icon in the sidebar, so its name
  has room (#2379).
- A window made by dragging out a tab starts without sidebar, preview pane or
  Miller columns. Their usual toggles bring them back (#2371).

### Fixed

- Copying files to a Google Drive mounted with rclone works on Linux; it failed
  with "Invalid argument" (#2374, #2108). Moving files into it, or replacing a
  file there, is still refused.
- Deleting a file on a network share no longer says it failed (#2367).
- With a plugin that records changes, cropping an image works on drives without
  hard links, such as Google Drive on Windows (#2370).
- Settings no longer shifts sideways when you switch sections (#2373).
- A tile with grouped edits has an arrow to open them (#2364).
- A recently opened file is no longer sometimes missing from the history when the
  disk is slow (#2329).

## v0.51.3 — 2026-12-23

Plugins and Keyboard Shortcuts are now part of the Settings window.

### Changed

- Plugins and Keyboard Shortcuts are sections of Settings instead of windows
  of their own. Each plugin is listed under Plugins in the sidebar (#2323).
- The Settings search also finds plugins and their settings (#2323).
- The default app icon is now called Sunset; the picture is the same. On Windows
  its setting no longer asks you to reopen the app (#2353).

## v0.51.2 — 2026-12-23

The app opens about twice as fast on Windows, and its windows come back where
you left them.

### Added

- Each window reopens with its last position, size, maximized state and
  display. On Wayland only the size is kept (#2296).
- The README and install guide explain how to install with Scoop (#2332).

### Changed

- On Windows the first frame appears in about half the time: 125 ms instead of
  272 ms on the machine we measured (#2313).

### Fixed

- On Windows, a tab dragged outside the window keeps its picture under the
  pointer (#2280).
- On Windows, the taskbar button follows Settings › Appearance › App Icon the
  next time the app is opened (#2335).
- Settings no longer repeats a section's name above it (#2335).
- Translucency Opacity eases into solid instead of jumping at 100% (#2321).
- While a preview loads, the spinner shows on its own instead of over the
  previous image (#2308).
- A folder's preview updates when a file changes inside the single subfolders
  it skipped past (#2311).

## v0.51.1 — 2026-12-23

A memory bug on Windows is fixed, plugins can show their own file views, and
plugin settings are easier to find.

### Added

- Plugins can show their own views of a file. The next TraceExplorer update
  uses this for its Trace view (#2307).
- Settings › Plugins has a sidebar for choosing a plugin, and plugin dialogs
  can offer right-click menus on their settings (#2310).
- Settings › Appearance › App Icon offers Glint, the new default, and the
  Classic icon (#2316).

### Fixed

- On Windows, previewing a large image overwrote a few bytes of memory each
  time, which could close the app (#2326).
- Settings has round corners on its left side too (#2310).
- A copy shows its full size as soon as it has been counted (#2307).

## v0.51.0 — 2026-12-23

File names that are not valid text now work across the app, frames stay fast
with a large selection, and several things the old WebView app did are back.

### Added

- "Select with Edits" adds every edit made from the selected files, and
  "Toggle Show Lineage" can be run from the palette or a key (#2287).
- "Set Current View Mode as Default" saves the pane's view for new panes.
  Switching the view no longer changes that default (#2288).
- File Recovery shows how much space the retained files use, and warns when
  the budget is full (#2285).
- The commit graph and Source Control are read ahead, so they open with
  content (#2291).
- Refresh says whether anything changed (#2284).
- Code and work bookmarks have their own icon and colour (#2286).
- Many controls have hover text again (#2292).

### Changed

- Selecting everything in a big folder no longer freezes the app. With 50,000
  files selected in List view a frame took 5.9 seconds and now takes 24 ms
  (#2297).

### Fixed

- Names that are not valid text work when compressing, extracting, saving a
  copy, cropping, staging in git, and in the file picker (#1638).
- Stopping a plugin also stops the programs it started, so one of them can no
  longer keep the app from closing (#1643).
- Showing a finished image that was moved or deleted says so (#2289).
- A refused drag out of the Trash says why (#2290).

## v0.50.0 — 2026-12-23

Tauri Explorer is now a native app. It draws its own interface with GPUI
instead of a web page in a WebView, so it no longer needs WebView2 on Windows
or WebKitGTK on Linux (#2281). It installs over earlier versions and updates
from them.

**When you update:** settings, bookmarks and plugins carry over. Tabs and
workspaces start afresh. Plugin windows built as web pages do not open; update
TraceExplorer and Image Generation to versions made for v0.50.0.

### Added

- The app downloads and verifies an update in the background, then restarts
  into it.
- Plugins can show native dialogs with searchable grouped dropdowns, menus,
  thumbnails and several jobs at once (#2281).
- The Resolution column in Details view sorts (#2275).
- The address bar marks Google Drive, WSL and removable drives (#2277, #2278).

### Changed

- The Demo, Nano Banana, Upscale and Theme from Image built-in plugins are
  gone. The Image Generation and TraceExplorer plugins generate and edit
  images.

### Fixed

- On Windows, deleting from a drive without a Recycle Bin offers to delete
  permanently (#2276).
- On Windows, WebP, GIF and network images can be set as wallpaper (#2129),
  and a zoomable preview shows a magnifying glass (#2270).

### Known gaps

- Trace view, the graph of how images were made, is not in the native app yet.
- Screen readers and input methods for languages such as Chinese and Japanese
  have not been verified.

## v0.44.0 — 2026-12-23

### Added

- Settings open as a dialog with a section sidebar and grouped cards; a
  search still spans every section. Settings → AI lists profiles as an
  expandable list with a Default badge (#2271).
- Tiles view says when file names are hidden and offers to show them; names
  stay visible in folders with no image or video (#2262).
- Releases can publish signed APT/RPM repositories and the AUR package, off
  until their keys are configured (#2001).
- On Windows, toggling Translucency changes windows that are already open
  (#1923).

### Changed

- Selected entries get a soft accent fill instead of side bars and a heavy
  focus ring, in Details, List and Tiles (#2261).
- The Details column resize handle matches the app's other resize handles
  (#2260).

### Fixed

- Settings search matches words, not scattered letters (#2273).
- On Windows, Open With shows Windows' own application chooser (#2199).
- On Windows, deleting several Recycle Bin items removes all of them (#2009).

## v0.43.0 — 2026-12-22

### Added

- Copy and move progress shows how many items are done ("2 of 5 items") and
  an estimate of the time left (#2256).

### Changed

- The active split pane is marked with a soft accent ring (#2241).

### Fixed

- A single tab split into panes keeps the tab bar hidden (#2253).
- Setting the wallpaper with hyprpaper 0.8 no longer reports a failure on
  success, and spawned hyprpaper daemons are reaped (#2249).
- A plugin file view no longer throws when its plugin is unregistered while
  it is open (#2250).
- A hovered scrollbar thumb stays clear of a rounded card corner (#2245).

## v0.42.0 — 2026-12-21

### Added

- Tiles view can hide file names (Settings → Appearance → "Show File Names in
  Tiles", or "Toggle File Names in Tiles" in the command palette). Tiles then
  shrink to their thumbnails, names show on hover, and a "Names hidden" pill in
  the status bar brings them back (#2226).
- Right-clicking Recycle Bin in the sidebar offers "Empty Recycle Bin…", and
  the Trash view's background menu offers "Empty Trash…"; both confirm before
  permanently deleting everything in the Trash (#2234).

### Fixed

- A text, CSV, Markdown or code file larger than 512 KB previews its start
  instead of showing "File too large" (#2231).
- Trash records whose file is gone no longer raise an "items could not be
  read" error every time the Trash is opened (#2233).
- Clicking an unmounted drive shows a spinner in its sidebar row and a
  "Mounting…" notice until the drive opens (#2232).
- The Soft Cards and Hairline Ledger layouts become translucent under a window
  material like the Default layout (#2225, part of #2224).

## v0.41.1 — 2026-12-20

### Fixed

- In the video preview, a click on a video that has started playing pauses or
  resumes it; a click enters fullscreen only before playback starts, and a
  double click toggles fullscreen (#2194).
- Scrollbar thumbs clear the rounded corners of cards instead of running into
  them (#2200).
- The Soft Cards segmented control's track is no longer clipped at the top
  (#2187).
- On Windows, folders reached through a POSIX-style path (such as WSL) list
  their children with `/` separators again (#2218).

## v0.41.0 — 2026-12-19

### Added

- Installed plugins can declare `entryLineage` providers in their manifests
  (#2185).
- Plugin artifact services accept video (MP4) outputs alongside PNG, with
  provider options passed through unchanged (#2184, #2190).

### Fixed

- Mounting a drive that fails with the kernel's generic "wrong fs type" error
  now explains the cause: a dirty NTFS volume gets the `chkdsk` / `ntfsfix`
  remedy, and a missing NTFS or exFAT driver names the package to install
  (#2208).
- In fullscreen preview, the mouse wheel scrolls text, markdown and code;
  Ctrl+wheel zooms (#2198).
- Double-clicking a folder or archive preview no longer enters fullscreen
  (#2197).
- Google Drive no longer shows a redundant "gdrive" label in the sidebar
  (#2206).
- The Report Issue dialog drops the reminder paragraph under the diagnostics
  checkboxes (#2207).
- Video previews load from symlinked and hidden folders again (#2195).

### Internal

- Signed self-update installation, slow-load diagnosis, launch arguments,
  directory identity and WSL-routed git status moved into the shared platform
  crate (#2188, #2192, #2204, #2209). Linux Recycle Bin opener fallbacks and
  GitHub avatar fetching gained injectable test seams (#2097, #2202).

## v0.40.0 — 2026-12-14

### Added

- Keybinding overrides are saved to `keybindings.json` in the config folder
  instead of WebView storage, and reload when that file changes. Existing
  overrides move over on first launch (#2176).
- The command palette's recently used commands are kept in the shared history
  store instead of WebView storage (#2178).

### Fixed

- Commit message boxes no longer show a horizontal scrollbar at interface
  zoom levels other than 100% (#2172).

### Internal

- Signal handling and large-listing memory release moved into the shared
  platform crate (#2168, #2170). GitHub pushes no longer deploy the website
  (#2174).

## v0.39.0 — 2026-12-13

### Added

- In the Soft Cards layout, the window tabs form one segmented control: a
  rounded track holding every tab, with the active tab raised (#2137).

### Fixed

- A folder copy starts right away instead of first counting the whole
  folder's size. On a large or slow folder (a network mount, node_modules, a
  photo library) the paste used to sit idle until the count finished. The
  byte total now appears in the progress once it is known (#2160).
- Pressing keys in the file list works again after switching views from the
  command palette (#2144).
- Folder Peek tiles show Git status chips and tinted names. The HTML preview
  and the Git graph's column menu and table lay out correctly under
  interface zoom. AI Columns request a peeked folder's rows once it is opened
  and share agent slots instead of refusing columns past the quota (#2146).
- Very large PNGs preview instead of showing "Cannot preview image" (#2142).
- JPEG thumbnails: lossless JPEGs no longer overrun the decode buffer;
  damaged files no longer cache black thumbnails; large progressive photos
  above about 89 MP decode again (#2139, #2140).
- A folder and a symlink to it both see changes, and a retargeted symlink
  root watches its new target (#2139, #2140).
- The Nix build runs against current nixos-unstable, fixing a blank window
  with newer GPU drivers (#2126).

## v0.38.0 — 2026-12-12

v0.37.6 was prepared but never published; its changes ship in this release.

### Added

- The file picker reuses the Explorer's sidebar, with a one-level Miller
  column and address-bar autocomplete (#2087). It has sidebar and Miller
  column toggles and a List/Details/Tiles view switcher (#2090), starts with
  the Miller column off (#2102), and remembers the sidebar and Miller column
  expand/collapse state (#2103).
- New installs get VS Code's default shortcuts for panel toggles: Ctrl+B
  (sidebar), Ctrl+` (terminal), Ctrl+Shift+G (Source Control), Ctrl+Shift+E
  (Miller columns), Ctrl+K Ctrl+S (keyboard shortcuts), Ctrl+K Ctrl+T (theme)
  and Ctrl+R (open recent). Existing installs keep the shortcuts they had
  (#2104).

### Fixed

- Still AVIF images show in the Preview pane on webviews without an AVIF
  decoder, and large AVIF photos no longer fail to preview; the image keeps
  its rotation, crop and colour space, and the pane shows its resolution
  (#2107).
- Toggling the Preview pane affects only the window it was toggled in
  (#2110).
- The Commit Graph's Date column fits dates that show the year, so the year
  no longer wraps into the next row (#2101).
- The **Confirm before deleting** row in Settings lines up with the other
  rows again (#2111).
- Set as wallpaper works with hyprpaper 0.8 over IPC instead of rewriting
  its config and restarting it (#2088).
- The file picker is no longer clipped when the app is zoomed (#2102).
- Closing a view while a Git pull, fetch or remote-branch delete is still
  running no longer leaves the operation registered forever; it can still be
  cancelled, and its slot is released when it finishes (#2089).
- Saving a setting, plugin storage, a folder's view settings or the
  manually hidden items no longer overwrites a change another window, the
  user or a sync tool made to the same file in the meantime: each save
  merges only the keys or folders it changed (#2093, #2130).
- **Create Symlink** names the link `name - Link.ext`, keeping the
  extension; a link to a file shows its target's icon, and links to folders
  get the link badge too, so a new link no longer looks like a copy (#2127,
  #2128).
- Copying folders shows byte progress while each folder copies, instead of
  jumping from 0% to 100% per folder (#2086, #2106).
- Deleting from an rclone-mounted Google Drive works; it was refused with
  "Deletion staging directory is not a fresh private directory" (#2109).

### Changed

- GitHub pull-request services, the Git avatar cache, Git network task
  ownership, the Recycle Bin launcher and the shared history database path
  moved into the shared, Tauri-free crate, with no other change in behaviour
  (#2089, #2112, #2123).

## v0.37.5 — 2026-12-07

### Fixed

- A mounted Google Drive (rclone or GVfs) now appears under **Cloud &
  Remote** in the sidebar on Linux and macOS, and clicking it opens the
  mount (#2056).
- With row thumbnails on, the new-folder editor in Details and List looks
  like the other rows: same icon size, position and text size (#2054).
- An edit made in the same second as staging that kept the file the same
  size no longer disappears from `git status`, the Git badges and
  `git commit -a` (#2065).
- Accented names sort the same way everywhere in the app, so "Éclair" sorts
  between "eagle" and "Fig" rather than after "zed" (#2073).

### Changed

- More backend services (AI and plugins, terminal, Git, file history and
  recovery, settings and diagnostics) moved into the shared, Tauri-free
  crate, with no change in behaviour (#2036, #2040, #2042, #2043, #2044,
  #2046, #2059, #2068, #2070, #2076, #2079).

## v0.37.4 — 2026-12-05

### Fixed

- Dragging files out of the app works again on Linux with WebKitGTK 2.54.4
  and later, and folders keep highlighting as drop targets on repeated drags
  in the same folder (#2020).
- The Trash shows a trash icon in the address bar instead of a folder icon
  followed by `trash://`, and clicking the icon opens the Trash (#2018).
- The "Drop to pin" badge no longer shifts the Bookmarks list while you drag
  over it (#2019).

### Changed

- Backend file services moved into a shared, Tauri-free crate, with no change
  in behaviour (#2023, #2024, #2029).

## v0.37.3 — 2026-12-04

### Fixed

- Split panes now shrink to fit a small window instead of making the
  workspace scroll: no scrollbar under the panes, and Floating Islands' split
  shadows are no longer cut off (#2005).
- Double-clicking a video in fullscreen preview leaves fullscreen; playback
  ends as it was (#2010).
- Moving a tab to another window can no longer duplicate the tab or lose it
  when the target window is slow to adopt it (#2007).

### Changed

- Folder listings are now built by a new native core that scans straight
  into a compact table, avoiding per-entry allocations on the way to the
  file list (#2007).

## v0.37.2 — 2026-12-02

### Fixed

- User colour themes no longer vanish from a running window when their load
  fails once: they are now served as an ordinary stylesheet that reloads on
  every theme-file change and keeps the current themes if a reload fails
  (#1996).
- Using Tauri Explorer as the FileChooser portal backend no longer stalls
  portal apps for about 25 seconds at login: the backend now owns its D-Bus
  name before GTK starts (#1995).

## v0.37.1 — 2026-12-01

### Changed

- The plugin host's required Svelte version is now defined once and checked
  against the Svelte the app ships, so a dependency update can no longer leave
  plugin compatibility checks on an older release (#1992).

## v0.37.0 — 2026-11-30

### Added

- On Windows, translucent (acrylic) windows with dark themes no longer wash
  out to grey: each surface is painted darker to cancel the grey floor that
  acrylic adds (#1966).
- Release builds can Authenticode-sign the Windows installers through
  SignPath Foundation, once enabled for the repository (#1978).

### Fixed

- A custom theme, and other settings, no longer revert to defaults after a
  reinstall: a settings change made before `settings.json` finished loading
  could overwrite it (#1986).
- Clicking a pane no longer scrolls an overflowing workspace (#1983).
- Every release is marked as the latest on GitHub again, and 1.x installs
  still receive the update bridge (#1972).

## v0.36.0 — 2026-11-29

### Added

- Install a plugin from the command line with
  `tauri-explorer --install-plugin <package>`. While Explorer is open the
  package is queued and installed on the next launch, with a toast showing the
  installed version (#1952).
- Plugins can show unsaved generations in Folder Peek beneath their sources,
  and image-generation jobs estimate their remaining time from the model's
  past runs (#1952).
- A "Reload App" command in the command palette reloads the window and keeps
  its tabs (#1965).
- New tabs and split panes keep the Miller columns of the pane they were
  opened from (#1964).

### Fixed

- The delete confirmation and inline rename belong to their own pane, so a
  hidden tab or a second split pane can no longer swallow shortcuts or cancel
  a rename (#1956, #1960), and a dialog left open in a hidden tab no longer
  blocks input (#1959).
- Light user themes let the window's translucent material show through in
  Floating Islands (#1953).
- Settings explain when a Windows translucency change takes effect (#1950).
- Sidebar section menus open at the pointer when the window is zoomed (#1945).
- Floating Islands split panes no longer show square shadow wedges at their
  corners (#1944).

## v0.35.0 — 2026-11-28

### Added

- Split tabs show a miniature of their pane layout as the tab icon, and the
  active tab's title shows the focused pane's name at full strength while
  dimming the others (#1935).
- One resize handle for every panel: a hairline that grows into an accent bar
  on hover in the Default layout, and a capsule grip in the gutter in Floating
  Islands (#1925).

### Fixed

- A file whose contents change (edited in another app, overwritten or
  re-exported) now shows its new thumbnail in Tiles, List and Details views
  without a restart (#1937).
- Clicking a fullscreen video pauses it instead of minimizing the window
  (#1926).
- The trash is called "Recycle Bin" on Windows (#1919).

## v0.34.0 — 2026-11-27

### Added

- Thematic scrollbars: the thumb is a thin neutral line at rest, an
  accent-tinted bar while the pointer is over its scroller and a full accent
  bar on hover or drag, without reflowing content. Nine themes give their
  scrollbars a signature look, and WebView2 on Windows no longer falls back to
  the native scrollbar in List and Tiles views (#1920).

### Fixed

- On Windows, Acrylic and Mica translucency now stays drawn while a window is
  unfocused instead of turning solid (#1903).

## v0.33.3 — 2026-11-26

### Fixed

- Settings → Plugins no longer keeps showing "could not start" for a plugin
  package after you disable or uninstall it (#1597).

## v0.33.2 — 2026-11-25

### Fixed

- The embedded terminal now passes paths to PowerShell verbatim. Folder sync
  uses `cd -LiteralPath`, and dropped or Alt+T paths are single-quoted, so
  names containing `$`, backticks, `[ ]` or quotes (such as `$Recycle.Bin` or
  `Photos [2024]`) no longer expand or match as wildcards (#1597).

## v0.33.1 — 2026-11-24

### Fixed

- WebM, M4V, FLV, MPEG, M4A, Opus, AAC, M4B and other media files that get a
  thumbnail now also show the media icon, colour and a "Video" or "Audio File"
  type label, not the generic grey icon and "File" label (#1597).

## v0.33.0 — 2026-11-23

### Added

- "Check for Updates" in the command palette runs the update check on demand,
  without waiting for the daily check, and reports when the app is already up
  to date or why the check failed. "Toggle Install Updates Automatically"
  switches automatic updates from the palette (#1901).

## v0.32.0 — 2026-11-22

### Added

- AI Columns: right-click a Details column header, choose "Add AI column…"
  and describe a property ("invoice date"). A read-only folder agent answers
  it for every file in the folder in one job; answers are cached per file and
  can be refreshed or removed from the header menu or the palette (#1886).

### Fixed

- The selected tab carries the accent again in the Floating Islands layout
  (#1891).
- The Report Issue dialog fits small and zoomed windows: its header and
  Submit/Cancel stay on screen and only the form scrolls (#1892).
- Opening the Recycle Bin no longer adds it to the sidebar's Recent section
  (#1893).
- Google Drive for desktop shows in the Windows sidebar again (#1894).

## v0.31.0 — 2026-11-21

### Added

- Compact is now a density setting for every layout instead of a layout of
  its own: Settings → Appearance, or "Toggle Compact Mode" in the palette,
  tightens whichever layout is applied. A saved Compact layout migrates to
  Default with Compact on (#1878).
- Plugins can add items to the Details column-header menu
  (`registerDetailColumnMenuItem`), remove the columns they registered
  (`registerDetailColumns` and `registerCommand` return disposers), and run a
  read-only folder agent through the configured Claude Code or Codex CLI
  (`ctx.agent`) (#1884).
- Homebrew: `brew install --cask xnmp/tap/tauri-explorer` installs the signed
  release again, and every release updates the cask (#1876).

### Changed

- The tab-search caret beside the new-tab button appears only once the tabs
  crowd: when inactive tabs shrink to icons or the strip scrolls (#1881).

### Fixed

- Hairline Ledger sets its chrome in its monospace while file names keep the
  theme's face, and Default and Hairline Ledger draw a rule between the
  sidebar and the file pane again (#1879).

## v0.30.1 — 2026-11-20

### Changed

- Hairline Ledger layout: the active tab now owns the window, as in Default
  and Compact. The active tab is a hole in the paper strip, one square
  hairline runs round it and along the strip's base, and the tab, sidebar,
  toolbar and file list share one surface (#1871).

### Fixed

- Hairline Ledger: sidebar markers for Recent and named folders take the
  folder colour instead of the text colour, and a selected tile is ruled
  with the accent instead of being inverted into a solid block (#1871).

## v0.30.0 — 2026-11-20

### Added

- Git status: a changed file's name now takes its status colour (modified
  amber, added or untracked green, deleted or conflicted red, renamed blue),
  and the status letter sits in a small tinted chip. Ignored files are
  dimmed. This applies in every view mode, and themes can override the
  colours (#1852).
- Git graph: right-click a local branch pill and choose "Create pull
  request…" to open a PR for any local branch, not only the checked-out
  one (#1847).

### Changed

- Default and Compact layouts: the active tab now owns the window. The tab,
  sidebar, toolbar and file list share one surface colour, only the strip
  round the tabs is shaded, and one outline runs round the active tab
  through its curved feet and along the strip's base (#1856, #1858).
- Soft Cards layout: even 6px spacing round the cards, an inset rounded
  selection in every view mode, a lighter backdrop in light themes, thin
  scrollbars, and the terminal and source-control panel drawn as cards
  (#1848, #1854).
- Git graph: the toolbar's Create PR button moved to the branch pill's
  context menu, and the two-commit comparison was removed (#1846, #1847).

### Fixed

- Dialogs and menus opened from a pane, the sidebar or the toolbar now cover
  the title bar and status bar. In Floating Islands the title bar stayed
  sharp over a dialog's dimmed backdrop, and clicking a tab went through it
  and switched tabs; in Default the active tab did the same. A click there
  now only closes the dialog or menu (#1859).

## v0.29.2 — 2026-11-19

### Fixed

- Address bar on Windows: typing a path with backslashes, such as
  `C:\Users\fo`, now shows folder suggestions. A bare drive letter such as
  `D:` suggests that drive's top-level folders (#1597).
- Git graph: the setting that dims merges which only bring a pull request
  up to date with its base branch no longer picks a remote branch that only
  ends with the base's name, such as `origin/release/main` for `main`. It
  could dim the wrong merge (#1597).

## v0.29.1 — 2026-11-19

### Added

- Reports: a bug report can include two opt-in sections, both unticked by
  default and shown in full before sending. "Recent errors" adds the warning
  and error lines Tauri Explorer logged in this session and the previous one,
  with your home folder shown as `~`. "Recent actions" adds the last commands,
  view changes and navigation steps by name only, never folder paths, file
  names or typed text. Crash reports include the recent actions too (#1685,
  #1688).
- Crashes that leave no crash report, such as the app being killed or
  running out of memory, are now noticed on the next launch: the crash
  notice says Tauri Explorer did not exit cleanly last time and offers a
  report. Quitting, closing the last window, updates, logging out and
  shutting down are never reported (#1686).
- Details view on Linux: the Date opened column also shows when a file was
  last opened in another app, from the desktop's recent-files list. Turn this
  off in Settings with "Use OS Recent Files for Date Opened" (#1526).

### Fixed

- Removable drives on Linux: when mounting needs a password but no
  authentication agent is running, the error now says so and how to fix it,
  instead of showing the raw system error (#1660).
- Source control: a failed stage or unstage now shows an error instead of
  failing silently.
- Context menu and settings: shortcut hints now follow your own key bindings,
  and an unbound command shows no hint.
- Quick Open no longer replaces its results with late events from a finished
  search, and a failed search no longer leaves the spinner running.
- The file picker no longer remembers a folder that failed to load as empty.
- Update checks and GitHub requests now give up after a timeout instead of
  waiting forever on a stalled connection (#1827).
- Renaming a file with a non-UTF-8 name in a folder tracked by a provenance
  plugin no longer reports a spurious warning, and on Linux and macOS a file
  name containing a backslash now matches its Git status (#1827).

## v0.29.0 — 2026-11-18

### Added

- Tabs: right-click a tab for Close, Close Others, Close to the Right,
  Duplicate and Reopen Closed Tab. While you drag a tab, the tabs it passes
  move aside to show where it will land. The reorder animates into place,
  and the drag ghost shows the tab's icon (#1749).
- Troubleshooting: `tauri-explorer --diagnostics` prints the version, the
  environment summary, the log folder, the newest crash report and recent
  warnings and errors, then exits without opening a window. Use it when the
  app starts to a blank window or quits straight away (#1687).

### Changed

- Tabs: closing the active tab now activates the tab to its right, as
  browsers do, or the one to its left if it was the last tab (#1749).

## v0.28.0 — 2026-11-18

### Changed

- Versions: Tauri Explorer is alpha software, so releases are now numbered
  on the 0.x line, continuing from 0.28.0 after v1.28.2. Nothing else
  changes in this release. Automatic updates and update notices from v1.28.2
  treat it as newer. Older 1.x copies are offered v1.28.2 first, which then
  moves to this line. On Arch the package carries `epoch=1`, as the RPM
  does, so pacman and rpm upgrade to it; installing the `.deb` by hand with
  `dpkg -i` warns that it is a downgrade, which is expected. GitHub's
  "Latest" badge stays on v1.28.2 so 1.x copies keep finding it; the newest
  release is at the top of the releases page (#1783).

## v1.28.2 — 2026-11-18

### Changed

- Updates: this is the last 1.x release. Tauri Explorer is still alpha, so
  version numbers continue from 0.28.0. This release checks for updates
  through a dedicated update channel and recognises the 0.28 line as newer,
  so automatic updates (AppImage, macOS, Windows) and update notices carry
  on into it. Older 1.x copies are offered this release first, then move to
  the 0.28 line from here (#1783).

## v1.28.1 — 2026-11-18

### Added

- Windows 11: Translucency now works on Windows too. One Translucency
  setting (Settings → Appearance) turns the window material on everywhere:
  vibrancy on macOS, acrylic or Mica on Windows 11. It replaces the separate
  macOS Window Vibrancy and Native Blur toggles, and the Translucency
  Opacity slider applies on both platforms (#1757).

### Changed

- Floating Islands: the active tab now owns the whole window below the tab
  strip. Its surface runs edge to edge under every panel and the status bar,
  with rounded top corners, and tabs run over the sidebar. The only outline
  is the tab plus the surface's top edge. On Windows and Linux the first tab
  keeps its whole curve (#1785).

### Fixed

- macOS 26: Set as Wallpaper applies to every display and Space again
  (#1731).

## v1.28.0 — 2026-11-18

### Added

- macOS: a Translucency Opacity slider (Settings → Appearance, with Window
  Vibrancy and Native Blur on) sets how much of the frosted-glass material
  the Floating Islands panels cover, from see-through to opaque (#1735).

### Changed

- Floating Islands: the active tab owns the window. It joins the panel below
  it through curved feet drawn as one seamless SVG outline, with a light
  shadow around its whole border and a heavier one on the right side. The
  seam follows a tab frame by frame while tabs open, close and switch, and a
  sliding tab never shows a fragment of its title (#1734).

## v1.27.0 — 2026-11-17

### Added

- macOS: the sidebar uses native vibrancy on every window, tinted by the
  active theme (#1733).
- macOS: a new engraved tau app icon on an opaque squircle, so the Dock no
  longer puts it on a white plate (#1732).

### Changed

- macOS: the custom minimize/maximize/close buttons never render, since the
  native traffic lights are always there; the Show Window Controls setting
  is hidden on macOS (#1756).

### Fixed

- Word movement while renaming (Ctrl+Arrow, Option+Arrow on macOS) stops at
  every punctuation character, not only spaces and a few separators, and
  Ctrl/Option+Backspace/Delete delete by the same words (#1746).
- Bound Ctrl/Cmd shortcuts such as Ctrl+T work while a text field (like
  the address bar of a new window) has focus, and on macOS Option
  shortcuts on punctuation keys (such as the split commands) match again
  (#1730).
- macOS: text fields no longer show the autocorrect bubble (#1726).
- Selection, preview and the focus ring stay continuous when Ctrl+T opens a
  new tab (#1729).
- User themes that use `light-dark()` colours work in release builds
  (#1728).
- ResizeObserver loop notices no longer show up as crashes (#1725).
- Launching the AppImage opens the home folder instead of the AppImage
  mount (#1691).

## v1.26.0 — 2026-11-16

### Added

- Signed self-update: supported installs (Windows installers, the macOS app
  and AppImage) download, verify and install updates, then restart on
  request. Toggle it in Settings → Behavior → Install Updates Automatically;
  package-manager, Arch and Nix installs stay notify-only (#1679).
- Crashes are reported through the Report Issue dialog and relay, with the
  crash attached as an opt-in, previewed section; no GitHub account needed
  (#1684).
- Reports, crash files, the log and the About dialog include environment
  details: OS version, webview engine and version, session type and install
  kind (#1683).
- Crowded window tabs compress, and a tab search finds open tabs (#1705).
- New panes open with an anchored reveal animation, and file entries glide
  into their new layout when a pane splits (#1703, #1718).
- Page Up and Page Down move the theme picker's selection five rows (#1716).

### Fixed

- Release crash backtraces keep function names instead of `<unknown>`
  (#1682).
- Opening a pane in a large folder stays responsive during its reveal
  (#1709).
- Drag-and-drop hover, spring peek and drop targets land under the cursor on
  scaled Linux displays (#1704).
- Miller columns stay inline in split panes under Floating Islands instead of
  jumping between islands as focus moves (#1699).

## v1.25.2 — 2026-11-16

### Changed

- The macOS DMG is now signed with a Developer ID and notarized by Apple, so
  it opens like any other downloaded app; the `xattr` quarantine workaround
  is no longer needed (#1671). macOS asks once more for Finder access the
  first time Delete moves files to the Trash, and any Full Disk Access granted
  to an earlier, unsigned version must be granted again.
- The Git Commit Graph is now opt-in: enable it in Settings → Experimental
  (#1675).

### Fixed

- Dragging files into apps that read the drag's HTML first, such as
  Obsidian, inserts the files instead of a `urn:tauri-explorer:drag:…`
  token (Linux, #1656).

## v1.25.1 — 2026-11-15

### Fixed

- Settings → AI → Language models now uses the same dropdowns, text fields,
  switches and buttons as the rest of Settings instead of the platform's
  native widgets, which looked out of place on Linux (#1658).

## v1.25.0 — 2026-11-13

### Added

- Right-click the sidebar Recent heading to choose how many recent locations
  it lists (3, 5, 10, 15 or 20); the choice is the same setting as in the
  Settings dialog (#1661).

### Fixed

- AVIF files get thumbnails in every build, decoded by the same bundled
  decoder the preview pane uses, instead of only builds with the optional
  dav1d feature (#1659).

## v1.24.3 — 2026-11-12

### Fixed

- The terminal matches the active theme: its background is the same surface
  as the file panes, and its ANSI colours follow the theme's status and accent
  colours (black and white stay readable on light themes). In island mode it
  floats on its own island (#1651).

## v1.24.2 — 2026-11-11

### Fixed

- Files whose names are not valid UTF-8 can be listed, opened, renamed,
  copied, moved, deleted and undone exactly, instead of failing or redirecting
  a delete to another file; features not yet migrated refuse such names before
  making any change (#1592).
- Discard runs smudge filter drivers, so Git LFS files are restored as content
  rather than pointer text (#1616).
- Unstage and other index writers no longer drop a concurrent staging command
  (#1617).
- Git status rows match `git status` for intent-to-add, `rm --cached` and
  `status.renames` (#1619).
- Details view headers show hairline separators between columns (#1644).

### Changed

- Miller column listings and tab dragging were restructured for stability
  (#1642).

## v1.24.1 — 2026-11-10

### Fixed

- Save a Copy refuses a destination that is the same file as the source
  (symlink, hard link or `..` spelling) instead of copying it onto itself
  (#1588).
- Folder views keep refreshing under a continuous stream of file changes
  instead of waiting for a quiet period (#1593).
- Moving or copying a symlink into its own target moves the link itself
  (#1594).
- Unreadable, oversized or non-text files in the user theme folder are skipped
  instead of breaking the theme list, which is now sorted (#1595).
- Git unstage and discard treat file names literally rather than as patterns,
  and unstaging matches `git reset` exactly, including case variants (#1589).
- Branch sync never moves a branch checked out, rebasing or bisecting in
  another worktree (#1590).
- Add to .gitignore writes an anchored, escaped pattern and never writes
  through a symlink (#1591).
- A stale Git graph page cursor reloads instead of showing the wrong page
  (#1596).
- Discard never writes through a symlink, shows a working-tree rename as
  separate deleted and untracked rows, refuses to replace a non-empty
  directory, and refuses to remove nested repositories, linked worktrees or
  ignored content (#1604, #1605, #1606, #1615).

## v1.24.0 — 2026-11-10

### Added

- Compact and Soft Cards built-in layout themes (#1548).
- Drag items out of the Trash onto a folder, tab or bookmark to restore them
  there (#1554).
- Google Drive folders show a drive badge on their folder icon (#1551).
- On volumes without a usable trash (such as some Google Drive mounts), Delete
  offers a confirmed permanent delete instead of failing (#1550).

### Changed

- Plugin packages in the Plugins menu use the same row, switch and button
  controls as the rest of Settings (#1529).
- The app icon's tau is filled in, and the Windows icon is no longer enlarged
  (#1553).
- Bulk Rename has been removed (#1562).

### Fixed

- The AI filter always reports what happened (no model, failure, no matches),
  accepts Alt+Enter from AltGr layouts, and times out after 5 s instead of
  hanging (#1522).
- Horizon theme repository folders are no longer painted in its error red
  (#1552).
- A saved GitHub token is now used for user reports; CSV previews with a BOM
  parse their header; office/PDF files are no longer treated as text; Git
  amend keeps the original author (#1562).

## v1.23.0 — 2026-11-08

### Added

- Details view gains a "Date opened" column, backed by an app-owned history of
  files launched from Tauri Explorer; it is hidden by default and sortable
  (#1525).
- The Details Length column is sortable, covering video durations and plugin
  lengths (#1531).
- Special folders keep their folder colour and show their kind as a corner
  badge (#1527).

### Fixed

- Built-in icon shadows are baked into the artwork instead of a per-frame CSS
  filter, speeding up Tiles scrolling in WebKitGTK (#1532).
- Queued plugin installs are applied when profile ownership is acquired after
  startup instead of waiting for another restart (#1528).

## v1.22.0 — 2026-11-06

### Added

- Plugins can register file-type icons and Details columns: plugin icons show
  in every view mode, and plugin columns (with an optional Length value) load
  lazily per rendered row (#1523).

### Fixed

- Plugin file icons no longer slow Tiles scrolling in WebKitGTK (#1530).
- CI's Linux dependency install now times out apt and dpkg reliably (#1520).

## v1.21.0 — 2026-11-05

### Added

- AI filter: press Alt+Enter in the Ctrl+F filter box to ask the configured
  language model which entries of the current folder match the query (#1506).
- The pane filter now applies inside Folder Peek: peeked levels are filtered,
  and folders with a match a bounded depth below them stay visible (#1510).
- Peeked folder listings are remembered, so re-opening a peek paints at once
  while its first read revalidates (#1509).

### Fixed

- Pasting onto Google Drive and other GVfs mounts no longer fails when the
  mount rejects permission changes (#1507).
- Deleting from Google Drive and other GVfs locations now works (#1508).

## v1.20.0 — 2026-11-03

### Added

- Special folder icons now also appear in Miller columns, the sidebar
  (bookmarks and Quick Access), the window tab bar and the navigation history
  menu, drawn in the active icon pack's style (#1499).

### Fixed

- Dependabot keeps `zip` major-version bumps out of the routine Cargo group so
  its feature rename cannot break the grouped update (#1497).

## v1.19.0 — 2026-11-02

### Added

- Common folder names (src, lib, tests, docs, node_modules, .git, .github,
  .vscode, config, scripts, assets, images, public, dist/build, packages,
  styles, Music, Videos, Downloads and more) show special folder icons drawn
  in the active icon pack's own style, in every view mode (#1491).

### Changed

- Repository folders are tinted in the Git colour and carry a branch glyph
  drawn in each icon pack's idiom (a flat knock-out on Material and Classic,
  a stroked outline on Minimal and Catppuccin) instead of the diamond plate
  (#1490).

### Fixed

- The Linux-only launch-path resolver and its test are compiled only on Linux,
  fixing the Windows Rust test failure (#1488).

## v1.18.0 — 2026-11-01

### Added

- `tauri-explorer --new-tab PATH` opens PATH as a new tab in the running
  instance's most recently focused window and focuses it, instead of opening
  a new window (Linux; without a running instance it opens a window as
  before). Launch flags may now appear before or after the path (#1478).
- `arch_install.sh` installs the latest release through pacman by default,
  repackaging the release .deb after verifying GitHub's digest; `--source`
  keeps the source build (#1473).

### Changed

- Repository folders show a theme-coloured Git emblem centred on the folder
  instead of a corner badge, so it no longer collides with the Tiles peek
  caret (#1477).

### Fixed

- `arch_install.sh` asks for sudo before any release work, so it no longer
  stalls on a password prompt partway through (#1475).
- Dependabot npm (now bun) and cargo dependency updates run again (#1479).

## v1.17.0 — 2026-10-31

### Added

- Settings → Issue Reports accepts an optional GitHub personal access token.
  With one saved, text-only Report Issue submissions are filed directly as the
  token's user; the token is kept in the OS credential store and never shown
  again. Reports with attachments, and reports without a token, still go
  through the anonymous relay, and the dialog says which identity will file
  the issue (#1455).
- An optional "Thumbnails in Details and List" setting (Settings → Appearance,
  or the command palette) shows a 48px image/video thumbnail in place of each
  row's icon in Details and List views; folders and other files show a larger
  icon. Off by default (#1465).

## v1.16.0 — 2026-10-30

### Added

- With Show traces on, a lineage provider can label each edit with its prompt.
  Details gains an optional Prompt column (hideable, resizable and sortable),
  edits under a parent show their prompt (or short title) instead of the
  filename, and the name filter also matches prompt text. Rename still edits
  the filename (#1449).
- When another process holds the plugin profile, the refusal now names it: its
  executable, PID and since when it has owned the profile (Linux and macOS;
  Windows keeps the generic message) (#1433).

### Fixed

- With Folder Peek carets turned off, images whose edits Show traces groups
  under them get an expand/collapse button at the end of the row, so their
  edits can be opened with the mouse again; clicking the row still selects and
  previews the image (#1448).
- Revealing a file right after entering a folder, while its lineage was still
  loading, no longer hides the file under a closed parent: its lineage opens
  and it stays selected (#1443).

### Housekeeping

- Windows native smoke CI no longer times out on a cold Rust cache: the job
  cap is 75 minutes and each Windows compile step has its own bound (#1447).
- The startup bundle cap is raised by 512 bytes for this release's eager
  additions, with the measurement noted (#1456).
- Linux native smoke CI no longer fails after a fully passing suite when the
  document portal's mount outlives the test session (#1463).
- The plugin-owner record from #1433 compiles on macOS again, restoring the
  macOS builds, and its lease tests follow Windows' locking rules (#1460,
  #1461, #1462).

## v1.15.1 — 2026-10-28

### Fixed

- On macOS, Set as Wallpaper now changes every display, and every Space where
  macOS allows it, returning the desktop to "Show on all Spaces". If a Space or
  display could not be changed, the notification says so (#1441).

### Housekeeping

- `arch_install.sh --build-only` builds the Arch package ahead of time without
  sudo, and `--install-only` installs that build in seconds, warning when the
  checkout has changed since the build (#1439).

## v1.15.0 — 2026-10-28

### Added

- PgUp/PgDn move the highlighted row by 10 in Quick Open and the command
  palette, stopping at the first and last rows (#1419).
- The video preview has a speaker button beside Play: click to mute or unmute
  (the previous level is kept), and hover or focus opens an upright volume
  slider above it. The mouse wheel steps the volume by 5% (#1425).

### Changed

- Large folders open 30–37% faster: listings are sent to the window in a compact
  binary format, freed off the reply path and sorted in parallel. A 500,000-entry
  folder opens in about 0.9 s instead of 1.4 s (#1417).
- Large folders use much less memory: the app releases a 500,000-entry listing's
  memory after you leave it (about 35 MB retained instead of 750 MB), and keeps
  it to about 150 MB while it is open (#1416, #1417).
- Markdown previews render progressively and only for the latest selection, so
  moving through a folder of long documents no longer lags (#1418).

### Fixed

- The FileChooser portal backend now exits after a minute idle, or as soon as it
  is idle after an update replaces its binary, and a second backend no longer
  lingers beside the first (#1427).

## v1.14.0 — 2026-10-27

### Added

- Layout themes: choose Default, Floating Islands or Hairline Ledger, or drop
  your own CSS layouts into `<config>/layouts/*.css` (#1306).
- Markdown previews render LaTeX math with KaTeX (#1393).
- The command palette matches common synonyms, so "trash" or "erase" finds Delete,
  "unpin" finds Remove Bookmark, and so on (#1247).
- Measured folder-load and navigation numbers with reproducible fixtures, in
  `docs/performance.md` (#983).

### Fixed

- An open command palette updates when Git targets arrive late, and highlights
  match by command ID (#1236).
- Quick Open's recursive walk runs on its own thread pool, so a busy pool can no
  longer stall it, and incomplete walks are never cached (#1404).
- The startup frame sampler no longer forces a WebKit ResizeObserver loop
  (#1384).

### Changed

- Large components (Git Graph, SCM sidebar, preview pane, settings) are split
  into smaller modules with no behaviour change (#1372).
- CI runs fewer, better-targeted jobs: specs are selected from a coverage impact
  map, browser shards share one frontend build, and apt dependencies are cached
  (#1123, #1367, #1368, #1371, #1381).

## v1.13.3 — 2026-10-23

### Added

- HTML previews fit wide documents to the pane by default, showing a
  desktop-width page in full. Zoom out/in, Fit, 100% and fullscreen controls sit
  above the preview, and the chosen zoom survives reloads of the same file. The
  document stays sandboxed (#1352).

### Fixed

- Selected rows show only the accent edge again on every platform. The full
  border seen on macOS was the keyboard focus ring, which clicked rows inherited
  after keyboard navigation; #1334's full selection border is reverted (#1351).
- Zooming an HTML preview scales the page as laid out instead of reflowing it
  at a narrower width, and wide zoomed pages scroll horizontally around their
  visible centre instead of leaving stuck scrollbars (#1361).

### Changed

- List peeks open in place: clicking a folder always opens its compact card at
  its own row, shrinking to fit near the bottom of a column instead of jumping
  to the next one. "+N more" spills the folder's rows into the rest of that
  column and the next, then a final "+N more" shows them all. The folder's
  header never moves, and Less or closing returns to the compact card (#1360,
  #1365).
- In Details view the folder peek Open control sits at the right end of the Name
  column without a caret, following column resizes; long names truncate before
  it (#1359).

## v1.13.2 — 2026-10-22

### Added

- HTML files render in the preview pane instead of showing their source. The
  page runs in a sandboxed frame: scripts and remote resources are blocked,
  while inline styles and embedded images still display (#1332).

### Changed

- With peek carets hidden, the hovered Open action in List view sits at the far
  right of the folder row again (#1328).

### Fixed

- List folder peeks show the outer folder's lineage guide alongside nested
  guides, matching Details view (#1330).
- Selected rows on Linux (WebKitGTK) show the full accent border on all four
  sides, as on macOS, instead of only an underline (#1334).
- A fully expanded List peek keeps a reachable "Less" control that restores the
  scrollable column (#1329).

## v1.13.1 — 2026-10-19

### Changed

- List peek “+N more” first fills a scrollable column for large groups; click
  it again to flow all children across columns. “Less” returns to the scrollable
  column, preserving nested folders and keyboard navigation (#1324).
- With peek carets hidden, the hovered Open action sits immediately beside
  the folder title in Details and List (#1325).

### Fixed

- Dragging onto files or empty rows inside an open peek targets that peek's
  folder in Details, List and Tiles; nested files target their immediate
  parent, and the peek stays open after the move (#1323).
- Image preview pixel counts describe the original image rather than its
  smaller display rendition (#1299).
- Plain text and extensionless prose retain ordinary text colours (#1244).
- Markdown code, tables and headings follow the configured preview font size
  consistently with text and source-code previews (#1245).

## v1.13.0 — 2026-10-19

Folder Peek lets you browse folders inline in Details, List and Tiles, with
spring-loaded expansion while dragging. This release also adds selectable icon
themes and fixes repeated peek notices, restored-tab expansion and legacy
sidebar shortcuts.

### Added

- Folder Peek in Details, List and Tiles, including nested folder expansion,
  scrollable List groups, resizable Tiles panels and keyboard navigation
  (#1238, #1240, #1241, #1243, #1258, #1265, #1266).
- Optional peek carets: with carets hidden, click a folder to expand it and
  use Open / Enter to navigate into it (#1248, #1250, #1298, #1300).
- Hover a folder in caretless Details or List to reveal an Open button for
  navigating into it (#1316).
- Spring-loaded folder peeks while dragging, with safe drop routing and
  cleanup when a drag ends or is cancelled (#1242, #1268, #1269, #1282, #1287).
- Selectable Material, Classic, Minimal and Catppuccin icon themes (#1246).

### Changed

- Page Up and Page Down move the file-list selection by ten lines
  (#1295, #1297).
- List peek groups use indentation and guide lines without surrounding
  bounding boxes (#1311).
- Caret-less double-click advice appears at most once per minute per window
  (#1307).

### Fixed

- Reopening a closed tab or split pane restores its own peek expansion;
  fresh tabs stay independent and expansion remains session-only (#1308).
- An obsolete saved Files Sidebar binding no longer steals Alt+M T from
  Terminal after the sidebar is rebound. The sidebar default remains
  Alt+M B, and custom bindings are preserved (#1309, #1310).
- Tiles peek panels align selected folder tabs and tile sizing, with
  measurable selected-state contrast (#1294, #1296, #1304, #1305).
- Thumbnail cache invalidation and rename use the correct cache keys
  (#1267, #1276).
- The Command Palette discovers plugin commands registered while it is open
  (#1270, #1271).
- Git graph merge-base jumps cancel pending path-filter reloads, and native
  Git watcher readiness handles normalized paths (#1281, #1286, #1254, #1256).

## v1.12.2 — 2026-10-17

Hotfix for Linux file drags that failed to move files into folders. Cancelling
a drag with Escape also no longer blocks the next drag. Trash gains permanent
deletion with confirmation, and Recycle Bin is easier to reach from search.

### Added

- Permanently delete Trash items from the context menu, Delete or Shift+Delete,
  always with confirmation and checks that the exact listed item is deleted
  (#1216, #1218).
- Open Recycle Bin from the Command Palette. Quick Open includes it when it
  appears in your visited-location history (#1216, #1218).

### Changed

- The application icon fills the opening to the right of the tau, making the
  complete letter visible inside the jade folder (#1231, #1232).
- Default shortcuts for Toggle Sidebar and Toggle Terminal are now Alt+M B
  and Alt+M T. Custom bindings are preserved (#1216, #1218).
- Required Linux native tests exercise real file moves in Details, List, Tiles
  and Miller columns, modifier-controlled copies, and Escape followed by a new
  drag. Filesystem outcomes and a deliberate transport-failure control prevent
  simulated drag events alone from passing the gate (#1226, #1227).

### Fixed

- Linux in-app file drags use WebKit's original native drag source and complete
  receiver negotiation, restoring moves into folders (#1217, #1218).
- Completed Linux drag contexts are released so cancelling a drag with Escape
  does not leave an invisible input window blocking the next gesture (#1227).

## v1.12.1 — 2026-10-16

Trash and Recycle Bin now open inside Tauri Explorer, with original locations
and restore actions. Switching between recent tabs preserves their file lists
and scroll positions, and keyboard navigation and drag selection do less work.
This release also fixes silent Linux video previews, adds fullscreen PDF page
shortcuts, and improves clipboard and drag-and-drop reliability.

### Added

- An in-app Trash / Recycle Bin location with Details, List and Tiles views,
  original locations, deletion dates and Restore. Restore refuses occupied
  destinations and missing original folders. On macOS, restore is available
  for items Tauri Explorer trashed and recorded; other items can be managed
  through Open in System File Manager (#863, #1183).
- Left and Right arrows change pages in fullscreen PDF previews, while open
  dialogs retain ownership of their keyboard input (#1010, #1186).

### Changed

- Recently active tabs keep their file lists mounted, preserving scroll
  positions and avoiding a rebuild when switching back (#1173, #1193).
- Git Graph classifies merged, stale and squash-merged branches against the
  configured trunk instead of assuming a single merge style (#1081, #1185).
- CI selects affected tests on pull requests, runs the full suites on dev
  pushes, and reuses verified passing results for unchanged inputs (#1133,
  #1175, #1176, #1196, #1201, #1204).

### Fixed

- Linux video previews play supported audio through a synchronized companion
  stream when the preview video has no native audio track (#1171, #1190).
- Keyboard shortcuts check availability only for matching prefixes, avoiding
  repeated full-directory scans during navigation (#1174, #1191).
- Drag selection holds the previous preview until release, avoiding expensive
  image and plugin preview loads during the drag (#1169, #1192).
- Wayland Cut verifies a unique clipboard-write token rather than matching
  file-list bytes, so an external Copy of the same files cannot authorize a
  move (#927, #1184).
- Native file drags on GNOME retain the intended Copy or Move action when
  source focus returns (#1100, #1187).
- Windows clipboard probes have bounded waits and preserve timeout errors;
  native tests read file-drop paths without the stalled Shell cmdlet (#1188,
  #1189, #1194, #1195, #1202, #1203).
- Windows directory identity checks fall back for information classes FAT32
  does not support (#793, #1181).
- Windows Recycle Bin listings preserve exact original filenames, including
  extensions hidden by Explorer settings (#1208, #1210).
- Report Issue preserves attachment rejection details, including video size
  limits, instead of replacing them with a generic submission error (#1170,
  #1197).
- Plugin process execution no longer infers operation custody from an
  unrelated operation; spool access follows explicit ownership (#1172, #1177).
- Unix-only child-environment tests no longer break Windows builds (#1179,
  #1178, #1180).

## v1.12.0 — 2026-10-15

This update adds plugin SDK 3 with shared AI services: installed plugins use
one set of AI connections owned by Tauri Explorer, and the app keeps their
work safe across crashes, upgrades and removal. Plugins can also open dialogs
over a single pane and accept dropped files. Preview loads large images much
faster and shows their resolution, and full screen behaves better. On Linux,
scrolling and menus are smoother again and a crashed renderer reloads the
window. It pairs with TraceExplorer v0.3.0, which requires this version.

### Added

- Plugin SDK 3 with shared AI services. Tauri Explorer now owns the text and
  image generation connections (OpenAI-compatible endpoints, Codex CLI and
  Claude Code), and plugins declare and use services such as
  `image-generation` instead of each keeping its own credentials. Every AI
  operation is recorded durably. A crash never reruns paid work, and
  disabling, removing or upgrading a plugin never strands work it started.
  Interrupted operations settle on their own without asking you. SDK 1 and
  SDK 2 plugins keep working unchanged (#1048, #1052, #1063, #1072, #1073,
  #1103).
- Finished image jobs show their cost and a Show image action in the progress
  dialog, the Jobs panel and the completion notification. Time estimates are
  kept separately for each provider, model, size and set of inputs, and a job
  that runs long says so instead of sitting at 100% (#1086, #1109).
- New plugin capabilities, each feature-detectable: dialogs scoped to one pane
  that leave the other panes usable (`paneDialogs`); drop targets for files
  from panes or other apps (`fileDropTargets`); a single Tiles-view cell for
  plugin-owned grids (`fileTile`); the combined selection across panes
  (`combinedSelection`); selection updates that keep the range anchor
  (`selectionAnchor`); a "pending" file-view eligibility that briefly holds
  the pane's first paint instead of flashing the listing
  (`fileViewEligibilityPending`); and opening the image editor directly in a
  plugin's own tool (#1050, #1089, #1091, #1098, #1112, #1115).
- Ctrl-clicking a file in another pane adds it to the selection without
  moving focus or clearing the other panes (#1089).
- Preview info and a new Details view Resolution column show image
  dimensions, and a new Length column shows video durations (#995, #1065,
  #1117, #1144).
- When a video can't be played, Preview names its codec and offers Download
  (#1140).
- Git Graph can create, merge and approve pull requests through `gh`, and can
  jump to the fork point of two branches. A new "Git: Open Issues in Browser"
  command opens the repository's GitHub issues (#1055, #1088, #1090, #1122).
- An About command shows the running app version (#999).
- "Show hidden files" in the file list's right-click menu (#1116, #1126).
- Report Issue accepts short MP4, WebM and MOV clips (#1074).

### Changed

- Preview shows a display-sized, cached copy of large images and loads full
  resolution only for full screen or zoom, so stepping through big photos is
  much faster. Going back to an image Preview has already shown no longer
  reloads it (#1014, #1054, #1067, #1129).
- In Preview, only a click on the picture itself enters full screen, and
  clicking a video toggles full screen. Text reached in full screen keeps its
  docked size and zooms with the mouse wheel (#1039, #1070, #1127, #1128).
- Linux keeps WebKitGTK compositing on instead of turning it off everywhere,
  which makes scrolling, drag selection and menus much smoother and stops
  secondary windows turning white on NVIDIA. Machines without a GPU still use
  CPU painting (#1057, #1060, #1077).
- Context menus and dialogs open with a reveal that never flashes the content
  underneath (#1062, #1066, #1080, #1085, #1087).

### Fixed

- Linux reloads the window after the WebKitGTK renderer crashes, as macOS
  does, instead of leaving it blank. On WebKitGTK 2.52 the JavaScriptCore
  setting behind most of those crashes is turned off (#1026, #1136, #1145).
- WebKitGTK renderer settings the app makes no longer leak into the terminal
  or the apps it launches (#1079, #1141).
- Leaving full screen Preview no longer paints a stale frame or resizes the
  hidden panes behind it (#1061, #1075, #1125, #1153).
- Drag selection in folders of thousands of large pictures keeps up with the
  pointer (#1149).
- Folders no longer stay Loading for up to 30 seconds after a cancelled Quick
  Open search (#1157).
- Copy and Cut stay consistent across windows, even after closing the window
  they came from (#1155).
- Drops onto Quick Access and plugin drop targets are no longer lost when a
  drag ends in an unusual order (#1095, #1158, #1159).
- Quick Open and Preview's Stage/Discard actions respect a dialog open over a
  pane (#1094, #1096, #1099, #1130, #1142, #1156).
- No more false "crashed last time" notice on every startup (#1056, #1068).
- Context menus and the Details column menu open at the pointer under
  interface zoom (#1053, #1084, #1119).
- The docked Preview image no longer shrinks when plugin info is long (#1120,
  #1121).
- A finished AI job's elapsed time stops counting (#1076).
- Back and Forward tooltips show the shortcuts actually bound (#997).
- Symlinked folder icons match real folders at the small tile size (#1064).
- Config file watches survive retargeting a symlink to a nested folder
  (#1001).
- File Recovery (opt-in on Linux): an edited destination no longer leaves a
  move record stuck, and an unresolved record no longer blocks unrelated
  writes (#794, #1154, #1163).

## v1.11.6 — 2026-10-10

Hotfix for folder loads that could stall for a minute after Quick Open searched
a large folder such as the home directory.

### Fixed

- Recursive search-cache watcher registration, cleanup and recovery now run
  independently of folder navigation. A slow, unreadable or over-capacity search
  tree no longer holds the shared watcher lock needed by other panes and windows.
  Cache coverage is revoked immediately on the final folder-watch release, and
  late registration cannot revive an old cache after release/reacquire (#1028).
- The Preview pane virtualizes huge folder listings instead of rendering every
  entry at once (#1040).
- Generated image themes solve text contrast for WCAG AA (#791).
- Create Theme from Image appears in the shared AI submenu (#1041).
- Plugin profile ownership is released even when descendants inherit process
  descriptors (#1037).

## v1.11.5 — 2026-10-09

This update lets an image a plugin shows in Preview, such as an unsaved
TraceExplorer image, go full screen like any image file. Plugin views can now
follow the folder's tile size, and failed plugin jobs offer Retry right in
the Image generation panel. It pairs with TraceExplorer v0.2.2.

### Added

- Plugin file views can match the folder's tile size (capability
  `tileSize`): the pane handle's `tileSize` gives the size the Tiles view
  would use there (the folder's own size from Tile View: Set Size or the
  context menu's Icon Size, else the global setting) and updates when either
  changes, and `ui/file-tiles` accepts that size through an optional `size`
  prop. Without it, file tiles in a plugin file view follow that folder's
  size too, so plugins built before this also follow Tile View: Set Size;
  elsewhere they keep following the global setting. A malformed per-folder
  size now falls back to the global setting rather than Medium (#1029).
- Failed plugin jobs can offer Retry right on their entry in Background
  Operations (the Image generation panel) and the Background Jobs panel, so
  an AI image edit that fails (for example when the model replies with a
  refusal instead of an image) is one click to try again. Plugins opt in by
  passing `retry` when they register the job (capability `jobRetry`); the
  failed entry is replaced by the new job and focus moves to it, or the
  entry keeps the reason the retry could not start, which is also shown as
  a notification. An entry cannot be dismissed while its retry is starting,
  and a disabled or removed plugin's jobs no longer offer Retry (#1031).

### Changed

- Tile View: Set Size keeps a plugin file view that is showing, which now
  follows the new size, instead of switching the pane to Tiles; from a
  built-in view it still switches to Tiles (#1029).

### Fixed

- An image shown in Preview by a plugin, such as an unsaved TraceExplorer
  image that exists only in a temp folder, can now be viewed full screen like
  any image file: double-click the Preview pane or click the image, zoom with
  +/-, 0 or the mouse wheel, drag or use the arrow keys to pan, and press Esc
  to leave. Full screen shows the image at its full resolution rather than
  the Preview thumbnail. Plugin Preview-info sections are now hidden in full
  screen too, for files as well as plugin images (#1033).

## v1.11.4 — 2026-10-09

This update records why a folder takes more than 5 seconds to load, so you
can send that with a bug report, and keeps the Preview image steady when
moving between images. It also lets plugin Preview sections line up with the
built-in info rows. It pairs with TraceExplorer v0.2.1.

### Added

- When a folder takes more than 5 seconds to load, Tauri Explorer now records
  why while the load is still stuck: which step was waiting (queued behind
  another listing, file-watcher setup, reading the directory, per-entry
  metadata, sorting, and so on), entries read so far, any entry whose
  metadata read is hanging, time spent encoding or delivering a very large
  listing, and the folder's filesystem type (for example an sshfs, rclone or
  NFS mount, also when reached through a symlink). Records are kept in the
  `slow-loads` folder inside the logs folder, and Report Issue offers to
  attach those from the last 24 hours to a bug report, showing exactly what
  will be sent; they include folder paths but no file names, and can be
  excluded (#1022, #1023).

### Fixed

- Preview no longer blanks the image for a frame or more when the selection
  moves from one image to another: the previous image stays until the next
  one is decoded (with a spinner over it if that takes a while), so the pane
  does not flash or re-lay out. Plugin Preview-info sections can now line up
  with the host's info rows in every dock through `--preview-info-inset`
  (#1024).

## v1.11.3 — 2026-10-08

This update adds installable plugins with a revamped plugin SDK, AI image
editing with provenance tracking, video playback in Preview, and a new app
icon. It also adds Open With on Linux, native Cut on every platform, and a
Linux install that no longer leaves older per-user copies shadowing the
package.

### Added

- Plugin SDK 2: plugins can contribute a main file view that replaces a pane's
  listing (chosen from the view options or a plugin command, remembered per
  pane, and falling back to the built-in view where it does not apply),
  Preview-info sections, and pane-scoped Preview targets for non-file
  subjects such as unsaved images. SDK 1 plugins keep working unchanged.
- Plugin workers created from blob URLs are permitted (`worker-src blob:`).
- Plugins can show files as Tiles-view tiles in their own sections through
  the SDK module `ui/file-tiles` (capability `fileTiles`): the same tile
  look, thumbnails, names and tile-size setting as the built-in Tiles view,
  with selection, opening and the context menu left to the plugin (#1018).
- Plugins can be installed as `.teplugin` packages from the Plugins dialog
  and the command palette (Install Plugin…), then disabled or removed without
  deleting their outputs or history. Plugins can add inspectors beside the
  active pane, and inspectors can be resized horizontally or vertically
  with sizes remembered and keyboard controls (#978, #996, #998, #1013).
- TraceExplorer now ships as a separate installable plugin rather than being
  built into the app. It records image provenance (crops, replacements and
  AI edits) and shows it as a read-only graph of images and the operations
  between them, with details for each node (#979, #986, #996).
- AI image editing through the TraceExplorer plugin: generate images into a
  folder or edit up to eight selected images using a Codex sign-in or an
  OpenAI API key. Ctrl+E opens AI edit and Ctrl+Enter submits; Codex, 2K
  resolution and keeping the aspect ratio are the defaults. AI editing opens
  directly in its tool, separate from Crop Image…, and generation shows
  elapsed time and estimated progress in Background Operations (#979, #986,
  #991, #1013).
- A Codex executable path setting, and Codex is found when Explorer is
  launched from the desktop with a different PATH than your terminal (#990).
- Crop Image… in the command palette and the Preview, with format-preserving
  saves (#681, #963, #991).
- Local videos play in the Preview pane with play/pause, seeking, volume and
  fullscreen, and video thumbnails carry a play badge so they are not
  mistaken for images (#823, #953, #971).
- Open With on Linux: a context-menu action opens the selected file with an
  installed application without changing the default association (#822,
  #958).
- Keyboard Shortcuts has its own dialog, separate from Settings, and the
  palette offers both. Plugins likewise has its own searchable dialog
  (#758, #954, #1002).
- PDF preview has centered zoom, hand-tool navigation and a more compact
  layout (#728, #729, #730).
- Git graph shows author avatars, with Gravatar lookup available as an
  opt-in setting (#725).
- Cut works on Wayland, Windows and macOS as well as X11, verifying native
  clipboard ownership before moving a file (#877, #923).
- New jade tau-aperture app icon (#1012).

### Changed

- Linux file pickers opened through portals are parented to the requesting
  window and stay above it. You can type to select matching entries, press
  Enter to open folders, use Ctrl+F to filter the current column, and use
  Ctrl+P to search recent files and frequent folders (#1008).
- On Arch, setup can install the latest TraceExplorer plugin package, with
  `--plugin-path` or `TRACE_EXPLORER_PLUGIN_PATH` to choose another (#998).
- The Arch install script skips frontend rebuilds when nothing changed,
  authenticates before building, and builds in isolated staging (#981, #988,
  #989).
- Updated Rust, Tauri and frontend dependencies (#720, #846).

### Fixed

- With Preview docked at the bottom or top, a plugin's Preview-info section
  takes the height it needs instead of scrolling inside a clipped box, and
  the image follows it directly without a gap. Plugin Preview targets (such
  as unsaved images) get the same docked layout as files (#1018).
- The Arch package is now the only install. After installing it, the setup
  script moves aside per-user launcher, desktop-entry and portal overrides
  that shadowed the package (kept under
  `~/.local/state/tauri-explorer/retired-overrides/`), warns if
  `tauri-explorer` still resolves outside `/usr/bin`, and reports any running
  old instance that would keep launching the previous build (#1016).
- Opening or switching tabs no longer puts the address bar back into editing
  (#1006, #1009).
- The address bar stays visible when a single pane is shorter than the
  minimum pane height (#1004, #1005).
- Highlighted code in Preview uses the configured preview font (#1002).
- Minimum-size video docks and their error messages stay usable (#973).
- Workspaces no longer show needless scrollbars at fractional zoom (#977).
- The crop editor is more polished and opens faster (#982, #984).
- Pasting clipboard images shows progress immediately (#722, #961).
- Marquee selection stays aligned with scaled and virtualized lists
  (#756, #853, #959).
- Dismissed Recent locations are down-ranked without erasing history (#754,
  #956).
- Custom shortcuts record and run complete key chords (#759, #955).
- HTML files use a web-document icon instead of the HTML5 shield (#821,
  #950).
- The Google Drive sidebar shortcut no longer reappears on every refresh
  (#731, #952).
- Empty-folder markers are cleared after moves (#678).
- A Cut is claimed before moving, so only one paste moves it (#871, #908).
- On Windows, Paste no longer waits behind PowerShell (#912, #945).
- A terminated macOS web view is reloaded (#942, #944).
- Settings no longer deadlock when the configuration watcher hands over
  (#913, #935).
- Plugin event, provider and activation failures name the plugin that caused
  them (#890, #906).

## v1.11.2 — 2026-09-30

### Fixed

- Reopening Report Issue while a report is still submitting keeps Submit
  disabled, preventing duplicate reports (#851).
- A completed report preserves newer draft edits. Image retries use the
  current in-memory selection, including images removed or replaced after a
  failure. Text survives application restarts; image drafts last until the
  window closes (#851).

## v1.11.1 — 2026-09-30

This update prepares a small alpha tester cohort with safer file actions and
more reliable feedback. Qualify the downloaded installer on each invited
platform before sending invitations.

### Fixed

- File clipboard writes now follow one process-wide order across windows. On
  X11, Cut verifies native clipboard ownership before moving a file; an
  external Copy of the same path remains a Copy (#835).
- Enter on a complete address-bar path navigates to that directory instead of
  its first child (#711).
- Embedded terminal paste uses the native clipboard fallback when WebKit
  denies browser clipboard access, and paste bytes stay ordered with other
  terminal input (#732).
- Embedded zsh history respects the selected `HISTFILE` through startup-file
  initialization (#784).
- The Linux Trash shortcut opens the file manager's native Trash view even
  when the default directory handler is a terminal (#723, #733, #757).
- In-app report text is saved before submission, remains available after a
  definite failure, and avoids prompting a duplicate after an uncertain
  response. Reports with images use the same relay path as text reports.
- The showcase's download fallback opens the releases page when the GitHub
  release API is unavailable.

### Release limits

- File Cut is available only on X11 until native clipboard ownership can be
  verified on Wayland, Windows, and macOS. File Copy remains available.
- Display-scale-specific marquee selection on Linux (#756) and platform
  acceptance beyond the qualified first cohort remain separate follow-ups.

## v1.11.0 — 2026-09-29

File operations have clearer ownership and recovery behavior, and keyboard and
preview layouts work more consistently across window sizes and platforms.

### Improved

- **Copy and paste use one ordered copy session.** Per-item conflict decisions,
  cancellation, progress, and one Undo follow the confirmed completed prefix
  rather than a second legacy copy path (#776, #802).
- **File Recovery handles more interrupted moves safely on Linux.** Retirement
  refuses mount boundaries and retains retryable records when a retained root
  cannot be inspected or removed (#760).
- **Keyboard traversal has a visible focus path** through the main regions in
  Details, List, and Tiles; the selected file row also keeps DOM focus when
  pointer drag acquisition suppresses native focus (#797, #800).
- **Tested preview layouts contain long filenames, metadata, and controls**
  across narrow docks, zoom levels, and fullscreen states (#792).
- **Terminal input reaches terminal-hosted applications in order**, including
  the core navigation chords that Explorer owns (#709).
- **Focus and theme contrast are clearer** in the tested light and dark
  themes (#785).

### Fixed

- Copy followed immediately by Paste in the same Windows window no longer
  waits for the operating-system clipboard mirror to finish (#715).
- Closing many child windows on Linux releases their WebKit views instead of
  retaining shared-memory descriptors until the main window stops responding
  (#817).
- **Windows case and separator variants of a directory share one listing and
  watcher identity.** A pane continues refreshing after navigation through a
  variant spelling (#799).
- Atomic installation of the zsh integration shim avoids concurrent startup
  races (#780).
- A failing plugin command reports its own error without disabling an unrelated
  active plugin (#782).
- Symlinked recovery artifact roots are rejected before they can claim an
  unrelated destination (#788).

### Qualification

- Native recovery cases run in a dedicated gated Linux CI job. macOS runner
  contracts cover real PTY lifecycle and case-only filesystem rename (#774,
  #798). A hosted Windows bounded soak completed one deterministic cycle, and
  the Mac2 native UI pilot exercised child listing and parent navigation on
  merged changes (#809, #825). A pinned Linux qualification build completed a
  four-hour native soak with 2,510 cycles and bounded late resource growth
  (#817).
- The final `dev` product source at `de35c97b` passed type, unit, performance,
  Rust, load, and all-view browser gates (2,372 browser cases passed, 36
  skipped). Exact-commit hosted recovery passed 19 gated cases; full native
  smoke passed 76 Windows cases with 36 skips and 97 Linux cases with 18 skips.
  Mac2 UI, platform Rust, and CI passed, following five consecutive full
  post-fix Windows `dev` smoke runs. Virtual-Mac startup measurements do not
  qualify the physical-Mac half-bounce target.

### Release limits

- Durable copy and move recovery remain opt-in Linux build features. Durable
  recovery admission adapters on Windows and macOS are not implemented.
- Physical-Mac startup against the hardware half-bounce target remains
  unqualified.
- UNC server/share case folding is outside the qualified Windows directory
  identity scope.

## v1.10.0 — 2026-09-26

Faster large folders, removable drives that mount on demand, and file operations
that can no longer act on something other than what you selected.

### Added

- **Unmounted USB and SD volumes appear in the Linux sidebar** and mount when opened, through UDisks2. Labels with spaces display correctly, and a mount failure leaves the current folder in place (#677).
- **Durable move retirement** (opt-in build feature `durable-move-recovery`, Linux): discarding a completed move, or reclaiming artifacts after a restore, is journaled across both artifact roots. A root that cannot be emptied is refused before anything is recorded (#736).

### Improved

- **Large folders open faster and scroll with shorter pauses.** Listings are delivered as one complete immutable snapshot, in a compact columnar format (#737, #748). Arch release measurements on a 100,000-file folder:
  - Immutable listings (#737): startup p50 fell from 837 ms to 626 ms, and the median maximum frame gap from 462 ms to 155 ms.
  - Columnar delivery (#748), measured against a separate baseline: p50 fell from 653 ms to 595 ms, and frame gaps in Details, List and Tiles fell to 94–113 ms.
- **Every native Undo and Redo takes part in operation ownership.** Trash restore, Copy Undo and rename inverses now wait for, or refuse to run beside, another operation on the same files. They no longer mutate paths that operation holds (#740, #749).
- **Deleting now reserves the files it will touch before it starts**, so it cannot remove a file that a running copy is reading (#735).

### Fixed

- **Permanent delete removes only the entry you selected** (Linux; macOS uses the same code but was not qualified natively). If another program swaps a different file or folder into its place first, nothing unrelated is deleted. Any leftover item is reported with its location instead of silently removed (#739).
- **Renaming `foo` to `FOO`** no longer overwrites a separate `FOO` entry on case-sensitive filesystems (#749).
- Two windows starting at the same moment no longer fail recovery initialization (#742).

### Release limits

- The macOS half-bounce startup target remains unmet and unverified. The performance numbers above are Linux (WebKitGTK) measurements (#696).
- The permanent-delete identity protection was qualified natively on Linux only. Windows keeps its previous path-based removal. macOS requires read access to the containing folder (#739).
- Durable copy and move recovery remain opt-in build features.
- A noticeable pause remains when opening very large folders (#748).

## v1.9.1 — 2026-09-11

Durable file-operation recovery, safer archive extraction, and qualification
work that turns intermittent test failures into recorded evidence.

### Added

- **Cut, paste and drop run as one ordered move session**: each conflict is decided per item, Cancel leaves the already-moved prefix in place, and one Undo returns exactly that prefix (#685).
- **Durable move records** (opt-in build feature `durable-move-recovery`, Linux): cross-filesystem moves publish the destination before the source is parked, every step is journaled, and Undo restores by record identity rather than by path (#685).
- **Recovery storage budgets and retirement**: File Recovery shows retained space and record counts, offers "Reclaim space" and per-record discard, and retires artifacts through a crash-safe journal that never removes the only known copy of a displaced or parked file (#687).

### Improved

- **Archive compress and extract are owned operations**: they claim their output like moves and copies do, refuse to run while another operation owns the destination, and release ownership on every exit including window loss (#686).
- **Startup phases are attributed end to end** with correlated clocks, including the pre-run interval, so unexplained time stays visible rather than inferred; an interactive Mac runbook consumes the same report (#696).

### Fixed

- **Quick Access rows no longer navigate to a placeholder home directory** before the real home directory resolves (#702).
- **Compressing over an existing file** no longer truncates and then deletes it; **extracting into an existing folder** no longer merges into it and removes it on failure (#686).
- **A cross-filesystem move whose source cleanup fails** now reports an uncertain outcome that must be inspected in File Recovery instead of a clean success (#685).
- **Interrupted move restorations** stay retryable and non-destructive; retention enforcement never runs at startup (#685, #687).
- Backward keyboard traversal out of the file list is qualified per engine; the previous WebKit exemption is now limited to pointer-click entry (#692).

### Release limits

- The macOS half-bounce startup target remains unmet and unverified until the interactive Mac runbook is executed (#696).
- Durable copy and move recovery remain opt-in build features; move records are listed and measured but not yet automatically retired (#687).
- Native qualification on Linux intermittently loses the WebDriver session for a freshly opened window; the failure now carries renderer and driver process evidence (#703).

## v1.9.0 — 2026-09-10

An architecture and reliability update, with new structured previews and safer
ownership of background work, file operations, and restored windows.

### Added

- **CSV previews render as tables**, with virtualized rows for large files and a text fallback for malformed input (#667).
- **Markdown frontmatter appears as readable properties** above the preview (#671).
- **Move files onto bookmarked folders** by dragging them to the sidebar (#676).

### Improved

- **Optional features and inactive restored panes load on demand**, reducing work competing with initial file browsing (#684).
- **Background work has explicit lifetimes** across tabs, panes, windows, plugins, previews, and terminals. Superseded requests cannot replace current results, and caches and observers have bounded ownership (#684).
- **File operations retain confirmed outcomes and history** across partial failures, cancellation, and the loss of their originating window (#684).

### Fixed

- **Windows paths and Git views** handle drive roots, UNC paths, and short-name aliases consistently; native deletion and restore report their actual outcomes (#684).
- **Restored panes and transferred tabs** reveal usable file content and retain their navigation and resource lifetimes (#684).
- **Vertical previews stay usable under zoom** while continuing to follow live pointer resizing (#700, #701).
- **Directory changes and replaced watched folders** refresh the correct pane without publishing stale directory contents (#684).
- **Linux Recycle Bin** falls back when the desktop rejects the trash URI (#662, #673).
- **Unsent report text survives closing and restarting**, and video previews request appropriately sized frames (#663, #665).
- **Settings and configuration writes** preserve symlink targets and reject malformed inputs without corrupting live state (#684).

### Release limits

- Startup improvements do not yet establish the macOS half-bounce target.
- Durable overwrite recovery remains an opt-in build feature. Ordinary overwrite Undo does not restore replaced destination contents; executable durable moves and recovery-artifact retirement remain follow-up work.

## v1.8.1 — 2026-08-11

Reliability and responsiveness fixes for previews, Quick Open, git integrations, and Windows CI.

### Improved

- **Quick Open is substantially faster in large directories** by reusing cached, watched directory listings instead of repeatedly traversing the tree (#653).
- **Update notifications follow the active theme** (#652), and Git repository badges have clearer styling and theme-aware colours (#646, #649).

### Fixed

- **Video previews render their first frame reliably** and size correctly when entering fullscreen (#654).
- **Hung git network operations can be cancelled**, preventing stalled fetch, pull, and push actions from blocking the app indefinitely (#643).
- **Windows Tauri smoke tests run on hosted CI again** by attaching the runtime-matched Edge driver to WebView2 through an E2E-only debug port (#655).

### Housekeeping

- Updated routine frontend and Rust dependencies, including TypeScript 6 and git2 0.21 (#641, #642).

## v1.8.0 — 2026-08-09

Live config reload, in-app bug reporting with image attachments, git session undo, and a large git-graph/SCM feature batch.

### Added

- **Config edits apply without a restart** — external changes to `settings.json`, user themes, bookmarks, and folder views hot-reload into the running app, including symlinked config targets; invalid JSON surfaces a toast instead of silently reverting (#599, #613, #626).
- **In-app bug & feature reporting** — Command Palette → "Report Issue" (or Alt+I) pre-fills OS/app info, submits optimistically in the background with a progress toast, supports image and clipboard-screenshot attachments, and saves a retryable draft on failure (#553, #569, #587, #596, #597).
- **Git session undo** — merge, pull, branch/tag delete, and branch rename record an undo snapshot re-verified before the inverse runs; Ctrl+Z from the graph (#574).
- **Compare any two commits** in the git graph as a tree-to-tree diff, with per-file patches in the preview pane (#629).
- **PR conversation/review threads** rendered inline from a PR badge, alongside an inline CI check-log viewer for failed checks (#633, #576).
- **Branch tracing** — hovering or selecting a commit highlights its branch lineage through the graph; Ctrl+Up/Down jumps along the same branch line (#573, #540).
- **Git graph file-path filter** (#551), **bulk-hide remote-only branches** (#541), **mute base-update merges into open PR branches** (#637), and a **persistent detached-HEAD indicator** (#543).
- **Git actions in the command palette** (#575).
- **SCM: hunk-level stage/unstage/discard** in the diff view (#563), **per-file commit history** (#568), **fuzzy filter** in the staging sidebar (#539), and **archive-or-trash for untracked files** (#550).
- **Pane focus hotkeys** — Alt+L/P/;/' move focus between panes (#537).
- **Active directory shown in the OS window title** (#552).
- **Google Drive mounts discovered on Linux**; removable drives enumerated from the mount table (#630).
- **One-command Windows source install** — `windows_install.ps1` (#581).

### Improved

- **Tiles-view thumbnail scrolling no longer janks** — decode gating and pipeline diagnostics eliminate long frames during fast scrolls, with a CI regression guard (#593).
- **Hover feedback on file entries, sidebar, and tabs is immediate** — CSS transition settling no longer reads as input latency (#628).
- **Git status on slow/network mounts** — per-entry probes are skipped, abandoned scans cancelled, and badge status no longer takes git index locks (#556, #565, #566).
- **Git graph stays responsive across tab switches** and pins the checked-out branch lane leftmost (#621, #542).
- **Quick Open debounces recursive backend searches** so large trees don't compete with typing (#615).
- **Watcher refresh cadence adapts to slow listings** (#620).
- **Shorter relative dates** in the file list ("now"/"5m"/"2h") (#549).

### Fixed

- **Duplicate theme ids, dialog mount crashes, and lazy-dialog chunk-load failures no longer soft-lock the app or its hotkeys** (#584, #585).
- **Terminal-hosted apps own their keys** — only the core-navigation allowlist stays with the explorer, chord prefixes included; Alt+M T remains available from terminal focus (#583, #618).
- **Markdown preview headings and links are coloured** per theme (#612); tall images fit the preview pane (#579); zoomed image panning is smooth (#639); fullscreen preview expands correctly from top/bottom docks (#631).
- **Ctrl+Home/End navigate the file list** (#632); **Copy Path works from the context menu** (#617); **Recycle Bin appears in the sidebar** (#616).
- **Miller columns refresh after folder mutations** (#623); **new windows focus the address bar** (#622); **macOS context-menu placement under zoom** (#627).
- **Git repository folder markers are validated** before decorating (#619); the repo icon no longer leaks into tab titles (#534).
- **Tab-state localStorage writes are coalesced off the interaction path** (#535).

## v1.7.0 — 2026-07-19

Inline git commit panel, PR details in the git graph, and a dockable preview pane.

### Added

- **Inline stage/unstage/commit panel** on the uncommitted-changes row in the git graph — stage individual files or groups, edit the commit message, and commit without leaving the graph (#466).
- **PR details dropdown in the git graph** — clicking a PR badge now opens an in-app dropdown with the PR body and recent comments, CI-status colors, and review/comment-count icons, instead of only linking out to GitHub (#468).
- **Dockable preview pane** — dock to the right (default), bottom, or top edge via a palette command or hotkey (Alt+Shift+P), plus an auto-dock mode that picks an orientation based on window size (#460, #467).
- **Git-repo folder icon** in the file list marks directories that are git repositories (#463).
- **"Mute merge commits" toggle** in the git graph header dims merge-commit rows to cut visual noise when skimming history; today's commits also get compact relative dates ("now"/"5m"/"2h").

### Improved

- **Git graph font size follows the explorer pane's font size** setting instead of a fixed size (#465).
- **Git-repo tab-title decoration is on by default** (#471).
- **Details view no longer renders every row on large directories** — a missing `min-height: 0` defeated virtualization, so a 5000-entry directory rendered all 5000 DOM nodes instead of the ~30 visible ones; fling-scrolling now produces zero long tasks instead of over a second of blocked time (#469).

### Fixed

- **Leading blank line trimmed from git graph commit messages** (#464).
- **`mac_install.sh` builds from source** instead of downloading a prebuilt release, fixing a hard failure on Intel Macs (only an arm64 asset ever shipped) (#462).
- **Committing with nothing staged now errors** instead of silently creating an empty commit, matching real git behavior (#466).
- **The commit panel's in-flight guard is un-defeatable** — Escape-and-reopen mid-commit could previously start a second concurrent commit; the "Uncommitted Changes (N)" count no longer goes stale on a partial stage (#466).
- **Mock load-repo fixtures are now opt-in** behind a query param instead of always injected, fixing E2E flakiness in list/tiles view modes (#472).

### Housekeeping

Nix flake for the dev shell and release builds (#470); fsync-safe test wrapper for slow-flush drives; Windows Tauri E2E leg moved to manual-only after chronic CI hangs; several e2e flake fixes (preview-pane bounding-box race, paste-spec baseURL usage, view-switch helper click targets).

## v1.6.0 — 2026-07-18

Pane-island polish, GitHub PR badges in the git graph, and a one-command macOS installer.

### Added

- **Open-PR badges in the git graph** — a branch with an open GitHub pull request gets a purple `⇄ #N` chip beside its ref chips (grey for drafts); clicking it opens the PR in your browser. Works off the repo's GitHub remote with a short-lived cache, respects `GITHUB_TOKEN`/`GH_TOKEN` for higher rate limits, and quietly shows nothing for non-GitHub remotes or offline machines (#449).
- **One-command macOS install** — `curl -fsSL https://raw.githubusercontent.com/xnmp/tauri-explorer/main/mac_install.sh | bash` downloads the latest DMG, installs to /Applications (sudo only if needed), and clears the quarantine flag that made the un-notarized app report as "damaged" (#453).

### Improved

- **Each split pane is its own island in island mode** — the container island steps aside and every pane floats separately with the standard inter-island gap; the active pane keeps its accent border. In normal mode the divider between panes is now clearly visible instead of a near-invisible hairline (#448).

### Fixed

- **Git graph background matches the explorer pane** — the graph no longer paints its own opaque surface over the pane, so it follows the content-opacity setting and island-mode transparency like every other pane view (#450).

## v1.5.0 — 2026-07-18

A git-graph correctness and speed overhaul driven by an adversarial architecture review, per-pane SCM, and a batch of quality-of-life features.

### Fixed

- **Pull (and every graph action) now updates the git graph** — the graph had three competing refresh triggers and silently dropped a refresh that arrived while a load was in flight, so a pull could settle on pre-pull state forever. One generation-counted `reload()` with a dirty-flag re-run replaces them; an action's own change notification no longer double-loads the graph (#432).
- **F5 refreshes the git graph even when the terminal is focused** — function keys now fall through the terminal's key gate to app bindings, and the graph's F5 is a real registered command scoped to the active pane instead of a hidden window listener (#432).
- **Remote branches can be checked out as local tracking branches** — right-clicking a remote chip offers "Checkout `branch` (tracking `origin/branch`)" instead of only a detached checkout; ref identity is preserved through the graph's chip model (#432).
- **Commits are no longer silently skipped when paging past a stash** — paging now keys on a real-commit cursor instead of the returned row count, which over-skipped by the number of woven stash rows (#432, #431).
- **Only the checked-out branch is highlighted when several branches sit on HEAD**; detached HEAD highlights none (#433).
- **No more white focus rings on the selected commit and tab titles after F5** — F5's keyboard interaction promoted the click-focused row to `:focus-visible`; transient focus is dropped on refresh while keyboard-Tab rings remain (#433).
- **Miller columns no longer render twice in island mode without a sidebar** — both render sites now consume one shared `islandMode` derived (#434).
- **The SCM panel docks flat inside the explorer pane** like the miller bar instead of floating as a hover card; island chrome is opt-in per surface, not implied by vibrancy (#434).
- **Memory leaks fixed**: per-pane SCM stores are now disposed when panes close (the map previously grew one entry per pane ever opened), panel-resize document listeners survive mid-drag unmounts, plus a window-tabs focus listener and a breadcrumb debounce timer (#439).
- **Downvoting a Quick Open result no longer kills keyboard input**, and the downvote button stays out of the modal's Tab order (#438).

### Improved

- **Git graph is much faster** (#431): the author filter went from a per-branch 2000-commit revwalk (re-run on every popover open) to a single cached walk over all tips; a shared per-repo status fetch with in-flight dedup replaces 2–3 full working-tree scans per change event; commit file lists are LRU-cached so re-clicking a commit is instant.
- **Git graph shows a loading spinner** when scrolling loads more commits (#433).

### Added

- **New File in the context menu** — create an empty file with inline naming (like New Folder) in all three views, plus a `file.newFile` palette command (#436).
- **Quick Open downvote** — Ctrl+Delete or the hover button demotes a result by halving its recorded accesses; ranking recovers naturally if you open it again (#438).
- **Per-pane SCM panel** — in split layouts each pane toggles its own SCM panel; the global setting is now just the default for new panes (#434).
- **"F5 also syncs local branches" setting** — the graph's refresh can fetch and fast-forward behind local branches, reporting diverged ones in a toast and never touching them (#432).
- **Premium theme effects are now opt-in** — the aurora-style surface treatment added to all themes in v1.4.2 sits behind a "Premium Theme Effects" toggle, restoring the flatter high-contrast look as the default (#437).
- **Terminal panel header shows a terminal icon** instead of a text title (#435).

## v1.4.2 — 2026-07-14

A big WSL/Windows correctness pass, a rebuilt git-graph filter, and a premium surface treatment for every theme.

### Fixed

- **Terminal cd sync speaks the spawned shell's dialect** — a pane inside `\\wsl.localhost` spawns a WSL (POSIX) shell, but cd syncs were sent in cmd.exe syntax with an ESC clear-prefix that zsh read as a meta key, eating the `c` of `cd` (`zsh: command not found: d`). The backend now reports what it actually spawned, paths translate both directions (`/home/…` ↔ `\\wsl.localhost\…`, `/mnt/c` ↔ `C:\`), and resizing the panel can no longer flood the shell with cds.
- **Explorer no longer errors on WSL terminal startup** — the shell's reported cwd (`/home/user/...`) was treated as a Windows path (`unable to find folder: \home\user\...`); it now maps back to the distro's UNC share.
- **Cmd+C/Cmd+V work in the terminal on macOS** — they copied/pasted _files_ in the explorer instead of terminal text.
- **Terminal selection aligns under app zoom** — the panel counter-zooms to net 1.0 and scales the font instead, so xterm's pointer math is exact.
- **Home/End work at the mac prompt** — default bindings (clearable in Settings) map Home/End and Option+←/→ to line-start/end and word moves.
- **Quick Open finds folders in WSL repos** — the walk from Windows crossed the 9P network boundary once per directory, so build-output folders like `target/release/bundle/deb` effectively never arrived; WSL roots now delegate the walk to the distro's native `find`.
- **Windows no longer opens in `C:\Program Files\tauri-explorer`** — a launch cwd equal to the install directory is discarded in favor of home.
- **Shortcuts work immediately after Alt+Tab on Windows** — the app re-asserts webview keyboard focus on window activation (WebView2 quirk).
- **Toasts render in git-graph mode** — the toast overlay was mounted inside the file list, so graph-mode actions (including F5 refresh) gave no feedback at all; it now lives at the app root and F5 shows "Refreshing graph…" → "Fetched from remotes".
- **Clipboard paste error toast** — no more "[object Object]", and a failed file-list probe no longer flashes an error when the paste succeeds another way (e.g. pasting an image on macOS).
- **Active-tab fillet hairline** — the stroke ring now holds a solid 1px core, so the right corner can't render a pixel short at unlucky tab widths.
- **Git graph re-entry is instant** — filtered views are snapshot-cached too (keyed by repo + filter), so going BACK into a large repo paints from cache instead of re-running the whole filtered log.

### Added

- **Git graph filter overhaul** — a select/deselect-all checkbox, themed author checkboxes (ticking an author toggles every branch they created), replacing the unthemed native dropdown.
- **Git graph detail options** — hash/parents/author/date in the commit detail block are hidden by default (toggle "Details metadata" in the header menu); "Parent" is a new optional column.
- **Git graph action modals** — Reset and Delete Branch suboptions open a modal instead of hover-cascading submenus; right-clicking a branch badge scopes Delete Branch to that badge.
- **Terminal shortcut recorder** — bind line-editing shortcuts by pressing keys (Backspace clears, Esc cancels), with new word-left/word-right actions.
- **Premium surface treatment for all themes** — Aurora's accent-tinted hairlines, glow shadows, breadcrumb pills and focus rings ported to every theme as pure CSS variables; dark themes gain a static accent backdrop with gently translucent surfaces. Zero runtime cost (the animated starfield stays Aurora-only).
- **Miller columns as their own island** — in floating-islands mode without a sidebar, on every platform (previously macOS vibrancy only).

### Performance

- **SCM panel is instant on `\\wsl.localhost` repos** — status and diff delegate to the distro's native `git` (warm stat cache) instead of libgit2 re-hashing every tracked file across the 9P network boundary; stage/unstage/commit are unchanged and everything falls back to libgit2 if `wsl.exe` fails.

## v1.4.1 — 2026-07-14

Correctness fixes for Windows and WSL repos, plus a snappier paste.

### Fixed

- **Fullscreen preview no longer shows the app behind it** — in island modes (Windows Mica/Acrylic, macOS vibrancy, floating islands) the fullscreen surface painted nothing, so the sidebar and file list stayed visible behind the image and it read as a second preview.
- **The SCM panel stops inventing modified files on Windows** — two causes, same dead-end row: the POSIX exec bit Windows can't read (a Linux-created repo's `core.filemode = true` marked every executable as modified), and CRLF working trees whose diff is empty once the line-ending filter runs. Entries whose diff has nothing to show are now dropped on Windows, so the panel agrees with `git status`; on Linux a `chmod` is still a real change.
- **Diffs survive background refreshes** — repos on `\\wsl.localhost` are polled every 3s, and each poll used to cancel the diff request in flight; on a slow share the preview flashed a spinner forever and settled on "No changes to display". An open diff now loads once, stays visible while it re-verifies, and never wedges on a spinner.
- **Quick Open can reach build-output folders** — `target`, `node_modules`, `dist`, `build` and `out` were pruned outright, so nothing inside them was findable (Ctrl+P for `nsis` never found `target/release/bundle/nsis`). They are now searched in a deferred second pass, ranked below source files so artifacts can't crowd them out.
- **Quick Open always finds the cwd's own entries** — direct children of the current folder are matched even before the backend walk returns.
- **Sidebar SCM diffs reach the preview pane** — clicking a change in the sidebar's SCM view opened a diff the preview pane never read.
- **SCM panel live updates** — watcher key symmetry plus polling for repos on UNC paths, so the panel refreshes on git changes from outside the app.
- **Git graph merge edges** — stretched merge edges now cross out of the child dot immediately.

### Added

- **Relative times for today's commits in the git graph** — "2h ago" instead of a timestamp for commits from the last day.

### Performance

- **Snappier paste** — the size estimate runs concurrently, entries appear incrementally, and the toast lands earlier.

## v1.4.0 — 2026-07-13

A git-graph feature wave plus theme, terminal, and Windows fixes.

### Added

- **Git graph: live and navigation-aware** — the graph watches its repo and refreshes immediately when git state changes (a pull from the terminal, a commit from another window), and it follows directory changes: navigating within the repo keeps it, into another repo retargets it, out of any repo returns to the file listing.
- **Git graph: F5 fetch + palette command** — F5 refreshes the graph including a `git fetch --all --prune`; "Git: Fetch from Origin" is available from the command palette in any repo folder.
- **Git graph: delete branch** — safe delete, force delete, and delete-plus-tracking-remote from the commit context menu; remote-only branches get their own delete item.
- **Git graph: hideable columns** — right-click the header to toggle Author/Date/Commit (persisted).
- **Git graph: filter branches by author** — the branch popover gains an author dropdown; the author is the branch creator (first commit unique to the branch).
- **Git graph: remote-only branches marked** — dashed outline + cloud glyph on branches with no local counterpart, and a "Local branches only" toggle in the branch filter.
- **Git graph: diffs in the preview pane** — with the preview pane open, clicking a file in a commit's details shows the diff there (with a commit-sha badge) instead of inline.
- **Checkout offers a pull** — checking out a branch whose remote is ahead offers a fast-forward pull.
- **Themes: Catppuccin (Mocha), Nord, Gruvbox** — canonical palettes, auto-discovered by the theme picker.
- **Terminal: configurable line-editing shortcuts** — bind Home/End/Alt+Backspace/Ctrl+U (and more) to shell line-editing actions in Settings → Terminal; unbound keys keep native behavior.

### Fixed

- **Git graph branch colors** — a branch line's tail no longer flips to another branch's color where it merges; branch tips always get their own color.
- **Git graph startup** — the graph paints as soon as the commit log arrives instead of waiting for a full working-tree status scan (seconds on large repos).
- **Repo cache identity** — repo roots are reported without a trailing separator everywhere, so the same repo can't carry two cache identities.
- **Fast tab switching with the terminal** — the injected-cd echo tracker now counts duplicates and normalizes paths, so rapid A→B→A switches can't drag a tab (or its git graph) to a stale directory.
- **Terminal Ctrl+C / Ctrl+V** — Ctrl+C copies the terminal selection when one exists (interrupt otherwise); Ctrl+V pastes reliably through xterm's bracketed-paste path.
- **Tab bar polish** — tightened padding around the close button; the active tab's fillet hairline now joins the vertical and baseline hairlines seamlessly; floating-islands mode renders tab fillets again.
- **Windows: terminal in WSL folders** — panes inside `\\wsl$\…` spawn `wsl.exe` in the equivalent Linux directory instead of a shell that can't use UNC working directories.
- **Windows: fullscreen preview** — no longer clipped to the preview island (the app stayed visible around the image).
- **Windows: git panel** — the changes list no longer comes up empty (path-separator mismatch in the directory filter).
- **Windows: backdrop translucency** — islands are translucent over Mica/Acrylic at the Backdrop Opacity slider's strength instead of fully opaque, so the native material actually shows through.

## v1.3.3 — 2026-07-13

A macOS polish patch.

### Fixed

- **macOS app icon** — macOS 26 (Tahoe) rendered the old padded icon shrunken on a grey system tile. The icon now ships at full frame with its own silhouette (the same artwork the Windows Store logos use), so the dock shows it correctly without manual fixes.
- **Install instructions** — Homebrew removed `--no-quarantine`, and right-click → Open no longer bypasses the "damaged" dialog for un-notarized apps on macOS 15+. The README and cask caveat now give the working command: `xattr -r -d com.apple.quarantine /Applications/tauri-explorer.app` (run right after install). Proper notarization is planned.

## v1.3.2 — 2026-07-13

A distribution + git-workflow release: the app gets a proper bundle identifier and install channels (AUR, winget, Homebrew), and the git tooling grows into a real multi-repo workflow — per-pane panels, a filterable graph, and resizable columns.

### Added

- **Per-pane git panels** — each pane's Source Control panel now follows its own directory, so two panes open on two different repos show independent staging areas, commit boxes, and status. Repo watchers are reference-counted, so panes (or windows) sharing a repo no longer disturb each other's live updates.
- **SCM panel alongside the commit graph** — opening the git graph no longer hides Source Control; working-tree changes and history are visible side by side.
- **Branch filter in the git graph** — a VS Code-style branch popover (text filter, per-branch checkboxes, hover "only", "All branches") shows just the branches you care about; the history walk happens repo-side, and the selection persists per repo.
- **Resizable git graph columns** — a new header row (Message / Author / Date / Commit) with drag handles; the graph lane gutter can be pinned to a fixed width so deep histories can't squeeze out the commit messages. Widths persist.

### Changed

- **New bundle identifier `io.github.xnmp.tauri-explorer`** (was `com.explorer.app`). macOS treats this as a new app identity: window tabs and quick-open history reset once after upgrading (settings are unaffected — they live in a version-independent location).
- **Install channels**: AUR (`tauri-explorer-bin`), winget (`xnmp.TauriExplorer`), and a Homebrew cask (`xnmp/tap/tauri-explorer`) are packaged in-repo; README lists all install options.
- Frontend toolchain moved to vite 8 (Rolldown), vitest 4, and TypeScript 5.9; Rust dependencies refreshed (tokio 1.52, chrono, trash, opener, icns). No user-visible changes expected.

### Fixed

- Website download links now track the released version.

## v1.3.1 — 2026-07-12

A hardening release: two new safety features, a faster feel in git repos and large folders, security fixes, and a very large investment in test coverage and regression guards.

### Added

- **Merge-conflict handling in Source Control** — when a merge, rebase, cherry-pick, or revert leaves conflicts, the panel shows an in-progress banner with the conflict count and one-click **Abort** (plus **Continue** for rebases). Committing is blocked until conflicts are resolved, and discarding a conflicted file no longer risks silently deleting it from disk.
- **Frontend crash capture** — uncaught webview errors are now recorded locally exactly like Rust panics and surface in the next-launch crash notice; **Report a Bug** pre-fills the issue with a recent log excerpt. Everything stays local and opt-in — nothing is ever sent automatically.

### Improved

- **Git feels instant**: entering a repo pre-warms the git graph and Source Control caches in the background, so opening either paints immediately instead of "Loading history…".
- **Large flat folders list faster** — per-file metadata lookups now run in parallel.
- **Faster startup, smaller bundle** — cold-start dialogs (Quick Open, Command Palette, content search, conflict, jobs, file picker) load on demand; main chunk gzip down ~5.7%.
- **Website**: the demo Explorer window now floats with a margin, rounded corners, and shadow instead of filling the page edge-to-edge.

### Fixed

- **Security hardening**: zip extraction now rejects archives whose declared total size would fill the disk (zip-bomb guard), and the asset-protocol scope no longer exposes plugin API-key files or browser profile data to the webview. Side effect by design: remote images in Markdown previews are blocked by CSP and render as links instead.

### Internal

- Test & tooling sweep: outcome-asserting E2E coverage for git-graph actions (reset/cherry-pick/revert/merge/rebase/tag), bulk rename, conflict-dialog branches, jobs panel, clipboard paste, address bar, and the most defect-prone stores (571 E2E tests total); mock↔backend contract tests so the browser mock can't drift from the Rust backend; tiered merge gating (@smoke tags + affected-by-diff selection); Criterion perf benches and a bundle-size budget; a non-blocking architecture linter enforcing layering rules; plugin workspace-API seam and layering refactors; accessibility warnings triaged to zero; weekly Dependabot updates.

## v1.3.0 — 2026-07-11

### Added

- **Upscale plugin** — right-click a JPG/PNG/WebP → "Upscale Image" runs ByteDance SeedVR2 on fal.ai (2-4×) and drops the result next to the original, with jobs-panel progress and toasts. API key lives in plugin settings (or the `FAL_KEY` env var).
- **Floating Islands on every platform** — the island layout (rounded floating panels) is no longer gated behind macOS vibrancy / Windows Mica. A new Appearance toggle enables it anywhere; without native transparency the backdrop gets a themed depth gradient instead. Structural surfaces (sidebar) now read as a heavier material than content islands, and `prefers-reduced-transparency` is honored.

### Improved

- Clipboard failures now tell you why: a missing `wl-clipboard`/`xclip` surfaces as a toast ("copy works in-app, but the system clipboard failed…") instead of a silent no-op copy.
- Architecture sweep (adversarial review, applied): ~600 lines of duplicated plugin-dialog CSS unified; shared Rust plugin-job scaffolding; panel resize/persist logic deduplicated into one composable; tab-title logic extracted from the window-tabs store; `api/open.ts` + `api/system.ts` split out of the IPC grab-bag; dead code removed; +21 new behavior tests for previously untested stores.

## v1.2.0 — 2026-07-11

### Added

- **Per-pane git graph** — Ctrl+Alt+G now toggles the commit graph _inside the active pane_ instead of opening a separate window tab, so a graph can sit right next to a normal explorer pane in a split. Invoking it again from within the graph returns the pane to its file listing. Old saved graph tabs migrate automatically.
- **Drop files on the terminal** — dropping files onto the integrated terminal (or pressing Alt+T with a selection) types their shell-escaped paths at the prompt.
- **Syntax highlighting in diff views** via a shared highlight palette.

### Improved

- **Source Control panel**: summaries are cached per repo (switching panes/tabs no longer refetches and flashes), a loading skeleton shows while the first fetch runs instead of a premature "Not a git repository", row action glyphs are now uniform SVG icons, and hovered actions get a visible highlight (discard tints red).
- **Drag ghosts**: multi-file drags show a fanned stack with a count badge, and every drag ghost (single files included) is translucent so the drop target stays visible.
- **Git graph performance**: windowed rendering for large histories and instant repaint from a per-repo snapshot cache.
- **Active tab polish**: the hairline border traces the fillet curves as one continuous stroke and composites opaquely over the pane surface.

### Fixed

- Terminal: cwd sync no longer races fast tab switches; app shortcuts win over the shell while the terminal is focused; theme switches repaint reliably under WebKitGTK; Alt+M T toggles the terminal instead of only opening it.
- Multi-file drops recover from WebKitGTK's flattened uri-list; Super+Alt pane-split hotkeys work on Linux.
- Thumbnails: cache hits paint full-res immediately and survive layout shifts/remounts.
- Inline new-folder editor renders correctly inside the virtual list; marquee selection tracks the cursor under zoom; folder drop-target highlight no longer blinks; drive letters render as normal breadcrumbs.
- Security hardening: ZIP extraction guards against symlink zip-slip, `open_external_url` is host-pinned, AI job temp dirs are randomized, and vitest/vite were bumped past security advisories.

## v1.1.0 — 2026-07-05

### Added

- **AI rename autocomplete** — start a rename and the AI Rename plugin suggests a better filename right under the box; press Tab (or click the hint) to accept. Same privacy rules as the picker: nothing is sent without your Gemini key, content hint for text files only, and a settings toggle to turn it off.
- **Image preview: click to go front-and-center** — click the image in the preview pane for the fullscreen view (Left/Right step through siblings, +/− and Ctrl+wheel zoom, Esc or another click reverts).
- **Git graph, VSCode-parity pass** — commit details now expand inline below the clicked row (the graph stretches around them); clicking a changed file shows its diff right there; the synthetic _Uncommitted Changes_ row is clickable too (staged files badged). Default shortcut **Ctrl+Alt+G**.
- **Theme from Image plugin** — right-click an image (or "Create Theme from Wallpaper") → median-cut palette → a generated theme in your themes folder, applied immediately.
- **VSCode-style Source Control panel** — compact rows, right-edge colored status letters, inline dimmed paths, pill count badges, primary Commit button.
- Command palette matching is token-based and word-order-agnostic ("git graph" and "graph git" both work), and a "Set Current View Mode as Default" command replaces the old implicit behavior.

### Fixed

- Context menus opened away from the cursor while zoomed (both the file menu's keep-on-screen clamp and the git-graph menu); now regression-guarded by a dedicated zoom E2E suite.
- Changing one pane's view mode no longer silently rewrites the global default.
- Terminal output no longer races listener registration on startup.
- Filesystem-watcher creation failure (e.g. inotify exhaustion) degrades to no live refresh instead of crashing the app at startup.
- Removed the one-time "Everything here is a keystroke away" panel.

### Security (pre-launch audit, all tiers implemented)

- Image decoding is hard-capped (16384px / 256MB / 200MB file) at every decode site — a crafted image header can no longer OOM the app.
- The Nano Banana integration no longer runs gemini with `--yolo`: tool auto-approval is restricted to `edit_image`, and filenames are staged under neutral names so they can never inject into the model command.
- Asset-protocol scope now denies credential directories (`.ssh`, `.gnupg`, `.aws`, …) on every platform; CSP tightened (`object-src 'none'`, `base-uri 'self'`); update-check URLs pinned to github.com; crash reports written `0o600`.

## v1.0.1 — 2026-07-05

### Fixed

- **macOS: app crashed instantly at launch** — Windows-only glob patterns in the asset-protocol scope broke scope parsing on macOS (caught by the new macOS launch-smoke CI). Scopes are now per-platform. If you tried v1.0.0 on a Mac, this is the release that actually opens.
- Marquee selection lost when releasing the mouse before the next animation frame (surfaced by the new WebKit test suite; timing-dependent on all platforms).

### Added

- Fuzzy quick-open (Ctrl+P) inside the system file-picker window (Linux portal mode).
- CI: full e2e suite under WebKit (macOS webview proxy), macOS launch smoke, real-binary Windows/Linux specs for clipboard round-trip and theme switching.

## v1.0.0 — 2026-07-05

First stable release.

### Added

- **Crash reporting (local only)** — panics are saved to `<log dir>/crashes/`; the next launch offers a pre-filled GitHub issue. Nothing is ever sent automatically.
- **Update checker** — once a day, a small notice appears when a newer release exists (notification only, no auto-download).
- **Keyboard shortcut cheatsheet** — `Ctrl+/` (or "Keyboard Shortcuts" in the palette) shows every live binding, including your custom rebinds.
- First-run hint pointing at `Ctrl+P` / `Ctrl+Shift+P`.
- MIT `LICENSE` file, README badges, CHANGELOG.

### Security

- Config files (which can hold plugin API keys) are written with owner-only permissions on Unix.
- AI plugins accept the `GEMINI_API_KEY` environment variable so the key never has to be stored on disk.

### Known limitations

- Binaries are not code-signed yet: macOS Gatekeeper and Windows SmartScreen will warn on first launch.
- Updates are manual (download from Releases); a built-in updater is planned.

## v0.9.0 — 2026-07-04

- Git graph parity polish: continuous branch curves, stash tracking, combined local+remote ref chips with up-to-date indicator, uncommitted-changes row, complex-merge rendering (#179).
- More prominent Chrome-style tab fillets (#157).

## v0.8.0 — 2026-07-04

- Git graph context actions: checkout, merge, rebase, create branch/tag, cherry-pick, revert, reset, copy hash (#173).
- Chrome-style live window detach when dragging tabs out (#176).
- Feature flags for terminal and git graph (#175).
- Streaming, cancellable large copy operations; large zip/unzip hardening (#174).
- Tab fillets curve into the pane like Chrome (#157).

## v0.7.0 — 2026-07-04

- Per-pane tabs with drag-and-drop between panes and windows (#140).
- Git commit graph view (#51/#56/#57/#58).
- Integrated terminal panel (#150).
- Virtualized List and Tiles views for large directories (#128).
- Git panel improvements (#156), adversarial-testing fixes (#167).

## v0.6.0 — 2026-06-25

- Command palette polish, quick open frecency, workspace management.
- Nano Banana and AI rename/organize extracted into plugins (#144/#145).

## v0.5.0 — 2026-06-24

- Plugin system, content search improvements, theme system expansion.

## v0.4.0 — 2026-06-13

- Windows support hardening (paths, clipboard, cross-device moves).
- Linux desktop portal (system file picker) backend.

## v0.3.0 — 2026-04-20

- Dual-pane mode, Miller columns, preview pane.

## v0.2.7 — 2026-03-11

- Details/List/Tiles views, fuzzy quick open, ripgrep content search.

## v0.1.0 — 2026-03-11

- Initial release: Tauri v2 + Svelte 5 file explorer with command palette.
