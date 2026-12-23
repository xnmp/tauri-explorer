import { existsSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { nfpmConfig } from "../scripts/nfpm-config.mjs";

const repositories = JSON.parse(
  readFileSync(new URL("../src-tauri/tauri.linux-repos.conf.json", import.meta.url), "utf8"),
).bundle.linux;
const base = { version: "1.2.3", description: "Files" };

describe.each(["deb", "rpm"] as const)("nfpmConfig for the .%s", (format) => {
  const plain = nfpmConfig({ format, ...base });
  const registered = nfpmConfig({ format, ...base, repositories: repositories[format] });

  it("does not require the WebView shell's libraries", () => {
    expect(plain.depends.filter((d) => /webkit|gtk/i.test(d))).toEqual([]);
  });

  it("registers a repository only when asked to", () => {
    expect(plain).not.toHaveProperty("scripts");
    const added = registered.contents.slice(plain.contents.length).map((c) => c.dst);
    expect(added).toEqual(Object.keys(repositories[format].files));
    expect(registered.scripts?.postinstall).toBeTruthy();
  });

  it("packs only files this repository has", () => {
    // The repository key is written during the release (scripts/linux-repos.sh prepare).
    const sources = plain.contents.map((c) => c.src);
    const built = "src-tauri/target/release/tauri-explorer";
    expect(sources).toContain(built);
    expect(sources.filter((s) => s !== built && !existsSync(new URL(`../${s}`, import.meta.url)))).toEqual([]);
  });
});

it("keeps the .rpm's epoch, without which 0.x would be older than the 1.28 line", () => {
  expect(nfpmConfig({ format: "rpm", ...base }).epoch).toBe("1");
  expect(nfpmConfig({ format: "deb", ...base })).not.toHaveProperty("epoch");
});
