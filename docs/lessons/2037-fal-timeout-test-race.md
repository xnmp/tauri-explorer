# #2037 — fal global-timeout test raced its own setup

`fal::tests::every_fal_request_has_a_global_time_bound` waited up to 1 s for
its stub server to *accept* the connection before checking the client result.
The client's 20 ms `timeout_global` also bounds connect, so on a loaded CI
runner the client correctly timed out before ever reaching `accept`, and the
test failed on the setup wait (`Err(Timeout)` at the `accepted_rx` unwrap),
blocking a release.

Lesson: when a test asserts that a short bound fires, assert only the bounded
call's outcome under a generous wall-clock limit. Don't make a handshake that
the bound itself may preempt a precondition, and unblock a helper thread still
in `accept` (dummy connect) so it always joins.
