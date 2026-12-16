<#
  Minimal reproduction: reading device permissions per role through the Config REST API until the
  management server runs out of SQL connections (seen on XProtect 2026 R2 after about 100 requests).

  It sends one request at a time, each for another camera and role, and stops at the first one that
  fails. It changes nothing: the task without values answers 400 with the current values in "params".
  TEST SYSTEMS ONLY: the management server may answer nobody for a while afterwards.

  .\mprod.ps1 -Server https://localhost -SkipCertificateCheck
  .\mprod.ps1 -Server https://localhost -SkipCertificateCheck -SamePair     # one camera and one role, for comparison

  Sign in with a basic user in the Administrators role. Windows PowerShell 5.1 or PowerShell 7.
#>
param(
    [string]$Server = 'https://localhost',
    [System.Management.Automation.PSCredential]$Credential = (Get-Credential -Message 'XProtect basic user (administrator)'),
    [int]$Count = 300,
    [switch]$SamePair,
    [switch]$SkipCertificateCheck
)
$ErrorActionPreference = 'Stop'
$Server = $Server.TrimEnd('/')
Add-Type -AssemblyName System.Net.Http
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
$handler = New-Object System.Net.Http.HttpClientHandler
if ($SkipCertificateCheck) {
    if ($PSVersionTable.PSVersion.Major -ge 6) { $handler.ServerCertificateCustomValidationCallback = [System.Net.Http.HttpClientHandler]::DangerousAcceptAnyServerCertificateValidator }
    else {
        if (-not ('TrustAll' -as [type])) { Add-Type 'public static class TrustAll { public static void On() { System.Net.ServicePointManager.ServerCertificateValidationCallback = delegate { return true; }; } }' }
        [TrustAll]::On()
    }
}
$http = New-Object System.Net.Http.HttpClient($handler)
$http.Timeout = [TimeSpan]::FromSeconds(60)

function Read-Answer($response) { [pscustomobject]@{ Status = [int]$response.StatusCode; Text = $response.Content.ReadAsStringAsync().GetAwaiter().GetResult() } }
function Get-Items($path) {
    $answer = Read-Answer $http.GetAsync("$Server/api/rest/v1/$path").GetAwaiter().GetResult()
    if ($answer.Status -ne 200) { throw "GET $path answered $($answer.Status): $($answer.Text)" }
    ($answer.Text | ConvertFrom-Json).array
}

# Sign in
$form = New-Object 'System.Collections.Generic.Dictionary[string,string]'
$form['grant_type'] = 'password'; $form['client_id'] = 'GrantValidatorClient'
$form['username'] = $Credential.UserName; $form['password'] = $Credential.GetNetworkCredential().Password
$login = Read-Answer $http.PostAsync("$Server/API/IDP/connect/token", (New-Object System.Net.Http.FormUrlEncodedContent($form))).GetAwaiter().GetResult()
if ($login.Status -ne 200) { throw "Sign-in answered $($login.Status)." }
$http.DefaultRequestHeaders.Authorization = New-Object System.Net.Http.Headers.AuthenticationHeaderValue('Bearer', ($login.Text | ConvertFrom-Json).access_token)

$cameras = @(Get-Items 'cameras')
$roles = @(Get-Items 'roles' | Where-Object { $_.roleType -eq 'UserDefined' })
if (-not $cameras.Count -or -not $roles.Count) { throw 'This needs at least one enabled camera and one user-defined role.' }
Write-Host "$($cameras.Count) cameras, $($roles.Count) user-defined roles; up to $Count requests, one after the other$(if ($SamePair) { ', always the same camera and role' })"

# The requests
$total = [Diagnostics.Stopwatch]::StartNew()
for ($i = 0; $i -lt $Count; $i++) {
    $n = if ($SamePair) { 0 } else { $i }
    $url = "$Server/api/rest/v1/cameras/$($cameras[$n % $cameras.Count].id)?task=ChangeSecurityPermissions"
    $body = '{"userPath":{"type":"roles","id":"' + $roles[$n % $roles.Count].id + '"}}'
    $one = [Diagnostics.Stopwatch]::StartNew()
    try { $answer = Read-Answer $http.PostAsync($url, (New-Object System.Net.Http.StringContent($body, [Text.Encoding]::UTF8, 'application/json'))).GetAwaiter().GetResult() }
    catch { $answer = [pscustomobject]@{ Status = 0; Text = "No answer: $($_.Exception.GetBaseException().Message)" } }
    $ms = $one.ElapsedMilliseconds
    $good = $answer.Status -eq 400 -and $answer.Text.Contains('"params"')
    if (-not $good -or $ms -gt 1000 -or ($i + 1) % 25 -eq 0) { Write-Host ('{0,5}  HTTP {1}  {2,6} ms  at {3:n1} s' -f ($i + 1), $answer.Status, $ms, $total.Elapsed.TotalSeconds) }
    if (-not $good) {
        Write-Host "REPRODUCED: request $($i + 1) failed after $i good ones." -ForegroundColor Red
        Write-Host $answer.Text.Substring(0, [Math]::Min(600, $answer.Text.Length))
        return
    }
}
Write-Host "Not reproduced: all $Count requests were answered in $([Math]::Round($total.Elapsed.TotalSeconds, 1)) s." -ForegroundColor Green
