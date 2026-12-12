# #2067 — a dropped listener's port is not a refused target

Tests that need a "connection refused" endpoint used to bind `127.0.0.1:0`,
read the port and drop the listener. The port is then free: under parallel
`cargo test` another test's stub server (also binding `:0`) can be handed the
same port, so the "refused" request connects and the assertion fails. It
passed alone and failed only under load.

Use `user_report::refusing_loopback_addr()` (platform crate, `cfg(test)`): a
socket bound with socket2 but never listening. Nothing accepts on it, so
connects are refused, and the port stays occupied for as long as the returned
socket lives, so nothing else can bind it. Keep the socket alive
(`let (_held, addr) = …`; a bare `_` would drop it at once).
