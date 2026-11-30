# Code signing policy

Windows releases of Tauri Explorer are signed. Free code signing provided by
[SignPath.io](https://signpath.io), certificate by
[SignPath Foundation](https://signpath.org).

## What is signed

Only the Windows installers attached to a
[GitHub release](https://github.com/xnmp/tauri-explorer/releases): the MSI
(including the `tauri-explorer.exe` it installs) and the NSIS `-setup.exe`.
They are built from the source in this repository by
[`.github/workflows/release.yml`](../.github/workflows/release.yml) on
GitHub-hosted runners. SignPath fetches them directly from that workflow run,
which is how it verifies their origin. Nothing built elsewhere, and no
third-party binary, is signed with this certificate. The macOS DMG is signed
separately with the maintainer's Apple Developer ID.

## Team roles

| Role       | Members                              |
| ---------- | ------------------------------------ |
| Committers | [xnmp](https://github.com/xnmp)      |
| Reviewers  | [xnmp](https://github.com/xnmp)      |
| Approvers  | [xnmp](https://github.com/xnmp)      |

Changes from outside contributors are merged only after a committer reviews
them. An approver approves every signing request manually in SignPath.
Everyone in these roles uses multi-factor authentication on GitHub and
SignPath.

## Privacy policy

Tauri Explorer has no telemetry, analytics or automatic crash upload. Crash
reports and logs stay on your computer. It makes these network requests:

**Automatically, without a specific action from you:**

- **Update check.** About once a day, a request to github.com for this
  project's update manifest. With automatic updates on (the default, under
  Settings → Behavior), a newer signed release is downloaded from GitHub. Turn
  it off to be notified instead of updated.
- **Git graph avatars.** When the git graph shows a commit by a
  `@users.noreply.github.com` address, the avatar is fetched from
  avatars.githubusercontent.com, which receives the GitHub user ID or login in
  that address. Hide the avatar column to stop this. Other email addresses are
  sent to Gravatar (as an MD5 hash) only if you turn on Gravatar, which is off
  by default.
- **Pull-request badges.** When the git graph is open for a repository whose
  remote is on github.com, the repository's open pull requests are requested
  from api.github.com, using `GITHUB_TOKEN` or `GH_TOKEN` from your
  environment if one is set.

**Only when you ask for it:**

- Git fetch, pull and push, to your repository's own remotes.
- Pull-request actions and CI check logs in the git graph, from GitHub.
- AI features, to the provider and API key you configure. Nothing is sent
  without a configured provider.
- Image upscaling, to fal.ai with your key.
- **Report Issue.** The report you write, the environment details shown in
  the dialog, any contact details you enter and any images or videos you
  attach are sent to this project's relay at tauri-explorer.vercel.app, which
  stores attachments as public files on Vercel Blob and files the report as a
  public issue on this GitHub repository. If you saved your own GitHub token
  for reports, the app files the issue with api.github.com directly instead.
  If you choose the GitHub form, the app opens it in your browser and sends
  nothing itself. Submitted reports and attachments are public.

Plugins you install are separate programs and may make their own requests.

Each of these services handles the data under its own privacy policy, for
example [GitHub's](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement)
and [Vercel's](https://vercel.com/legal/privacy-policy).
