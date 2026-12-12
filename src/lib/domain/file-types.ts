/**
 * File type detection and display utilities.
 * Extracted from FileItem.svelte for reusability and maintainability.
 */

import { iconEntry } from "./symlink";
import type { FileEntry } from "./file";
import { compactRelativeTime } from "./relative-time";
import { isVirtualPath } from "./virtual-path";

/** Formats supported by the native crop encoder; requires a local file. */
export function isCroppableImage(entry: FileEntry): boolean {
  return entry.kind === "file" && !isVirtualPath(entry.path)
    && /\.(jpe?g|png|gif|webp|bmp|svg|avif|icns)$/i.test(entry.name);
}

// Constructing Intl state per visible row costs ~100µs of ICU setup. Keep one
// formatter for the absolute-date tooltip that accompanies relative labels.
const absoluteDateFormatter = new Intl.DateTimeFormat(undefined, {
  month: "numeric",
  day: "numeric",
  year: "numeric",
  hour: "numeric",
  minute: "2-digit",
});

/** File type descriptive names - Windows 11 style */
const FILE_TYPE_MAP: Record<string, string> = {
  // Documents
  txt: "Text Document",
  doc: "Microsoft Word Document",
  docx: "Microsoft Word Document",
  pdf: "Adobe Acrobat Document",
  rtf: "Rich Text Format",
  odt: "OpenDocument Text",

  // Spreadsheets
  xls: "Microsoft Excel Worksheet",
  xlsx: "Microsoft Excel Worksheet",
  csv: "CSV File",
  ods: "OpenDocument Spreadsheet",

  // Presentations
  ppt: "Microsoft PowerPoint Presentation",
  pptx: "Microsoft PowerPoint Presentation",
  odp: "OpenDocument Presentation",

  // Images
  jpg: "JPEG Image",
  jpeg: "JPEG Image",
  png: "PNG Image",
  gif: "GIF Image",
  bmp: "BMP Image",
  svg: "SVG Image",
  webp: "WebP Image",
  avif: "AVIF Image",
  ico: "Icon",
  icns: "Apple Icon",

  // Archives
  zip: "Compressed (zipped) Folder",
  rar: "WinRAR Archive",
  "7z": "7-Zip Archive",
  tar: "TAR Archive",
  gz: "GZ Archive",

  // Code
  js: "JavaScript File",
  ts: "TypeScript File",
  jsx: "React JavaScript File",
  tsx: "React TypeScript File",
  py: "Python File",
  java: "Java File",
  cpp: "C++ Source File",
  c: "C Source File",
  h: "C/C++ Header File",
  cs: "C# Source File",
  go: "Go Source File",
  rs: "Rust Source File",
  php: "PHP File",
  rb: "Ruby File",
  swift: "Swift Source File",
  kt: "Kotlin Source File",

  // Web
  html: "HTML Document",
  htm: "HTML Document",
  css: "Cascading Style Sheet",
  scss: "SCSS File",
  sass: "Sass File",
  less: "LESS File",
  json: "JSON File",
  xml: "XML Document",
  yaml: "YAML File",
  yml: "YAML File",

  // Executables & Scripts
  exe: "Application",
  msi: "Windows Installer Package",
  bat: "Windows Batch File",
  cmd: "Windows Command Script",
  ps1: "PowerShell Script",
  sh: "Shell Script",
  bash: "Bash Script",
  ahk: "AutoHotkey Script",
  lnk: "Shortcut",

  // System
  dll: "Dynamic Link Library",
  sys: "System File",
  ini: "Configuration Settings",
  cfg: "Configuration File",
  conf: "Configuration File",
  reg: "Registration Entries",

  // Media
  mp3: "MP3 Audio File",
  wav: "WAV Audio File",
  flac: "FLAC Audio File",
  ogg: "OGG Audio File",
  mp4: "MP4 Video",
  avi: "AVI Video",
  mkv: "MKV Video",
  mov: "QuickTime Movie",
  wmv: "Windows Media Video",

  // Fonts
  ttf: "TrueType Font",
  otf: "OpenType Font",
  woff: "Web Open Font Format",
  woff2: "Web Open Font Format 2",

  // Data
  db: "Database File",
  sql: "SQL File",
  sqlite: "SQLite Database",

  // Misc
  md: "Markdown Document",
  log: "Log File",
  tmp: "Temporary File",
};

/** File icon colors - Windows 11 style */
const FILE_COLOR_MAP: Record<string, string> = {
  // Documents - Blue
  txt: "#2b579a", doc: "#2b579a", docx: "#2b579a", rtf: "#2b579a", odt: "#2b579a",

  // PDF - Red
  pdf: "#d13438",

  // Spreadsheets - Green
  xls: "#217346", xlsx: "#217346", csv: "#217346", ods: "#217346",

  // Presentations - Orange
  ppt: "#d24726", pptx: "#d24726", odp: "#d24726",

  // Images - Teal/Cyan
  jpg: "#008272", jpeg: "#008272", png: "#008272", gif: "#008272",
  bmp: "#008272", svg: "#008272", webp: "#008272", ico: "#008272", icns: "#008272", avif: "#008272",

  // Archives - Purple
  zip: "#744da9", rar: "#744da9", "7z": "#744da9", tar: "#744da9", gz: "#744da9",

  // Code - Various
  js: "#f7df1e", ts: "#3178c6", jsx: "#61dafb", tsx: "#3178c6",
  py: "#3776ab", java: "#ed8b00", cpp: "#659ad2", c: "#a8b9cc",
  h: "#a8b9cc", cs: "#68217a", go: "#00add8", rs: "#dea584",
  php: "#777bb4", rb: "#cc342d", swift: "#f05138", kt: "#7f52ff",

  // Web
  html: "#e44d26", htm: "#e44d26", css: "#264de4", scss: "#cf649a",
  sass: "#cf649a", less: "#1d365d", json: "#f5a623", xml: "#f16529",
  yaml: "#cb171e", yml: "#cb171e",

  // Executables
  exe: "#0078d4", msi: "#0078d4", bat: "#4d4d4d", cmd: "#4d4d4d",
  ps1: "#012456", sh: "#4eaa25", bash: "#4eaa25", ahk: "#5f9e54",

  // Shortcut - Blue
  lnk: "#4273ca",

  // System - Gray
  dll: "#6d6d6d", sys: "#6d6d6d", ini: "#6d6d6d", cfg: "#6d6d6d",
  conf: "#6d6d6d", reg: "#0078d4",

  // Media
  mp3: "#f472b6", wav: "#f472b6", flac: "#f472b6", ogg: "#f472b6",
  mp4: "#a855f7", avi: "#a855f7", mkv: "#a855f7", mov: "#a855f7", wmv: "#a855f7",

  // Fonts - Gray
  ttf: "#6d6d6d", otf: "#6d6d6d", woff: "#6d6d6d", woff2: "#6d6d6d",

  // Data - Teal
  db: "#0d9488", sql: "#0d9488", sqlite: "#0d9488",

  // Misc
  md: "#083fa1", log: "#6d6d6d", tmp: "#9ca3af",
};

/** Icon categories for different SVG paths */
export type IconCategory = "document" | "image" | "archive" | "code" | "media" | "executable" | "default";

const ICON_CATEGORY_MAP: Record<string, IconCategory> = {
  // Documents
  txt: "document", doc: "document", docx: "document", pdf: "document",
  rtf: "document", odt: "document", xls: "document", xlsx: "document",
  csv: "document", ods: "document", ppt: "document", pptx: "document",
  odp: "document", md: "document",

  // Images
  jpg: "image", jpeg: "image", png: "image", gif: "image",
  bmp: "image", svg: "image", webp: "image", ico: "image", icns: "image", avif: "image",

  // Archives
  zip: "archive", rar: "archive", "7z": "archive", tar: "archive", gz: "archive",

  // Code
  js: "code", ts: "code", jsx: "code", tsx: "code", py: "code",
  java: "code", cpp: "code", c: "code", h: "code", cs: "code",
  go: "code", rs: "code", php: "code", rb: "code", swift: "code",
  kt: "code", html: "code", htm: "code", css: "code", scss: "code",
  sass: "code", less: "code", json: "code", xml: "code", yaml: "code",
  yml: "code", sql: "code", ahk: "code",

  // Media
  mp3: "media", wav: "media", flac: "media", ogg: "media",
  mp4: "media", avi: "media", mkv: "media", mov: "media", wmv: "media",

  // Executables
  exe: "executable", msi: "executable", bat: "executable", cmd: "executable",
  ps1: "executable", sh: "executable", bash: "executable",
};

/** Extract file extension from filename (empty if no dot or dot-only prefix like ".gitignore") */
export function getExtension(name: string): string {
  const dotIndex = name.lastIndexOf(".");
  if (dotIndex <= 0) return "";
  return name.slice(dotIndex + 1).toLowerCase();
}

// Media extensions are also the fallback for the type, colour and icon
// tables, so every file that gets a media thumbnail is labelled as media.
/** Video extensions that support frame-extraction thumbnails (requires ffmpeg) */
const VIDEO_THUMBNAIL_EXTENSIONS = new Set([
  "mp4", "mov", "mkv", "webm", "avi", "wmv", "flv", "m4v", "mpg", "mpeg",
]);

/** Audio extensions that may carry embedded cover art (thumbnail via ffmpeg) */
const AUDIO_THUMBNAIL_EXTENSIONS = new Set([
  "m4a", "mp3", "flac", "ogg", "opus", "aac", "wma", "m4b", "aiff", "alac",
]);

/** Get descriptive file type from entry - Windows 11 style */
export function getFileType(entry: FileEntry): string {
  if (entry.kind === "directory") {
    return "File folder";
  }

  const ext = getExtension(entry.name);
  if (FILE_TYPE_MAP[ext]) return FILE_TYPE_MAP[ext];
  if (VIDEO_THUMBNAIL_EXTENSIONS.has(ext)) return `${ext.toUpperCase()} Video`;
  if (AUDIO_THUMBNAIL_EXTENSIONS.has(ext)) return `${ext.toUpperCase()} Audio File`;
  return ext ? `${ext.toUpperCase()} File` : "File";
}

/** Get icon color based on file extension - Windows 11 style colors */
export function getFileIconColor(entry: FileEntry): string {
  if (entry.kind === "directory") {
    return ""; // Handled by folder-specific styling
  }

  const ext = getExtension(iconEntry(entry).name);
  return FILE_COLOR_MAP[ext]
    || (VIDEO_THUMBNAIL_EXTENSIONS.has(ext) ? FILE_COLOR_MAP.mp4
      : AUDIO_THUMBNAIL_EXTENSIONS.has(ext) ? FILE_COLOR_MAP.mp3
      : "#6d6d6d"); // Default gray
}

/** Get file icon category for different SVG paths */
export function getFileIconCategory(entry: FileEntry): IconCategory {
  if (entry.kind === "directory") return "default";

  const ext = getExtension(entry.name);
  if (ICON_CATEGORY_MAP[ext]) return ICON_CATEGORY_MAP[ext];
  return VIDEO_THUMBNAIL_EXTENSIONS.has(ext) || AUDIO_THUMBNAIL_EXTENSIONS.has(ext) ? "media" : "default";
}

/** Image extensions that support thumbnail generation */
const THUMBNAIL_EXTENSIONS = new Set(["jpg", "jpeg", "png", "gif", "webp", "bmp", "icns", "avif"]);

/** Check if an entry is a Windows `.lnk` shortcut file. */
export function isShortcut(entry: FileEntry): boolean {
  return entry.kind === "file" && entry.name.toLowerCase().endsWith(".lnk");
}

/**
 * Check if a directory entry is a git repo root (backend-flagged `is_git_repo`,
 * set after the backend validates the directory as a Git repository — see
 * `src-tauri/src/files/mod.rs::metadata_to_entry`). Never true for files,
 * even if `is_git_repo` were somehow set on one (defensive: the flag should
 * only ever appear on directories, but icon selection shouldn't trust that
 * blindly). A symlinked directory takes priority over the repo badge (#463) —
 * callers combine this with `is_symlink` when picking the rendered icon.
 */
export function isGitRepoFolder(entry: FileEntry): boolean {
  return entry.kind === "directory" && entry.is_git_repo === true;
}

/** Check if a file is an image that supports thumbnails */
export function isImageFile(entry: FileEntry): boolean {
  if (entry.kind === "directory") return false;
  const ext = getExtension(entry.name);
  return THUMBNAIL_EXTENSIONS.has(ext);
}

/**
 * Check if a file is an SVG. SVGs are vector images the webview can render
 * natively from their source, so they preview as images without going through
 * the raster thumbnail backend (which can't decode them) — kept separate from
 * {@link isImageFile} for that reason.
 */
export function isSvgFile(entry: FileEntry): boolean {
  if (entry.kind === "directory") return false;
  return getExtension(entry.name) === "svg";
}

/**
 * Check if a file gets a media thumbnail via ffmpeg — a video frame, or the
 * embedded cover art of an audio file (m4a, mp3, …). Both go through the same
 * backend command (`get_video_thumbnail_data`).
 */
export function isVideoFile(entry: FileEntry): boolean {
  if (entry.kind === "directory") return false;
  const ext = getExtension(entry.name);
  return VIDEO_THUMBNAIL_EXTENSIONS.has(ext) || AUDIO_THUMBNAIL_EXTENSIONS.has(ext);
}

/** Video identity, excluding audio cover art that shares the thumbnail API. */
export function isVideoMediaFile(entry: FileEntry): boolean {
  return entry.kind === "file" && VIDEO_THUMBNAIL_EXTENSIONS.has(getExtension(entry.name));
}

/** Labels for well-known extensionless files */
const EXTENSIONLESS_LABELS: Record<string, string> = {
  "Dockerfile": "DOCK",
  "Makefile": "MAKE",
  "Vagrantfile": "VGRNT",
  "Procfile": "PROC",
  "Rakefile": "RAKE",
  "Gemfile": "GEM",
  "Brewfile": "BREW",
  "Justfile": "JUST",
  "CMakeLists.txt": "CMAKE",
  "PKGBUILD": "PKG",
};

/** Max characters for an extension label before truncating */
const MAX_EXT_LABEL_LENGTH = 5;

/** Get uppercase extension label for display on file icons (e.g. "TS", "JSON") */
export function getFileExtensionLabel(entry: FileEntry): string {
  if (entry.kind === "directory") return "";
  const ext = getExtension(entry.name);
  if (!ext) return EXTENSIONLESS_LABELS[entry.name] ?? "";
  const label = ext.toUpperCase();
  if (label.length > MAX_EXT_LABEL_LENGTH) return label.slice(0, MAX_EXT_LABEL_LENGTH);
  return label;
}

/** Well-known extensionless or dotfiles that are plaintext */
const KNOWN_TEXT_FILES = new Set([
  ".gitignore", ".gitattributes", ".gitmodules",
  ".dockerignore", ".editorconfig", ".eslintrc", ".prettierrc",
  ".npmrc", ".nvmrc", ".env", ".envrc", ".flake8",
  "Dockerfile", "Makefile", "Gemfile", "Procfile",
  "Rakefile", "Justfile", "Vagrantfile", "Brewfile",
  "CMakeLists.txt", "PKGBUILD", "LICENSE", "CHANGELOG",
  "AUTHORS", "CONTRIBUTORS", "CODEOWNERS",
]);

/** Additional text extensions not in ICON_CATEGORY_MAP */
const EXTRA_TEXT_EXTENSIONS = new Set([
  "txt", "md", "log", "cfg", "ini", "toml", "conf",
  "sh", "bash", "zsh", "fish",      // Shell scripts
  "env", "properties",               // Config files
  "patch", "diff",                   // Diffs
  "lock",                            // Lock files
  "gitignore", "dockerignore",       // Ignore files (when extracted as ext)
  "editorconfig",
  "svelte", "vue",                   // Frontend templates
  "lua", "pl", "pm",                 // Scripting languages
  "r",                               // R language
  "tex", "bib",                      // LaTeX
  "csv", "tsv",                      // Data files
]);

/** "document" icon extensions that are binary containers, not text. */
const BINARY_DOCUMENT_EXTENSIONS = new Set([
  "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "pdf",
]);

/** Check if a file is a text/code file that can be previewed */
export function isTextFile(entry: FileEntry): boolean {
  if (entry.kind === "directory") return false;

  // Check well-known extensionless/dot filenames
  if (KNOWN_TEXT_FILES.has(entry.name)) return true;

  const ext = getExtension(entry.name);
  if (BINARY_DOCUMENT_EXTENSIONS.has(ext)) return false;
  const category = ICON_CATEGORY_MAP[ext];
  if (category === "code" || category === "document") return true;
  if (EXTRA_TEXT_EXTENSIONS.has(ext)) return true;

  return false;
}

/** Check if a file is a PDF */
export function isPdfFile(entry: FileEntry): boolean {
  if (entry.kind === "directory") return false;
  return getExtension(entry.name) === "pdf";
}

/** Check if a file is a ZIP archive (previewable as a folder-style listing). */
export function isZipFile(entry: FileEntry): boolean {
  if (entry.kind === "directory") return false;
  return getExtension(entry.name) === "zip";
}

/**
 * Format a timestamp as a compact elapsed interval for file-list and metadata
 * displays. Returns "" for unparseable input instead of "Invalid Date".
 */
export function formatDate(isoString: string, now = new Date()): string {
  const date = new Date(isoString);
  if (Number.isNaN(date.getTime())) return "";
  return compactRelativeTime(now.getTime() - date.getTime());
}

/** Format an absolute timestamp for the file-list relative-date tooltip. */
export function formatAbsoluteDate(isoString: string): string {
  const date = new Date(isoString);
  if (Number.isNaN(date.getTime())) return "";
  return absoluteDateFormatter.format(date);
}
