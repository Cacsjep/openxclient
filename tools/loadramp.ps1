<#
.SYNOPSIS
  Finds out how many requests at once a Milestone XProtect API takes: starts with one and goes up
  step by step until requests fail or get too slow, then stops. TEST SYSTEMS ONLY.

.DESCRIPTION
  Only reads; nothing in Milestone is changed. Every step keeps a fixed number of requests in the
  air for some seconds and measures how many were answered, how fast, and how many failed. The
  first step that fails too often or is too slow ends the test: it does not keep pushing a server
  that is already in trouble. Afterwards it waits and asks once more, to say whether the server
  has recovered.

  What is asked (-Test):
    members      the users of every role, role after role   (what OpenXClient reads for its page)
    users        the list of all basic users                (one big answer)
    roles        the list of all roles
    permissions  the permissions of a camera for a role     (the heavy one: every camera with every role)
    overall      the overall security of a role, per area   (what the "Overall security" tab of a role reads)

  With -Rate it does not hold a number of requests in the air but sends a fixed number per second,
  whether they are answered or not, step after step. That finds the limit of a request that breaks
  the server by how many were sent in a short time, not by how many ran at once (the permissions
  of a device do: the management server ran out of SQL connections after about 100 of them, sent
  one after the other). A step stops as soon as -StopAfterFailed requests have failed.

  TEST SYSTEMS ONLY, and none that anybody is using: the last step is meant to be more than the server
  can take, and the management server may answer nobody for a while.

  Sign in with a Milestone basic user in the Administrators role. Works with Windows PowerShell 5.1
  and PowerShell 7.

.EXAMPLE
  .\loadramp.ps1 -Server https://vms.example -User admin
  The users of the roles, with 1, 2, 4, 6, 8, 12, 16, 24, 32, 48, 64 requests at once, 15 seconds each.

.EXAMPLE
  .\loadramp.ps1 -Server https://vms.example -User admin -Test permissions -Steps 1,2,3,4,6,8 -Seconds 20
  The heavy request, in small steps.

.EXAMPLE
  .\loadramp.ps1 -Server https://vms.example -User admin -Test permissions -Rate 1,2,5,10
  The heavy request at 1, then 2, 5 and 10 per second, 3 minutes each with a minute of rest between.
#>
[CmdletBinding()]
param(
    [string]$Server = 'https://localhost',
    [string]$User,
    [System.Management.Automation.PSCredential]$Credential,
    [ValidateSet('members', 'users', 'roles', 'permissions', 'overall')][string]$Test = 'members',
    # How many requests are in the air at once, step after step.
    [ValidateRange(1, 2000)][int[]]$Steps = @(1, 2, 4, 6, 8, 12, 16, 24, 32, 48, 64),
    # Instead of -Steps: how many requests are sent per second, step after step.
    [ValidateRange(0.01, 1000)][double[]]$Rate,
    # How long every step runs, and the rest between two steps. With -Rate: 180 and 60 unless given.
    [ValidateRange(2, 3600)][int]$Seconds = 15,
    [ValidateRange(0, 3600)][int]$Pause = 5,
    # With -Rate: a step stops as soon as this many requests have failed. 0: runs its full time.
    [ValidateRange(0, 100000)][int]$StopAfterFailed = 3,
    # A step with more failed requests than this (in percent), or a slower 95th percentile, ends the test.
    [ValidateRange(0, 100)][double]$MaxErrorPercent = 1,
    [ValidateRange(100, 600000)][int]$MaxP95Ms = 5000,
    # A request without an answer after this many seconds counts as failed.
    [ValidateRange(1, 600)][int]$TimeoutSec = 30,
    # At most this many different roles (and cameras) are asked for, around and around.
    [ValidateRange(1, 100000)][int]$MaxTargets = 500,
    [switch]$AcceptUntrustedCertificate,
    # Do not ask before starting.
    [switch]$Force
)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'

$Server = $Server.Trim().TrimEnd('/')
if ($Rate) {
    if (-not $PSBoundParameters.ContainsKey('Seconds')) { $Seconds = 180 }
    if (-not $PSBoundParameters.ContainsKey('Pause')) { $Pause = 60 }
}
if ($Server -notmatch '^https?://') { throw "The server address must start with https:// or http:// (got '$Server')." }

# ---------- connection

[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
# Windows PowerShell sends only two requests at once to one server unless told otherwise.
[Net.ServicePointManager]::DefaultConnectionLimit = 4096
[Net.ServicePointManager]::Expect100Continue = $false
$Core = $PSVersionTable.PSVersion.Major -ge 6
Add-Type -AssemblyName System.Net.Http
$handler = New-Object System.Net.Http.HttpClientHandler
$Common = @{ UseBasicParsing = $true; TimeoutSec = 120 }
if ($AcceptUntrustedCertificate) {
    if ($Core) {
        $Common.SkipCertificateCheck = $true
        $handler.ServerCertificateCustomValidationCallback = [System.Net.Http.HttpClientHandler]::DangerousAcceptAnyServerCertificateValidator
    } else {
        if (-not ('LoadRampTrustAll' -as [type])) {
            Add-Type -TypeDefinition 'public static class LoadRampTrustAll { public static void On() { System.Net.ServicePointManager.ServerCertificateValidationCallback = delegate { return true; }; } }'
        }
        [LoadRampTrustAll]::On()
    }
}
if ($Core) { $handler.MaxConnectionsPerServer = 4096 }
$http = New-Object System.Net.Http.HttpClient($handler)
$http.Timeout = [TimeSpan]::FromSeconds($TimeoutSec)

# The name carries a number: a window that ran an older version of this script still has the older type.
if (-not ('LoadRamp2' -as [type])) {
    $source = @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Net.Http;
using System.Net.Http.Headers;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

public class LoadRampResult2 {
    public int Requests;
    public int Failed;
    public double Seconds;
    public double[] Ms = new double[0];
    public Dictionary<string, int> Outcomes = new Dictionary<string, int>();
    public string FirstError = "";
    // How many requests were answered well before the first one failed; -1 when none failed.
    public int GoodBeforeFirstFailure = -1;
    public double SecondsToFirstFailure = -1;
    public bool StoppedEarly;
}

public class LoadRampCall2 {
    public HttpClient Http;
    public string Token;
    public string Method;
    public string[] Urls;
    public string[] Bodies;
    public int[] OkStatus;
    public string MustContain;
    public int StopAfterFailed;
    public LoadRampResult2 Result = new LoadRampResult2();
    public List<double> Times = new List<double>();
    public object Gate = new object();
    public Stopwatch Clock = new Stopwatch();
    public int Next = -1;
    public int InFlight;
    public volatile bool Stop;
}

public static class LoadRamp2 {
    static LoadRampCall2 Call(HttpClient http, string token, string method, string[] urls, string[] bodies, int[] okStatus, string mustContain, int stopAfterFailed) {
        var c = new LoadRampCall2();
        c.Http = http; c.Token = token; c.Method = method; c.Urls = urls; c.Bodies = bodies; c.OkStatus = okStatus; c.MustContain = mustContain; c.StopAfterFailed = stopAfterFailed;
        return c;
    }

    static async Task One(LoadRampCall2 c) {
        int i = (int)((uint)Interlocked.Increment(ref c.Next) % (uint)c.Urls.Length);
        Interlocked.Increment(ref c.InFlight);
        var sw = Stopwatch.StartNew();
        string outcome;
        string detail = "";
        bool ok = false;
        try {
            using (var request = new HttpRequestMessage(new HttpMethod(c.Method), c.Urls[i])) {
                request.Headers.Authorization = new AuthenticationHeaderValue("Bearer", c.Token);
                if (c.Bodies != null && c.Bodies[i] != null) request.Content = new StringContent(c.Bodies[i], Encoding.UTF8, "application/json");
                using (var response = await c.Http.SendAsync(request).ConfigureAwait(false)) {
                    string text = await response.Content.ReadAsStringAsync().ConfigureAwait(false);
                    int code = (int)response.StatusCode;
                    outcome = code.ToString();
                    ok = Array.IndexOf(c.OkStatus, code) >= 0 && (c.MustContain == null || text.Contains(c.MustContain));
                    if (!ok) detail = text.Length > 240 ? text.Substring(0, 240) : text;
                }
            }
        } catch (TaskCanceledException) {
            outcome = "no answer in time";
        } catch (Exception e) {
            Exception inner = e;
            while (inner.InnerException != null) inner = inner.InnerException;
            outcome = "connection failed";
            detail = inner.Message;
        }
        double ms = sw.Elapsed.TotalMilliseconds;
        Interlocked.Decrement(ref c.InFlight);
        lock (c.Gate) {
            var r = c.Result;
            if (ok) outcome = "ok";
            else {
                if (r.GoodBeforeFirstFailure < 0) {
                    r.GoodBeforeFirstFailure = r.Requests - r.Failed;
                    r.SecondsToFirstFailure = c.Clock.Elapsed.TotalSeconds;
                    r.FirstError = outcome + (detail.Length > 0 ? ": " + detail : "");
                }
                r.Failed++;
                if (c.StopAfterFailed > 0 && r.Failed >= c.StopAfterFailed) { c.Stop = true; r.StoppedEarly = true; }
            }
            r.Requests++;
            c.Times.Add(ms);
            int seen;
            r.Outcomes.TryGetValue(outcome, out seen);
            r.Outcomes[outcome] = seen + 1;
        }
    }

    static LoadRampResult2 Done(LoadRampCall2 c) {
        c.Result.Seconds = c.Clock.Elapsed.TotalSeconds;
        c.Times.Sort();
        c.Result.Ms = c.Times.ToArray();
        return c.Result;
    }

    // Keeps `workers` requests in the air for `seconds`: each worker sends its next request as soon as the last one is answered.
    public static LoadRampResult2 Run(HttpClient http, string token, string method, string[] urls, string[] bodies, int[] okStatus, string mustContain, int workers, int seconds) {
        var c = Call(http, token, method, urls, bodies, okStatus, mustContain, 0);
        return Task.Run(async () => {
            var until = TimeSpan.FromSeconds(seconds);
            var tasks = new List<Task>();
            c.Clock.Start();
            for (int w = 0; w < workers; w++) {
                tasks.Add(Task.Run(async () => { while (c.Clock.Elapsed < until) await One(c).ConfigureAwait(false); }));
            }
            await Task.WhenAll(tasks).ConfigureAwait(false);
            return Done(c);
        }).GetAwaiter().GetResult();
    }

    // Sends `perSecond` requests every second for `seconds`, answered or not. Stops early after `stopAfterFailed`
    // failures, or when 100 requests wait for an answer: then the server has stopped answering.
    public static LoadRampResult2 RunRate(HttpClient http, string token, string method, string[] urls, string[] bodies, int[] okStatus, string mustContain, double perSecond, int seconds, int stopAfterFailed) {
        var c = Call(http, token, method, urls, bodies, okStatus, mustContain, stopAfterFailed);
        return Task.Run(async () => {
            var tasks = new List<Task>();
            int sent = 0;
            c.Clock.Start();
            while (!c.Stop) {
                double due = sent * 1000.0 / perSecond;
                if (due >= seconds * 1000.0) break;
                double wait = due - c.Clock.Elapsed.TotalMilliseconds;
                if (wait >= 1) await Task.Delay((int)wait).ConfigureAwait(false);
                if (c.Stop) break;
                if (Volatile.Read(ref c.InFlight) >= 100) { c.Stop = true; lock (c.Gate) { c.Result.StoppedEarly = true; } break; }
                tasks.Add(One(c));
                sent++;
            }
            await Task.WhenAll(tasks).ConfigureAwait(false);
            return Done(c);
        }).GetAwaiter().GetResult();
    }
}
'@
    if ($Core) { Add-Type -TypeDefinition $source } else { Add-Type -TypeDefinition $source -ReferencedAssemblies 'System.Net.Http' }
}

if (-not $Credential) {
    if (-not $User) { $User = Read-Host 'Milestone user (basic user in the Administrators role)' }
    $Credential = New-Object System.Management.Automation.PSCredential($User, (Read-Host "Password of $User" -AsSecureString))
}

function Get-Token {
    $form = @{ grant_type = 'password'; client_id = 'GrantValidatorClient'; username = $Credential.UserName; password = $Credential.GetNetworkCredential().Password }
    try {
        $answer = Invoke-RestMethod @Common -Method Post -Uri "$Server/API/IDP/connect/token" -Body $form -ContentType 'application/x-www-form-urlencoded'
    } catch {
        $status = ''
        if ($_.Exception.PSObject.Properties['Response'] -and $_.Exception.Response) { try { $status = [int]$_.Exception.Response.StatusCode } catch { } }
        if ($status -eq 400) { throw 'Wrong user name or password. Sign in with a Milestone basic user, not a Windows account.' }
        throw "Cannot sign in at $Server : $($_.Exception.Message)"
    }
    if (-not $answer.access_token) { throw "$Server gave no token. Is this a Milestone management server with the API Gateway?" }
    return $answer.access_token
}

function Get-List([string]$Token, [string]$Path) {
    $answer = Invoke-RestMethod @Common -Uri "$Server/api/rest/v1/$Path" -Headers @{ Authorization = "Bearer $Token"; Accept = 'application/json' }
    if ($answer -and $answer.PSObject.Properties['array'] -and $answer.array) { return @($answer.array) }
    return @()
}

function Get-Percentile([double[]]$sorted, [double]$p) {
    if (-not $sorted.Length) { return 0 }
    return $sorted[[Math]::Min($sorted.Length - 1, [int][Math]::Ceiling($p * $sorted.Length) - 1)]
}

# ---------- what is asked

$token = Get-Token
$site = Get-List $token 'sites' | Select-Object -First 1
Write-Host ("Connected to {0} (XProtect {1}) at {2}" -f $site.name, $site.version, $Server)

$api = "$Server/api/rest/v1"
$method = 'GET'
$bodies = $null
$okStatus = @(200)
$mustContain = $null
switch ($Test) {
    'users' { $urls = @("$api/basicUsers"); $what = 'the list of all basic users' }
    'roles' { $urls = @("$api/roles"); $what = 'the list of all roles' }
    'members' {
        $roles = @(Get-List $token 'roles' | Select-Object -First $MaxTargets)
        if (-not $roles.Count) { throw 'This site has no roles.' }
        $urls = @($roles | ForEach-Object { "$api/roles/$($_.id)/users" })
        $what = "the users of $($roles.Count) roles, one role per request"
    }
    'permissions' {
        # Asked like OpenXClient does: the task without values answers 400 together with the values it has.
        $roles = @(Get-List $token 'roles' | Where-Object { $_.roleType -eq 'UserDefined' } | Select-Object -First $MaxTargets)
        $cameras = @(Get-List $token 'cameras' | Select-Object -First $MaxTargets)
        if (-not $roles.Count -or -not $cameras.Count) { throw 'The permissions test needs at least one camera and one role that is not an administrator role.' }
        $count = [Math]::Min($MaxTargets, [Math]::Max($roles.Count, $cameras.Count))
        $urls = New-Object 'string[]' $count
        $bodies = New-Object 'string[]' $count
        for ($i = 0; $i -lt $count; $i++) {
            $urls[$i] = "$api/cameras/$($cameras[$i % $cameras.Count].id)?task=ChangeSecurityPermissions"
            $bodies[$i] = '{"userPath":{"type":"roles","id":"' + $roles[$i % $roles.Count].id + '"}}'
        }
        $method = 'POST'
        $okStatus = @(400)
        $mustContain = '"params"'
        $what = "the permissions of $($cameras.Count) camera(s) for $($roles.Count) role(s) (read only)"
    }
    'overall' {
        # Asked like OpenXClient does: the task without values answers 400 together with the values it has.
        # Three areas every version has (management server, recording servers, failover servers), for every role.
        $roles = @(Get-List $token 'roles' | Where-Object { $_.roleType -eq 'UserDefined' } | Select-Object -First $MaxTargets)
        if (-not $roles.Count) { throw 'The overall test needs at least one role that is not an administrator role.' }
        $areas = @('e9914e39-a67a-496c-a3c1-5b4aaab28f15', '9710735d-eb10-44ea-888d-fa8ab05a6433', '6339122c-04f5-41f2-b3e3-3555997cfcef')
        $count = [Math]::Min($MaxTargets, $roles.Count * $areas.Count)
        $urls = New-Object 'string[]' $count
        $bodies = New-Object 'string[]' $count
        for ($i = 0; $i -lt $count; $i++) {
            $urls[$i] = "$api/roles/$($roles[$i % $roles.Count].id)?task=ChangeOverallSecurityPermissions"
            $bodies[$i] = '{"securityNamespace":"' + $areas[[Math]::Floor($i / $roles.Count) % $areas.Count] + '"}'
        }
        $method = 'POST'
        $okStatus = @(400)
        $mustContain = '"params"'
        $what = "the overall security of $($roles.Count) role(s) in $($areas.Count) areas (read only)"
    }
}

Write-Host "Test '$Test': $what."
$levels = if ($Rate) { $Rate } else { $Steps }
$ends = "A step ends the test with more than $MaxErrorPercent % failed or a 95th percentile over $MaxP95Ms ms."
if ($Rate) {
    Write-Host ("Steps: {0} requests per second, {1} s each, {2} s rest between. {3}" -f ($Rate -join ', '), $Seconds, $Pause, $ends)
    $few = @($Rate | Where-Object { $_ * $Seconds -lt 150 })
    if ($few.Count) { Write-Warning ("At {0} per second, {1} s are fewer than 150 requests: too few to say that the rate holds. Use a longer -Seconds." -f ($few -join ', '), $Seconds) }
} else {
    Write-Host ("Steps: {0} requests at once, {1} s each. {2}" -f ($Steps -join ', '), $Seconds, $ends)
}
if (-not $Force) {
    $said = Read-Host "The last step is meant to be more than $Server can take; it may answer nobody for a moment. Type yes to start"
    if ($said -ne 'yes') { Write-Host 'Not started.'; exit 1 }
}

# ---------- the steps

Write-Host ''
$first = if ($Rate) { 'sent/s' } else { 'at once' }
$unit = if ($Rate) { 'per second' } else { 'at once' }
Write-Host ('{0,8} {1,9} {2,8} {3,9} {4,9} {5,9} {6,7}  {7}' -f $first, 'requests', 'ok/s', 'half ms', '95 % ms', 'worst ms', 'failed', 'answers')
$held = $null
$broke = $null
foreach ($level in $levels) {
    try { $token = Get-Token } catch { $broke = @{ Level = $level; Why = "signing in failed: $($_.Exception.Message)" }; break }
    if ($Rate) { $r = [LoadRamp2]::RunRate($http, $token, $method, [string[]]$urls, [string[]]$bodies, [int[]]$okStatus, $mustContain, [double]$level, $Seconds, $StopAfterFailed) }
    else { $r = [LoadRamp2]::Run($http, $token, $method, [string[]]$urls, [string[]]$bodies, [int[]]$okStatus, $mustContain, [int]$level, $Seconds) }
    $perSecond = if ($r.Seconds -gt 0) { ($r.Requests - $r.Failed) / $r.Seconds } else { 0 }
    $p50 = Get-Percentile $r.Ms 0.5
    $p95 = Get-Percentile $r.Ms 0.95
    $worst = if ($r.Ms.Length) { $r.Ms[$r.Ms.Length - 1] } else { 0 }
    $failedPercent = if ($r.Requests) { 100.0 * $r.Failed / $r.Requests } else { 100 }
    $answers = ($r.Outcomes.GetEnumerator() | Sort-Object Key | ForEach-Object { "$($_.Key) x$($_.Value)" }) -join ', '
    Write-Host ('{0,8} {1,9} {2,8:N1} {3,9:N0} {4,9:N0} {5,9:N0} {6,6:N1}%  {7}' -f $level, $r.Requests, $perSecond, $p50, $p95, $worst, $failedPercent, $answers)
    $why = $null
    if (-not $r.Requests) { $why = 'no request was answered' }
    elseif ($r.StoppedEarly -and -not $r.Failed) { $why = '100 requests were waiting for an answer' }
    elseif ($r.StoppedEarly -or $failedPercent -gt $MaxErrorPercent) {
        $why = ('{0} request(s) failed, the first after {1} good ones, {2:N0} s into the step. First failure: {3}' -f $r.Failed, $r.GoodBeforeFirstFailure, $r.SecondsToFirstFailure, $r.FirstError)
    }
    elseif ($p95 -gt $MaxP95Ms) { $why = ('the slowest 5 % took longer than {0:N0} ms' -f $p95) }
    if ($why) { $broke = @{ Level = $level; Why = $why }; break }
    $held = @{ Level = $level; PerSecond = $perSecond; P95 = $p95; Requests = $r.Requests; Seconds = $r.Seconds }
    if ($level -ne $levels[-1]) { Start-Sleep -Seconds $Pause }
}

# ---------- what came out

Write-Host ''
if ($held -and $Rate) { Write-Host ("Held: {0} requests per second for {1:N0} s ({2} requests), 95 % within {3:N0} ms." -f $held.Level, $held.Seconds, $held.Requests, $held.P95) }
elseif ($held) { Write-Host ("Held: {0} requests at once, {1:N1} answered per second, 95 % within {2:N0} ms." -f $held.Level, $held.PerSecond, $held.P95) }
else { Write-Host 'Not even the first step held.' }
if ($broke) {
    Write-Host ("Broke at {0} {1}: {2}" -f $broke.Level, $unit, $broke.Why)
    # Asked with the request of the test itself: the list of sites is answered long before the rest is.
    Write-Host 'Asking every 5 s until the server answers this request again (at most 5 minutes)...'
    $wait = [Diagnostics.Stopwatch]::StartNew()
    $back = $false
    while (-not $back -and $wait.Elapsed.TotalSeconds -lt 300) {
        Start-Sleep -Seconds 5
        try {
            $probe = [LoadRamp2]::RunRate($http, (Get-Token), $method, [string[]]@($urls[0]), [string[]]$(if ($bodies) { @($bodies[0]) } else { $null }), [int[]]$okStatus, $mustContain, 1, 1, 1)
            $back = $probe.Requests -gt 0 -and -not $probe.Failed
        } catch { }
    }
    if ($back) { Write-Host ("The server answers again, {0:N0} s after the step ended." -f $wait.Elapsed.TotalSeconds) }
    else { Write-Warning 'The server still does not answer after 5 minutes. Look at the Management Server and API Gateway (IIS) on that computer.' }
} else {
    Write-Host ("No step broke. The limit is above {0} {1}: run again with higher steps." -f $levels[-1], $unit)
}
Write-Host 'OpenXClient itself never sends more than 6 requests at once.'
$http.Dispose()
if ($broke) { exit 1 } else { exit 0 }
