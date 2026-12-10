# #2092 — a bound-only port times out on macOS, it does not refuse

Symptom: after #2082, three refused-connection tests failed on the macOS leg of
`rust-platforms.yml` (`TimedOut` instead of `ConnectionRefused`, so the client
reported `submission_uncertain`).

Cause: `refusing_loopback_addr()` held a socket that was bound but not
listening. Linux and Windows answer a SYN to such a port with an RST; macOS
(BSD TCP) drops it silently, so the connect hangs.

Rule: a "refused" test target must have no listener AND an occupied port. Hold
the port with an established connection whose listener was closed
(`RefusingLoopbackGuard`): with no listener every OS replies RST, and the live
connection keeps the port out of `bind(:0)` reach (#2067). Do not rely on
bind-only, `shutdown` or `SO_LINGER` tricks: they differ per OS.
