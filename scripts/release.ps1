# Builds, signs and publishes a Pier release on GitHub.
#
#   .\scripts\release.ps1 -NewKey   Once: makes the signing key (asks for a password).
#                                   Commit keys\pier.pub afterwards; Pier builds after that trust it.
#   .\scripts\release.ps1 -DryRun   Builds dist\PierSetup.exe and the signed pier.exe, publishes nothing.
#   .\scripts\release.ps1           Also creates the GitHub release v<version> with the files.
#
# The secret key lives outside the repo, in %USERPROFILE%\.minisign\pier.key. Back it up: without it
# you can't sign updates that existing copies of Pier will accept.
param([switch]$NewKey, [switch]$DryRun)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$key = Join-Path $env:USERPROFILE '.minisign\pier.key'
$pub = Join-Path $root 'keys\pier.pub'
Push-Location $root
try {
    if ($NewKey) {
        cargo run -q --release -p pier-release -- keygen $key $pub
        if ($LASTEXITCODE -ne 0) { throw 'keygen failed' }
        Write-Host 'Now commit keys\pier.pub and rebuild Pier, so new builds trust this key.'
        return
    }
    if (-not (Test-Path $key)) { throw 'No signing key yet. Run: .\scripts\release.ps1 -NewKey' }
    if ((Get-Content $pub -Raw) -notmatch 'RW') { throw 'keys\pier.pub has no public key. Run -NewKey first.' }

    $version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
    cargo build --release -p pier
    if ($LASTEXITCODE -ne 0) { throw 'build failed' }
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
    $dist = Join-Path $root 'dist'
    New-Item -ItemType Directory -Force $dist | Out-Null
    cargo build --release -p pier-release
    if ($LASTEXITCODE -ne 0) { throw 'build failed' }
    Copy-Item (Join-Path $target 'release\pier.exe') (Join-Path $dist 'pier.exe') -Force
    & (Join-Path $target 'release\pier-release.exe') stamp-icon (Join-Path $dist 'pier.exe') (Join-Path $root 'assets\pier.ico')
    if ($LASTEXITCODE -ne 0) { throw 'icon stamping failed' }
    & (Join-Path $target 'release\pier-release.exe') sign $key (Join-Path $dist 'pier.exe')
    if ($LASTEXITCODE -ne 0) { throw 'signing failed' }

    # The installer (NSIS) wraps the signed exe. The updater keeps using pier.exe + .minisig.
    $nsis = (Get-Command makensis -ErrorAction SilentlyContinue).Source
    if (-not $nsis) { $nsis = Join-Path ${env:ProgramFiles(x86)} 'NSIS\makensis.exe' }
    if (-not (Test-Path $nsis)) { throw 'NSIS not found. Install it: winget install NSIS.NSIS' }
    $setup = Join-Path $dist 'PierSetup.exe'
    & $nsis /V2 "/DVERSION=$version" "/DEXE=$(Join-Path $dist 'pier.exe')" "/DOUT=$setup" (Join-Path $root 'installer\pier.nsi')
    if ($LASTEXITCODE -ne 0) { throw 'installer build failed' }
    $sums = foreach ($f in 'PierSetup.exe', 'pier.exe') { (Get-FileHash (Join-Path $dist $f) -Algorithm SHA256).Hash.ToLower() + "  $f" }
    [IO.File]::WriteAllText((Join-Path $dist 'SHA256SUMS.txt'), ($sums -join "`n") + "`n")

    # Release notes: this version's section of CHANGELOG.md.
    $notes = New-Object System.Collections.Generic.List[string]
    $in = $false
    foreach ($line in Get-Content CHANGELOG.md -Encoding UTF8) {
        if ($line -match '^## ') { $in = $line -match "^## $([regex]::Escape($version))\b"; continue }
        if ($in) { $notes.Add($line) }
    }
    $notesFile = Join-Path $dist 'notes.md'
    [IO.File]::WriteAllText($notesFile, ($notes -join "`n").Trim() + "`n")

    if ($DryRun) { Write-Host "Built dist\PierSetup.exe and signed dist\pier.exe ($version). Not published."; return }
    $gh = (Get-Command gh -ErrorAction SilentlyContinue).Source
    if (-not $gh) { $gh = Join-Path $env:ProgramFiles 'GitHub CLI\gh.exe' }
    if (-not (Test-Path $gh)) { throw 'GitHub CLI (gh) not found. Install it, or publish dist\ by hand.' }
    & $gh release create "v$version" $setup (Join-Path $dist 'pier.exe') (Join-Path $dist 'pier.exe.minisig') (Join-Path $dist 'SHA256SUMS.txt') --title "Pier $version" --notes-file $notesFile
} finally {
    Pop-Location
}
