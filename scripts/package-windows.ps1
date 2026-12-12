<#
.SYNOPSIS
    Build and package a Windows release of FinalClues.

.DESCRIPTION
    Usage: scripts/package-windows.ps1 <version>
      <version>  version without the leading `v`, for example 0.1.0

    Output:
      dist/finalclues-<version>-windows-x64.zip
      dist/finalclues-<version>-windows-x64.zip.sha256
    and the zip's SHA-256 is printed.

    The zip contains `foxai-app.exe` (the Tauri app), `finalclues.exe` (the
    CLI) and `fclues.exe` (a copy of the CLI) flat at the root. The CLI finds
    the app as `foxai-app.exe` next to itself (see
    crates/foxai-cli/src/gui.rs, app_binary_candidates).

    The React UI under crates/foxai-app/ui-src is prebuilt and committed to
    crates/foxai-app/ui, which is the Tauri `frontendDist`, so no Node
    toolchain is needed to build the app.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true, Position = 0)]
    [string] $Version
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$target = 'x86_64-pc-windows-msvc'
$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $repoRoot

Write-Host "==> Building the FinalClues app and CLI ($target)"
cargo build --release --target $target -p foxai-app -p foxai-cli
if ($LASTEXITCODE -ne 0) {
    throw "cargo build failed with exit code $LASTEXITCODE"
}

$releaseDir = Join-Path $repoRoot "target/$target/release"
$appExe = Join-Path $releaseDir 'foxai-app.exe'
$cliExe = Join-Path $releaseDir 'finalclues.exe'
foreach ($path in @($appExe, $cliExe)) {
    if (-not (Test-Path -LiteralPath $path)) {
        throw "expected $path to exist after the build"
    }
}

Write-Host '==> Staging the archive'
$distDir = Join-Path $repoRoot 'dist'
$staging = Join-Path $distDir 'staging-windows-x64'
if (Test-Path -LiteralPath $staging) {
    Remove-Item -LiteralPath $staging -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $staging | Out-Null

Copy-Item -LiteralPath $appExe -Destination (Join-Path $staging 'foxai-app.exe')
Copy-Item -LiteralPath $cliExe -Destination (Join-Path $staging 'finalclues.exe')
Copy-Item -LiteralPath $cliExe -Destination (Join-Path $staging 'fclues.exe')

Write-Host '==> Creating the zip'
New-Item -ItemType Directory -Force -Path $distDir | Out-Null
$zip = Join-Path $distDir "finalclues-$Version-windows-x64.zip"
if (Test-Path -LiteralPath $zip) {
    Remove-Item -LiteralPath $zip -Force
}
# `-Path <staging>\*` keeps the entries flat, with no staging directory prefix.
Compress-Archive -Path (Join-Path $staging '*') -DestinationPath $zip -Force
Remove-Item -LiteralPath $staging -Recurse -Force

$hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash.ToLowerInvariant()
Set-Content -LiteralPath "$zip.sha256" -Value "$hash  $(Split-Path -Leaf $zip)" -NoNewline

Write-Host '==> Done'
Write-Host $zip
Write-Host "SHA256 $hash"
