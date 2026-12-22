# #2277, #2278 — Address bar anchors for mounts

The breadcrumb's first crumb was drawn from the path's text alone, so a Google
Drive, WSL or removable mount looked like any folder. What a path sits on is a
fact about the mount table, not the path: `domain::address_anchor` takes the
mounts and returns the anchor's kind, and the longest matching mount wins, so a
mount inside the home folder is not drawn as Home.
