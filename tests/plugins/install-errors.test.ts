import { beforeEach, expect, it, vi } from "vitest";
const h = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn(), error: vi.fn(), show: vi.fn() }));
vi.mock("$lib/api/common", () => ({ invoke: h.invoke, isTauri: () => true, extractError: String }));
vi.mock("@tauri-apps/api/event", () => ({ listen: h.listen }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ label: "main" }) }));
vi.mock("$lib/state/toast.svelte", () => ({ toastStore: { error: h.error, show: h.show } }));
beforeEach(() => {
  vi.resetModules(); h.invoke.mockReset(); h.listen.mockReset(); h.error.mockReset(); h.show.mockReset();
  h.listen.mockResolvedValue(() => {});
});
const registry = { registerInstalled: vi.fn(), removeInstalled: vi.fn() };

it("reports queued installation failures once while retaining registry change notifications", async () => {
  h.invoke.mockResolvedValue({ errors: ["Queued plugin could not be installed: invalid archive", "Second package failed"], installed: [] });
  const { watchInstalledPackages } = await import("$lib/plugins/installed");
  await watchInstalledPackages(registry); await watchInstalledPackages(registry);
  expect(h.error).toHaveBeenCalledExactlyOnceWith("Queued plugin could not be installed: invalid archive; Second package failed");
  expect(h.invoke).toHaveBeenCalledExactlyOnceWith("take_pending_plugin_install_notices");
  expect(h.listen).toHaveBeenCalledTimes(1);
});

it("does not duplicate registry listeners if reading startup failures fails", async () => {
  h.invoke.mockRejectedValue(new Error("Reply lost"));
  const log = vi.spyOn(console, "error").mockImplementation(() => {});
  try {
    const { watchInstalledPackages } = await import("$lib/plugins/installed");
    await watchInstalledPackages(registry); await watchInstalledPackages(registry);
    expect(h.listen).toHaveBeenCalledTimes(1);
    expect(h.error).not.toHaveBeenCalled();
    expect(log).toHaveBeenCalled();
  } finally { log.mockRestore(); }
});

it("surfaces a profile-ownership refusal that names the holding process verbatim (#1433)", async () => {
  const refusal = "Another Tauri Explorer process owns this plugin profile (held by /usr/bin/tauri-explorer (PID 4242, owner since 2026-10-29 09:15:00)); AI operations and plugin changes are available there until it exits";
  h.invoke.mockResolvedValue({ errors: [refusal], installed: [] });
  const { watchInstalledPackages } = await import("$lib/plugins/installed");
  await watchInstalledPackages(registry);
  expect(h.error).toHaveBeenCalledExactlyOnceWith(refusal);
  expect(h.error.mock.calls[0][0]).toMatch(/held by \/usr\/bin\/tauri-explorer \(PID 4242, owner since /);
});

it("announces successful startup updates even when another package failed", async () => {
  h.invoke.mockResolvedValue({
    errors: ["Unrelated package failed"],
    installed: [
      { name: "Image Generation", version: "0.1.3" },
      { name: "TraceExplorer", version: "0.4.9" },
    ],
  });
  const { watchInstalledPackages } = await import("$lib/plugins/installed");
  await watchInstalledPackages(registry);
  await watchInstalledPackages(registry);
  expect(h.show).toHaveBeenCalledExactlyOnceWith(
    "Installed Image Generation 0.1.3, TraceExplorer 0.4.9", "success", { duration: 5000 },
  );
  expect(h.error).toHaveBeenCalledExactlyOnceWith("Unrelated package failed");
});

it("reports a queued update when a targeted focus event follows the initial read", async () => {
  let gainFocus = () => {};
  h.listen.mockImplementation(async (event, handler, options) => {
    // Tauri's label-targeted emit only reaches subscriptions for that label.
    if (event === "plugins:changed" && options?.target === "main") {
      gainFocus = () => handler({ event, payload: null });
    }
    return () => {};
  });
  let focused = false;
  h.invoke.mockImplementation(async (command) => {
    if (command === "list_installed_plugins") return [];
    return { errors: [], installed: focused ? [{ name: "TraceExplorer", version: "0.4.12" }] : [] };
  });
  const { watchInstalledPackages } = await import("$lib/plugins/installed");
  await watchInstalledPackages(registry);
  expect(h.show).not.toHaveBeenCalled();
  focused = true;
  gainFocus();
  await vi.waitFor(() => expect(h.show).toHaveBeenCalledExactlyOnceWith(
    "Installed TraceExplorer 0.4.12", "success", { duration: 5000 },
  ));
});
