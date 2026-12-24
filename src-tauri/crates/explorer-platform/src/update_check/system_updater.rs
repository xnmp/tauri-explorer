//! Which system updater delivers releases to this install (#2001), so the
//! notice can name it.
//!
//! The `.deb` and `.rpm` register the project's repository when they are
//! installed (`packaging/linux-repos/`), unless the build shipped without one.
//! Users and distribution upgrades can switch it off, so the notice names a
//! system updater only while its source is there and enabled.

use super::eligibility::{Bundle, InstallFacts, Os};
use serde::Serialize;

const APT_SOURCE: &str = "/etc/apt/sources.list.d/tauri-explorer.sources";
const DNF_REPO: &str = "/etc/yum.repos.d/tauri-explorer.repo";
/// Present on Arch and its derivatives, where a `Deb` binary can only come
/// from `arch_install.sh` (or the AUR) repacking the `.deb`.
const PACMAN_CONFIG: &str = "/etc/pacman.conf";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SystemUpdater {
    Apt,
    Dnf,
    /// `arch_install.sh`, which repacks the `.deb` as `tauri-explorer-bin`.
    Arch,
    /// The flake or profile that installed it (#2126).
    Nix,
}

/// Where every Nix install runs from.
const NIX_STORE: &str = "/nix/store";

pub fn detect(facts: &InstallFacts) -> Option<SystemUpdater> {
    detect_with(facts, |path| std::fs::read_to_string(path).ok())
}

/// The same for an executable without Tauri's bundle metadata (the native
/// shell): a copy under `/usr` came from a system package, one in the Nix
/// store from Nix.
pub fn detect_for_executable(exe: &std::path::Path) -> Option<SystemUpdater> {
    if exe.starts_with(NIX_STORE) {
        return Some(SystemUpdater::Nix);
    }
    if Os::current() != Os::Linux || !exe.starts_with("/usr") {
        return None;
    }
    [Bundle::Deb, Bundle::Rpm].into_iter().find_map(|bundle| {
        detect(&InstallFacts {
            os: Os::Linux,
            bundle: Some(bundle),
            replaceable_appimage: false,
            macos_app: false,
        })
    })
}

fn detect_with(
    facts: &InstallFacts,
    read: impl Fn(&str) -> Option<String>,
) -> Option<SystemUpdater> {
    let enabled = |path| read(path).is_some_and(|text| !is_disabled(&text));
    match (facts.os, facts.bundle) {
        (Os::Linux, Some(Bundle::Deb)) if enabled(APT_SOURCE) => Some(SystemUpdater::Apt),
        (Os::Linux, Some(Bundle::Deb)) if read(PACMAN_CONFIG).is_some() => {
            Some(SystemUpdater::Arch)
        }
        (Os::Linux, Some(Bundle::Rpm)) if enabled(DNF_REPO) => Some(SystemUpdater::Dnf),
        _ => None,
    }
}

/// `Enabled: no` in a deb822 source, `enabled=0` in a repo file. Both formats
/// ignore the key's case and spell false several ways.
fn is_disabled(source: &str) -> bool {
    source.lines().any(|line| {
        line.split_once([':', '=']).is_some_and(|(key, value)| {
            key.trim().eq_ignore_ascii_case("enabled")
                && ["no", "false", "0", "off"].contains(&value.trim().to_ascii_lowercase().as_str())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // As packaging/linux-repos/ writes them (tests/linux-repos.test.ts keeps
    // the paths above in step with those scripts).
    const SOURCES: &str =
        "# To stop them, change\n# \"Enabled\" to \"no\".\nEnabled: yes\nTypes: deb\n";
    const REPO: &str = "# To stop them, set\n# enabled=0\n[tauri-explorer]\nenabled=1\n";

    fn detect_among(bundle: Bundle, files: &[(&str, &str)]) -> Option<SystemUpdater> {
        let facts = InstallFacts {
            os: Os::Linux,
            bundle: Some(bundle),
            replaceable_appimage: false,
            macos_app: false,
        };
        detect_with(&facts, |path| {
            let found = files.iter().find(|(name, _)| *name == path);
            found.map(|(_, text)| text.to_string())
        })
    }

    #[test]
    fn names_the_updater_whose_repository_the_package_registered() {
        assert_eq!(
            detect_among(Bundle::Deb, &[(APT_SOURCE, SOURCES)]),
            Some(SystemUpdater::Apt)
        );
        assert_eq!(
            detect_among(Bundle::Rpm, &[(DNF_REPO, REPO)]),
            Some(SystemUpdater::Dnf)
        );
    }

    #[test]
    fn a_disabled_repository_delivers_nothing() {
        let apt = SOURCES.replace("Enabled: yes", "Enabled: no");
        assert_eq!(detect_among(Bundle::Deb, &[(APT_SOURCE, &apt)]), None);
        let dnf = REPO.replace("\nenabled=1", "\nenabled = 0");
        assert_eq!(detect_among(Bundle::Rpm, &[(DNF_REPO, &dnf)]), None);
    }

    #[test]
    fn a_repacked_deb_on_arch_updates_through_the_install_script() {
        assert_eq!(
            detect_among(Bundle::Deb, &[(PACMAN_CONFIG, "[options]")]),
            Some(SystemUpdater::Arch)
        );
    }

    #[test]
    fn a_copy_in_the_nix_store_updates_through_nix() {
        let detect = |exe: &str| detect_for_executable(std::path::Path::new(exe));
        assert_eq!(
            detect("/nix/store/0c1p-tauri-explorer-0.52.1/bin/tauri-explorer"),
            Some(SystemUpdater::Nix)
        );
        assert_eq!(detect("/nix/storefront/tauri-explorer"), None);
        assert_eq!(detect("/home/ada/nix/store/tauri-explorer"), None);
    }

    #[test]
    fn names_nothing_without_a_repository() {
        assert_eq!(detect_among(Bundle::Deb, &[]), None);
        assert_eq!(detect_among(Bundle::Rpm, &[(APT_SOURCE, SOURCES)]), None);
        assert_eq!(
            detect_among(Bundle::AppImage, &[(APT_SOURCE, SOURCES)]),
            None
        );
    }
}
