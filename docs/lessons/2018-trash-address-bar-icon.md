# #2018 — Trash address bar showed a folder icon and raw `trash://`

**Symptom.** Opening the Trash (Linux GNOME report) showed the address bar as
`[folder icon] › trash://`: the generic root-folder anchor followed by the raw
virtual scheme crumb.

**Root cause.** `NavigationBar.svelte` picks the breadcrumb's leading anchor
(home / WSL / Google Drive / removable / root) from the crumbs. Virtual paths
get their crumbs from `virtualBreadcrumbs`, whose first crumb is the scheme
root `trash://`. No anchor recognised it, so the fallback `root` anchor (folder
icon, navigating to `/`) rendered and the scheme root stayed a visible crumb.

**Fix.** `domain/virtual-path.ts` `trashBreadcrumbAnchor(crumbs)` returns
`{ path: "trash://", slice: 1 }` for Trash crumbs; the bar renders a `trash`
anchor (the sidebar's bin glyph, labelled with `trashName()`) that absorbs the
scheme crumb, just as the home icon absorbs the home prefix. The anchor now
also navigates to the Trash root instead of `/`.

**Lesson.** A new built-in virtual location needs an explicit address-bar
anchor; otherwise it inherits the filesystem root anchor plus a raw
`scheme://` crumb. Keep the decision in a domain seam so it is unit-testable
(`tests/domain/virtual-path.test.ts`); browser coverage is in
`e2e/trash-view.spec.ts`.
