//! The folder `explorer-gpui [--new-tab] [PATH]` opens: the Tauri shell's
//! rules (#1478, [`super::launch_args`]): flags in any position, unknown
//! `--flags` ignored, `--` ends options, the first positional wins.

/// The launch folder from the arguments after the program name,
/// canonicalised when it exists; `None` opens home.
pub fn start_path<I, S>(args: I) -> Option<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let path = super::launch_args::parse(args).path?;
    Some(
        std::fs::canonicalize(&path)
            .map(|c| crate::domain::wire::to_wire(&c))
            .unwrap_or(path),
    )
}

#[cfg(test)]
mod tests {
    use super::start_path;

    #[test]
    fn a_leading_flag_does_not_replace_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let canonical = crate::domain::wire::to_wire(&std::fs::canonicalize(dir.path()).unwrap());
        let path = dir.path().to_str().unwrap();
        assert_eq!(start_path(["--new-tab", path]), Some(canonical.clone()));
        assert_eq!(start_path([path, "--new-tab"]), Some(canonical.clone()));
        assert_eq!(
            start_path(["--file-chooser-portal", path, "/elsewhere"]),
            Some(canonical),
            "unknown flags are skipped and the first path wins"
        );
        assert_eq!(start_path(["--", "--new-tab"]), Some("--new-tab".into()));
        assert_eq!(start_path(Vec::<String>::new()), None);
    }
}
