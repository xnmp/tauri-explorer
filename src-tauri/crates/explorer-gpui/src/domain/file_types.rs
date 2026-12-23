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

/// `(label, hex color, icon category)` for each known extension.
fn ext_meta(ext: &str) -> Option<(&'static str, &'static str, Option<IconCategory>)> {
    use IconCategory as C;
    Some(match ext {
        "txt" => ("Text Document", "#2b579a", Some(C::Document)),
        "doc" | "docx" => ("Microsoft Word Document", "#2b579a", Some(C::Document)),
        "pdf" => ("Adobe Acrobat Document", "#d13438", Some(C::Document)),
        "rtf" => ("Rich Text Format", "#2b579a", Some(C::Document)),
        "odt" => ("OpenDocument Text", "#2b579a", Some(C::Document)),
        "xls" | "xlsx" => ("Microsoft Excel Worksheet", "#217346", Some(C::Document)),
        "csv" => ("CSV File", "#217346", Some(C::Document)),
        "ods" => ("OpenDocument Spreadsheet", "#217346", Some(C::Document)),
        "ppt" | "pptx" => (
            "Microsoft PowerPoint Presentation",
            "#d24726",
            Some(C::Document),
        ),
        "odp" => ("OpenDocument Presentation", "#d24726", Some(C::Document)),
        "jpg" | "jpeg" => ("JPEG Image", "#008272", Some(C::Image)),
        "png" => ("PNG Image", "#008272", Some(C::Image)),
        "gif" => ("GIF Image", "#008272", Some(C::Image)),
        "bmp" => ("BMP Image", "#008272", Some(C::Image)),
        "svg" => ("SVG Image", "#008272", Some(C::Image)),
        "webp" => ("WebP Image", "#008272", Some(C::Image)),
        "avif" => ("AVIF Image", "#008272", Some(C::Image)),
        "ico" => ("Icon", "#008272", Some(C::Image)),
        "icns" => ("Apple Icon", "#008272", Some(C::Image)),
        "zip" => ("Compressed (zipped) Folder", "#744da9", Some(C::Archive)),
        "rar" => ("WinRAR Archive", "#744da9", Some(C::Archive)),
        "7z" => ("7-Zip Archive", "#744da9", Some(C::Archive)),
        "tar" => ("TAR Archive", "#744da9", Some(C::Archive)),
        "gz" => ("GZ Archive", "#744da9", Some(C::Archive)),
        "js" => ("JavaScript File", "#f7df1e", Some(C::Code)),
        "ts" => ("TypeScript File", "#3178c6", Some(C::Code)),
        "jsx" => ("React JavaScript File", "#61dafb", Some(C::Code)),
        "tsx" => ("React TypeScript File", "#3178c6", Some(C::Code)),
        "py" => ("Python File", "#3776ab", Some(C::Code)),
        "java" => ("Java File", "#ed8b00", Some(C::Code)),
        "cpp" => ("C++ Source File", "#659ad2", Some(C::Code)),
        "c" => ("C Source File", "#a8b9cc", Some(C::Code)),
        "h" => ("C/C++ Header File", "#a8b9cc", Some(C::Code)),
        "cs" => ("C# Source File", "#68217a", Some(C::Code)),
        "go" => ("Go Source File", "#00add8", Some(C::Code)),
        "rs" => ("Rust Source File", "#dea584", Some(C::Code)),
        "php" => ("PHP File", "#777bb4", Some(C::Code)),
        "rb" => ("Ruby File", "#cc342d", Some(C::Code)),
        "swift" => ("Swift Source File", "#f05138", Some(C::Code)),
        "kt" => ("Kotlin Source File", "#7f52ff", Some(C::Code)),
        "html" | "htm" => ("HTML Document", "#e44d26", Some(C::Code)),
        "css" => ("Cascading Style Sheet", "#264de4", Some(C::Code)),
        "scss" => ("SCSS File", "#cf649a", Some(C::Code)),
        "sass" => ("Sass File", "#cf649a", Some(C::Code)),
        "less" => ("LESS File", "#1d365d", Some(C::Code)),
        "json" => ("JSON File", "#f5a623", Some(C::Code)),
        "xml" => ("XML Document", "#f16529", Some(C::Code)),
        "yaml" | "yml" => ("YAML File", "#cb171e", Some(C::Code)),
        "exe" => ("Application", "#0078d4", Some(C::Executable)),
        "msi" => ("Windows Installer Package", "#0078d4", Some(C::Executable)),
        "bat" => ("Windows Batch File", "#4d4d4d", Some(C::Executable)),
        "cmd" => ("Windows Command Script", "#4d4d4d", Some(C::Executable)),
        "ps1" => ("PowerShell Script", "#012456", Some(C::Executable)),
        "sh" => ("Shell Script", "#4eaa25", Some(C::Executable)),
        "bash" => ("Bash Script", "#4eaa25", Some(C::Executable)),
        "ahk" => ("AutoHotkey Script", "#5f9e54", Some(C::Code)),
        "lnk" => ("Shortcut", "#4273ca", None),
        "dll" => ("Dynamic Link Library", "#6d6d6d", None),
        "sys" => ("System File", "#6d6d6d", None),
        "ini" => ("Configuration Settings", "#6d6d6d", None),
        "cfg" | "conf" => ("Configuration File", "#6d6d6d", None),
        "reg" => ("Registration Entries", "#0078d4", None),
        "mp3" => ("MP3 Audio File", "#f472b6", Some(C::Media)),
        "wav" => ("WAV Audio File", "#f472b6", Some(C::Media)),
        "flac" => ("FLAC Audio File", "#f472b6", Some(C::Media)),
        "ogg" => ("OGG Audio File", "#f472b6", Some(C::Media)),
        "mp4" => ("MP4 Video", "#a855f7", Some(C::Media)),
        "avi" => ("AVI Video", "#a855f7", Some(C::Media)),
        "mkv" => ("MKV Video", "#a855f7", Some(C::Media)),
        "mov" => ("QuickTime Movie", "#a855f7", Some(C::Media)),
        "wmv" => ("Windows Media Video", "#a855f7", Some(C::Media)),
        "ttf" => ("TrueType Font", "#6d6d6d", None),
        "otf" => ("OpenType Font", "#6d6d6d", None),
        "woff" => ("Web Open Font Format", "#6d6d6d", None),
        "woff2" => ("Web Open Font Format 2", "#6d6d6d", None),
        "db" => ("Database File", "#0d9488", None),
        "sql" => ("SQL File", "#0d9488", Some(C::Code)),
        "sqlite" => ("SQLite Database", "#0d9488", None),
        "md" => ("Markdown Document", "#083fa1", Some(C::Document)),
        "log" => ("Log File", "#6d6d6d", None),
        "tmp" => ("Temporary File", "#9ca3af", None),
        _ => return None,
    })
}

fn mapped_type(ext: &str) -> Option<&'static str> {
    ext_meta(ext).map(|(label, _, _)| label)
}

fn mapped_color(ext: &str) -> Option<&'static str> {
    ext_meta(ext).map(|(_, color, _)| color)
}

fn mapped_category(ext: &str) -> Option<IconCategory> {
    ext_meta(ext).and_then(|(_, _, cat)| cat)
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
