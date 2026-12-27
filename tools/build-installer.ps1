<#
.SYNOPSIS
  Build the Rostod release executable and its Windows installer (.msi).

.DESCRIPTION
  Requires the WiX Toolset v4 or later on PATH (`dotnet tool install --global wix`).
  Output: target\installer\Rostod-<version>-x64.msi

.PARAMETER Manufacturer
  Publisher name shown in Windows' installed-apps list.
#>
param([string]$Manufacturer = "CodeGator")

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

Write-Host "Building release executable..."
cargo build --release --locked -p rostod-app
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

# Version from the workspace manifest (MSI versions are major.minor.patch).
$version = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages |
    Where-Object { $_.name -eq "rostod-app" } | Select-Object -ExpandProperty version
$version = ($version -split "[-+]")[0]

$out = Join-Path $root "target\installer"
New-Item -ItemType Directory -Force $out | Out-Null
$msi = Join-Path $out "Rostod-$version-x64.msi"

# The installer shows the license as rich text.
$license = Join-Path $out "license.rtf"
$body = (Get-Content -LiteralPath LICENSE -Raw) -replace '([\\{}])', '\$1' -replace '\r?\n\r?\n', '\par\par ' -replace '\r?\n', ' '
Set-Content -LiteralPath $license -Encoding ascii -Value "{\rtf1\ansi{\fonttbl{\f0 Segoe UI;}}\f0\fs18 $body}"

Write-Host "Building installer $msi ..."
wix build installer\rostod.wxs -arch x64 -ext WixToolset.UI.wixext -ext WixToolset.Util.wixext `
    -d "Version=$version" `
    -d "Manufacturer=$Manufacturer" `
    -d "BinDir=$(Join-Path $root 'target\release')" `
    -d "AssetsDir=$(Join-Path $root 'assets')" `
    -d "RootDir=$root" `
    -d "License=$license" `
    -o $msi
if ($LASTEXITCODE -ne 0) { throw "wix build failed" }
Write-Host "Done: $msi"
