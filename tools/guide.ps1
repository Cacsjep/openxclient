# Prints parts of the guide (AGENTS.md, docs/agents/), so that nobody has to read a whole topic file for one section.
# Reads files only. From anywhere, several at once:
#   powershell -ExecutionPolicy Bypass -File tools/guide.ps1 4.5.5 6.13 view.js api/maps.rs
# A number gives that section; one that has numbered parts gives what stands before them and the list of the parts with
# their size. The parts of a section with three numbers carry a letter (4.5.15.a): four numbers
# read as a network address, which the guide may not hold. A file name gives the row of the module in architecture.md. Nothing gives the list of all sections.
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = New-Object Text.UTF8Encoding $false
$root = Split-Path -Parent $PSScriptRoot
$sections = @(); $rows = @()
foreach ($file in @('AGENTS.md') + @(Get-ChildItem (Join-Path $root 'docs/agents') -Filter *.md | Sort-Object Name | ForEach-Object { "docs/agents/$($_.Name)" })) {
  $current = $null
  foreach ($line in [IO.File]::ReadAllLines((Join-Path $root $file))) { # UTF-8, also in Windows PowerShell
    if ($line -match '^#{2,5} (\d+(?:\.\d+)*(?:\.[a-z])?)\.? ') {
      $current = [pscustomobject]@{ Number = $Matches[1]; Title = $line.TrimStart('#', ' '); File = $file; Lines = New-Object Collections.Generic.List[string] }
      $sections += $current
    }
    if ($current) { $current.Lines.Add($line) }
    if ($file -like '*architecture.md' -and $line -match '^\| `([^`]+\.(?:rs|js))`') { $rows += [pscustomobject]@{ Name = $Matches[1].Replace('\', '/'); Line = $line } }
  }
}
function Get-Entry($s) { '{0}  [{1}, {2:0.0} KB]' -f $s.Title, $s.File, (($s.Lines | Measure-Object Length -Sum).Sum / 1000) }

if ($args.Count -eq 0) { $sections | ForEach-Object { Get-Entry $_ }; exit 0 }
$missing = 0
foreach ($asked in $args) {
  $want = "$asked".Replace('\', '/') -replace '^(\./)?(src|web/js)/', ''
  $found = @($sections | Where-Object { $_.Number -eq $want })
  $row = @($rows | Where-Object { $_.Name -eq $want })
  foreach ($s in $found) { "[$($s.File)]"; $s.Lines }
  $parts = @($sections | Where-Object { $_.Number.StartsWith("$want.") })
  if ($parts) { 'Parts:'; $parts | ForEach-Object { '  ' + (Get-Entry $_) } }
  $row | ForEach-Object { $_.Line }
  if (-not ($found -or $parts -or $row)) { "Nothing in the guide is called $asked."; $missing = 1 }
}
exit $missing
