<#
.SYNOPSIS
  Reads how Milestone gives one camera's configuration over its Config REST API, for OpenXClient.
  Read only: a handful of GET requests, no tasks, nothing is changed.
.EXAMPLE
  .\probe-camera.ps1 -Server https://localhost -User admin -AcceptUntrustedCertificate -CameraId c11c11cc-111c-cccc-1111-11c111111111
#>
param(
    [string]$Server = 'https://localhost',
    [string]$User,
    [System.Management.Automation.PSCredential]$Credential,
    [string]$CameraId,
    [switch]$AcceptUntrustedCertificate,
    [string]$Out = '.\probe-camera-result.txt'
)
Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'
[System.Net.ServicePointManager]::SecurityProtocol = [System.Net.ServicePointManager]::SecurityProtocol -bor [System.Net.SecurityProtocolType]::Tls12
if ($AcceptUntrustedCertificate) {
    if (-not ('ProbeCamTrust' -as [type])) {
        Add-Type -TypeDefinition 'public static class ProbeCamTrust { static bool Any(object s, System.Security.Cryptography.X509Certificates.X509Certificate c, System.Security.Cryptography.X509Certificates.X509Chain h, System.Net.Security.SslPolicyErrors e) { return true; } public static void On() { System.Net.ServicePointManager.ServerCertificateValidationCallback = Any; } }'
    }
    [ProbeCamTrust]::On()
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

function Read-Part([string]$path) {
    Say ''
    Say "==== GET $path"
    try {
        $r = Invoke-WebRequest -Uri "$Server/api/rest/v1/$path" -Headers $headers -UseBasicParsing
        $text = $r.Content
        # Nothing secret is expected here, but a field named like a password is not written.
        $text = [regex]::Replace($text, '("[^"]*(?i:password|secret|token)[^"]*"\s*:\s*)"[^"]*"', '$1"<not shown>"')
        Say "HTTP $([int]$r.StatusCode), $($text.Length) characters"
        try { $text = ($text | ConvertFrom-Json) | ConvertTo-Json -Depth 12 } catch { }
        if ($text.Length -gt 60000) { $text = $text.Substring(0, 60000) + "`n... cut after 60000 characters" }
        Say $text
        return $r.Content
    } catch {
        $code = ''
        if ($_.Exception.PSObject.Properties['Response'] -and $_.Exception.Response) { $code = [int]$_.Exception.Response.StatusCode }
        Say "failed: HTTP $code $($_.Exception.Message)"
        return $null
    }
}

Say "OpenXClient camera probe 1.0, $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $Server"
if (-not $CameraId) {
    $all = Invoke-RestMethod -Uri "$Server/api/rest/v1/cameras" -Headers $headers -UseBasicParsing
    $first = @($all.array | Where-Object { $_.enabled })[0]
    if (-not $first) { Say 'Milestone lists no enabled camera.'; exit 1 }
    $CameraId = $first.id
    Say "No -CameraId: taking '$($first.name)'"
}
Say "Camera: $CameraId"
[void](Read-Part "cameras/$CameraId")
foreach ($part in 'settings', 'streams', 'motionDetections', 'privacyProtections', 'clientSettings', 'hardwareDeviceEvents', 'fisheyeLenses', 'ptzPresets', 'customProperties', 'patrollingProfiles') {
    [void](Read-Part "cameras/$CameraId/$part")
}
# Whether Milestone tells which values a setting may take.
[void](Read-Part "cameras/$CameraId`?resources")
[void](Read-Part "cameras/$CameraId/settings?includeValueTypeInfo=true")
[void](Read-Part "cameras/$CameraId`?tasks")
[System.IO.File]::WriteAllLines((Join-Path (Get-Location) ($Out -replace '^\.\\', '')), $lines)
Write-Host ''
Write-Host "Written to $Out"
