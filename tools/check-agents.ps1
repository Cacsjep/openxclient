# Checks that AGENTS.md is current with the tree: CLAUDE.md is only its import, AGENTS.md names every
# module of the service and of the page, and it holds no address of a real system.
# Run from the repository: pwsh -File tools\check-agents.ps1 (CI runs it in the job "service").
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)
$bad = @()

# 1. CLAUDE.md: only comment lines, blank lines and the import.
$lines = Get-Content CLAUDE.md | Where-Object { $_.Trim() -ne '' }
$body  = ($lines -join "`n") -replace '(?s)<!--.*?-->', ''
$rest  = @($body -split "`n" | Where-Object { $_.Trim() -ne '' })
if ($rest.Count -ne 1 -or $rest[0].Trim() -ne '@AGENTS.md') {
  $bad += 'CLAUDE.md must contain only a comment and the line @AGENTS.md'
}

# 2. AGENTS.md names every module.
$guide = Get-Content AGENTS.md -Raw
$mods  = @(Get-ChildItem src -Recurse -Filter *.rs) + @(Get-ChildItem web\js -Filter *.js)
foreach ($m in $mods) {
  $name = if ($m.Directory.Name -eq 'api') { "api\$($m.Name)" } else { $m.Name }
  if ($guide -notmatch [regex]::Escape("``$name``")) { $bad += "AGENTS.md does not mention $name" }
}

# 3. Nothing private: no IPv4 address other than loopback and the wildcard, no e-mail address.
$ips = [regex]::Matches($guide, '\b\d{1,3}(\.\d{1,3}){3}\b') | ForEach-Object Value |
       Where-Object { $_ -notin '127.0.0.1', '0.0.0.0' }
if ($ips) { $bad += "AGENTS.md contains addresses: $($ips -join ', ')" }
if ($guide -match '[\w.+-]+@[\w-]+\.[\w.]+') { $bad += 'AGENTS.md contains an e-mail address' }

if ($bad) { $bad | ForEach-Object { Write-Host "::error::$_" }; exit 1 }
Write-Host 'AGENTS.md and CLAUDE.md are in order.'
