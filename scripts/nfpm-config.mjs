#!/usr/bin/env node
// nfpm-config.mjs — print nfpm's configuration for the .deb or the .rpm
// (scripts/linux-packages.sh). JSON, which nfpm reads as YAML. Paths are
// relative to the repository root.
//
// Usage:  node scripts/nfpm-config.mjs deb|rpm [--repositories]
//   --repositories adds the files and maintainer scripts that register the
//   package repositories (src-tauri/tauri.linux-repos.conf.json, #2001).

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

/** @typedef {"deb" | "rpm"} Format */

// Vulkan, Wayland and xkbcommon load at run time, so no tool finds them.
/** @type {Record<Format, string[]>} */
const DEPENDS = {
  deb: [
    "libc6 (>= 2.35)", "libasound2 | libasound2t64", "libdbus-1-3", "libfontconfig1",
    "libglib2.0-0 | libglib2.0-0t64", "libxkbcommon0", "libxkbcommon-x11-0", "libxcb1", "zlib1g",
    "libwayland-client0", "libvulkan1", "xclip", "wl-clipboard",
  ],
  rpm: [
    "alsa-lib", "dbus-libs", "fontconfig", "glib2", "libxkbcommon", "libxkbcommon-x11", "libxcb",
    "libz.so.1()(64bit)", "libwayland-client", "vulkan-loader", "xclip", "wl-clipboard",
  ],
};
// FFmpeg draws video previews; Fedora's own repositories name it differently.
/** @type {Record<Format, string[]>} */
const RECOMMENDS = {
  deb: ["ffmpeg", "mesa-vulkan-drivers"],
  rpm: ["mesa-vulkan-drivers"],
};

const icon = (/** @type {string} */ file, /** @type {number} */ size) =>
  ({ src: `src-tauri/icons/${file}`, dst: `/usr/share/icons/hicolor/${size}x${size}/apps/tauri-explorer.png` });

/**
 * @param {{ format: Format, version: string, description: string,
 *   repositories?: { files: Record<string, string>, postInstallScript: string, postRemoveScript: string } }} options
 *   `repositories`: the format's section of tauri.linux-repos.conf.json, whose
 *   paths are relative to src-tauri/.
 */
export function nfpmConfig({ format, version, description, repositories }) {
  const fromTauri = (/** @type {string} */ path) => join("src-tauri", path);
  return {
    name: "tauri-explorer",
    arch: "amd64",
    platform: "linux",
    version,
    // The 0.x line follows 1.28.x; rpm has always carried this epoch (#1783).
    ...(format === "rpm" && { release: "1", epoch: "1" }),
    section: "utils",
    priority: "optional",
    maintainer: "xnmp <12470190+xnmp@users.noreply.github.com>",
    description,
    homepage: "https://github.com/xnmp/tauri-explorer",
    license: "MIT",
    depends: DEPENDS[format],
    recommends: RECOMMENDS[format],
    contents: [
      { src: "src-tauri/target/release/tauri-explorer", dst: "/usr/bin/tauri-explorer", file_info: { mode: 0o755 } },
      { src: "packaging/tauri-explorer.desktop", dst: "/usr/share/applications/tauri-explorer.desktop" },
      icon("32x32.png", 32),
      icon("128x128.png", 128),
      icon("128x128@2x.png", 256),
      { src: "LICENSE", dst: "/usr/share/doc/tauri-explorer/copyright" },
      ...Object.entries(repositories?.files ?? {}).map(([dst, src]) => ({ src: fromTauri(src), dst })),
    ],
    ...(repositories && {
      scripts: {
        postinstall: fromTauri(repositories.postInstallScript),
        postremove: fromTauri(repositories.postRemoveScript),
      },
      ...(format === "rpm" && { rpm: { signature: { key_file: "${RPM_KEY_FILE}" } } }),
    }),
  };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const [format, flag] = process.argv.slice(2);
  if ((format !== "deb" && format !== "rpm") || (flag && flag !== "--repositories")) {
    console.error("Usage: node scripts/nfpm-config.mjs deb|rpm [--repositories]");
    process.exit(2);
  }
  const read = (/** @type {string} */ path) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");
  const description = /^description = "(.*)"$/m.exec(read("src-tauri/Cargo.toml"))?.[1] ?? "";
  const repositories = flag ? JSON.parse(read("src-tauri/tauri.linux-repos.conf.json")).bundle.linux[format] : undefined;
  console.log(JSON.stringify(nfpmConfig({ format, version: JSON.parse(read("package.json")).version, description, repositories }), null, 2));
}
