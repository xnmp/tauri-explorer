# Build the latest GPUI shell (branch feat/gpui-migration) and install it on
# Windows. Linux and macOS: gpui_install.sh.
#
#   scripts\gpui_install.ps1                  build the branch's tip and install it
#   scripts\gpui_install.ps1 -Source DIR      build from an existing checkout instead
#   scripts\gpui_install.ps1 -Replace         install it in place of the WebView app
#   scripts\gpui_install.ps1 -Restore         put the backed-up WebView app back
#
# By default the shell is a separate install beside the WebView app, which it
# leaves alone: %LOCALAPPDATA%\Programs\tauri-explorer-gpui\tauri-explorer-gpui.exe,
# with a "Tauri Explorer (GPUI)" Start menu shortcut. Self-update does not
# touch it (no NSIS uninstaller beside it). The two share settings and history.
#
# -Replace swaps the WebView app's tauri-explorer.exe instead (the NSIS
# installer's %LOCALAPPDATA%\tauri-explorer, or the MSI's Program Files
# folder), so its Start menu and desktop shortcuts open the GPUI shell. The
# first such install keeps the WebView executable beside it as
# tauri-explorer.webview.exe, which -Restore puts back. With no WebView
# install, it goes to %LOCALAPPDATA%\tauri-explorer\tauri-explorer.exe.
#
# Needs git, rustup with the MSVC build tools (the crate pins its toolchain),
# CMake, Perl and NASM (the AVIF and JPEG codecs build from C):
#   winget install Kitware.CMake StrawberryPerl.StrawberryPerl NASM.NASM
param(
    [string]$Source = "",
    [switch]$Replace,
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
if ($Replace -or $Restore) {
    $target = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $target) { $target = $candidates[0] }
} else {
    $target = Join-Path $env:LOCALAPPDATA "Programs\tauri-explorer-gpui\tauri-explorer-gpui.exe"
}
$backup = Join-Path (Split-Path $target) "tauri-explorer.webview.exe"

# A running copy holds its executable open; close it first.
function Stop-Explorer {
    $running = Get-Process -Name ([IO.Path]::GetFileNameWithoutExtension($target)) -ErrorAction SilentlyContinue |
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

# Visual Studio's generator reruns CMake for each project of a parallel
# build, and those runs garble AOM's generated config (explorer-avif); Ninja,
# which the VS Build Tools ship, regenerates once.
if (-not $env:CMAKE_GENERATOR) {
    $ninja = (Get-Command ninja -ErrorAction SilentlyContinue).Source
    if (-not $ninja) {
        $vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
        $vs = if (Test-Path $vswhere) { & $vswhere -latest -products * -property installationPath }
        $candidate = if ($vs) { Join-Path $vs "Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja\ninja.exe" }
        if ($candidate -and (Test-Path $candidate)) { $ninja = $candidate; $env:Path = "$(Split-Path $ninja);$env:Path" }
    }
    if ($ninja) { $env:CMAKE_GENERATOR = "Ninja" }
}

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
if ($Replace -and (Test-Path $target) -and -not (Test-Path $backup) -and
    -not (Select-String -Path $target -Pattern "explorer-gpui" -SimpleMatch -Quiet)) {
    Copy-Item $target $backup
    Write-Host "Kept the WebView app as $backup (gpui_install.ps1 -Restore puts it back)."
}
Copy-Item -Force $built $target
Write-Host "Installed the GPUI shell at $target."
if (-not $Replace) {
    $shortcut = Join-Path ([Environment]::GetFolderPath("Programs")) "Tauri Explorer (GPUI).lnk"
    $link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
    $link.TargetPath = $target
    $link.WorkingDirectory = Split-Path $target
    $link.Save()
    Write-Host "Start menu: Tauri Explorer (GPUI)."
    exit 0
}
Write-Host "Note: the shell's self-update and the WebView installer both put the WebView app back; rerun this script after one, and turn off 'Install Updates Automatically' in Settings to keep the GPUI shell."
