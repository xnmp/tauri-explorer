#!/usr/bin/env bash
# ci-test-rust.sh — one ci.yml rust-suite target (fmt, clippy, tests), run
# through the test-result cache (scripts/test-cache.mjs ci:rust, #1176).
# RUST_SELECTION comes from scripts/rust-affected.mjs: ALL, NONE or the
# workspace members for `cargo test -p`.
set -euo pipefail
manifest=src-tauri/Cargo.toml
case "${RUST_SELECTION:?}" in NONE) exit 0 ;; esac
if [ "${RUST_SUITE:?}" = default ]; then
  cargo fmt --manifest-path "$manifest" --all -- --check
  node scripts/check-core-purity.mjs
  cargo clippy --manifest-path "$manifest" -p explorer-core --all-targets -- -D warnings
  cargo test --manifest-path "$manifest" -p explorer-core
  # The Tauri-free platform crate owns Linux-only tests (trash, mounts,
  # recovery journal) that the root package's --all-targets never compiles.
  cargo clippy --manifest-path "$manifest" -p explorer-platform --all-targets -- -D warnings
fi
cargo clippy --manifest-path "$manifest" --all-targets --features "${RUST_CLIPPY_FEATURES:?}" -- -D warnings
if [ "$RUST_SUITE" != default ]; then
  # The root package's --all-targets lints only the platform's lib. Its
  # feature-gated tests (durable copy/move sessions, the recovery seed) moved
  # there with the recovery runtime (#2043); lint them with the features they
  # need. The platform defines no `avif`, so name its features explicitly.
  cargo clippy --manifest-path "$manifest" -p explorer-platform --all-targets --features durable-recovery,e2e-renderer-recovery,e2e-hooks -- -D warnings
fi
case "$RUST_SELECTION" in
  ALL)
    # The root package alone would skip explorer-platform's tests (#2024).
    cargo test --manifest-path "$manifest" --features "${RUST_TEST_FEATURES:?}" -p tauri-explorer -p explorer-platform ;;
  *)
    packages=()
    for p in $RUST_SELECTION; do packages+=(-p "$p"); done
    cargo test --manifest-path "$manifest" --features "${RUST_TEST_FEATURES:?}" "${packages[@]}" ;;
esac
