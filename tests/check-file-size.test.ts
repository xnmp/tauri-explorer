import { describe, expect, it } from "vitest";
import { FILE_LINE_LIMIT, checkFileSizes, countLines, limitedLines, sourceFiles } from "../scripts/check-file-size.mjs";

describe("countLines", () => {
  it("counts like wc -l for newline-terminated text", () => {
    expect(countLines("")).toBe(0);
    expect(countLines("a\n")).toBe(1);
    expect(countLines("a\nb\n")).toBe(2);
  });
  it("counts a final unterminated line", () => {
    expect(countLines("a\nb")).toBe(2);
    expect(countLines("\n\n")).toBe(2);
  });
});

describe("limitedLines", () => {
  const code = "fn a() {}\n\n";
  it("leaves out a Rust file's trailing test module", () => {
    expect(limitedLines("a.rs", `${code}#[cfg(test)]\nmod tests {\n    use super::*;\n}\n`)).toBe(2);
    expect(limitedLines("a.rs", `${code}#[cfg(all(test, unix))]\n#[allow(dead_code)]\nmod tests {\n}\n`)).toBe(2);
  });
  it("counts test-only items that are not a module, and other files whole", () => {
    expect(limitedLines("a.rs", `${code}#[cfg(test)]\nfn b() {}\n`)).toBe(4);
    expect(limitedLines("a.ts", `${code}#[cfg(test)]\nmod tests {\n}\n`)).toBe(5);
  });
});

describe("sourceFiles", () => {
  it("holds the frontend and the crates the released app is built from", () => {
    const files = sourceFiles(process.cwd());
    expect(files).toContain("src/lib/domain/file.ts");
    for (const crate of ["explorer-gpui", "explorer-platform", "explorer-core"]) {
      expect(files).toContain(`src-tauri/crates/${crate}/src/lib.rs`);
    }
    expect(files.some((file) => file.includes("/vendor/"))).toBe(false);
  });
});

describe("checkFileSizes", () => {
  const limit = 10;
  it("passes files at or below the limit", () => {
    expect(checkFileSizes([{ path: "src/a.ts", lines: 10 }, { path: "src/b.ts", lines: 0 }], {}, limit)).toEqual({ errors: [], notes: [] });
  });
  it("fails a file over the limit without an entry", () => {
    const { errors } = checkFileSizes([{ path: "src/big.ts", lines: 11 }], {}, limit);
    expect(errors).toHaveLength(1);
    expect(errors[0]).toContain("src/big.ts: 11 lines exceeds the 10-line limit");
  });
  it("passes an allowlisted file at its entry", () => {
    expect(checkFileSizes([{ path: "src/big.ts", lines: 40 }], { "src/big.ts": 40 }, limit)).toEqual({ errors: [], notes: [] });
  });
  it("passes an allowlisted file below its entry, noting the tighter value", () => {
    const result = checkFileSizes([{ path: "src/big.ts", lines: 30 }], { "src/big.ts": 40 }, limit);
    expect(result.errors).toEqual([]);
    expect(result.notes[0]).toContain("lower the entry");
  });
  it("fails an allowlisted file that grew past its entry", () => {
    const { errors } = checkFileSizes([{ path: "src/big.ts", lines: 41 }], { "src/big.ts": 40 }, limit);
    expect(errors[0]).toContain("grew to 41 lines, past its allowlist entry of 40");
  });
  it("fails a stale entry for a file now within the limit", () => {
    const { errors } = checkFileSizes([{ path: "src/split.ts", lines: 10 }], { "src/split.ts": 900 }, limit);
    expect(errors[0]).toContain("remove its stale allowlist entry");
  });
  it("fails an entry whose file no longer exists", () => {
    const { errors } = checkFileSizes([], { "src/gone.ts": 900 }, limit);
    expect(errors[0]).toContain("src/gone.ts: allowlisted (900) but no longer exists");
  });
  it("does not treat inherited object keys as entries", () => {
    const { errors } = checkFileSizes([{ path: "constructor", lines: 11 }], {}, limit);
    expect(errors[0]).toContain("exceeds");
  });
  it("reports every failure, not just the first", () => {
    const { errors } = checkFileSizes([{ path: "src/a.ts", lines: 11 }, { path: "src/b.ts", lines: 50 }], { "src/b.ts": 20, "src/c.ts": 30 }, limit);
    expect(errors).toHaveLength(3);
  });
  it("defaults to the 1000-line limit", () => {
    expect(FILE_LINE_LIMIT).toBe(1000);
    expect(checkFileSizes([{ path: "src/a.ts", lines: 1000 }], {}).errors).toEqual([]);
    expect(checkFileSizes([{ path: "src/a.ts", lines: 1001 }], {}).errors).toHaveLength(1);
  });
});
