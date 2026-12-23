# windows-signed-installers.ps1 — adopt SignPath's signed Windows installers
# into the bundle directory and re-sign them for the updater (#1978,
# docs/windows-signing.md).
#
# Usage: ./scripts/windows-signed-installers.ps1 -SignedDir <dir> -BundleDir <dir> [-TestCertificate]
#
# -TestCertificate is for windows-signing-check.yml, which signs through
# SignPath's test-signing policy: its certificate is not publicly trusted, so
# the checks require a timestamped signature on every file but not a trusted
# SignPath Foundation one.
#
# release.yml's Windows build runs this after the SignPath action has written
# the signed artifact to -SignedDir. That artifact mirrors the unsigned one
# release.yml uploaded from -BundleDir: msi/<name>.msi and nsis/<name>-setup.exe.
#
# Every check fails the release rather than publish an installer that is
# unsigned, signed by someone else, untimestamped, or whose updater signature
# covers the pre-Authenticode bytes (installed apps would reject that update).
#
# Needs TAURI_SIGNING_PRIVATE_KEY (and its password, if any) in the
# environment, as `cargo tauri bundle` does.

param(
  [Parameter(Mandatory = $true)][string]$SignedDir,
  [Parameter(Mandatory = $true)][string]$BundleDir,
  [switch]$TestCertificate
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$Publisher = 'CN=SignPath Foundation'

function Assert-SignPathSigned([string]$Path) {
  $sig = Get-AuthenticodeSignature -FilePath $Path
  if ($null -eq $sig.SignerCertificate) {
    throw "${Path}: not signed ($($sig.Status): $($sig.StatusMessage))"
  }
  $subject = $sig.SignerCertificate.Subject
  if (-not $TestCertificate) {
    if ($sig.Status -ne 'Valid') {
      throw "${Path}: Authenticode status is $($sig.Status): $($sig.StatusMessage)"
    }
    if ($subject -notmatch [regex]::Escape($Publisher)) {
      throw "${Path}: signed by '$subject', expected '$Publisher'"
    }
  }
  # A timestamp keeps the signature valid after the certificate expires.
  if ($null -eq $sig.TimeStamperCertificate) {
    throw "${Path}: signature carries no timestamp"
  }
  Write-Host "${Path}: signed by $subject"
}

function Get-SingleFile([string]$Pattern) {
  $found = @(Get-ChildItem -Path $Pattern -File)
  if ($found.Count -ne 1) {
    throw "expected exactly one file matching $Pattern; found $($found.Count)"
  }
  return $found[0]
}

$installers = @(
  (Get-SingleFile (Join-Path $BundleDir 'msi/*.msi')),
  (Get-SingleFile (Join-Path $BundleDir 'nsis/*-setup.exe'))
)

foreach ($installer in $installers) {
  $relative = Join-Path $installer.Directory.Name $installer.Name
  $signed = Join-Path $SignedDir $relative
  if (-not (Test-Path -LiteralPath $signed -PathType Leaf)) {
    throw "SignPath returned no $relative in $SignedDir"
  }
  Assert-SignPathSigned $signed
  Copy-Item -LiteralPath $signed -Destination $installer.FullName -Force
}

# The MSI's artifact configuration also signs the app executable inside it.
# An administrative install unpacks the MSI without installing it.
$msi = $installers[0].FullName
$extract = Join-Path ([System.IO.Path]::GetTempPath()) "tauri-explorer-msi-$PID"
$admin = Start-Process -FilePath 'msiexec.exe' -Wait -PassThru -ArgumentList @(
  '/a', "`"$msi`"", '/qn', "TARGETDIR=`"$extract`""
)
if ($admin.ExitCode -ne 0) {
  throw "msiexec /a exited $($admin.ExitCode) unpacking $msi"
}
$inner = @(Get-ChildItem -Path $extract -Recurse -File -Filter 'tauri-explorer.exe')
if ($inner.Count -ne 1) {
  throw "expected one tauri-explorer.exe inside $msi; found $($inner.Count)"
}
Assert-SignPathSigned $inner[0].FullName
Remove-Item -LiteralPath $extract -Recurse -Force

# Authenticode signing changed the installer bytes, so the updater signatures
# `cargo tauri bundle` wrote no longer match. Replace them.
foreach ($installer in $installers) {
  $updaterSig = "$($installer.FullName).sig"
  Remove-Item -LiteralPath $updaterSig -Force -ErrorAction SilentlyContinue
  & cargo tauri signer sign $installer.FullName
  if ($LASTEXITCODE -ne 0) {
    throw "cargo tauri signer sign exited $LASTEXITCODE for $($installer.FullName)"
  }
  if (-not (Test-Path -LiteralPath $updaterSig -PathType Leaf)) {
    throw "cargo tauri signer sign wrote no $updaterSig"
  }
  Write-Host "$($installer.Name): updater signature regenerated"
}
