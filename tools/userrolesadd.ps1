<#
.SYNOPSIS
  Adds test users and roles to a Milestone XProtect site for load tests, and removes them again.
  TEST SYSTEMS ONLY: it writes hundreds of users and roles.

.DESCRIPTION
  -Add creates basic users "<prefix>-user-0001" ... and roles "<prefix>-role-001" ... and spreads
  the users over the roles. -Rem deletes the users and roles -Add made, and no others.
  What stays: the empty view group Milestone makes with the name of every role. Delete those in
  Management Client.

  How it knows what is its own: the name must fit "<prefix>-user-<number>" or
  "<prefix>-role-<number>", AND the description must be the marker this script writes
  ("userrolesadd.ps1 test data <prefix>"). A user or role that only has a similar name is left alone.

  Both can be run again: -Add skips what is already there (so it continues after an interruption),
  -Rem removes what is left. The requests are sent one after the other on purpose: a burst of
  parallel requests exhausts the SQL connection pool of the management server.

  Sign in with a Milestone basic user that is a member of the Administrators role. Windows accounts
  cannot be used. Works with Windows PowerShell 5.1 and PowerShell 7.

.EXAMPLE
  .\userrolesadd.ps1 -Add -Server https://vms.example -User admin
  Asks for the password, then adds 500 users and 100 roles, 5 users in each role.

.EXAMPLE
  .\userrolesadd.ps1 -Rem -Server https://vms.example -User admin
  Shows how many test users and roles it found, asks, and deletes them.

.EXAMPLE
  .\userrolesadd.ps1 -Add -Users 2000 -Roles 50 -Prefix load2 -AcceptUntrustedCertificate
  Another size and another prefix. Remove it with the same -Prefix.
#>
[CmdletBinding(DefaultParameterSetName = 'Help')]
param(
    # Create the test users and roles.
    [Parameter(ParameterSetName = 'Add', Mandatory = $true)][switch]$Add,
    # Delete the test users and roles that -Add made.
    [Parameter(ParameterSetName = 'Rem', Mandatory = $true)][switch]$Rem,
    # Address of the management server.
    [string]$Server = 'https://localhost',
    # Milestone basic user in the Administrators role. Asked for when left out.
    [string]$User,
    # Instead of -User: a credential object, for running without a prompt.
    [System.Management.Automation.PSCredential]$Credential,
    # How many users and roles -Add makes.
    [Parameter(ParameterSetName = 'Add')][ValidateRange(0, 100000)][int]$Users = 500,
    [Parameter(ParameterSetName = 'Add')][ValidateRange(0, 10000)][int]$Roles = 100,
    # Start of every name. -Rem only removes what has the same prefix.
    [ValidatePattern('^[A-Za-z0-9]{1,20}$')][string]$Prefix = 'bench',
    # Make users and roles only; do not put the users into the roles.
    [Parameter(ParameterSetName = 'Add')][switch]$NoMembers,
    # The management server uses a certificate this computer does not trust.
    [switch]$AcceptUntrustedCertificate,
    # -Rem: do not ask before deleting.
    [Parameter(ParameterSetName = 'Rem')][switch]$Force
)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'

if ($PSCmdlet.ParameterSetName -eq 'Help') {
    Write-Host 'Use -Add to create the test users and roles, or -Rem to remove them. Examples:'
    Write-Host '  .\userrolesadd.ps1 -Add -Server https://vms.example -User admin'
    Write-Host '  .\userrolesadd.ps1 -Rem -Server https://vms.example -User admin'
    Write-Host 'More: Get-Help .\userrolesadd.ps1 -Full'
    exit 2
}

$Server = $Server.Trim().TrimEnd('/')
if ($Server -notmatch '^https?://') { throw "The server address must start with https:// or http:// (got '$Server')." }
$Marker = "userrolesadd.ps1 test data $Prefix"
$UserName = { param($n) '{0}-user-{1:D4}' -f $Prefix, $n }
$RoleName = { param($n) '{0}-role-{1:D3}' -f $Prefix, $n }
$UserPattern = '^' + [regex]::Escape($Prefix) + '-user-\d+$'
$RolePattern = '^' + [regex]::Escape($Prefix) + '-role-\d+$'

# ---------- connection

[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
$Core = $PSVersionTable.PSVersion.Major -ge 6
$Common = @{ UseBasicParsing = $true; TimeoutSec = 120 }
if ($AcceptUntrustedCertificate) {
    if ($Core) { $Common.SkipCertificateCheck = $true }
    else {
        # Windows PowerShell has no switch for it: every certificate is accepted for this process only.
        if (-not ('UserRolesAddTrustAll' -as [type])) {
            Add-Type -TypeDefinition 'public static class UserRolesAddTrustAll { public static void On() { System.Net.ServicePointManager.ServerCertificateValidationCallback = delegate { return true; }; } }'
        }
        [UserRolesAddTrustAll]::On()
    }
}

if (-not $Credential) {
    if (-not $User) { $User = Read-Host 'Milestone user (basic user in the Administrators role)' }
    $Credential = New-Object System.Management.Automation.PSCredential($User, (Read-Host "Password of $User" -AsSecureString))
}

# What the server said in a failed answer, as text.
function Get-FailureText($err) {
    $status = ''
    $body = ''
    $response = $null
    if ($err.Exception.PSObject.Properties['Response']) { $response = $err.Exception.Response }
    if ($response) {
        try { $status = [int]$response.StatusCode } catch { }
        if ($err.ErrorDetails -and $err.ErrorDetails.Message) { $body = $err.ErrorDetails.Message }
        elseif ($response.PSObject.Methods['GetResponseStream']) {
            try {
                $stream = $response.GetResponseStream()
                $stream.Position = 0
                $body = (New-Object IO.StreamReader($stream)).ReadToEnd()
            } catch { }
        }
    }
    if (-not $body) { $body = $err.Exception.Message }
    try {
        $json = $body | ConvertFrom-Json
        if ($json.error.details) { $body = ($json.error.details | ForEach-Object { $_.errorText }) -join '; ' }
        elseif ($json.error_description) { $body = $json.error_description }
        elseif ($json.error -is [string]) { $body = $json.error }
    } catch { }
    if ($body.Length -gt 300) { $body = $body.Substring(0, 300) + '...' }
    return @{ Status = $status; Text = $body }
}

$script:Token = $null
$script:TokenUntil = [datetime]::MinValue

function Get-Token([switch]$Fresh) {
    if (-not $Fresh -and $script:Token -and (Get-Date) -lt $script:TokenUntil) { return $script:Token }
    $form = @{ grant_type = 'password'; client_id = 'GrantValidatorClient'; username = $Credential.UserName; password = $Credential.GetNetworkCredential().Password }
    try {
        $answer = Invoke-RestMethod @Common -Method Post -Uri "$Server/API/IDP/connect/token" -Body $form -ContentType 'application/x-www-form-urlencoded'
    } catch {
        $why = Get-FailureText $_
        if ($why.Status -eq 400 -or $why.Text -match 'invalid_grant|invalid_username_or_password') { throw 'Wrong user name or password. Sign in with a Milestone basic user, not a Windows account.' }
        throw "Cannot sign in at $Server : $($why.Text)"
    }
    if (-not $answer.access_token) { throw "$Server gave no token. Is this a Milestone management server with the API Gateway?" }
    $seconds = 3600
    if ($answer.PSObject.Properties['expires_in'] -and $answer.expires_in) { $seconds = [int]$answer.expires_in }
    $script:Token = $answer.access_token
    $script:TokenUntil = (Get-Date).AddSeconds([Math]::Max(30, $seconds - 120))
    return $script:Token
}

# One request to the configuration API. Tried again when the server is busy or the token ran out.
function Invoke-Ms([string]$Method, [string]$Path, $Body = $null) {
    $attempt = 0
    $fresh = $false
    while ($true) {
        $call = @{ Method = $Method; Uri = "$Server/api/rest/v1/$Path"; Headers = @{ Authorization = "Bearer $(Get-Token -Fresh:$fresh)"; Accept = 'application/json' } }
        if ($null -ne $Body) {
            $call.Body = [Text.Encoding]::UTF8.GetBytes(($Body | ConvertTo-Json -Depth 6 -Compress))
            $call.ContentType = 'application/json; charset=utf-8'
        }
        try {
            $answer = Invoke-RestMethod @Common @call
            # A task answers 200 also when it failed: its state says how it went.
            if ($answer -and $answer.PSObject.Properties['result'] -and $answer.result -and $answer.result.PSObject.Properties['state'] -and $answer.result.state -and $answer.result.state -ne 'Success') {
                $text = ''
                if ($answer.result.PSObject.Properties['errorText']) { $text = $answer.result.errorText }
                throw "state $($answer.result.state) $text"
            }
            return $answer
        } catch {
            $why = Get-FailureText $_
            $fresh = $why.Status -eq 401
            $busy = $why.Status -eq 401 -or ($why.Status -is [int] -and $why.Status -ge 500) -or $why.Text -match 'connection from the pool'
            if ($busy -and $attempt -lt 3) {
                Start-Sleep -Milliseconds (500 * [Math]::Pow(2, $attempt))
                $attempt++
                continue
            }
            throw "$Method $Path failed ($($why.Status)): $($why.Text)"
        }
    }
}

function Get-List([string]$Path) {
    $answer = Invoke-Ms GET $Path
    if ($answer -and $answer.PSObject.Properties['array'] -and $answer.array) { return @($answer.array) }
    return @()
}

function Get-Field($item, [string]$name) {
    if ($item -and $item.PSObject.Properties[$name] -and $null -ne $item.$name) { return [string]$item.$name }
    return ''
}

# The resource id of a basic user is its SID in small letters.
function Get-UserId($user) {
    $id = Get-Field $user 'id'
    if ($id) { return $id }
    return (Get-Field $user 'sid').ToLower()
}

# Ours: the name fits and the description is the marker. The list may come without descriptions; then the item itself is asked.
function Test-Ours($item, [string]$pattern, [string]$resource, [string]$id) {
    if ((Get-Field $item 'name') -notmatch $pattern) { return $false }
    if ($item.PSObject.Properties['description']) { return (Get-Field $item 'description') -eq $Marker }
    $one = Invoke-Ms GET "$resource/$id"
    return (Get-Field $one.data 'description') -eq $Marker
}

function New-Password {
    # Never shown or kept: nobody is meant to sign in with these users. Long, with all kinds of characters.
    $sets = 'ABCDEFGHJKLMNPQRSTUVWXYZ', 'abcdefghijkmnpqrstuvwxyz', '23456789', '!#%+-_=?'
    $bytes = New-Object byte[] 28
    $rng = [Security.Cryptography.RandomNumberGenerator]::Create()
    $rng.GetBytes($bytes)
    $rng.Dispose()
    $chars = for ($i = 0; $i -lt $bytes.Length; $i++) { $set = $sets[$i % $sets.Count]; $set[$bytes[$i] % $set.Length] }
    return -join $chars
}

function Show-Step([string]$activity, [int]$done, [int]$total) {
    if ($total -gt 0) { Write-Progress -Activity $activity -Status "$done of $total" -PercentComplete ([Math]::Min(100, 100 * $done / $total)) }
}

# ---------- start

$watch = [Diagnostics.Stopwatch]::StartNew()
$null = Get-Token
$site = Get-List 'sites' | Select-Object -First 1
Write-Host ("Connected to {0} (XProtect {1}) at {2}" -f (Get-Field $site 'name'), (Get-Field $site 'version'), $Server)

$allUsers = Get-List 'basicUsers'
$allRoles = Get-List 'roles'
$failed = 0

if ($Add) {
    $userByName = @{}
    foreach ($u in $allUsers) { $userByName[(Get-Field $u 'name').ToLower()] = $u }
    $roleByName = @{}
    foreach ($r in $allRoles) { $roleByName[(Get-Field $r 'name').ToLower()] = $r }

    # A name that is taken by something that is not ours stops everything before anything is made.
    $foreign = @()
    for ($i = 1; $i -le $Users; $i++) { $u = $userByName[(& $UserName $i).ToLower()]; if ($u -and -not (Test-Ours $u $UserPattern 'basicUsers' (Get-UserId $u))) { $foreign += (& $UserName $i) } }
    for ($i = 1; $i -le $Roles; $i++) { $r = $roleByName[(& $RoleName $i).ToLower()]; if ($r -and -not (Test-Ours $r $RolePattern 'roles' (Get-Field $r 'id'))) { $foreign += (& $RoleName $i) } }
    if ($foreign.Count) { throw "These names exist already and were not made by this script: $(($foreign | Select-Object -First 10) -join ', '). Use another -Prefix." }

    $madeUsers = 0; $madeRoles = 0; $madeMembers = 0; $hadUsers = 0; $hadRoles = 0
    $step = [Diagnostics.Stopwatch]::StartNew()
    $sids = New-Object 'string[]' ($Users + 1)
    for ($i = 1; $i -le $Users; $i++) {
        $name = & $UserName $i
        Show-Step "Adding users to $Server" $i $Users
        $known = $userByName[$name.ToLower()]
        if ($known) { $sids[$i] = Get-Field $known 'sid'; $hadUsers++; continue }
        try {
            $made = Invoke-Ms POST 'basicUsers' @{ name = $name; description = $Marker; password = (New-Password) }
            $sids[$i] = Get-Field $made.result 'sid'
            $madeUsers++
        } catch { $failed++; Write-Warning "$name : $($_.Exception.Message)" }
    }
    Write-Progress -Activity "Adding users to $Server" -Completed
    $usersTime = $step.Elapsed.TotalSeconds

    $step.Restart()
    $roleIds = New-Object 'string[]' ($Roles + 1)
    for ($i = 1; $i -le $Roles; $i++) {
        $name = & $RoleName $i
        Show-Step "Adding roles to $Server" $i $Roles
        $known = $roleByName[$name.ToLower()]
        if ($known) { $roleIds[$i] = Get-Field $known 'id'; $hadRoles++; continue }
        try {
            $made = Invoke-Ms POST 'roles' @{ name = $name; description = $Marker }
            $roleIds[$i] = Get-Field $made.result 'id'
            $madeRoles++
        } catch { $failed++; Write-Warning "$name : $($_.Exception.Message)" }
    }
    Write-Progress -Activity "Adding roles to $Server" -Completed
    $rolesTime = $step.Elapsed.TotalSeconds

    $step.Restart()
    if (-not $NoMembers -and $Users -gt 0 -and $Roles -gt 0) {
        # User 1 goes into role 1, user 2 into role 2, ... and around again: the same number in every role.
        $present = @{}
        for ($r = 1; $r -le $Roles; $r++) {
            Show-Step "Putting users into roles" (($r - 1) * [Math]::Ceiling($Users / $Roles)) $Users
            if (-not $roleIds[$r]) { continue }
            $have = @{}
            try { foreach ($m in (Get-List "roles/$($roleIds[$r])/users")) { $have[(Get-Field $m 'sid').ToUpper()] = $true } } catch { }
            for ($i = $r; $i -le $Users; $i += $Roles) {
                if (-not $sids[$i] -or $have[$sids[$i].ToUpper()]) { continue }
                try {
                    $null = Invoke-Ms POST "roles/$($roleIds[$r])/users?task=AddRoleMember" @{ sid = $sids[$i] }
                    $madeMembers++
                } catch { $failed++; Write-Warning "$(& $UserName $i) -> $(& $RoleName $r) : $($_.Exception.Message)" }
            }
        }
        Write-Progress -Activity 'Putting users into roles' -Completed
    }
    $membersTime = $step.Elapsed.TotalSeconds

    Write-Host ''
    Write-Host ("Users   added {0,6}   already there {1,6}   {2,8:N1} s" -f $madeUsers, $hadUsers, $usersTime)
    Write-Host ("Roles   added {0,6}   already there {1,6}   {2,8:N1} s" -f $madeRoles, $hadRoles, $rolesTime)
    if (-not $NoMembers) { Write-Host ("Members added {0,6}                          {1,8:N1} s" -f $madeMembers, $membersTime) }
    Write-Host ("Total {0:N1} s. Remove everything again with:  .\userrolesadd.ps1 -Rem -Server {1} -Prefix {2}" -f $watch.Elapsed.TotalSeconds, $Server, $Prefix)
}

if ($Rem) {
    $ourRoles = @($allRoles | Where-Object { (Get-Field $_ 'roleType') -eq 'UserDefined' -and (Test-Ours $_ $RolePattern 'roles' (Get-Field $_ 'id')) })
    $ourUsers = @($allUsers | Where-Object { (Get-Field $_ 'name') -ne $Credential.UserName -and (Test-Ours $_ $UserPattern 'basicUsers' (Get-UserId $_)) })
    $skipped = @($allUsers | Where-Object { (Get-Field $_ 'name') -match $UserPattern }).Count + @($allRoles | Where-Object { (Get-Field $_ 'name') -match $RolePattern }).Count - $ourUsers.Count - $ourRoles.Count
    if ($skipped -gt 0) { Write-Warning "$skipped user(s) or role(s) have a name like the test data but not its description. They are left alone." }
    if (-not $ourUsers.Count -and -not $ourRoles.Count) {
        Write-Host "Nothing to remove: no test users or roles with the prefix '$Prefix'."
        exit 0
    }
    Write-Host ("Found {0} test user(s) and {1} test role(s) with the prefix '{2}', from {3} to {4}." -f $ourUsers.Count, $ourRoles.Count, $Prefix, (@($ourUsers + $ourRoles | ForEach-Object { Get-Field $_ 'name' } | Sort-Object)[0]), (@($ourUsers + $ourRoles | ForEach-Object { Get-Field $_ 'name' } | Sort-Object)[-1]))
    if (-not $Force) {
        $said = Read-Host "Delete them from $Server ? This cannot be undone. Type yes"
        if ($said -ne 'yes') { Write-Host 'Nothing was deleted.'; exit 1 }
    }
    $gone = 0
    $total = $ourRoles.Count + $ourUsers.Count
    # Roles first: with them go the memberships.
    foreach ($r in $ourRoles) {
        Show-Step "Removing test data from $Server" $gone $total
        try { $null = Invoke-Ms DELETE "roles/$(Get-Field $r 'id')"; $gone++ } catch { $failed++; Write-Warning "$(Get-Field $r 'name') : $($_.Exception.Message)" }
    }
    foreach ($u in $ourUsers) {
        Show-Step "Removing test data from $Server" $gone $total
        try { $null = Invoke-Ms DELETE "basicUsers/$(Get-UserId $u)"; $gone++ } catch { $failed++; Write-Warning "$(Get-Field $u 'name') : $($_.Exception.Message)" }
    }
    Write-Progress -Activity "Removing test data from $Server" -Completed
    Write-Host ("Removed {0} of {1} in {2:N1} s." -f $gone, $total, $watch.Elapsed.TotalSeconds)
}

if ($failed) {
    Write-Warning "$failed step(s) failed. Run the same command again: it continues where it stopped."
    exit 1
}
exit 0
