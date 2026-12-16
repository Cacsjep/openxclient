<#
.SYNOPSIS
  Tests that OpenXClient really deactivates and activates users with their shifts: makes
  test users and several work schedules with short shifts, watches Milestone while the shifts
  come and go, says for every expected change whether and how fast it happened, and removes
  everything it made.

.DESCRIPTION
  What it does, through the API of OpenXClient (as the page does):
    1. makes test users "<prefix>-user-01" ... (basic users, random passwords that are not kept)
    2. checks that OpenXClient refuses an administrator on a work schedule
    3. makes work schedules "<prefix>-1" ... with one shift each, today, one after the other:
       schedule 1 from T to T+5 min, schedule 2 from T+5 to T+10 min, and so on
       - one user is on schedule 1 AND 2: must stay activated over the change of shift
       - schedule 3 names a user group instead of users
    4. asks MILESTONE ITSELF (not OpenXClient) every few seconds whether each user can log in, and
       compares with what the shifts say:
       - on a work schedule but before the shift:  deactivated
       - shift starts:                             activated
       - shift ends:                               deactivated
       - work schedules deleted at the end:        activated again
    5. deletes the work schedules, the group and the users, also when it is stopped with Ctrl+C

  A change counts as OK when Milestone shows it within -Tolerance seconds. Nothing but its own
  test users, group and work schedules is touched. With the defaults it runs about 30 minutes.

  Sign in with a Milestone basic user in the Administrators role (the same as on the page of
  OpenXClient): user groups and work schedules are changed by administrators only, and the test
  users are made with this login. OpenXClient must be set up (its service account stored): the
  shifts are applied with that account. Run it on the computer of OpenXClient, or one with the
  same clock.
  Works with Windows PowerShell 5.1 and PowerShell 7.

.EXAMPLE
  .\shifttest.ps1 -User admin -AcceptUntrustedCertificate
  5 work schedules, shifts of 5 minutes, 2 users each, against https://localhost:5290 and https://localhost.

.EXAMPLE
  .\shifttest.ps1 -User admin -Minutes 1 -AcceptUntrustedCertificate
  The same with shifts of one minute: done in about 8 minutes.

.EXAMPLE
  .\shifttest.ps1 -User admin -Cleanup -AcceptUntrustedCertificate
  Only removes what an earlier run left behind.
#>
[CmdletBinding()]
param(
    # Address of OpenXClient and of the Milestone management server.
    [string]$OpenXClient = 'https://localhost:5290',
    [string]$Milestone = 'https://localhost',
    [string]$User,
    [System.Management.Automation.PSCredential]$Credential,
    [ValidateRange(1, 20)][int]$Schedules = 5,
    # How long each shift is.
    [ValidateRange(1, 120)][int]$Minutes = 5,
    [ValidateRange(1, 20)][int]$UsersPerSchedule = 2,
    # A change must show in Milestone within this many seconds.
    [ValidateRange(5, 600)][int]$Tolerance = 30,
    # Milestone is asked this often.
    [ValidateRange(1, 60)][int]$Every = 2,
    # The first shift starts on the next whole minute after this many seconds.
    [ValidateRange(0, 3600)][int]$LeadSeconds = 90,
    [ValidatePattern('^[A-Za-z0-9]{1,20}$')][string]$Prefix = 'shifttest',
    # Only remove what an earlier run left behind.
    [switch]$Cleanup,
    # OpenXClient has a certificate of its own making, and the management server often one this computer does not trust.
    [switch]$AcceptUntrustedCertificate
)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'

$OpenXClient = $OpenXClient.Trim().TrimEnd('/')
$Milestone = $Milestone.Trim().TrimEnd('/')
foreach ($address in $OpenXClient, $Milestone) { if ($address -notmatch '^https?://') { throw "An address must start with https:// or http:// (got '$address')." } }
$Marker = "shifttest.ps1 test data $Prefix"
$UserPattern = '^' + [regex]::Escape($Prefix) + '-user-\d+$'
$Inv = [Globalization.CultureInfo]::InvariantCulture
function Format-Time([datetime]$t, [string]$how = 'HH:mm:ss') { return $t.ToString($how, $Inv) }

# ---------- connections

[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
$Core = $PSVersionTable.PSVersion.Major -ge 6
$Common = @{ UseBasicParsing = $true; TimeoutSec = 120 }
if ($AcceptUntrustedCertificate) {
    if ($Core) { $Common.SkipCertificateCheck = $true }
    else {
        if (-not ('ShiftTestTrustAll' -as [type])) {
            Add-Type -TypeDefinition 'public static class ShiftTestTrustAll { public static void On() { System.Net.ServicePointManager.ServerCertificateValidationCallback = delegate { return true; }; } }'
        }
        [ShiftTestTrustAll]::On()
    }
}

if (-not $Credential) {
    if (-not $User) { $User = Read-Host 'Milestone user (basic user in the Administrators role)' }
    $Credential = New-Object System.Management.Automation.PSCredential($User, (Read-Host "Password of $User" -AsSecureString))
}

# Status and text of a failed answer.
function Get-Failure($err) {
    $status = 0
    $text = ''
    if ($err.Exception.PSObject.Properties['Response'] -and $err.Exception.Response) { try { $status = [int]$err.Exception.Response.StatusCode } catch { } }
    if ($err.ErrorDetails -and $err.ErrorDetails.Message) { $text = $err.ErrorDetails.Message }
    if (-not $text) { $text = $err.Exception.Message }
    try {
        $json = $text | ConvertFrom-Json
        if ($json.PSObject.Properties['error'] -and $json.error -is [string]) { $text = $json.error }
        elseif ($json.PSObject.Properties['error'] -and $json.error.PSObject.Properties['details']) { $text = ($json.error.details | ForEach-Object { $_.errorText }) -join '; ' }
    } catch { }
    if ($text.Length -gt 300) { $text = $text.Substring(0, 300) + '...' }
    return @{ Status = $status; Text = $text }
}

function ConvertTo-Body($value) {
    return , [Text.Encoding]::UTF8.GetBytes((ConvertTo-Json -InputObject $value -Depth 10 -Compress))
}

# OpenXClient: signed in like the page, with a session cookie.
$script:Oxc = $null
function Connect-OpenXClient {
    $body = ConvertTo-Body @{ username = $Credential.UserName; password = $Credential.GetNetworkCredential().Password }
    try {
        $null = Invoke-RestMethod @Common -Method Post -Uri "$OpenXClient/api/login" -Body $body -ContentType 'application/json' -SessionVariable session
    } catch {
        $why = Get-Failure $_
        $hint = ''
        if (-not $why.Status -and -not $AcceptUntrustedCertificate) { $hint = ' OpenXClient has a certificate of its own making: try -AcceptUntrustedCertificate.' }
        throw "Cannot sign in at OpenXClient ($OpenXClient): $($why.Text)$hint"
    }
    $script:Oxc = $session
}

function Invoke-Oxc([string]$Method, [string]$Path, $Body = $null) {
    $call = @{ Method = $Method; Uri = "$OpenXClient$Path"; WebSession = $script:Oxc }
    if ($null -ne $Body) { $call.Body = ConvertTo-Body $Body; $call.ContentType = 'application/json; charset=utf-8' }
    try { return Invoke-RestMethod @Common @call }
    catch {
        $why = Get-Failure $_
        $failure = New-Object Exception("OpenXClient $Method $Path failed ($($why.Status)): $($why.Text)")
        $failure.Data['Status'] = $why.Status
        throw $failure
    }
}

# Milestone: asked directly, so the test does not believe OpenXClient about its own work.
$script:Token = $null
$script:TokenUntil = [datetime]::MinValue
function Get-Token {
    if ($script:Token -and (Get-Date) -lt $script:TokenUntil) { return $script:Token }
    $form = @{ grant_type = 'password'; client_id = 'GrantValidatorClient'; username = $Credential.UserName; password = $Credential.GetNetworkCredential().Password }
    try { $answer = Invoke-RestMethod @Common -Method Post -Uri "$Milestone/API/IDP/connect/token" -Body $form -ContentType 'application/x-www-form-urlencoded' }
    catch { throw "Cannot sign in at Milestone ($Milestone): $((Get-Failure $_).Text)" }
    $seconds = 3600
    if ($answer.PSObject.Properties['expires_in'] -and $answer.expires_in) { $seconds = [int]$answer.expires_in }
    $script:Token = $answer.access_token
    $script:TokenUntil = (Get-Date).AddSeconds([Math]::Max(30, $seconds - 120))
    return $script:Token
}

function Get-MilestoneUsers {
    $answer = Invoke-RestMethod @Common -Uri "$Milestone/api/rest/v1/basicUsers" -Headers @{ Authorization = "Bearer $(Get-Token)"; Accept = 'application/json' }
    if ($answer -and $answer.PSObject.Properties['array'] -and $answer.array) { return @($answer.array) }
    return @()
}

function Get-Field($item, [string]$name) {
    if ($item -and $item.PSObject.Properties[$name] -and $null -ne $item.$name) { return [string]$item.$name }
    return ''
}

# SID (capitals) to whether the user can log in, as Milestone says it now.
function Get-States {
    $states = @{}
    foreach ($u in (Get-MilestoneUsers)) { $states[(Get-Field $u 'sid').ToUpper()] = (Get-Field $u 'status') -eq 'Enabled' }
    return $states
}

function New-Password {
    $sets = 'ABCDEFGHJKLMNPQRSTUVWXYZ', 'abcdefghijkmnpqrstuvwxyz', '23456789', '!#%+-_=?'
    $bytes = New-Object byte[] 28
    $rng = [Security.Cryptography.RandomNumberGenerator]::Create()
    $rng.GetBytes($bytes)
    $rng.Dispose()
    $chars = for ($i = 0; $i -lt $bytes.Length; $i++) { $set = $sets[$i % $sets.Count]; $set[$bytes[$i] % $set.Length] }
    return -join $chars
}

# Removes the work schedules, groups and users of this test. Users only with the name AND the description of the test.
function Remove-TestData([switch]$Quiet) {
    $removed = 0
    $local = Invoke-Oxc GET '/api/data/local'
    foreach ($w in @($local.work.schedules | Where-Object { $_ -and $_.name -like "$Prefix-*" })) {
        try { $null = Invoke-Oxc DELETE "/api/workschedules/$($w.id)"; $removed++ } catch { Write-Warning $_.Exception.Message }
    }
    foreach ($g in @($local.groups | Where-Object { $_ -and $_.name -like "$Prefix-*" })) {
        try { $null = Invoke-Oxc DELETE "/api/groups/$($g.id)"; $removed++ } catch { Write-Warning $_.Exception.Message }
    }
    foreach ($u in (Get-MilestoneUsers)) {
        if ((Get-Field $u 'name') -notmatch $UserPattern -or (Get-Field $u 'description') -ne $Marker) { continue }
        try { $null = Invoke-Oxc DELETE "/api/basicusers/$((Get-Field $u 'sid').ToUpper())"; $removed++ } catch { Write-Warning $_.Exception.Message }
    }
    if (-not $Quiet -or $removed) { Write-Host "Removed $removed test item(s) (work schedules, group, users)." }
}

# ---------- start

Connect-OpenXClient
$null = Get-Token
$status = Invoke-Oxc GET '/api/status'
Write-Host "Signed in at OpenXClient ($OpenXClient) and at Milestone ($Milestone)."
if ($status.PSObject.Properties['connected'] -and -not $status.connected) { throw 'OpenXClient is not connected to Milestone. Sign in on its page and store the login first.' }

if ($Cleanup) { Remove-TestData; exit 0 }
Remove-TestData -Quiet

$failures = New-Object System.Collections.Generic.List[string]
$transitions = @()
$made = $false
try {
    # ---------- 1. an administrator must be refused
    $data = Invoke-Oxc GET '/api/data'
    $adminRoles = @($data.roles | Where-Object { $_.roleType -ne 'UserDefined' } | ForEach-Object { [string]$_.id })
    $adminSid = @($data.memberships | Where-Object { $adminRoles -contains [string]$_.roleId } | ForEach-Object { [string]$_.sid }) | Select-Object -First 1
    $admin = if ($adminSid) { @($data.users | Where-Object { [string]$_.sid -eq $adminSid }) | Select-Object -First 1 } else { $null }
    if ($admin) {
        $day = Format-Time (Get-Date) 'yyyy-MM-dd'
        $try = @{ id = [guid]::NewGuid().ToString(); name = "$Prefix-admin"; description = $Marker; start = '00:00'; end = '00:01'; enabled = $false; days = @{ $day = @{ users = @($admin); groupIds = @() } } }
        try {
            $null = Invoke-Oxc POST '/api/workschedules' $try
            $null = Invoke-Oxc DELETE "/api/workschedules/$($try.id)"
            $failures.Add("OpenXClient took the administrator '$($admin.displayName)' on a work schedule; it must refuse.")
            Write-Host "FAILED  administrator '$($admin.displayName)' was accepted on a work schedule (taken off again)"
        } catch {
            if ($_.Exception.Data['Status'] -eq 400) { Write-Host "OK      administrator '$($admin.displayName)' is refused on a work schedule" }
            else { throw }
        }
    } else { Write-Host 'SKIPPED the administrator check: no member of an administrator role found' }

    # ---------- 2. users, group, work schedules
    $made = $true
    $count = $Schedules * $UsersPerSchedule
    $users = @()
    for ($i = 1; $i -le $count; $i++) {
        $users += Invoke-Oxc POST '/api/basicusers' @{ name = ('{0}-user-{1:D2}' -f $Prefix, $i); description = $Marker; password = (New-Password) }
    }
    Write-Host "Made $count test users."
    $states = Get-States
    foreach ($u in $users) { if (-not $states[$u.sid.ToUpper()]) { throw "The new user $($u.account) is not activated in Milestone to begin with." } }

    $first = (Get-Date).AddSeconds($LeadSeconds)
    $first = $first.Date.AddHours($first.Hour).AddMinutes($first.Minute + 1)
    # Who is on which shift: user index to its shifts. Schedule s has the users (s-1)*n .. s*n-1.
    $shifts = @{}
    for ($i = 0; $i -lt $count; $i++) { $shifts[$i] = @() }
    $plan = @()
    for ($s = 1; $s -le $Schedules; $s++) {
        $from = $first.AddMinutes(($s - 1) * $Minutes)
        $to = $from.AddMinutes($Minutes)
        $own = @((($s - 1) * $UsersPerSchedule)..($s * $UsersPerSchedule - 1))
        $named = @($own)
        # The first user of schedule 2 is on schedule 1 as well: two shifts in a row.
        if ($s -eq 1 -and $Schedules -ge 2) { $named += $UsersPerSchedule }
        foreach ($i in $named) { $shifts[$i] += , @($from, $to) }
        $plan += @{ Number = $s; From = $from; To = $to; Users = $named; ByGroup = ($s -eq 3) }
    }
    $lastEnd = $first.AddMinutes($Schedules * $Minutes)

    $groupId = $null
    $scheduleIds = @()
    foreach ($p in $plan) {
        $dayOf = @{ users = @($p.Users | ForEach-Object { $users[$_] }); groupIds = @() }
        if ($p.ByGroup) {
            $groupId = [guid]::NewGuid().ToString()
            $null = Invoke-Oxc POST '/api/groups' @{ id = $groupId; name = "$Prefix-group"; description = $Marker; members = @($p.Users | ForEach-Object { $users[$_] }) }
            $dayOf = @{ users = @(); groupIds = @($groupId) }
        }
        $id = [guid]::NewGuid().ToString()
        $null = Invoke-Oxc POST '/api/workschedules' @{
            id = $id; name = "$Prefix-$($p.Number)"; description = $Marker; enabled = $true
            start = (Format-Time $p.From 'HH:mm'); end = (Format-Time $p.To 'HH:mm')
            days = @{ (Format-Time $p.From 'yyyy-MM-dd') = $dayOf }
        }
        $scheduleIds += $id
        $who = ($p.Users | ForEach-Object { $users[$_].account }) -join ', '
        Write-Host ("Work schedule {0}-{1}: {2} to {3}  {4}{5}" -f $Prefix, $p.Number, (Format-Time $p.From 'HH:mm'), (Format-Time $p.To 'HH:mm'), $who, $(if ($p.ByGroup) { '  (as a user group)' } else { '' }))
    }
    $saved = Get-Date
    if ($saved -ge $first) { throw 'Setting up took longer than the lead time. Run again with a higher -LeadSeconds.' }

    # ---------- 3. what must happen, per user
    function Test-OnShift([int]$i, [datetime]$t) {
        foreach ($shift in $shifts[$i]) { if ($shift[0] -le $t -and $t -lt $shift[1]) { return $true } }
        return $false
    }
    $edges = @($plan | ForEach-Object { $_.From; $_.To } | Sort-Object -Unique)
    for ($i = 0; $i -lt $count; $i++) {
        $state = $false
        $transitions += [pscustomobject]@{ User = $i; At = $saved; Enabled = $false; Why = 'on a work schedule, shift not started'; Seen = $null; Flapped = $false }
        foreach ($edge in $edges) {
            $now = Test-OnShift $i $edge
            if ($now -ne $state) {
                $transitions += [pscustomobject]@{ User = $i; At = $edge; Enabled = $now; Why = $(if ($now) { 'shift started' } else { 'shift ended' }); Seen = $null; Flapped = $false }
                $state = $now
            }
        }
    }

    # Asks Milestone once and ticks off what it shows.
    function Watch-Once {
        $asked = Get-Date
        $states = Get-States
        $answered = Get-Date
        for ($i = 0; $i -lt $count; $i++) {
            $mine = @($transitions | Where-Object { $_.User -eq $i })
            $current = @($mine | Where-Object { $_.At -le $asked }) | Select-Object -Last 1
            $next = @($mine | Where-Object { $_.At -gt $asked }) | Select-Object -First 1
            if (-not $current -or ($next -and $next.At -le $answered)) { continue } # a change fell into the question itself
            $sid = $users[$i].sid.ToUpper()
            if (-not $states.ContainsKey($sid)) { continue }
            if ($states[$sid] -eq $current.Enabled) {
                if (-not $current.Seen) {
                    $current.Seen = $answered
                    $late = ($answered - $current.At).TotalSeconds
                    Write-Host ("{0}  {1,-22} {2,-11} after {3,4:N0} s  ({4}){5}" -f (Format-Time $answered), $users[$i].account, $(if ($current.Enabled) { 'activated' } else { 'deactivated' }), $late, $current.Why, $(if ($late -gt $Tolerance) { '  LATE' } else { '' }))
                }
            } elseif ($current.Seen -and -not $current.Flapped) {
                $current.Flapped = $true
                Write-Host ("{0}  {1,-22} is {2} again although nothing changed  WRONG" -f (Format-Time $answered), $users[$i].account, $(if ($states[$sid]) { 'activated' } else { 'deactivated' }))
            }
        }
    }

    function Watch-Until([datetime]$until, [switch]$StopWhenAllSeen) {
        while ((Get-Date) -lt $until) {
            try { Watch-Once } catch { Write-Warning "Asking Milestone failed: $($_.Exception.Message)" }
            if ($StopWhenAllSeen -and -not @($transitions | Where-Object { -not $_.Seen }).Count) { break }
            $nextEdge = @($edges | Where-Object { $_ -gt (Get-Date) }) | Select-Object -First 1
            $text = if ($nextEdge) { "next change of shift at $(Format-Time $nextEdge 'HH:mm') (in $([int]($nextEdge - (Get-Date)).TotalSeconds) s)" } else { 'last shift is over' }
            Write-Progress -Activity 'Watching Milestone' -Status $text
            Start-Sleep -Seconds $Every
        }
        Write-Progress -Activity 'Watching Milestone' -Completed
    }

    Write-Host ''
    Write-Host ("Watching Milestone every {0} s until {1}. A change is OK within {2} s." -f $Every, (Format-Time $lastEnd.AddSeconds($Tolerance + 10)), $Tolerance)
    Watch-Until $lastEnd.AddSeconds($Tolerance + 10)

    # ---------- 4. without the work schedules everyone must be let in again
    foreach ($id in $scheduleIds) { $null = Invoke-Oxc DELETE "/api/workschedules/$id" }
    $deleted = Get-Date
    for ($i = 0; $i -lt $count; $i++) {
        $transitions += [pscustomobject]@{ User = $i; At = $deleted; Enabled = $true; Why = 'work schedules deleted'; Seen = $null; Flapped = $false }
    }
    Write-Host 'Work schedules deleted: everyone must be activated again.'
    Watch-Until $deleted.AddSeconds([Math]::Max(60, 2 * $Tolerance)) -StopWhenAllSeen
}
finally {
    if ($made) {
        Write-Host ''
        try { Remove-TestData } catch { Write-Warning "Could not remove the test data: $($_.Exception.Message). Run again with -Cleanup." }
    }
}

# ---------- what came out

$ok = 0
foreach ($t in $transitions) {
    $name = $users[$t.User].account
    $what = "$(if ($t.Enabled) { 'activated' } else { 'deactivated' }) at $(Format-Time $t.At) ($($t.Why))"
    if (-not $t.Seen) { $failures.Add("$name was never $what.") }
    elseif (($t.Seen - $t.At).TotalSeconds -gt $Tolerance) { $failures.Add(("$name was $what only after {0:N0} s." -f ($t.Seen - $t.At).TotalSeconds)) }
    elseif ($t.Flapped) { $failures.Add("$name was $what, but did not stay so.") }
    else { $ok++ }
}
$delays = @($transitions | Where-Object { $_.Seen } | ForEach-Object { ($_.Seen - $_.At).TotalSeconds } | Sort-Object)
Write-Host ''
Write-Host ("{0} of {1} expected changes happened in time." -f $ok, $transitions.Count)
if ($delays.Count) { Write-Host ("Seen after: half within {0:N0} s, slowest {1:N0} s (Milestone was asked every {2} s, so that much is the watching itself)." -f $delays[[int](($delays.Count - 1) / 2)], $delays[-1], $Every) }
if ($failures.Count) {
    Write-Host ''
    Write-Host "FAILED: $($failures.Count) thing(s) are not as they must be:"
    $failures | ForEach-Object { Write-Host "  - $_" }
    exit 1
}
Write-Host 'PASSED: every user was deactivated and activated exactly with its shifts.'
exit 0
