<#
.SYNOPSIS
    Signs a drafted release's checksum file, so installed copies of Rostod will accept the update.

.DESCRIPTION
    Rostod installs an update only if its SHA256SUMS.txt is signed with the key whose public half is in
    crates/rostod-windows/src/updates/update-key.pub. The private key stays on this computer and is never put in CI.

    -Init   Makes the key pair once, and writes the public key into the repository. Commit that file.
    (none)  Downloads the draft's files, checks that the checksums match them, signs SHA256SUMS.txt (asking for the
            key's passphrase), checks the signature against the key in the repository, and uploads it to the draft.

    Needs minisign (https://jedisct1.github.io/minisign/) and the GitHub CLI, signed in.

.PARAMETER Version
    The release to sign. Defaults to rostod-app's version in Cargo.toml.
#>
[CmdletBinding()]
param(
    [switch] $Init,
    [string] $Version
)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$publicKey = Join-Path $root 'crates/rostod-windows/src/updates/update-key.pub'
$secretKey = Join-Path $env:USERPROFILE '.minisign/rostod.key'

function Assert-Tool([string] $name) {
    if (-not (Get-Command $name -ErrorAction SilentlyContinue)) { throw "$name is not installed or not on PATH." }
}
function Invoke-Native([scriptblock] $command) {
    & $command
    if ($LASTEXITCODE -ne 0) { throw "A command failed with exit code ${LASTEXITCODE}: $command" }
}

Assert-Tool minisign

if ($Init) {
    if (Test-Path $secretKey) { throw "A key already exists at $secretKey. It is not replaced: back it up and remove it yourself if you mean to." }
    # The file is the placeholder until a key is made, and only then may it be written over.
    if (-not (Select-String -Path $publicKey -Pattern 'REPLACE_ME' -Quiet)) { throw "$publicKey already holds a key, so no other is made." }
    New-Item -ItemType Directory -Force (Split-Path $secretKey) | Out-Null
    # Asks for a passphrase. Choose one, and keep it and the key file somewhere safe: a lost key cannot be replaced
    # for copies already installed.
    Invoke-Native { minisign -G -f -p $publicKey -s $secretKey -c 'Rostod update key' }
    Write-Host "`nPublic key written to $publicKey. Commit it, and back up $secretKey."
    return
}

Assert-Tool gh

if (-not $Version) {
    $metadata = cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
    $Version = ($metadata.packages | Where-Object { $_.name -eq 'rostod-app' }).version
}
if (-not $Version) { throw 'No version was given or found.' }
$tag = "v$Version"

if ((Get-Content -Raw $publicKey) -match 'REPLACE_ME') { throw 'There is no update key yet. Run this script with -Init first, and commit the key.' }
if (-not (Test-Path $secretKey)) { throw "The secret key $secretKey is missing." }

# Only a draft is signed: a published release is never changed.
$release = gh release view $tag --json isDraft | ConvertFrom-Json
if (-not $release.isDraft) { throw "$tag is already published, so it is not signed or changed." }

$work = Join-Path ([IO.Path]::GetTempPath()) "rostod-sign-$([guid]::NewGuid())"
New-Item -ItemType Directory $work | Out-Null
try {
    Invoke-Native { gh release download $tag --dir $work --pattern '*.msi' --pattern '*.zip' --pattern 'SHA256SUMS.txt' }
    $sums = Join-Path $work 'SHA256SUMS.txt'

    # Sign what the draft really holds: every file the checksums list must match.
    $listed = Get-Content $sums | Where-Object { $_.Trim() }
    if (-not $listed) { throw 'SHA256SUMS.txt lists nothing.' }
    foreach ($line in $listed) {
        $hash, $name = $line -split '  ', 2
        $actual = (Get-FileHash -LiteralPath (Join-Path $work $name) -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($actual -ne $hash) { throw "$name does not match SHA256SUMS.txt in the draft, so nothing was signed." }
    }

    $signature = "$sums.minisig"
    Invoke-Native { minisign -S -s $secretKey -m $sums -x $signature -t "Rostod $tag" }
    # The key in the repository is the one Rostod trusts, so it is the one to check against.
    Invoke-Native { minisign -V -p $publicKey -m $sums -x $signature }
    Invoke-Native { gh release upload $tag $signature --clobber }
    Write-Host "`n$tag's checksums are signed. It can be published."
}
finally {
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
