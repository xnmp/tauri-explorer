//! GitHub remote URL parsing, remote selection and issues-URL resolution,
//! shared by every shell (#2079).
//!
//! Pure URL parsing (`parse_github_remote`) and libgit2 remote resolution
//! (`selected_remote`, `remote_url`, `git_issues_url_for_root`) without any
//! network calls or Tauri dependency.

use crate::error::AppError;
use crate::git_common::open_repo_at;

/// Extract `(owner, repo)` from a GitHub remote URL. Only github.com hosts
/// are recognized (SSH scp-like syntax, `ssh://`, and `https://`); anything
/// else — other hosts, malformed input — returns `None`. Handles an optional
/// trailing `/` and an optional `.git` suffix.
pub fn parse_github_remote(url: &str) -> Option<(String, String)> {
    let url = url.trim();
    let path = url
        .strip_prefix("git@github.com:")
        .or_else(|| url.strip_prefix("ssh://git@github.com/"))
        .or_else(|| url.strip_prefix("https://github.com/"))
        .or_else(|| url.strip_prefix("http://github.com/"))?;

    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);

    let (owner, repo) = path.split_once('/')?;
    if owner.is_empty() || repo.is_empty() || repo.contains('/') {
        return None;
    }
    Some((owner.to_string(), repo.to_string()))
}

/// The repo's `origin` remote URL, falling back to the first configured
/// remote when there is no `origin`. `None` when the repo has no remotes at
/// all, or the resolved remote has no URL (e.g. a purely local remote).
pub fn selected_remote(repo: &git2::Repository) -> Option<(String, String)> {
    let names = repo.remotes().ok()?;
    let names: Vec<&str> = names
        .iter()
        .filter_map(|name| name.ok().flatten())
        .collect();
    let chosen = if names.contains(&"origin") {
        "origin"
    } else {
        names.first()?
    };
    repo.find_remote(chosen)
        .ok()?
        .url()
        .ok()
        .map(|url| (chosen.to_string(), url.to_string()))
}

/// The URL of [`selected_remote`], if any.
pub fn remote_url(repo: &git2::Repository) -> Option<String> {
    selected_remote(repo).map(|(_, url)| url)
}

/// The github.com issues page for the repo's selected remote (origin first),
/// or `None` when it has no remote or the remote is not on github.com.
pub fn git_issues_url_for_root(repo_root: &str) -> Result<Option<String>, AppError> {
    let repo = open_repo_at(repo_root)?;
    Ok(remote_url(&repo)
        .and_then(|url| parse_github_remote(&url))
        .map(|(owner, name)| format!("https://github.com/{owner}/{name}/issues")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_known_github_remote_shapes() {
        let cases: &[(&str, Option<(&str, &str)>)] = &[
            ("https://github.com/owner/repo.git", Some(("owner", "repo"))),
            ("https://github.com/owner/repo", Some(("owner", "repo"))),
            ("git@github.com:owner/repo.git", Some(("owner", "repo"))),
            ("git@github.com:owner/repo", Some(("owner", "repo"))),
            (
                "ssh://git@github.com/owner/repo.git",
                Some(("owner", "repo")),
            ),
            ("ssh://git@github.com/owner/repo", Some(("owner", "repo"))),
            ("http://github.com/owner/repo.git", Some(("owner", "repo"))),
            ("http://github.com/owner/repo", Some(("owner", "repo"))),
            // Trailing slash and whitespace.
            ("https://github.com/owner/repo/", Some(("owner", "repo"))),
            (
                "https://github.com/owner/repo.git/",
                Some(("owner", "repo")),
            ),
            ("git@github.com:owner/repo/", Some(("owner", "repo"))),
            ("git@github.com:owner/repo.git/", Some(("owner", "repo"))),
            ("ssh://git@github.com/owner/repo/", Some(("owner", "repo"))),
            (
                "  https://github.com/owner/repo.git  ",
                Some(("owner", "repo")),
            ),
            ("\tgit@github.com:owner/repo\n", Some(("owner", "repo"))),
            // Hyphenated / underscored / dotted names.
            (
                "https://github.com/my-org/my_repo.thing.git",
                Some(("my-org", "my_repo.thing")),
            ),
            // Non-GitHub and enterprise hosts.
            ("https://gitlab.com/owner/repo.git", None),
            ("git@bitbucket.org:owner/repo.git", None),
            ("https://github.company.com/owner/repo.git", None),
            ("git@github.enterprise.local:owner/repo.git", None),
            ("ssh://git@ghe.example.com/owner/repo.git", None),
            ("https://notgithub.com/owner/repo.git", None),
            ("https://github.com.evil.example/owner/repo.git", None),
            ("git@github.com.evil.example:owner/repo.git", None),
            // Unsupported schemes, credentials or explicit SSH ports.
            ("ftp://github.com/owner/repo.git", None),
            ("https://user:pass@github.com/owner/repo.git", None),
            ("ssh://git@github.com:22/owner/repo.git", None),
            ("ssh://user@github.com/owner/repo.git", None),
            ("HTTPS://github.com/owner/repo.git", None),
            // Malformed / empty / incomplete.
            ("not a url", None),
            ("", None),
            ("   \t\n  ", None),
            ("https://github.com/", None),
            ("https://github.com/.git", None),
            ("https://github.com/owner", None),
            ("https://github.com/owner/", None),
            ("https://github.com/owner/.git", None),
            ("https://github.com//repo", None),
            ("https://github.com/owner/repo/extra", None),
            ("git@github.com:owner", None),
            ("git@github.com:/owner/repo.git", None),
            ("ssh://git@github.com/", None),
            ("ssh://git@github.com/owner", None),
        ];
        for (input, expected) in cases {
            let actual = parse_github_remote(input);
            let expected = expected.map(|(o, r)| (o.to_string(), r.to_string()));
            assert_eq!(actual, expected, "input: {input:?}");
        }
    }

    fn repo_with_remotes(remotes: &[(&str, &str)]) -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let repo = git2::Repository::init(dir.path()).unwrap();
        for (name, url) in remotes {
            repo.remote(name, url).unwrap();
        }
        let root = dir.path().to_string_lossy().to_string();
        (dir, root)
    }

    #[test]
    fn selected_remote_prefers_origin_and_falls_back_to_first() {
        let (_dir, root) = repo_with_remotes(&[
            ("fork", "https://github.com/me/widgets.git"),
            ("origin", "https://github.com/octo/widgets.git"),
        ]);
        let repo = open_repo_at(&root).unwrap();
        assert_eq!(
            selected_remote(&repo),
            Some((
                "origin".to_string(),
                "https://github.com/octo/widgets.git".to_string()
            ))
        );

        let (_dir, root) = repo_with_remotes(&[("upstream", "git@github.com:octo/other.git")]);
        let repo = open_repo_at(&root).unwrap();
        assert_eq!(
            selected_remote(&repo),
            Some((
                "upstream".to_string(),
                "git@github.com:octo/other.git".to_string()
            ))
        );

        let (_dir, root) = repo_with_remotes(&[]);
        let repo = open_repo_at(&root).unwrap();
        assert_eq!(selected_remote(&repo), None);
    }

    #[test]
    fn selected_remote_returns_none_when_remote_has_no_url() {
        let dir = tempfile::tempdir().unwrap();
        let repo = git2::Repository::init(dir.path()).unwrap();
        // Configure a remote refspec without any URL (e.g. a purely local or
        // incomplete remote entry).
        repo.config()
            .unwrap()
            .set_str("remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*")
            .unwrap();
        assert_eq!(selected_remote(&repo), None);
        assert_eq!(
            git_issues_url_for_root(&dir.path().to_string_lossy()).unwrap(),
            None
        );
    }

    #[test]
    fn issues_url_covers_https_and_ssh_remotes() {
        for url in [
            "https://github.com/octo/widgets.git",
            "https://github.com/octo/widgets",
            "git@github.com:octo/widgets.git",
            "ssh://git@github.com/octo/widgets.git",
        ] {
            let (_dir, root) = repo_with_remotes(&[("origin", url)]);
            assert_eq!(
                git_issues_url_for_root(&root).unwrap().as_deref(),
                Some("https://github.com/octo/widgets/issues"),
                "remote: {url}"
            );
        }
    }

    #[test]
    fn issues_url_prefers_origin_then_first_remote() {
        let (_dir, root) = repo_with_remotes(&[
            ("fork", "https://github.com/me/widgets.git"),
            ("origin", "https://github.com/octo/widgets.git"),
        ]);
        assert_eq!(
            git_issues_url_for_root(&root).unwrap().as_deref(),
            Some("https://github.com/octo/widgets/issues")
        );
        let (_dir, root) = repo_with_remotes(&[("upstream", "git@github.com:octo/other.git")]);
        assert_eq!(
            git_issues_url_for_root(&root).unwrap().as_deref(),
            Some("https://github.com/octo/other/issues")
        );
    }

    #[test]
    fn issues_url_is_none_without_a_github_remote() {
        let (_dir, root) = repo_with_remotes(&[]);
        assert_eq!(git_issues_url_for_root(&root).unwrap(), None);
        let (_dir, root) = repo_with_remotes(&[("origin", "https://gitlab.com/octo/widgets.git")]);
        assert_eq!(git_issues_url_for_root(&root).unwrap(), None);
        let (_dir, root) = repo_with_remotes(&[("origin", "https://ghe.example.com/octo/w.git")]);
        assert_eq!(git_issues_url_for_root(&root).unwrap(), None);
    }

    #[test]
    fn issues_url_errors_outside_a_repository() {
        let dir = tempfile::tempdir().unwrap();
        assert!(git_issues_url_for_root(&dir.path().to_string_lossy()).is_err());
    }
}
