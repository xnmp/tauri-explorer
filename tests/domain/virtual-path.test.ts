/**
 * Virtual (plugin-provided) path helpers (src/lib/domain/virtual-path.ts).
 */

import { describe, it, expect } from "vitest";
import {
  isVirtualPath,
  isVirtualRoot,
  parseVirtualPath,
  virtualScheme,
  virtualBreadcrumbs,
  trashBreadcrumbAnchor,
} from "$lib/domain/virtual-path";
import { toNativeSeparators } from "$lib/domain/path";

describe("isVirtualPath", () => {
  it("recognizes scheme:// paths with a ≥2-char scheme", () => {
    expect(isVirtualPath("demo://")).toBe(true);
    expect(isVirtualPath("demo://a/b")).toBe(true);
    expect(isVirtualPath("keep://note/123")).toBe(true);
  });

  it("does not treat Windows drive letters as virtual", () => {
    expect(isVirtualPath("C://Users")).toBe(false); // single-char scheme
    expect(isVirtualPath("C:/Users")).toBe(false);
    expect(isVirtualPath("C:\\Users")).toBe(false);
  });

  it("rejects real paths and malformed input", () => {
    expect(isVirtualPath("/home/user")).toBe(false);
    expect(isVirtualPath("")).toBe(false);
    expect(isVirtualPath("demo:/single-slash")).toBe(false);
    expect(isVirtualPath("://noscheme")).toBe(false);
    expect(isVirtualPath("not a path")).toBe(false);
  });

  it("is case-insensitive on the scheme", () => {
    expect(isVirtualPath("Demo://x")).toBe(true);
    expect(virtualScheme("DEMO://x")).toBe("demo");
  });
});

describe("isVirtualRoot", () => {
  it("matches only the bare scheme root", () => {
    expect(isVirtualRoot("demo://")).toBe(true);
    expect(isVirtualRoot("demo://a")).toBe(false);
    expect(isVirtualRoot("/home")).toBe(false);
  });
});

describe("parseVirtualPath", () => {
  it("splits scheme and remainder", () => {
    expect(parseVirtualPath("demo://a/b")).toEqual({ scheme: "demo", rest: "a/b" });
    expect(parseVirtualPath("demo://")).toEqual({ scheme: "demo", rest: "" });
  });

  it("returns null for non-virtual input", () => {
    expect(parseVirtualPath("/home/user")).toBeNull();
    expect(parseVirtualPath("C:/Users")).toBeNull();
    expect(parseVirtualPath("")).toBeNull();
  });
});

describe("virtualScheme", () => {
  it("returns the lowercased scheme or null", () => {
    expect(virtualScheme("demo://x")).toBe("demo");
    expect(virtualScheme("/real/path")).toBeNull();
  });
});

describe("virtualBreadcrumbs", () => {
  it("yields scheme-root then one crumb per segment", () => {
    expect(virtualBreadcrumbs("demo://a/b")).toEqual([
      { name: "demo://", path: "demo://" },
      { name: "a", path: "demo://a" },
      { name: "b", path: "demo://a/b" },
    ]);
  });

  it("yields just the root for a bare scheme", () => {
    expect(virtualBreadcrumbs("demo://")).toEqual([{ name: "demo://", path: "demo://" }]);
  });

  it("ignores repeated/trailing slashes", () => {
    expect(virtualBreadcrumbs("demo://a//b/")).toEqual([
      { name: "demo://", path: "demo://" },
      { name: "a", path: "demo://a" },
      { name: "b", path: "demo://a/b" },
    ]);
  });

  it("returns null for non-virtual paths", () => {
    expect(virtualBreadcrumbs("/home/user")).toBeNull();
  });
});

describe("toNativeSeparators bypass", () => {
  it("leaves virtual paths untouched even when targeting backslashes", () => {
    expect(toNativeSeparators("demo://a/b", "\\")).toBe("demo://a/b");
  });

  it("still normalizes real paths", () => {
    expect(toNativeSeparators("C:/Users/x", "\\")).toBe("C:\\Users\\x");
    expect(toNativeSeparators("C:\\Users\\x", "/")).toBe("C:/Users/x");
  });
});

describe("isTrashPath case handling (#1823)", () => {
  it("treats the URI scheme case-insensitively", async () => {
    const { isTrashPath } = await import("$lib/domain/virtual-path");
    expect(isTrashPath("trash://")).toBe(true);
    expect(isTrashPath("Trash://x")).toBe(true);
    expect(isTrashPath("TRASH://x/y")).toBe(true);
    expect(isTrashPath("/home/trash://x")).toBe(false);
    expect(isTrashPath("")).toBe(false);
  });
});

describe("trashBreadcrumbAnchor (#2018)", () => {
  it("collapses the trash:// root crumb into the trash anchor", () => {
    // The address bar showed a root-folder icon followed by a raw "trash://"
    // crumb; the anchor must absorb that crumb so only the trash icon remains.
    expect(trashBreadcrumbAnchor(virtualBreadcrumbs("trash://")!)).toEqual({ path: "trash://", slice: 1 });
  });

  it("keeps crumbs below the Trash root and normalises the root spelling", () => {
    const crumbs = virtualBreadcrumbs("TRASH://abc")!;
    const anchor = trashBreadcrumbAnchor(crumbs)!;
    expect(anchor.path).toBe("trash://");
    expect(crumbs.slice(anchor.slice).map((c) => c.name)).toEqual(["abc"]);
  });

  it("is null outside the Trash", () => {
    expect(trashBreadcrumbAnchor(virtualBreadcrumbs("demo://a")!)).toBeNull();
    expect(trashBreadcrumbAnchor([{ path: "/" }, { path: "/home" }])).toBeNull();
    expect(trashBreadcrumbAnchor([])).toBeNull();
  });
});
