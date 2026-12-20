# Build the release exe and installer, then name the installer
# sciob_<version>_x64-setup.exe.
#
# Tauri names it after productName ("Sciob"); lower case matches the exe.
#
#   pwsh tools/build-installer.ps1

$ErrorActionPreference = "Stop"
$srcTauri = Join-Path $PSScriptRoot "..\src-tauri" | Resolve-Path
$version = (Get-Content (Join-Path $srcTauri "tauri.conf.json") -Raw | ConvertFrom-Json).version

# Rust writes the paths of source files into the exe, for its error messages.
# Shorten them, so that they don't show the Windows user name. The flags are
# separated by character 31, which allows spaces in the paths.
$repo = Split-Path $srcTauri
$oldFlags = $env:CARGO_ENCODED_RUSTFLAGS
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$HOME=~", "--remap-path-prefix=$repo=sciob" -join [char]31

Push-Location $srcTauri
try {
    cargo tauri build
    if ($LASTEXITCODE -ne 0) { throw "cargo tauri build failed" }
} finally {
    Pop-Location
    $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags
}

$exe = [IO.File]::ReadAllBytes((Join-Path $srcTauri "target\release\sciob.exe"))
foreach ($encoding in [Text.Encoding]::Latin1, [Text.Encoding]::Unicode) {
    if ($encoding.GetString($exe).Contains($HOME, "OrdinalIgnoreCase")) { throw "sciob.exe contains the path $HOME" }
}

$nsis = Join-Path $srcTauri "target\release\bundle\nsis"
$wanted = Join-Path $nsis "sciob_${version}_x64-setup.exe"
# Windows ignores case in file names, so go through a temporary name to make
# sure the new spelling sticks.
$built = Join-Path $nsis "Sciob_${version}_x64-setup.exe"
if (-not (Test-Path $built)) { throw "No installer for $version in $nsis" }
Move-Item $built "$wanted.tmp" -Force
Move-Item "$wanted.tmp" $wanted -Force
"Installer: $wanted"
