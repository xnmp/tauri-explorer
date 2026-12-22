import { describe, expect, it } from "vitest";
import type { FileEntry } from "$lib/domain/file";
import { openWithUnavailableReason } from "$lib/domain/open-with";

const file = { kind: "file", path: "/file.txt" } as FileEntry;
const directory = { kind: "directory", path: "/folder" } as FileEntry;
describe("Open with selection and platform availability", () => {
  it("supports one file on Linux and Windows", () => {
    expect(openWithUnavailableReason([file], "linux")).toBeNull();
    expect(openWithUnavailableReason([file], "windows")).toBeNull();
  });
  it.each([[], [directory], [file, file]].map(entries => ({ entries })))("explains ineligible selection %#", ({ entries }) => {
    expect(openWithUnavailableReason(entries, "linux")).toBe("Select one regular file to choose an application");
  });
  it("truthfully disables macOS", () => {
    expect(openWithUnavailableReason([file], "macos")).toBe("Open with is not available on macOS yet");
  });
});
