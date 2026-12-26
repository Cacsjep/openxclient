# Checks the tree against the rules of the guide (AGENTS.md, docs/agents/) a script can check: the guide is current, nothing private or
# hidden is in the tree, npm and the workflows stay locked down, and a few rules of the code (AGENTS.md 0.11).
# Reads files only: builds nothing, installs nothing, asks no other computer.
# Run from anywhere in the repository: powershell -ExecutionPolicy Bypass -File tools\check-agents.ps1
# (CI runs it too, on Linux with pwsh: nothing here may need Windows).
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)
$script:bad = @()
function Add-Finding($file, $line, $text) { $script:bad += "::error file=$file,line=$line::${file}:$line $text" }
function Read-Text($file) { [IO.File]::ReadAllText((Join-Path (Get-Location).Path $file)) } # UTF-8, also in Windows PowerShell
# Every match of $pattern in a text, with its line.
function Find-In($text, $pattern) {
  foreach ($m in [regex]::Matches($text, $pattern)) {
    [pscustomobject]@{ Line = ($text.Substring(0, $m.Index) -split "`n").Count; Text = $m.Value; Match = $m }
  }
}

# What git has, and what is new and not ignored: also before the commit. Git puts a name with other than plain letters
# into quotes; such a file would be passed over unread below, as Windows PowerShell does not read the name right.
$names = @(git -c core.quotepath=on ls-files --cached --others --exclude-standard)
if ($LASTEXITCODE -ne 0 -or $names.Count -eq 0) { throw 'git ls-files named no file' }
foreach ($n in $names) { if ($n.StartsWith('"')) { Add-Finding $n.Trim('"') 1 'has a name with other than plain letters (ASCII)' } }
$files = @($names | Where-Object { -not $_.StartsWith('"') -and (Test-Path -LiteralPath $_ -PathType Leaf) })

# ---------- the guide

# CLAUDE.md: only a comment and the import.
$rest = @((Read-Text 'CLAUDE.md') -replace '(?s)<!--.*?-->', '' -split "`n" | Where-Object { $_.Trim() -ne '' })
if ($rest.Count -ne 1 -or $rest[0].Trim() -ne '@AGENTS.md') { Add-Finding 'CLAUDE.md' 1 'must contain only a comment and the line @AGENTS.md' }

# The guide is AGENTS.md and its topic files in docs/agents/. architecture.md names every module; each file ends with the
# line that tells a reader they have all of it, and holds no address but loopback and the wildcard, and no e-mail address.
$parts = @('AGENTS.md') + @($files | Where-Object { $_ -match '^docs/agents/[^/]+\.md$' } | Sort-Object)
if ($parts -notcontains 'docs/agents/architecture.md') { Add-Finding 'docs/agents/architecture.md' 1 'is missing: it holds the list of modules' }
else {
  $map = Read-Text 'docs/agents/architecture.md'
  foreach ($f in $files) {
    $name = if ($f -match '^src/api/([^/]+\.rs)$') { "api\$($Matches[1])" } elseif ($f -match '^(?:src|web/js)/([^/]+\.(?:rs|js))$') { $Matches[1] } else { continue }
    if (-not $map.Contains("``$name``")) { Add-Finding 'docs/agents/architecture.md' 1 "does not mention $name" }
  }
}
foreach ($part in $parts) {
  $guide = Read-Text $part
  if (-not $guide.TrimEnd().EndsWith('End of the guide.')) { Add-Finding $part 1 'must end with the line "End of the guide."' }
  foreach ($hit in Find-In $guide '\b\d{1,3}(\.\d{1,3}){3}\b') {
    if ($hit.Text -notin '127.0.0.1', '0.0.0.0') { Add-Finding $part $hit.Line "contains the address $($hit.Text)" }
  }
  foreach ($hit in Find-In $guide '[\w.+-]+@[\w-]+\.[\w.]+') { Add-Finding $part $hit.Line 'contains an e-mail address' }
}

# ---------- files that never belong in the tree, and text in all others

$never = '(^|/)(\.env(\..*)?|cookies\.txt)$|\.(pem|pfx|p12|key|db|db-wal|db-shm|log|cookies|cred|msi|zip|mkv)$|^tools/.*-result\.txt$'
# Settings that make an editor or an agent run commands on the computer of whoever opens the repository.
$runs = '^(\.claude|\.cursor|\.vscode|\.husky)/|(^|/)\.mcp\.json$'
# Characters nobody sees: text that reads differently than it runs. Spelled by number, so this file has none.
# Zero width, direction marks, soft hyphen, the mark of UTF-8 but at the start, and the invisible "tag" letters.
$hidden = '[\u00AD\u200B-\u200F\u202A-\u202E\u2060-\u2069]|(?<!^)\uFEFF|\uDB40[\uDC00-\uDC7F]'
# Addresses of private networks: examples use 192.0.2.x, 198.51.100.x and 203.0.113.x.
$private = '(?<![\d.])(10\.\d{1,3}|192\.168|172\.(1[6-9]|2\d|3[01]))\.\d{1,3}\.\d{1,3}(?![\d.])'
# .wasm: compiled code (the vendored runtime in web\vendor\onnxruntime), read as text it "holds" any character there is.
$binary = '\.(png|ico|jpe?g|gif|webp|woff2?|ttf|pdf|wasm)$'
$texts = @{}
foreach ($f in $files) {
  if ($f -match $never) { Add-Finding $f 1 'does not belong in the repository'; continue }
  if ($f -match $runs) { Add-Finding $f 1 'makes a tool run commands on the computer of whoever opens the repository' }
  if ($f -match $binary) { continue }
  $text = Read-Text $f
  $texts[$f] = $text
  # The one exception: the worker of MapLibre (vendored, unchanged) holds a zero width space inside a string, in its test for one
  # (`hasZeroWidthSpaces`); no other hidden character is in its files, and the files are not edited.
  $found = @(Find-In $text $hidden)
  if ($f -eq 'web/vendor/maplibre/maplibre-gl-csp-worker.js' -and $found.Count -eq 1 -and $found[0].Text -eq [string][char]0x200B) { $found = @() }
  foreach ($hit in $found) { Add-Finding $f $hit.Line ('has a hidden character (U+{0:X4})' -f [int]$hit.Text[0]) }
  if ($f -match '(^|/)package-lock\.json$|^Cargo\.lock$') { continue }
  foreach ($hit in Find-In $text $private) {
    if ($hit.Text -eq '10.8.0.1' -and $f -in 'src/api/devadmin.rs', 'tools/check-agents.ps1') { continue } # an entry of a full list in a test, nobody's address
    Add-Finding $f $hit.Line "has the address $($hit.Text) of a private network: use 192.0.2.x"
  }
  # A key in a test is a few letters long; a real one has a whole line.
  foreach ($hit in Find-In $text '-----BEGIN [A-Z ]*PRIVATE KEY-----(\\[rn]|\s)*[A-Za-z0-9+/=]{60}') { Add-Finding $f $hit.Line 'has a private key' }
  foreach ($hit in Find-In $text '\b(gh[pousr]_[A-Za-z0-9]{30}|github_pat_\w{30}|npm_[A-Za-z0-9]{30}|AKIA[0-9A-Z]{16}|sk-ant-[\w-]{20})') { Add-Finding $f $hit.Line 'has an access token' }
}

# ---------- dependencies

$npmrc = @($texts['site/.npmrc'] -split "`n" | ForEach-Object { $_.Trim() })
foreach ($want in 'ignore-scripts=true', 'save-exact=true') {
  if ($npmrc -notcontains $want) { Add-Finding 'site/.npmrc' 1 "must say $want" }
}
$package = $texts['site/package.json'] | ConvertFrom-Json
foreach ($list in 'dependencies', 'devDependencies', 'optionalDependencies', 'overrides') {
  if (-not $package.$list) { continue }
  foreach ($d in $package.$list.PSObject.Properties) {
    if ($d.Value -isnot [string] -or $d.Value -notmatch '^\d+\.\d+\.\d+(-[\w.]+)?$') { Add-Finding 'site/package.json' 1 "$($d.Name): an exact version, not $($d.Value)" }
  }
}
foreach ($hit in Find-In $texts['site/package.json'] '"(pre|post)?(install|prepare)"\s*:') { Add-Finding 'site/package.json' $hit.Line "has the script $($hit.Text), which runs at an installation" }
foreach ($hit in Find-In $texts['site/package-lock.json'] '"resolved": "(?!https://registry\.npmjs\.org/)[^"]*"') { Add-Finding 'site/package-lock.json' $hit.Line "comes from elsewhere than registry.npmjs.org: $($hit.Text)" }
foreach ($hit in Find-In $texts['Cargo.lock'] 'source = "(?!registry\+https://github\.com/rust-lang/crates\.io-index")[^"]*"') { Add-Finding 'Cargo.lock' $hit.Line "comes from elsewhere than crates.io: $($hit.Text)" }

# The packages of the sub services: exact versions, a lock file, and nuget.org as the only source.
foreach ($f in @($files | Where-Object { $_ -match '^services/.*\.csproj$' })) {
  foreach ($hit in Find-In $texts[$f] '<PackageReference (?![^>]*Version="\[\d+(\.\d+){2,3}\]")[^>]*>') { Add-Finding $f $hit.Line "an exact version ([1.2.3]) is missing: $($hit.Text)" }
  $folder = $f -replace '[^/]+$', ''
  foreach ($want in 'packages.lock.json', 'nuget.config') { if ($files -notcontains "$folder$want") { Add-Finding $f 1 "has no $want beside it" } }
}
foreach ($f in @($files | Where-Object { $_ -match '(^|/)nuget\.config$' })) {
  if ($texts[$f] -notmatch '<clear />') { Add-Finding $f 1 'must clear the sources of the computer' }
  foreach ($hit in Find-In $texts[$f] '<add key="[^"]*" value="(?!https://api\.nuget\.org/v3/index\.json")[^"]*"') { Add-Finding $f $hit.Line 'names another source than nuget.org' }
}

# ---------- workflows

foreach ($f in @($files | Where-Object { $_ -match '^\.github/(workflows|actions)/.*\.ya?ml$' })) {
  $text = $texts[$f]
  foreach ($hit in Find-In $text '(?m)^\s*(?:-\s+)?uses:\s*(\S+)(.*)$') {
    $what = $hit.Match.Groups[1].Value.Trim('"', "'")
    if ($what.StartsWith('./')) { continue }
    if ($what -notmatch '@[0-9a-f]{40}$' -or $hit.Match.Groups[2].Value -notmatch '#\s*v?\d') { Add-Finding $f $hit.Line "$what must be pinned to a commit, with its version as a comment" }
  }
  if ($f -match '/workflows/' -and $text -notmatch '(?m)^permissions: \{\}\s*$') { Add-Finding $f 1 'must start from "permissions: {}"' }
  foreach ($hit in Find-In $text '(?m)^\s*(?:-\s+)?pull_request_target\b') { Add-Finding $f $hit.Line 'pull_request_target gives an outsider''s change the rights of this repository' }
  $out = [regex]::Matches($text, 'uses:\s*actions/checkout@').Count
  $kept = [regex]::Matches($text, '(?m)^\s*persist-credentials: false\s*$').Count
  if ($kept -lt $out) { Add-Finding $f 1 "a checkout without persist-credentials: false ($kept of $out have it)" }
  # npm never runs the scripts of packages.
  foreach ($hit in Find-In $text '(?m)^[^#\r\n]*\bnpm (ci|install|i)\b(?![^\r\n]*--ignore-scripts)[^\r\n]*') { Add-Finding $f $hit.Line 'npm without --ignore-scripts' }
}

# ---------- code

# The page: innerHTML takes our own icons and drawings (ic, I.name, an upper-case constant, an <svg> written there),
# never a name or a sentence. The exceptions are parameters that only ever get such a constant.
$drawn = '\bic\(|\bplayIcon\(|\bI\.\w|^\s*[A-Z][A-Z_]+\b|<svg|\bicon\b'
$given = @{ 'web/js/view.js' = 'text' } # the signs of the two steppers of the layout editor
foreach ($f in @($files | Where-Object { $_ -match '^web/(js/)?[^/]+\.js$' })) {
  $text = $texts[$f]
  foreach ($hit in Find-In $text '\b(?:inner|outer)HTML\s*(?::|\+?=(?!=))\s*((?:\$\{[^}]*\}|[^}\r\n;]|\r?\n\s*`)*)') {
    $value = $hit.Match.Groups[1].Value.Trim()
    if ($given[$f] -and $value -ceq $given[$f]) { continue }
    if ($value -cnotmatch $drawn -or $value -cmatch '\.(name|displayName|title|text|message|said|description|label)\b') { Add-Finding $f $hit.Line "puts something else than an icon of ours into the page as HTML: $value" }
  }
  foreach ($hit in Find-In $text '\binsertAdjacentHTML\b|\bdocument\.write\b|(?<![\w.])eval\(|\bnew Function\(|\bsetTimeout\(\s*[''"`]') { Add-Finding $f $hit.Line "uses $($hit.Text)" }
}

# The service: work that a request starts keeps its id (log::spawn). Counted before the tests of a file; these few
# are background work by design (one task shared by many viewers, users or requests).
$shared = @{ 'src/api/overall.rs' = 1; 'src/live.rs' = 1; 'src/recorders.rs' = 1 }
foreach ($f in @($files | Where-Object { $_ -match '^src/.*\.rs$' -and $_ -notin 'src/main.rs', 'src/log.rs' })) {
  $code = ($texts[$f] -split '(?m)^#\[cfg\(test\)\]\s*\r?\n(?:#\[[^\r\n]*\r?\n)*(?:pub(?:\([^)]*\))? )?mod \w+ \{')[0]
  $hits = @(Find-In $code '\btokio::(?:task::)?spawn\(')
  if ($hits.Count -gt [int]$shared[$f]) { Add-Finding $f $hits[-1].Line "tokio::spawn loses the request id: use log::spawn ($($hits.Count) here, $([int]$shared[$f]) known as background work)" }
}

if ($script:bad) { $script:bad | ForEach-Object { Write-Host $_ }; Write-Host "$($script:bad.Count) findings."; exit 1 }
Write-Host "In order: the guide, $($files.Count) files, dependencies, workflows, code."
