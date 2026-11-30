# Windows signing

Release MSI and NSIS installers are Authenticode-signed through
[SignPath Foundation](https://signpath.org)'s free program for open-source
projects (#1978). The publisher Windows shows is **SignPath Foundation**. The
public policy SignPath's terms require is
[code-signing-policy.md](code-signing-policy.md).

Signing does not silence SmartScreen at once. Since 2024 no certificate
(EV included) carries instant reputation. Warnings fade as signed downloads
accumulate, and the reputation carries over to later releases signed with the
same certificate.

## What runs where

- `release.yml`, Windows build, when the repository variable
  `WINDOWS_SIGNING` is `1`:
  1. `scripts/windows-signing.mjs mode` checks that every SignPath setting is
     present, before the build. Unset or `0`, the installers ship unsigned
     with a warning. `1` with anything missing fails.
  2. `cargo tauri build` builds the MSI and NSIS installers and their updater
     signatures, as before.
  3. The two installers are uploaded as the run artifact `windows-unsigned`.
  4. The SignPath action submits one signing request for it and waits up to
     four hours for an approver to approve it in the SignPath web app.
  5. `scripts/windows-signed-installers.ps1` checks that both installers and
     the `tauri-explorer.exe` inside the MSI are validly signed by SignPath
     Foundation and timestamped, moves them into the bundle directory, and
     regenerates the updater `.sig` files. Signing changed the installer
     bytes, so the signatures `cargo tauri build` wrote would make installed
     apps reject the update.
- The `release` job appends SignPath's required credit and the policy link to
  the GitHub release notes. The updater manifest's notes do not include it.
- `windows-signing-check.yml` (manual dispatch) runs the same build, signing
  and checks against any signing policy, and uploads the result for 7 days
  without tagging or publishing anything.

The NSIS installer gets an outer signature only. SignPath cannot reach inside
it, so the `tauri-explorer.exe` an NSIS install puts on disk is unsigned.
SmartScreen checks the downloaded installer, not the installed program, so
this does not bring back the warning. The NSIS uninstaller is unsigned too.

## One-time setup

1. **Apply.** The policy must be public first: it is linked as "Code signing
   policy" from the README and from every signed release's notes. Apply at
   <https://signpath.org/apply> with the repository URL. Acceptance is at
   SignPath Foundation's discretion and has no published turnaround.
2. **In SignPath**, once the project exists:
   - Add the **GitHub.com** trusted build system to the organization and link
     it to the project. That is how SignPath verifies the artifact came from
     this repository's workflow.
   - Set the project's default artifact configuration to:
     ```xml
     <?xml version="1.0" encoding="utf-8"?>
     <artifact-configuration xmlns="http://signpath.io/artifact-configuration/v1">
       <zip-file>
         <msi-file path="msi/tauri-explorer_*_x64_en-US.msi">
           <pe-file path="**/tauri-explorer.exe">
             <authenticode-sign/>
           </pe-file>
           <authenticode-sign/>
         </msi-file>
         <pe-file path="nsis/tauri-explorer_*_x64-setup.exe">
           <authenticode-sign/>
         </pe-file>
       </zip-file>
     </artifact-configuration>
     ```
     The zip mirrors the bundle directory: `msi/` and `nsis/`. The path of
     the executable inside the MSI has not been verified against SignPath. The
     check in step 4 fails with "expected one tauri-explorer.exe inside" if it
     is wrong.
   - Note the signing policy slugs: `test-signing` and `release-signing` by
     default.
   - Create a CI user (or API token) with submitter permission on the
     project.
3. **In GitHub**:
   ```bash
   gh secret set SIGNPATH_API_TOKEN
   gh variable set SIGNPATH_ORGANIZATION_ID --body <organization id>
   gh variable set SIGNPATH_PROJECT_SLUG --body <project slug>
   gh variable set SIGNPATH_SIGNING_POLICY_SLUG --body release-signing
   ```
4. **Check**: `gh workflow run windows-signing-check.yml --ref dev`. The
   default `test-signing` policy signs with an untrusted test certificate
   without approval, which proves the artifact configuration and the updater
   re-signing work. Download `signed-windows-installers` and confirm
   Properties → Digital Signatures lists the signer.
5. **Switch on**: `gh variable set WINDOWS_SIGNING --body 1`. From the next
   release, the Windows build waits for your approval in SignPath. Approve it
   from the link in the "Sign Windows installers" step's log.
6. After the first signed release, update the README sentence that says
   Windows binaries aren't signed.

## Every release

The Windows build pauses at "Sign Windows installers (SignPath)" until the
request is approved in SignPath (up to four hours, then the job fails). Rerun
the failed job to submit a new request. A rejected or timed-out request fails
the build before anything is published, because the release job needs every
build.
