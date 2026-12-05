# Wallpaper platform checks

This module lives in the platform crate (#2027); the app keeps only the
`set_as_wallpaper` command. Modules enabled by
`cfg(any(target_os = "macos", test))` also compile in Windows library tests. A
helper used only by macOS production code and Unix-only tests is dead code on
Windows under `clippy --all-targets -- -D warnings`. Validate that target
(`cargo clippy -p explorer-platform --all-targets` on Windows, or
`cargo xwin clippy --target x86_64-pc-windows-msvc -p explorer-platform
--all-targets --no-default-features` from Linux) when reintroducing platform
helpers; Linux tests alone missed #1752. See
`docs/lessons/1752-windows-wallpaper-lint.md`.
