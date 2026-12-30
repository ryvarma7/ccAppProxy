#requires -Version 5.1
<#
.SYNOPSIS
Build a portable zip of ccAppProxy from the release binary.

.DESCRIPTION
Copies the release binary (src-tauri/target/release/ccappproxy.exe), LICENSE and README.md
into dist-portable/ccAppProxy/ and compresses that folder to
dist-portable/ccAppProxy_<Version>_portable.zip.

.PARAMETER Version
Version string used in the zip filename. Default: 0.2.0.

.EXAMPLE
pwsh -File scripts/build-portable.ps1 -Version 0.2.0
#>
param(
  [string]$Version = "0.2.0"
)

$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
$exePath = Join-Path $repoRoot "src-tauri/target/release/ccappproxy.exe"
$licensePath = Join-Path $repoRoot "LICENSE"
$readmePath = Join-Path $repoRoot "README.md"

if (-not (Test-Path $exePath)) {
  throw "Release binary not found: $exePath. Run 'npm run tauri build' first."
}

$outRoot = Join-Path $repoRoot "dist-portable"
$pkgDir = Join-Path $outRoot "ccAppProxy"
$zipPath = Join-Path $outRoot "ccAppProxy_${Version}_portable.zip"

if (Test-Path $pkgDir) { Remove-Item -Recurse -Force $pkgDir }
if (Test-Path $zipPath) { Remove-Item -Force $zipPath }
New-Item -ItemType Directory -Force -Path $pkgDir | Out-Null

Copy-Item $exePath (Join-Path $pkgDir "ccappproxy.exe")
Copy-Item $licensePath (Join-Path $pkgDir "LICENSE")
if (Test-Path $readmePath) {
  Copy-Item $readmePath (Join-Path $pkgDir "README.md")
}

Compress-Archive -Path (Join-Path $pkgDir "*") -DestinationPath $zipPath -CompressionLevel Optimal

$size = (Get-Item $zipPath).Length
Write-Host "Portable zip: $zipPath ($size bytes)"
