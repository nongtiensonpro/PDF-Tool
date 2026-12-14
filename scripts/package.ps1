# Builds the release binary and packs a portable ZIP next to the project:
#   dist\PDF-Tool-v0.1.0-win64\pdf-tool.exe
#   dist\PDF-Tool-v0.1.0-win64\assets\app.ico
#   dist\PDF-Tool-v0.1.0-win64\README.md
#   dist\PDF-Tool-v0.1.0-win64.zip
#
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1
#
# No admin rights, no installer, no network needed: the app stays fully
# portable (settings live in %APPDATA%, reports next to the scanned files).

param(
    [string]$Configuration = 'release'
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path

$version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version = "([^"]+)"').Matches[0].Groups[1].Value
$exeName = 'pdf-tool.exe'
$stageName = "PDF-Tool-v$version-win64"
$dist = Join-Path $root 'dist'
$stage = Join-Path $dist $stageName

Write-Output "Building $exeName ($Configuration)..."
# cargo writes progress to stderr; keep the log quiet but fail loudly.
$previousPreference = $ErrorActionPreference
$ErrorActionPreference = 'Continue'
& cargo build --profile $Configuration 2>$null
$buildFailed = $LASTEXITCODE -ne 0
$ErrorActionPreference = $previousPreference
if ($buildFailed) { throw "cargo build failed with exit code $LASTEXITCODE" }
$exe = Join-Path $root "target\$Configuration\$exeName"
if (-not (Test-Path $exe -PathType Leaf)) { throw "Build did not produce $exe" }

if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Path $stage -Force | Out-Null
Copy-Item $exe (Join-Path $stage $exeName)
$assets = Join-Path $stage 'assets'
New-Item -ItemType Directory -Path $assets -Force | Out-Null
Copy-Item (Join-Path $root 'assets\app.ico') (Join-Path $assets 'app.ico')
Copy-Item (Join-Path $root 'README.md') (Join-Path $stage 'README.md')

$zip = Join-Path $dist "$stageName.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip -CompressionLevel Optimal

$exeItem = Get-Item (Join-Path $stage $exeName)
$zipItem = Get-Item $zip
Write-Output "OK: $stageName"
Write-Output ("  exe: {0} ({1:N0} bytes)" -f $exeItem.FullName, $exeItem.Length)
Write-Output ("  zip: {0} ({1:N0} bytes)" -f $zipItem.FullName, $zipItem.Length)
Write-Output 'Portable: unzip anywhere and run pdf-tool.exe (first run creates %APPDATA%\PDF Tool\settings.json).'
