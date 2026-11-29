# #1972 — GitHub "Latest" stuck on the v1.28.2 bridge

After the 1.28 → 0.28 reset (#1783), `release.yml` kept GitHub "Latest" on
v1.28.2 so 1.x installs, which read `releases/latest` and compare plain
versions, still found the bridge. The repo page then named v1.28.2 as the
latest release for every 0.x release after it.

What 1.26–1.28.1 self-updating installs need from `releases/latest` is a
`latest.json` they see as newer, not a particular release. The bridge's own
manifest (version 1.28.2, URLs and signatures of the v1.28.2 assets) is valid
on any release, so every release now becomes "Latest" and republishes it
unchanged; `scripts/update-channel.mjs bridge` refuses anything else.

- Never publish the newest release's own manifest as `latest.json`: a 1.x
  install orders 0.x below itself and is offered nothing.
- Accepted cost: notify-only 1.x installs (deb, rpm) read the API's
  `tag_name`, which no file can fake, so they show no notice after this.
