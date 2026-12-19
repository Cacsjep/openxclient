<#
.SYNOPSIS
  Reads where Milestone keeps the settings of Smart Map, for a map in OpenXClient: the background
  (tile server, Milestone Map Service, Bing, Google), the locations and overlays, and where cameras
  stand. Read only: GET requests, no tasks, nothing is changed.
.DESCRIPTION
  Asks, one request at a time:
    clientProfiles  the Smart Client profiles, the parts of the first one, and every part whose
                    name speaks of a map, with its definitions (the tile server address may be here)
    toolOptions     Tools > Options of the Management Client, its parts, and those that speak of a map
    gisMapLocations the Smart Map locations, with definitions and the parts of the first one
    cameras         how many cameras have a position, and the position and coverage fields of one
    mipKinds        plug-in kinds whose name speaks of a map, with the fields of their first item
                    (never its payload)
  A value whose key looks like a secret (key, secret, password, token, private, signing, credential,
  client id) is written as "<N chars>": a Bing key or a Google secret never reaches the report.
  The report names servers, cameras and places of the system: never publish it or commit it.
  Sign in with a Milestone basic user in the Administrators role.
.EXAMPLE
  .\probe-smartmap.ps1 -Server https://vms.example -User admin -AcceptUntrustedCertificate
#>
param(
    [string]$Server = 'https://localhost',
    [string]$User,
    [System.Management.Automation.PSCredential]$Credential,
    [switch]$AcceptUntrustedCertificate,
    [string]$Out = '.\probe-smartmap-result.txt'
)
Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'
[System.Net.ServicePointManager]::SecurityProtocol = [System.Net.ServicePointManager]::SecurityProtocol -bor [System.Net.SecurityProtocolType]::Tls12
if ($AcceptUntrustedCertificate) {
    if (-not ('ProbeMapTrust' -as [type])) {
        Add-Type -TypeDefinition 'public static class ProbeMapTrust { static bool Any(object s, System.Security.Cryptography.X509Certificates.X509Certificate c, System.Security.Cryptography.X509Certificates.X509Chain h, System.Net.Security.SslPolicyErrors e) { return true; } public static void On() { System.Net.ServicePointManager.ServerCertificateValidationCallback = Any; } }'
    }
    [ProbeMapTrust]::On()
}
if (-not $Credential) {
    if (-not $User) { $User = Read-Host 'Milestone user (basic user in the Administrators role)' }
    $Credential = New-Object System.Management.Automation.PSCredential($User, (Read-Host "Password of $User" -AsSecureString))
}
$Server = $Server.TrimEnd('/')
$lines = New-Object System.Collections.Generic.List[string]
function Say([string]$text) { $lines.Add($text); Write-Host $text }

$form = 'grant_type=password&client_id=GrantValidatorClient&username=' + [Uri]::EscapeDataString($Credential.UserName) + '&password=' + [Uri]::EscapeDataString($Credential.GetNetworkCredential().Password)
try {
    $token = (Invoke-RestMethod -Method Post -Uri "$Server/API/IDP/connect/token" -Body $form -ContentType 'application/x-www-form-urlencoded' -UseBasicParsing).access_token
} catch {
    Write-Host "Sign-in failed: $($_.Exception.Message)"
    exit 1
}
$form = $null
$headers = @{ Authorization = "Bearer $token" }

# A key that looks like a secret keeps its name; its value becomes its length.
$SecretKey = '(?i)(key|secret|password|pwd|token|private|signing|credential|clientid|client_id|payload)'
function Hide([string]$text) {
    return [regex]::Replace($text, '("([^"\\]*)"\s*:\s*)"((?:[^"\\]|\\.)*)"', {
        param($m)
        if ($m.Groups[2].Value -match $SecretKey -and $m.Groups[3].Value.Length -gt 0) { return $m.Groups[1].Value + '"<' + $m.Groups[3].Value.Length + ' chars>"' }
        return $m.Value
    })
}

# A long text (a logo in base64) becomes its length, so that it does not fill the report.
function Short([string]$text) {
    return [regex]::Replace($text, '"((?:[^"\\]|\\.){300,})"', { param($m) '"<' + $m.Groups[1].Value.Length + ' chars>"' })
}

# GET one path; writes status and the (hidden, cut) answer; hands back the parsed answer or $null.
function Read-Part([string]$path, [int]$max = 40000) {
    Say ''
    Say "==== GET $path"
    try {
        $r = Invoke-WebRequest -Uri "$Server/api/rest/v1/$path" -Headers $headers -UseBasicParsing
        $raw = $r.Content
        $parsed = $null
        try { $parsed = $raw | ConvertFrom-Json } catch { }
        $text = $raw
        if ($parsed) { $text = $parsed | ConvertTo-Json -Depth 14 }
        $text = Short (Hide $text)
        Say "HTTP $([int]$r.StatusCode), $($raw.Length) characters"
        if ($text.Length -gt $max) { $text = $text.Substring(0, $max) + "`n... cut after $max characters" }
        Say $text
        return $parsed
    } catch {
        $code = ''
        $body = ''
        if ($_.Exception.PSObject.Properties['Response'] -and $_.Exception.Response) {
            $code = [int]$_.Exception.Response.StatusCode
            try { $body = (New-Object System.IO.StreamReader($_.Exception.Response.GetResponseStream())).ReadToEnd() } catch { }
        }
        if ($body.Length -gt 600) { $body = $body.Substring(0, 600) + ' ...' }
        Say "failed: HTTP $code $($_.Exception.Message) $(Hide $body)"
        return $null
    }
}

# The names of the parts a ?resources answer lists, whatever its exact shape.
function Parts($answer) {
    if (-not $answer) { return @() }
    $json = $answer | ConvertTo-Json -Depth 14 -Compress
    $found = [regex]::Matches($json, '"(?:type|name|resourceType|path)"\s*:\s*"([A-Za-z][A-Za-z0-9]*)"') | ForEach-Object { $_.Groups[1].Value }
    return @($found | Select-Object -Unique)
}
function Items($answer) {
    if ($answer -and $answer.PSObject.Properties['array']) { return @($answer.array) }
    return @()
}
$MapWord = '(?i)(map|gis|smart|location|overlay|geo|tile|osm|bing|google)'

Say "OpenXClient Smart Map probe 1.1, $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $Server"

# Smart Client profiles: the tile server address is set on them in the Management Client. Each
# profile carries its sections inline (clientProfileGeneral, ...): their names, then the map ones whole.
$profiles = Items (Read-Part 'clientProfiles' 4000)
foreach ($p in $profiles) {
    $sections = @($p.PSObject.Properties | Where-Object { $_.Name -like 'clientProfile*' } | ForEach-Object { $_.Name })
    Say ''
    Say "==== profile '$($p.name)' (default: $($p.isDefaultProfile)): sections $($sections -join ', ')"
    foreach ($s in $sections) {
        if ($s -match $MapWord) { Say (Short (Hide ($p.$s | ConvertTo-Json -Depth 8))) }
    }
}
if ($profiles.Count -gt 0) {
    $first = $profiles[0]
    $parts = Parts (Read-Part "clientProfiles/$($first.id)?resources" 4000)
    Say ''
    Say "Parts of the first profile: $($parts -join ', ')"
    $defs = Read-Part "clientProfiles/$($first.id)?definitions" 1
    if ($defs) {
        $json = Short (Hide ($defs | ConvertTo-Json -Depth 14))
        $hits = [regex]::Matches($json, '"[^"]*(?i:map|gis|osm|tile|bing|google)[^"]*"\s*:\s*\{(?:[^{}]|\{[^{}]*\})*\}') | ForEach-Object { $_.Value }
        Say "Definitions of the map settings of the first profile:"
        foreach ($h in $hits) { Say $h }
    }
}

# Tools > Options of the Management Client.
$options = Read-Part 'toolOptions'
[void](Read-Part 'toolOptions?definitions')
foreach ($o in (Items $options)) {
    if ($o.PSObject.Properties['id']) {
        $parts = Parts (Read-Part "toolOptions/$($o.id)?resources")
        foreach ($part in $parts) { if ($part -match $MapWord) { [void](Read-Part "toolOptions/$($o.id)/$part`?definitions") } }
    }
}

# Smart Map locations.
$locations = Items (Read-Part 'gisMapLocations')
[void](Read-Part 'gisMapLocations?definitions')
if ($locations.Count -gt 0 -and $locations[0].PSObject.Properties['id']) {
    [void](Read-Part "gisMapLocations/$($locations[0].id)?resources")
}

# Cameras: how many are placed, and the fields of one (no name).
Say ''
Say '==== cameras with a position'
try {
    $cams = @((Invoke-RestMethod -Uri "$Server/api/rest/v1/cameras?disabled" -Headers $headers -UseBasicParsing).array)
    $placed = @($cams | Where-Object { $_.PSObject.Properties['gisPoint'] -and $_.gisPoint -and $_.gisPoint -ne 'POINT EMPTY' })
    Say "$($cams.Count) cameras, $($placed.Count) with a position"
    $fields = @($cams | Select-Object -First 1 | ForEach-Object { $_.PSObject.Properties.Name } | Where-Object { $_ -match '(?i)gis|coverage|icon|geo' })
    Say "Position fields of a camera: $($fields -join ', ')"
    if ($placed.Count -gt 0) {
        $one = $placed[0]
        foreach ($f in $fields) { Say "  $f = $($one.$f)" }
    }
} catch { Say "failed: $($_.Exception.Message)" }
foreach ($kind in 'inputEvents', 'outputs', 'microphones') {
    try {
        $list = @((Invoke-RestMethod -Uri "$Server/api/rest/v1/$kind`?disabled" -Headers $headers -UseBasicParsing).array)
        $n = @($list | Where-Object { $_.PSObject.Properties['gisPoint'] -and $_.gisPoint -and $_.gisPoint -ne 'POINT EMPTY' }).Count
        Say "$kind`: $($list.Count), $n with a position"
    } catch { Say "$kind`: failed: $($_.Exception.Message)" }
}

# Plug-in kinds of maps (Smart Map overlays and locations may be kept as MIP items).
Say ''
Say '==== plug-in kinds that speak of a map'
try {
    $kinds = @((Invoke-RestMethod -Uri "$Server/api/rest/v1/mipKinds" -Headers $headers -UseBasicParsing).array)
    $mapKinds = @($kinds | Where-Object { ("$($_.name) $($_.pluginName) $($_.displayName)") -match $MapWord })
    Say "$($kinds.Count) kinds, $($mapKinds.Count) of maps"
    foreach ($k in $mapKinds) {
        Say ''
        Say "kind $($k.id): name '$($k.name)', plug-in '$($k.pluginName)'"
        try {
            $items = @((Invoke-RestMethod -Uri "$Server/api/rest/v1/mipKinds/$($k.id)/mipItems" -Headers $headers -UseBasicParsing).array)
            Say "  $($items.Count) items"
            if ($items.Count -gt 0) {
                $props = @($items[0].PSObject.Properties | ForEach-Object {
                    $v = "$($_.Value)"
                    if ($_.Name -match $SecretKey) { $v = "<$($v.Length) chars>" } elseif ($v.Length -gt 160) { $v = $v.Substring(0, 160) + " ... ($($v.Length) chars)" }
                    "  $($_.Name) = $v"
                })
                foreach ($p in $props) { Say $p }
            }
        } catch { Say "  failed: $($_.Exception.Message)" }
    }
} catch { Say "failed: $($_.Exception.Message)" }

$token = $null
$headers = $null
[System.IO.File]::WriteAllLines((Join-Path (Get-Location) ($Out -replace '^\.\\', '')), $lines)
Write-Host ''
Write-Host "Written to $Out"
