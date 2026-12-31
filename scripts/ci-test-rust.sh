#!/usr/bin/env bash
# ci-test-rust.sh — one ci.yml rust-suite target (fmt, clippy, tests), run
# through the test-result cache (scripts/test-cache.mjs ci:rust, #1176).
# RUST_SUITE: `shared` is explorer-core and explorer-platform, which the
# released app is built from; `default` and `opt-in` are the unreleased WebView
# shell with the features ci.yml names (#2324).
set -euo pipefail
manifest=src-tauri/Cargo.toml
gpui_manifest=src-tauri/crates/explorer-gpui/Cargo.toml
if [ "${RUST_SUITE:?}" = shared ]; then
  cargo fmt --manifest-path "$gpui_manifest" --all -- --check
  node scripts/check-core-purity.mjs
  for package in explorer-core explorer-platform; do
    cargo clippy --manifest-path "$gpui_manifest" -p "$package" --all-targets -- -D warnings
    cargo test --manifest-path "$gpui_manifest" -p "$package"
  done
  exit
fi
if [ "$RUST_SUITE" != opt-in ]; then
  cargo fmt --manifest-path "$manifest" --all -- --check
fi
cargo clippy --manifest-path "$manifest" --all-targets --features "${RUST_CLIPPY_FEATURES:?}" -- -D warnings
cargo test --manifest-path "$manifest" --features "${RUST_TEST_FEATURES:?}" -p tauri-explorer
if [ "$RUST_SUITE" = opt-in ]; then
  # The root package's --all-targets lints only the platform's lib. Its
  # feature-gated tests (durable copy/move sessions, the recovery seed) moved
  # there with the recovery runtime (#2043); lint and run them with the
  # features they need against the shipped GPUI lockfile (#2554). The platform
  # defines no `avif`, so name its features explicitly.
  cargo clippy --manifest-path "$gpui_manifest" -p explorer-platform --all-targets --features durable-recovery,e2e-renderer-recovery,e2e-hooks -- -D warnings
  cargo test --manifest-path "$gpui_manifest" --features durable-recovery,e2e-hooks -p explorer-platform
fi
