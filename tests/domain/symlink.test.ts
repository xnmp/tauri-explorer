import { describe, expect, it } from "vitest";
import type { FileEntry } from "$lib/domain/file";
import { iconEntry, symlinkName } from "$lib/domain/symlink";
import { getFileIconCategory, getFileIconColor } from "$lib/domain/file-types";

const file = (over: Partial<FileEntry>): FileEntry =>
  ({ name: "x", path: "/a/x", kind: "file", size: 1, modified: "", ...over }) as FileEntry;

describe("symlinkName (#2128)", () => {
  it("keeps a file's extension so the link opens and looks like its target", () => {
    expect(symlinkName("report.pdf", "file")).toBe("report - Link.pdf");
    expect(symlinkName("archive.tar.gz", "file")).toBe("archive.tar - Link.gz");
  });

  it("appends to folders, dotfiles and extensionless names", () => {
    expect(symlinkName("photos.2024", "directory")).toBe("photos.2024 - Link");
    expect(symlinkName(".bashrc", "file")).toBe(".bashrc - Link");
    expect(symlinkName("Makefile", "file")).toBe("Makefile - Link");
  });
});

describe("iconEntry (#2127)", () => {
  it("gives a file link its target's icon", () => {
    const link = file({ name: "config", path: "/a/config", is_symlink: true, symlink_target: "/etc/app/config.yaml" });
    expect(getFileIconCategory(link)).not.toBe(getFileIconCategory(file({ name: "config.yaml" })));
    expect(getFileIconCategory(iconEntry(link))).toBe(getFileIconCategory(file({ name: "config.yaml" })));
    expect(iconEntry(link).path).toBe("/a/config");
    expect(getFileIconColor(link)).toBe(getFileIconColor(file({ name: "config.yaml" })));
  });

  it("handles Windows targets and leaves non-links, folders and targetless links alone", () => {
    const win = file({ name: "x", is_symlink: true, symlink_target: "C:\\data\\song.mp3" });
    expect(iconEntry(win).name).toBe("song.mp3");
    const plain = file({ name: "a.txt" });
    expect(iconEntry(plain)).toBe(plain);
    const dir = file({ kind: "directory", is_symlink: true, symlink_target: "/b/pics.zip" });
    expect(iconEntry(dir)).toBe(dir);
    const broken = file({ is_symlink: true });
    expect(iconEntry(broken)).toBe(broken);
  });
});
