# Builds the release program and the installer: installer\out\OpenXClient-<version>-win-x64.msi
# Needs Rust, the .NET SDK and the WiX toolset 5 (dotnet tool install --global wix --version 5.0.2) with its Util extension
# (wix extension add -g WixToolset.Util.wixext/5.0.2).
#
# The documentation ships inside the program: before this script, put the offline copy of the website into
# web\docs (cd site; npm ci --ignore-scripts; npm run build:offline; npm run install:offline). Without it the
# script stops, unless -NoDocs is given: a test build without the documentation (the page shows no link to it
# and the Start menu has no entry for it). -NoDocs only lets them be missing: docs that are in web\docs are shipped.
#
# The sub services are built first (tools\build-services.ps1).
#
# -Version builds the installer under another version number than the one of Cargo.toml: only for trying an
# upgrade (the program inside still says the version of Cargo.toml).
param([switch]$NoDocs, [string]$Version)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $docs = Test-Path web\docs\index.html
    if (-not $NoDocs -and -not $docs) {
        throw 'web\docs\index.html is missing: build the offline docs first (see the top of this script), or pass -NoDocs.'
    }
    & "$root\tools\build-services.ps1"
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw 'The program did not build.' }
    if (-not $Version) { $Version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"(.+)"').Matches[0].Groups[1].Value }
    # An MSI version is numbers only: a pre-release part (-rc.1) stays in the file name only.
    $msiVersion = ($Version -split '-')[0]
    New-Item -ItemType Directory -Force installer\out | Out-Null
    $msi = "installer\out\OpenXClient-$Version-win-x64.msi"
    # Where cargo has put the program: CARGO_TARGET_DIR when it is set, else an old one would be packed.
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$root\target" }
    wix build installer\Package.wxs -arch x64 -ext WixToolset.Util.wixext `
        -d "Version=$msiVersion" -d "Exe=$target\release\openxclient.exe" -d "Docs=$([int]$docs)" -d "Mip=$root\services\mip\dist" `
        -o $msi
    if ($LASTEXITCODE -ne 0) { throw 'The installer did not build.' }
    Write-Host "Built $msi"
    Write-Host "SHA-256 $((Get-FileHash $msi -Algorithm SHA256).Hash)"
} finally {
    Pop-Location
}
