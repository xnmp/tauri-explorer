//! Symlink presentation (`symlink.ts`, #2127/#2128): a link's name and icon
//! follow what it points at, so a new link reads as a link, not a copy.

use super::paths::basename;

/// Name for a new link to `name`: `report - Link.pdf`, keeping a file's
/// extension so the link gets its target's icon and opens with the same app.
/// Folders and dotfiles keep their whole name: `docs - Link`, `.bashrc - Link`.
/// A Windows drive (`D:`) goes without its colon, which no name there can have.
pub fn symlink_name(name: &str, is_dir: bool) -> String {
    match name.rfind('.').filter(|&dot| !is_dir && dot > 0) {
        Some(dot) => format!("{} - Link{}", &name[..dot], &name[dot..]),
        None => format!("{} - Link", name.trim_end_matches(':')),
    }
}

/// The name that picks an entry's icon: a file link shows the icon of the
/// file it points at (`config` -> `config.yaml` is YAML). Folders and links
/// without a target keep their own name.
pub fn icon_name<'a>(name: &'a str, is_dir: bool, link_target: Option<&'a str>) -> &'a str {
    match link_target.map(basename) {
        Some(target) if !is_dir && !target.is_empty() => target,
        _ => name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_link_keeps_its_extension_and_folders_and_dotfiles_their_whole_name() {
        assert_eq!(symlink_name("song.mp3", false), "song - Link.mp3");
        assert_eq!(symlink_name("a.tar.gz", false), "a.tar - Link.gz");
        assert_eq!(symlink_name("docs.d", true), "docs.d - Link");
        assert_eq!(symlink_name(".bashrc", false), ".bashrc - Link");
        assert_eq!(symlink_name("README", false), "README - Link");
        assert_eq!(symlink_name("D:", true), "D - Link");
    }

    #[test]
    fn a_file_link_wears_its_targets_name_for_the_icon() {
        assert_eq!(
            icon_name("config", false, Some("/etc/x/config.yaml")),
            "config.yaml"
        );
        assert_eq!(icon_name("Linked", true, Some("/a/Real")), "Linked");
        assert_eq!(icon_name("broken", false, None), "broken");
        assert_eq!(icon_name("plain.txt", false, None), "plain.txt");
    }
}
