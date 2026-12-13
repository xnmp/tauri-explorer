//! File type labels, icon colours and icon categories. Generated from
//! `src/lib/domain/file-types.ts` (FILE_TYPE_MAP, FILE_COLOR_MAP,
//! ICON_CATEGORY_MAP and the media extension sets); keep them in sync.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconCategory {
    Document,
    Image,
    Archive,
    Code,
    Media,
    Executable,
    Default,
}

/// Lowercased extension after the last dot; none for dotfiles or no dot.
pub fn extension(name: &str) -> String {
    match name.rfind('.') {
        Some(i) if i > 0 => name[i + 1..].to_lowercase(),
        _ => String::new(),
    }
}

// The media and image sets are the thumbnail backend's own (L:1597): a
// second copy here would drift, labelling a file the backend thumbnails
// as an "EXT File".
fn named(ext: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(format!("f.{ext}"))
}

pub fn is_video(ext: &str) -> bool {
    explorer_platform::thumbnails::is_supported_video(&named(ext))
}

pub fn is_audio(ext: &str) -> bool {
    explorer_platform::thumbnails::is_supported_audio(&named(ext))
}

pub fn is_thumbnail_image(ext: &str) -> bool {
    explorer_platform::thumbnails::is_supported_image(&named(ext))
}

fn mapped_type(ext: &str) -> Option<&'static str> {
    match ext {
        "txt" => Some("Text Document"),
        "doc" => Some("Microsoft Word Document"),
        "docx" => Some("Microsoft Word Document"),
        "pdf" => Some("Adobe Acrobat Document"),
        "rtf" => Some("Rich Text Format"),
        "odt" => Some("OpenDocument Text"),
        "xls" => Some("Microsoft Excel Worksheet"),
        "xlsx" => Some("Microsoft Excel Worksheet"),
        "csv" => Some("CSV File"),
        "ods" => Some("OpenDocument Spreadsheet"),
        "ppt" => Some("Microsoft PowerPoint Presentation"),
        "pptx" => Some("Microsoft PowerPoint Presentation"),
        "odp" => Some("OpenDocument Presentation"),
        "jpg" => Some("JPEG Image"),
        "jpeg" => Some("JPEG Image"),
        "png" => Some("PNG Image"),
        "gif" => Some("GIF Image"),
        "bmp" => Some("BMP Image"),
        "svg" => Some("SVG Image"),
        "webp" => Some("WebP Image"),
        "avif" => Some("AVIF Image"),
        "ico" => Some("Icon"),
        "icns" => Some("Apple Icon"),
        "zip" => Some("Compressed (zipped) Folder"),
        "rar" => Some("WinRAR Archive"),
        "7z" => Some("7-Zip Archive"),
        "tar" => Some("TAR Archive"),
        "gz" => Some("GZ Archive"),
        "js" => Some("JavaScript File"),
        "ts" => Some("TypeScript File"),
        "jsx" => Some("React JavaScript File"),
        "tsx" => Some("React TypeScript File"),
        "py" => Some("Python File"),
        "java" => Some("Java File"),
        "cpp" => Some("C++ Source File"),
        "c" => Some("C Source File"),
        "h" => Some("C/C++ Header File"),
        "cs" => Some("C# Source File"),
        "go" => Some("Go Source File"),
        "rs" => Some("Rust Source File"),
        "php" => Some("PHP File"),
        "rb" => Some("Ruby File"),
        "swift" => Some("Swift Source File"),
        "kt" => Some("Kotlin Source File"),
        "html" => Some("HTML Document"),
        "htm" => Some("HTML Document"),
        "css" => Some("Cascading Style Sheet"),
        "scss" => Some("SCSS File"),
        "sass" => Some("Sass File"),
        "less" => Some("LESS File"),
        "json" => Some("JSON File"),
        "xml" => Some("XML Document"),
        "yaml" => Some("YAML File"),
        "yml" => Some("YAML File"),
        "exe" => Some("Application"),
        "msi" => Some("Windows Installer Package"),
        "bat" => Some("Windows Batch File"),
        "cmd" => Some("Windows Command Script"),
        "ps1" => Some("PowerShell Script"),
        "sh" => Some("Shell Script"),
        "bash" => Some("Bash Script"),
        "ahk" => Some("AutoHotkey Script"),
        "lnk" => Some("Shortcut"),
        "dll" => Some("Dynamic Link Library"),
        "sys" => Some("System File"),
        "ini" => Some("Configuration Settings"),
        "cfg" => Some("Configuration File"),
        "conf" => Some("Configuration File"),
        "reg" => Some("Registration Entries"),
        "mp3" => Some("MP3 Audio File"),
        "wav" => Some("WAV Audio File"),
        "flac" => Some("FLAC Audio File"),
        "ogg" => Some("OGG Audio File"),
        "mp4" => Some("MP4 Video"),
        "avi" => Some("AVI Video"),
        "mkv" => Some("MKV Video"),
        "mov" => Some("QuickTime Movie"),
        "wmv" => Some("Windows Media Video"),
        "ttf" => Some("TrueType Font"),
        "otf" => Some("OpenType Font"),
        "woff" => Some("Web Open Font Format"),
        "woff2" => Some("Web Open Font Format 2"),
        "db" => Some("Database File"),
        "sql" => Some("SQL File"),
        "sqlite" => Some("SQLite Database"),
        "md" => Some("Markdown Document"),
        "log" => Some("Log File"),
        "tmp" => Some("Temporary File"),
        _ => None,
    }
}

fn mapped_color(ext: &str) -> Option<&'static str> {
    match ext {
        "txt" => Some("#2b579a"),
        "doc" => Some("#2b579a"),
        "docx" => Some("#2b579a"),
        "rtf" => Some("#2b579a"),
        "odt" => Some("#2b579a"),
        "pdf" => Some("#d13438"),
        "xls" => Some("#217346"),
        "xlsx" => Some("#217346"),
        "csv" => Some("#217346"),
        "ods" => Some("#217346"),
        "ppt" => Some("#d24726"),
        "pptx" => Some("#d24726"),
        "odp" => Some("#d24726"),
        "jpg" => Some("#008272"),
        "jpeg" => Some("#008272"),
        "png" => Some("#008272"),
        "gif" => Some("#008272"),
        "bmp" => Some("#008272"),
        "svg" => Some("#008272"),
        "webp" => Some("#008272"),
        "ico" => Some("#008272"),
        "icns" => Some("#008272"),
        "avif" => Some("#008272"),
        "zip" => Some("#744da9"),
        "rar" => Some("#744da9"),
        "7z" => Some("#744da9"),
        "tar" => Some("#744da9"),
        "gz" => Some("#744da9"),
        "js" => Some("#f7df1e"),
        "ts" => Some("#3178c6"),
        "jsx" => Some("#61dafb"),
        "tsx" => Some("#3178c6"),
        "py" => Some("#3776ab"),
        "java" => Some("#ed8b00"),
        "cpp" => Some("#659ad2"),
        "c" => Some("#a8b9cc"),
        "h" => Some("#a8b9cc"),
        "cs" => Some("#68217a"),
        "go" => Some("#00add8"),
        "rs" => Some("#dea584"),
        "php" => Some("#777bb4"),
        "rb" => Some("#cc342d"),
        "swift" => Some("#f05138"),
        "kt" => Some("#7f52ff"),
        "html" => Some("#e44d26"),
        "htm" => Some("#e44d26"),
        "css" => Some("#264de4"),
        "scss" => Some("#cf649a"),
        "sass" => Some("#cf649a"),
        "less" => Some("#1d365d"),
        "json" => Some("#f5a623"),
        "xml" => Some("#f16529"),
        "yaml" => Some("#cb171e"),
        "yml" => Some("#cb171e"),
        "exe" => Some("#0078d4"),
        "msi" => Some("#0078d4"),
        "bat" => Some("#4d4d4d"),
        "cmd" => Some("#4d4d4d"),
        "ps1" => Some("#012456"),
        "sh" => Some("#4eaa25"),
        "bash" => Some("#4eaa25"),
        "ahk" => Some("#5f9e54"),
        "lnk" => Some("#4273ca"),
        "dll" => Some("#6d6d6d"),
        "sys" => Some("#6d6d6d"),
        "ini" => Some("#6d6d6d"),
        "cfg" => Some("#6d6d6d"),
        "conf" => Some("#6d6d6d"),
        "reg" => Some("#0078d4"),
        "mp3" => Some("#f472b6"),
        "wav" => Some("#f472b6"),
        "flac" => Some("#f472b6"),
        "ogg" => Some("#f472b6"),
        "mp4" => Some("#a855f7"),
        "avi" => Some("#a855f7"),
        "mkv" => Some("#a855f7"),
        "mov" => Some("#a855f7"),
        "wmv" => Some("#a855f7"),
        "ttf" => Some("#6d6d6d"),
        "otf" => Some("#6d6d6d"),
        "woff" => Some("#6d6d6d"),
        "woff2" => Some("#6d6d6d"),
        "db" => Some("#0d9488"),
        "sql" => Some("#0d9488"),
        "sqlite" => Some("#0d9488"),
        "md" => Some("#083fa1"),
        "log" => Some("#6d6d6d"),
        "tmp" => Some("#9ca3af"),
        _ => None,
    }
}

fn mapped_category(ext: &str) -> Option<IconCategory> {
    match ext {
        "txt" => Some(IconCategory::Document),
        "doc" => Some(IconCategory::Document),
        "docx" => Some(IconCategory::Document),
        "pdf" => Some(IconCategory::Document),
        "rtf" => Some(IconCategory::Document),
        "odt" => Some(IconCategory::Document),
        "xls" => Some(IconCategory::Document),
        "xlsx" => Some(IconCategory::Document),
        "csv" => Some(IconCategory::Document),
        "ods" => Some(IconCategory::Document),
        "ppt" => Some(IconCategory::Document),
        "pptx" => Some(IconCategory::Document),
        "odp" => Some(IconCategory::Document),
        "md" => Some(IconCategory::Document),
        "jpg" => Some(IconCategory::Image),
        "jpeg" => Some(IconCategory::Image),
        "png" => Some(IconCategory::Image),
        "gif" => Some(IconCategory::Image),
        "bmp" => Some(IconCategory::Image),
        "svg" => Some(IconCategory::Image),
        "webp" => Some(IconCategory::Image),
        "ico" => Some(IconCategory::Image),
        "icns" => Some(IconCategory::Image),
        "avif" => Some(IconCategory::Image),
        "zip" => Some(IconCategory::Archive),
        "rar" => Some(IconCategory::Archive),
        "7z" => Some(IconCategory::Archive),
        "tar" => Some(IconCategory::Archive),
        "gz" => Some(IconCategory::Archive),
        "js" => Some(IconCategory::Code),
        "ts" => Some(IconCategory::Code),
        "jsx" => Some(IconCategory::Code),
        "tsx" => Some(IconCategory::Code),
        "py" => Some(IconCategory::Code),
        "java" => Some(IconCategory::Code),
        "cpp" => Some(IconCategory::Code),
        "c" => Some(IconCategory::Code),
        "h" => Some(IconCategory::Code),
        "cs" => Some(IconCategory::Code),
        "go" => Some(IconCategory::Code),
        "rs" => Some(IconCategory::Code),
        "php" => Some(IconCategory::Code),
        "rb" => Some(IconCategory::Code),
        "swift" => Some(IconCategory::Code),
        "kt" => Some(IconCategory::Code),
        "html" => Some(IconCategory::Code),
        "htm" => Some(IconCategory::Code),
        "css" => Some(IconCategory::Code),
        "scss" => Some(IconCategory::Code),
        "sass" => Some(IconCategory::Code),
        "less" => Some(IconCategory::Code),
        "json" => Some(IconCategory::Code),
        "xml" => Some(IconCategory::Code),
        "yaml" => Some(IconCategory::Code),
        "yml" => Some(IconCategory::Code),
        "sql" => Some(IconCategory::Code),
        "ahk" => Some(IconCategory::Code),
        "mp3" => Some(IconCategory::Media),
        "wav" => Some(IconCategory::Media),
        "flac" => Some(IconCategory::Media),
        "ogg" => Some(IconCategory::Media),
        "mp4" => Some(IconCategory::Media),
        "avi" => Some(IconCategory::Media),
        "mkv" => Some(IconCategory::Media),
        "mov" => Some(IconCategory::Media),
        "wmv" => Some(IconCategory::Media),
        "exe" => Some(IconCategory::Executable),
        "msi" => Some(IconCategory::Executable),
        "bat" => Some(IconCategory::Executable),
        "cmd" => Some(IconCategory::Executable),
        "ps1" => Some(IconCategory::Executable),
        "sh" => Some(IconCategory::Executable),
        "bash" => Some(IconCategory::Executable),
        _ => None,
    }
}

/// Windows 11 style type label ("File folder", "PNG Image", "XYZ File").
pub fn type_label(name: &str, is_dir: bool) -> String {
    if is_dir {
        return "File folder".into();
    }
    let ext = extension(name);
    if let Some(label) = mapped_type(&ext) {
        return label.into();
    }
    if is_video(&ext) {
        return format!("{} Video", ext.to_uppercase());
    }
    if is_audio(&ext) {
        return format!("{} Audio File", ext.to_uppercase());
    }
    if ext.is_empty() {
        "File".into()
    } else {
        format!("{} File", ext.to_uppercase())
    }
}

/// Icon colour as `#rrggbb`; `None` for directories (folder colour is themed).
pub fn icon_color(name: &str, is_dir: bool) -> Option<&'static str> {
    if is_dir {
        return None;
    }
    let ext = extension(name);
    Some(mapped_color(&ext).unwrap_or(if is_video(&ext) {
        "#a855f7"
    } else if is_audio(&ext) {
        "#f472b6"
    } else {
        "#6d6d6d"
    }))
}

/// `isImageFile` for a file name: a raster image the thumbnail backend
/// decodes (`THUMBNAIL_EXTENSIONS`).
pub fn is_image_name(name: &str) -> bool {
    is_thumbnail_image(&extension(name))
}

pub fn icon_category(name: &str, is_dir: bool) -> IconCategory {
    if is_dir {
        return IconCategory::Default;
    }
    let ext = extension(name);
    mapped_category(&ext).unwrap_or(if is_video(&ext) || is_audio(&ext) {
        IconCategory::Media
    } else {
        IconCategory::Default
    })
}

/// Well-known extensionless or dotfiles that are plain text (`KNOWN_TEXT_FILES`).
const KNOWN_TEXT_FILES: &[&str] = &[
    ".gitignore",
    ".gitattributes",
    ".gitmodules",
    ".dockerignore",
    ".editorconfig",
    ".eslintrc",
    ".prettierrc",
    ".npmrc",
    ".nvmrc",
    ".env",
    ".envrc",
    ".flake8",
    "Dockerfile",
    "Makefile",
    "Gemfile",
    "Procfile",
    "Rakefile",
    "Justfile",
    "Vagrantfile",
    "Brewfile",
    "CMakeLists.txt",
    "PKGBUILD",
    "LICENSE",
    "CHANGELOG",
    "AUTHORS",
    "CONTRIBUTORS",
    "CODEOWNERS",
];

/// Text extensions outside the icon category map (`EXTRA_TEXT_EXTENSIONS`).
const EXTRA_TEXT_EXTENSIONS: &[&str] = &[
    "txt",
    "md",
    "log",
    "cfg",
    "ini",
    "toml",
    "conf",
    "sh",
    "bash",
    "zsh",
    "fish",
    "env",
    "properties",
    "patch",
    "diff",
    "lock",
    "gitignore",
    "dockerignore",
    "editorconfig",
    "svelte",
    "vue",
    "lua",
    "pl",
    "pm",
    "r",
    "tex",
    "bib",
    "csv",
    "tsv",
];

/// "document" icon extensions that are binary containers, not text.
const BINARY_DOCUMENT_EXTENSIONS: &[&str] = &[
    "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "pdf",
];

/// `isTextFile`: a text or code file the preview can show as text.
pub fn is_text_file(name: &str, is_dir: bool) -> bool {
    if is_dir {
        return false;
    }
    if KNOWN_TEXT_FILES.contains(&name) {
        return true;
    }
    let ext = extension(name);
    if BINARY_DOCUMENT_EXTENSIONS.contains(&ext.as_str()) {
        return false;
    }
    matches!(
        mapped_category(&ext),
        Some(IconCategory::Code | IconCategory::Document)
    ) || EXTRA_TEXT_EXTENSIONS.contains(&ext.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_files_follow_the_webview_rules() {
        for name in ["a.txt", "a.rs", "Makefile", ".gitignore", "a.csv", "a.toml"] {
            assert!(is_text_file(name, false), "{name}");
        }
        for name in ["a.docx", "a.pdf", "a.png", "a.bin", "noext"] {
            assert!(!is_text_file(name, false), "{name}");
        }
        assert!(!is_text_file("a.txt", true), "folders are never text");
    }

    #[test]
    fn labels_match_the_webview_table() {
        assert_eq!(type_label("src", true), "File folder");
        assert_eq!(type_label("a.PNG", false), "PNG Image");
        assert_eq!(
            type_label("archive.zip", false),
            "Compressed (zipped) Folder"
        );
        assert_eq!(type_label("clip.webm", false), "WEBM Video");
        assert_eq!(type_label("song.opus", false), "OPUS Audio File");
        assert_eq!(type_label("data.xyz", false), "XYZ File");
        assert_eq!(type_label(".bashrc", false), "File");
        assert_eq!(type_label("Makefile", false), "File");
    }

    /// L:1597, `57b78535b`: every extension the thumbnail backend makes a
    /// media thumbnail for is labelled, coloured and categorised as media,
    /// and every image it decodes counts as an image file.
    #[test]
    fn every_thumbnailed_media_extension_reads_as_media() {
        use crate::domain::thumbnails;
        let candidates = [
            "mp4", "mov", "mkv", "webm", "avi", "wmv", "flv", "m4v", "mpg", "mpeg", "m4a", "mp3",
            "flac", "ogg", "opus", "aac", "wma", "m4b", "aiff", "alac", "wav", "3gp", "ts", "jpg",
            "jpeg", "png", "gif", "webp", "bmp", "icns", "avif", "svg", "txt",
        ];
        let mut media = 0;
        for ext in candidates {
            let name = format!("clip.{ext}");
            if thumbnails::is_media(&name) {
                media += 1;
                let label = type_label(&name, false);
                assert!(
                    label.contains("Video") || label.contains("Audio") || label.contains("Movie"),
                    "{ext}: {label}"
                );
                assert_ne!(icon_color(&name, false), Some("#6d6d6d"), "{ext}");
                assert_eq!(icon_category(&name, false), IconCategory::Media, "{ext}");
            }
            assert_eq!(
                is_image_name(&name),
                thumbnails::is_thumbnailable(&name),
                "{ext}"
            );
        }
        assert!(media >= 20, "the backend's media set: {media}");
    }

    #[test]
    fn colors_and_categories_fall_back_by_media_kind() {
        assert_eq!(icon_color("x.pdf", false), Some("#d13438"));
        assert_eq!(icon_color("x.webm", false), Some("#a855f7"));
        assert_eq!(icon_color("x.unknown", false), Some("#6d6d6d"));
        assert_eq!(icon_color("dir", true), None);
        assert_eq!(icon_category("x.flac", false), IconCategory::Media);
        assert_eq!(icon_category("x.zip", false), IconCategory::Archive);
    }
}
