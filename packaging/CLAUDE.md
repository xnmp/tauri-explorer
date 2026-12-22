# Packaging rules

The Linux FileChooser portal is selected through the user's
`~/.config/xdg-desktop-portal/portals.conf`; do not add deprecated `UseIn`
desktop matching to `packaging/tauri-explorer.portal`.

`packaging/linux-repos/` holds the `.deb`/`.rpm` maintainer scripts that register the
package repositories (#2001, `docs/linux-repos.md`). They run as root on every
install: never rewrite a source the user may have edited, and never leave a source
behind without its signing key.
