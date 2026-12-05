//! Entry icons: folder/file glyph by category, coloured like the WebView
//! shell's classic icon pack (`file-types.ts` FILE_COLOR_MAP, `--icon-folder`).

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{px, IntoElement, Styled as _};

use crate::domain::file_types::{self, IconCategory};
use crate::domain::theme::Rgba;
use crate::ui::theme::{hsla, Tokens};

pub fn glyph(name: &str, is_dir: bool, is_git_repo: bool, is_symlink: bool) -> IconName {
    if is_dir {
        return match (is_git_repo, is_symlink) {
            (true, _) => IconName::FolderGit2,
            (_, true) => IconName::FolderSymlink,
            _ => IconName::Folder,
        };
    }
    if is_symlink {
        return IconName::FileSymlink;
    }
    let ext = file_types::extension(name);
    match file_types::icon_category(name, false) {
        IconCategory::Document => IconName::FileText,
        IconCategory::Image => IconName::FileImage,
        IconCategory::Archive => IconName::FileArchive,
        IconCategory::Code => IconName::FileCode,
        IconCategory::Executable => IconName::FileTerminal,
        IconCategory::Media
            if file_types::is_audio(&ext)
                || matches!(ext.as_str(), "mp3" | "wav" | "flac" | "ogg") =>
        {
            IconName::FileMusic
        }
        IconCategory::Media => IconName::FileVideoCamera,
        IconCategory::Default => IconName::File,
    }
}

pub fn entry_icon(
    tokens: &Tokens,
    name: &str,
    is_dir: bool,
    is_git_repo: bool,
    is_symlink: bool,
    size: f32,
) -> impl IntoElement {
    let color = if is_dir {
        tokens.t.folder
    } else {
        file_types::icon_color(name, false)
            .and_then(Rgba::parse)
            .unwrap_or(Rgba::hex(0x6d6d6d))
    };
    Icon::new(glyph(name, is_dir, is_git_repo, is_symlink))
        .with_size(px((size * tokens.scale).round()))
        .text_color(hsla(color))
}
