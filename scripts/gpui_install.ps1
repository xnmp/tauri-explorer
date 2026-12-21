# Build the latest GPUI shell (branch feat/gpui-migration) and install it in
# place of the WebView app on Windows. Linux and macOS: gpui_install.sh.
#
#   scripts\gpui_install.ps1                  build the branch's tip and install it
#   scripts\gpui_install.ps1 -Source DIR      build from an existing checkout instead
#   scripts\gpui_install.ps1 -Restore         put the backed-up WebView app back
#
# Where the WebView app is installed (the NSIS installer's
# %LOCALAPPDATA%\tauri-explorer, or the MSI's Program Files folder), its
# tauri-explorer.exe is replaced, so the Start menu and desktop shortcuts open
# the GPUI shell. The first install keeps the WebView executable beside it as
# tauri-explorer.webview.exe, which -Restore puts back. With no WebView
# install, the shell goes to %LOCALAPPDATA%\tauri-explorer\tauri-explorer.exe.
#
# Needs git and rustup with the MSVC build tools (the crate pins its toolchain).
param(
    [string]$Source = "",
    [switch]$Restore
)
$ErrorActionPreference = "Stop"

$Branch = "feat/gpui-migration"
$RepoUrl = "https://github.com/xnmp/tauri-explorer.git"
$Cache = Join-Path $env:LOCALAPPDATA "tauri-explorer-gpui"

$candidates = @(
    (Join-Path $env:LOCALAPPDATA "tauri-explorer\tauri-explorer.exe"),
    (Join-Path $env:ProgramFiles "tauri-explorer\tauri-explorer.exe")
)
$target = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $target) { $target = $candidates[0] }
$backup = Join-Path (Split-Path $target) "tauri-explorer.webview.exe"

# A running copy holds its executable open; close it first.
function Stop-Explorer {
    $running = Get-Process -Name "tauri-explorer" -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -eq $target }
    if ($running) {
        Write-Host "Closing the running Tauri Explorer..."
        $running | Stop-Process
        $running | Wait-Process -Timeout 15 -ErrorAction SilentlyContinue
    }
}

if ($Restore) {
    if (-not (Test-Path $backup)) { throw "gpui_install: no WebView backup at $backup" }
    Stop-Explorer
    Move-Item -Force $backup $target
    Write-Host "Restored the WebView app at $target."
    exit 0
}

# The source: an existing checkout, or a cached clone reset to the branch tip.
if (-not $Source) {
    $Source = Join-Path $Cache "src"
    if (Test-Path (Join-Path $Source ".git")) {
        git -C $Source fetch --depth 1 origin $Branch
        if ($LASTEXITCODE) { throw "gpui_install: git fetch failed" }
        git -C $Source reset --hard FETCH_HEAD
    } else {
        New-Item -ItemType Directory -Force $Cache | Out-Null
        git clone --depth 1 --branch $Branch --single-branch $RepoUrl $Source
    }
    if ($LASTEXITCODE) { throw "gpui_install: could not get $Branch" }
}
$crate = Join-Path $Source "src-tauri\crates\explorer-gpui"
if (-not (Test-Path (Join-Path $crate "Cargo.toml"))) { throw "gpui_install: $Source has no GPUI crate (is it on $Branch?)" }

$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $Cache "target" }
Write-Host "Building the GPUI shell at $(git -C $Source rev-parse --short HEAD)..."
Push-Location $crate
try {
    $env:CARGO_TARGET_DIR = $targetDir
    cargo build --release
    if ($LASTEXITCODE) { throw "gpui_install: the build failed" }
} finally { Pop-Location }
$built = Join-Path $targetDir "release\explorer-gpui.exe"
if (-not (Test-Path $built)) { throw "gpui_install: the build produced no $built" }

Stop-Explorer
New-Item -ItemType Directory -Force (Split-Path $target) | Out-Null
# Keep the WebView executable once; a later install replaces only the shell.
if ((Test-Path $target) -and -not (Test-Path $backup) -and
    -not (Select-String -Path $target -Pattern "explorer-gpui" -SimpleMatch -Quiet)) {
    Copy-Item $target $backup
    Write-Host "Kept the WebView app as $backup (gpui_install.ps1 -Restore puts it back)."
}
Copy-Item -Force $built $target
Write-Host "Installed the GPUI shell at $target."
Write-Host "Note: the shell's self-update and the WebView installer both put the WebView app back; rerun this script after one, and turn off 'Install Updates Automatically' in Settings to keep the GPUI shell."
