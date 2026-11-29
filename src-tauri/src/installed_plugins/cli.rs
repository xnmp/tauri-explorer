//! Headless entry point for the normal installed-package transaction.
use std::{
    ffi::{OsStr, OsString},
    io::Write,
    path::{Path, PathBuf},
};

const USAGE: &str = "Usage: tauri-explorer --install-plugin <package.teplugin>";

fn requested(mut args: impl Iterator<Item = OsString>) -> Option<Result<PathBuf, &'static str>> {
    if args.next()?.as_os_str() != "--install-plugin" {
        return None;
    }
    let path = match args.next() {
        Some(arg) if arg == "--" => args.next(),
        path => path,
    };
    Some(match path {
        Some(path) if !path.is_empty() && args.next().is_none() => Ok(path.into()),
        _ => Err(USAGE),
    })
}

fn absolute_package_path(path: &Path) -> std::io::Result<PathBuf> {
    if !path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case(OsStr::new("teplugin")))
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Expected a .teplugin package",
        ));
    }
    std::path::absolute(path)
}

pub(crate) fn run_if_requested() -> Option<i32> {
    let request = requested(std::env::args_os().skip(1))?;
    #[cfg(windows)]
    crate::diagnostics_cli::attach_parent_console();
    let path = match request {
        Ok(path) => path,
        Err(usage) => {
            let _ = writeln!(std::io::stderr().lock(), "{usage}");
            return Some(2);
        }
    };
    let result = absolute_package_path(&path)
        .map_err(crate::error::AppError::from)
        .and_then(|path| super::install_offline(&path));
    Some(match result {
        Ok(super::InstallOutcome::Installed(plugin)) => {
            let _ = writeln!(
                std::io::stdout().lock(),
                "Installed {} {}",
                plugin.manifest.id,
                plugin.manifest.version
            );
            0
        }
        Ok(super::InstallOutcome::Queued) => {
            let _ = writeln!(
                std::io::stdout().lock(),
                "Plugin queued for the next Explorer startup"
            );
            0
        }
        Err(error) => {
            let _ = writeln!(std::io::stderr().lock(), "Plugin install failed: {error}");
            1
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Option<Result<PathBuf, &'static str>> {
        requested(args.iter().map(OsString::from))
    }

    #[test]
    fn reserves_only_the_leading_flag_and_reads_a_single_native_path() {
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&["--", "--install-plugin"]), None);
        assert_eq!(parse(&["--install-plugin"]), Some(Err(USAGE)));
        assert_eq!(
            parse(&["--install-plugin", "first.teplugin", "second.teplugin"]),
            Some(Err(USAGE))
        );
        assert_eq!(
            parse(&["--install-plugin", "--", "model with spaces.teplugin"]),
            Some(Ok("model with spaces.teplugin".into()))
        );
    }

    #[test]
    fn turns_relative_plugin_paths_into_absolute_paths() {
        assert!(absolute_package_path(Path::new("model.TEPLUGIN"))
            .unwrap()
            .is_absolute());
        assert!(absolute_package_path(Path::new("model.zip")).is_err());
    }
}
