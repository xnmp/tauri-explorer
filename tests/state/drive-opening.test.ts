import { expect, it, vi } from "vitest";
import { createDriveOpener } from "$lib/state/drive-opening";

const volume = { name: "USB Backup", path: null, kind: "removable" as const, deviceId: "/org/freedesktop/UDisks2/block_devices/sdb1" };
function setup() {
  const deps = { mount: vi.fn().mockResolvedValue({ ok: true, data: "/media/USB Backup" }), navigate: vi.fn(), error: vi.fn(), refresh: vi.fn().mockResolvedValue(undefined) };
  return { ...deps, open: createDriveOpener(deps) };
}
it("mounts before navigating, preserving spaces in the returned path", async () => {
  const s = setup();
  let finish!: (value: unknown) => void;
  s.mount.mockImplementation(() => new Promise(r => { finish = r; }));
  const opening = s.open(volume);
  expect(s.mount).toHaveBeenCalledWith(volume.deviceId);
  expect(s.navigate).not.toHaveBeenCalled();
  finish({ ok: true, data: "/media/USB Backup" });
  await opening;
  expect(s.navigate).toHaveBeenCalledExactlyOnceWith("/media/USB Backup");
  expect(s.refresh).toHaveBeenCalledOnce();
});
it("opens mounted volumes directly on every platform", async () => {
  const s = setup();
  for (const path of ["E:\\", "/Volumes/Backup", "/media/Google Drive"]) await s.open({ ...volume, path });
  expect(s.mount).not.toHaveBeenCalled();
  expect(s.navigate.mock.calls).toEqual([["E:\\"], ["/Volumes/Backup"], ["/media/Google Drive"]]);
});
it.each(["Not authorized", "Linux storage service (UDisks2) unavailable"])("reports %s without navigating", async error => {
  const s = setup(); s.mount.mockResolvedValue({ ok: false, error });
  await s.open(volume);
  expect(s.navigate).not.toHaveBeenCalled();
  expect(s.error).toHaveBeenCalledWith(expect.stringContaining(error));
});
it.each(["", "relative/path", "/media/bad\0path"])("rejects invalid mount result %j", async data => {
  const s = setup(); s.mount.mockResolvedValue({ ok: true, data });
  await s.open(volume);
  expect(s.navigate).not.toHaveBeenCalled();
  expect(s.error).toHaveBeenCalledOnce();
});
it("reports an unmounted row without an identity instead of mounting or navigating", async () => {
  const s = setup();
  await s.open({ name: "Mystery", path: null, kind: "removable" });
  expect(s.mount).not.toHaveBeenCalled();
  expect(s.navigate).not.toHaveBeenCalled();
  expect(s.error).toHaveBeenCalledWith(expect.stringContaining("no mountable volume"));
});
it("coalesces repeated clicks while a mount is pending", async () => {
  const s = setup(); let finish!: (value: unknown) => void;
  s.mount.mockImplementation(() => new Promise(r => { finish = r; }));
  const first = s.open(volume); const second = s.open(volume);
  expect(s.mount).toHaveBeenCalledOnce();
  finish({ ok: true, data: "/media/USB Backup" });
  await Promise.all([first, second]);
  expect(s.navigate).toHaveBeenCalledOnce();
});
it("shows the row as mounting and a progress notice until the mount settles (#2232)", async () => {
  for (const outcome of [{ ok: true, data: "/media/USB Backup" }, { ok: false, error: "Not authorized" }]) {
    const s = setup();
    const dismiss = vi.fn();
    const progress = vi.fn(() => dismiss);
    const open = createDriveOpener({ ...s, progress });
    let finish!: (value: unknown) => void;
    s.mount.mockImplementation(() => new Promise(r => { finish = r; }));
    expect(open.isMounting(volume)).toBe(false);
    const opening = open(volume);
    expect(open.isMounting(volume)).toBe(true);
    expect(open.isMounting({ ...volume, deviceId: "/other" })).toBe(false);
    expect(progress).toHaveBeenCalledExactlyOnceWith("Mounting USB Backup…");
    expect(dismiss).not.toHaveBeenCalled();
    finish(outcome);
    await opening;
    expect(open.isMounting(volume)).toBe(false);
    expect(dismiss).toHaveBeenCalledOnce();
  }
});
it("shows no mounting state for an already-mounted drive", async () => {
  const s = setup();
  const progress = vi.fn(() => () => {});
  const open = createDriveOpener({ ...s, progress });
  await open({ ...volume, path: "/media/USB Backup" });
  expect(progress).not.toHaveBeenCalled();
});
