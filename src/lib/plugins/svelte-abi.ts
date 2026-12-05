/**
 * Svelte version that precompiled plugin packages must target. A package's
 * compiled output calls `svelte/internal/client`, which has no stable ABI, so
 * the host only runs packages built against its own exact Svelte release.
 *
 * Keep equal to the exact `svelte` pin in package.json and to
 * `SVELTE_VERSION` in `src-tauri/crates/explorer-platform/src/installed_plugins/package.rs`;
 * `tests/plugins/svelte-abi-contract.test.ts` fails when they drift (#1597).
 * Its own module so `installed.ts` can read it without loading the runtime SDK.
 */
export const SVELTE_ABI = "5.56.3";
