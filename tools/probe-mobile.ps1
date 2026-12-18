<#
.SYNOPSIS
  Asks an XProtect Mobile Server once for its server status (GetServerStatus) and shows the answer,
  so that OpenXClient's page of the mobile server is built on what the server really says. Only reads.

.DESCRIPTION
  Sends exactly four commands to <Server>/XProtectMobile/Communication, one after the other:
    Connect          a session with a Diffie-Hellman key exchange (2048-bit prime, as the web SDK of Milestone)
    LogIn            the typed login, user name and password encrypted with the shared key (AES-256-CBC)
    GetServerStatus  once, without parameters; with -AskAllUsers once more, with the parameter UserId set to the
                     zero GUID (read in the server's code: a status asked with a UserId is not blanked, and the zero
                     GUID keeps every user), to see whether names and ids come then
    Disconnect       always, also after a failure, once a session exists
  Nothing else is sent, and nothing that changes a setting.

  The user name and the password are asked at run time; the password is read as a SecureString, never
  shown, written or kept, and the bytes of it are overwritten after the encryption. The session id and
  the challenges are never shown.

  Output: the answer of GetServerStatus as XML, with every name (users, cameras, recording servers)
  cut to its first two letters and "...", IP addresses and host names in addresses masked; then which of
  the figures were in it. The output still tells how many users were connected and what they watched:
  do not publish it.

  The login shows in the mobile server's own log and in the audit log of the management server like the
  sign-in of a Web Client. Works with Windows PowerShell 5.1.

.PARAMETER Server
  The address of the mobile server, for example https://vms.example:8082 (8081 for http).

.PARAMETER LoginType
  Basic (a basic user, the default) or Windows (DOMAIN\name; Milestone's word is ActiveDirectory).

.PARAMETER AcceptUntrusted
  Accept a certificate this computer does not trust (the self-signed one the mobile server makes).

.PARAMETER AskAllUsers
  Ask GetServerStatus a second time with UserId = 00000000-0000-0000-0000-000000000000 and say how many users came
  with a name and an id other than zero (names still cut to two letters).

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File tools\probe-mobile.ps1 -Server https://vms.example:8082 -AcceptUntrusted
#>
param(
    [string]$Server,
    [ValidateSet('Basic', 'Windows')][string]$LoginType = 'Basic',
    [switch]$AcceptUntrusted,
    [switch]$AskAllUsers
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Numerics

# Milestone's web SDK (XPMobileSDK.js, Lib/security/DiffieHellman.js, MIT): the 2048-bit prime, generator 2.
$script:Prime = [Numerics.BigInteger]::Parse('0' + '87A8E61DB4B6663CFFBBD19C651959998CEEF608660DD0F25D2CEED4435E3B00E00DF8F1D61957D4FAF7DF4561B2AA3016C3D91134096FAA3BF4296D830E9A7C209E0C6497517ABD5A8A9D306BCF67ED91F9E6725B4758C022E0B1EF4275BF7B6C5BFC11D45F9088B941F54EB1E59BB8BC39A0BF12307F5C4FDB70C581B23F76B63ACAE1CAA6B7902D52526735488A0EF13C6D9A51BFA4AB3AD8347796524D8EF6A167B5A41825D967E144E5140564251CCACB83E6B486F6B3CA3F7971506026C0B857F689962856DED4010ABD0BE621C3A3960A54E710C375F26375D7014103A4B54330C198AF126116D2276E11715F693877FAD7EF09CADB094AE91E1A1597', 'AllowHexSpecifier')
$script:Generator = [Numerics.BigInteger]2

# The little-endian bytes of a positive number without the sign byte: what the SDK's str2byteArray gives.
function Get-LeBytes([Numerics.BigInteger]$n) {
    $b = $n.ToByteArray()
    $len = $b.Length
    while ($len -gt 1 -and $b[$len - 1] -eq 0) { $len-- }
    if ($len -eq $b.Length) { return , $b }
    $out = New-Object byte[] $len
    [Array]::Copy($b, $out, $len)
    return , $out
}

function ConvertTo-Hex([byte[]]$bytes) { -join ($bytes | ForEach-Object { $_.ToString('x2') }) }

# A random private exponent of 160 bits, as randBigInt(160, 0) of the SDK.
function New-DhSecret {
    $b = New-Object byte[] 21
    $rng = [Security.Cryptography.RandomNumberGenerator]::Create()
    $rng.GetBytes($b); $rng.Dispose()
    $b[20] = 0
    return [Numerics.BigInteger]::new($b)
}

# createPublicKey: g^x mod p as little-endian bytes, then a 0 byte, in base64.
function Get-ClientPublicKey([Numerics.BigInteger]$secret) {
    $le = Get-LeBytes ([Numerics.BigInteger]::ModPow($script:Generator, $secret, $script:Prime))
    return [Convert]::ToBase64String([byte[]]($le + [byte]0))
}

# setServerPublicKey + getSharedKey: the server's key is base64 of little-endian bytes; the shared key is
# the hex (small letters) of the little-endian bytes of y^x mod p.
function Get-SharedHex([string]$serverKey, [Numerics.BigInteger]$secret) {
    $b = [Convert]::FromBase64String($serverKey)
    $y = [Numerics.BigInteger]::new([byte[]]($b + [byte]0))
    return ConvertTo-Hex (Get-LeBytes ([Numerics.BigInteger]::ModPow($y, $secret, $script:Prime)))
}

# encodeString: IV the hex characters 0 to 31 of the shared key, key 32 to 95 (AES-256), CBC, ISO 10126 padding.
function Protect-Bytes([byte[]]$plain, [string]$sharedHex, [string]$padding = 'ISO10126') {
    $hex = $sharedHex.Substring(0, 96)
    $iv = New-Object byte[] 16; $key = New-Object byte[] 32
    for ($i = 0; $i -lt 16; $i++) { $iv[$i] = [Convert]::ToByte($hex.Substring(2 * $i, 2), 16) }
    for ($i = 0; $i -lt 32; $i++) { $key[$i] = [Convert]::ToByte($hex.Substring(32 + 2 * $i, 2), 16) }
    $aes = [Security.Cryptography.Aes]::Create()
    try {
        $aes.Mode = 'CBC'; $aes.Padding = $padding; $aes.Key = $key; $aes.IV = $iv
        $enc = $aes.CreateEncryptor()
        $out = $enc.TransformFinalBlock($plain, 0, $plain.Length)
        $enc.Dispose()
        return [Convert]::ToBase64String($out)
    } finally { $aes.Dispose(); [Array]::Clear($key, 0, $key.Length) }
}

# CHAP.calculate: base64 of SHA-512 over the upper-case text of challenge and shared key.
function Get-ChapAnswer([string]$challenge, [string]$sharedHex) {
    $sha = [Security.Cryptography.SHA512]::Create()
    try { return [Convert]::ToBase64String($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes(($challenge + $sharedHex).ToUpperInvariant()))) }
    finally { $sha.Dispose() }
}

$script:Secrets = New-Object System.Collections.Generic.List[string]

# Masks: what was secret by value, IP addresses, the host of addresses.
function Hide-Text([string]$t) {
    if (-not $t) { return $t }
    foreach ($s in $script:Secrets) { if ($s -and $s.Length -ge 6) { $t = $t.Replace($s, '<secret>') } }
    # An id other than the zero GUID is shown as <id>: whether one came is what counts, not which.
    $t = [regex]::Replace($t, '(?i)\b(?!0{8}-0{4}-0{4}-0{4}-0{12})[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b', '<id>')
    $t = [regex]::Replace($t, '\b(?:\d{1,3}\.){3}\d{1,3}\b', 'x.x.x.x')
    $t = [regex]::Replace($t, '(?i)(?<![\w:.])(?:[0-9a-f]{0,4}:){2,7}[0-9a-f]{0,4}(?![\w:])', [Text.RegularExpressions.MatchEvaluator] {
            param($m) if ($m.Value -match '::|[a-f]' -or $m.Value.Split(':').Count -ge 5) { 'x:x::x' } else { $m.Value } })
    $t = [regex]::Replace($t, '(?i)\b(https?|wss?)://[^/:\s"<]+', '$1://host')
    return $t
}
function Hide-Name([string]$v) {
    if (-not $v) { return $v }
    $i = $v.LastIndexOf('\')
    if ($i -ge 0) {
        $domain = $v.Substring(0, $i)
        if ($domain -ne '[BASIC]') { $domain = Hide-Name $domain }
        return $domain + '\' + (Hide-Name $v.Substring($i + 1))
    }
    if ($v.Length -le 2) { return $v + '...' }
    return $v.Substring(0, 2) + '...'
}

$names = '(?i)^(name|username|user|camera|cameraname|rsname|servername|displayname|domain|email|externalip|serverip|connectionstring|localendpoint|remoteendpoint)$'
$versions = '(?i)^(ServerVersion|Major|Minor|Build|Revision|VersionString)$'
function Hide-Xml([Xml.XmlNode]$node) {
    $param = $node.LocalName -eq 'Param'
    if ($param -and $node.GetAttribute('Name') -match '(?i)^(ConnectionId|Challenge|ChalAnswer|PublicKey)$') { $node.SetAttribute('Value', '<secret>'); return }
    foreach ($a in @($node.Attributes)) {
        if ($param -and $a.Name -eq 'Name') { }
        elseif ($a.Name -match $names) { $a.Value = if ($a.Name -match '(?i)ip|endpoint|connectionstring') { Hide-Text $a.Value } else { Hide-Name $a.Value } }
        elseif ($a.Name -notmatch $versions) { $a.Value = Hide-Text $a.Value }
    }
    foreach ($c in @($node.ChildNodes)) {
        if ($c.NodeType -eq 'Element') {
            $leaf = -not ($c.ChildNodes | Where-Object { $_.NodeType -eq 'Element' })
            if ($c.LocalName -match '(?i)^(ConnectionId|Challenge|ChalAnswer)$') { $c.InnerText = '<secret>' }
            elseif ($node.LocalName -eq 'Command' -and $c.LocalName -match '^(Name|Type|Result)$') { }
            elseif ($leaf -and $c.LocalName -match $names) {
                $c.InnerText = if ($c.LocalName -match '(?i)ip|endpoint|connectionstring') { Hide-Text $c.InnerText } else { Hide-Name $c.InnerText }
            }
            elseif ($leaf -and $c.LocalName -match $versions) { }
            else { Hide-Xml $c }
            if ($c.LocalName -match $names -and $leaf) { foreach ($a in @($c.Attributes)) { $a.Value = Hide-Text $a.Value } }
        } elseif ($c.NodeType -eq 'Text' -or $c.NodeType -eq 'CDATA') { $c.Value = Hide-Text $c.Value }
    }
}

# The answer masked, then which figures came, by the names Milestone's assemblies give them (VideoOS.Mobile.Portable:
# ServerStatus, MobileUser, UserConnection, ConnectionQuality) and those the web SDK reads (CpuUsage, DiskUsage).
function Show-Status([Xml.XmlDocument]$x) {
    Hide-Xml $x.DocumentElement
    $sw = New-Object IO.StringWriter
    $w = New-Object Xml.XmlTextWriter($sw); $w.Formatting = 'Indented'; $w.Indentation = 2
    $x.WriteTo($w); $w.Flush()
    Write-Host ''
    Write-Host '--- GetServerStatus, masked ---'
    $shownXml = $sw.ToString()
    foreach ($s in $script:Secrets) { if ($s -and $s.Length -ge 6) { $shownXml = $shownXml.Replace($s, '<secret>') } }
    Write-Host $shownXml
    Write-Host '--- end ---'

    $words = New-Object System.Collections.Generic.HashSet[string] ([StringComparer]::OrdinalIgnoreCase)
    foreach ($e in $x.SelectNodes('//*')) { [void]$words.Add($e.LocalName); foreach ($a in @($e.Attributes)) { [void]$words.Add($a.Name); [void]$words.Add("$($e.LocalName)=$($a.Value)") } ; if ($e.ChildNodes.Count -eq 1 -and $e.FirstChild.NodeType -eq 'Text') { [void]$words.Add("$($e.LocalName)=$($e.InnerText)") } }
    $any = { param($list) foreach ($w in $list) { if ($words.Contains($w)) { return $true } }; return $false }
    $users = @($x.SelectNodes('//*[local-name()="MobileUsers"]/*')).Count
    Write-Host ''
    Write-Host 'Figures:'
    Write-Host ("  Server start time (UpSince):              {0}" -f $(if (& $any @('UpSince')) { 'present' } else { 'missing' }))
    Write-Host ("  CPU (CpuUsage):                           {0}" -f $(if (& $any @('CpuUsage', 'CpuUsagePercentage')) { 'present' } else { 'missing' }))
    Write-Host ("  Bandwidth (InBand / OutBand, BandWidthKb): {0}" -f $(if (& $any @('InBand', 'OutBand', 'BandWidthKb', 'BandWidthDecimalKb', 'InputBandwidth', 'OutputBandwidth')) { 'present' } else { 'missing' }))
    Write-Host ("  Users (MobileUsers):                      {0}" -f $(if (& $any @('MobileUsers', 'UsersCount')) { "present, $users listed" } else { 'missing' }))
    Write-Host ("  Per-user video / audio (StreamData):      {0}" -f $(if (& $any @('StreamData=Video', 'StreamData=Audio', 'StreamData')) { 'present' } else { 'missing (no connection open, or not sent)' }))
    Write-Host ("  Transcoded streams (Stream=Transcoded):   {0}" -f $(if (& $any @('Stream=Transcoded', 'Stream=fMP4', 'Stream')) { 'present' } else { 'missing (no connection open, or not sent)' }))
    Write-Host ("  Disk usage (DiskUsage):                   {0}" -f $(if (& $any @('DiskUsage')) { 'present' } else { 'missing' }))
    $el = @($x.SelectNodes('//*') | ForEach-Object { $_.LocalName } | Sort-Object -Unique) -join ', '
    Write-Host "  Elements in the answer: $el"
}

# Dot-sourced (a self-test of the key exchange and the masks), only the functions above are wanted.
if ($MyInvocation.InvocationName -eq '.') { return }

if (-not $Server -or $Server -notmatch '^https?://[^/]+$') { throw 'Give -Server as https://host:port (no path), for example https://vms.example:8082.' }
$url = $Server.TrimEnd('/') + '/XProtectMobile/Communication'
$secure = $Server -match '^https://'

[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
[Net.ServicePointManager]::Expect100Continue = $false
if ($AcceptUntrusted -and -not ('ProbeMobileTls' -as [type])) {
    Add-Type -TypeDefinition @'
using System.Net.Security;
using System.Security.Cryptography.X509Certificates;
public static class ProbeMobileTls {
    static bool Accept(object s, X509Certificate c, X509Chain ch, SslPolicyErrors e) { return true; }
    public static readonly RemoteCertificateValidationCallback AcceptAny = new RemoteCertificateValidationCallback(Accept);
}
'@
}

$script:Sequence = 0
$script:ConnectionId = $null
$script:SharedHex = $null
$script:Chap = $false
$script:Challenges = New-Object System.Collections.Generic.Queue[string]

# One command, as ConnectionRequest.generateData writes it; the answer is the last XML that is not "Processing".
function Send-Command([string]$name, [System.Collections.Specialized.OrderedDictionary]$params) {
    if ($script:Chap -and $script:Challenges.Count -gt 0) {
        $c = $script:Challenges.Dequeue()
        $params['Challenge'] = $c
        $params['ChalAnswer'] = Get-ChapAnswer $c $script:SharedHex
    }
    $script:Sequence++
    $p = ($params.GetEnumerator() | ForEach-Object { '<Param Name="' + $_.Key + '" Value="' + [Security.SecurityElement]::Escape([string]$_.Value) + '" />' }) -join ''
    $id = if ($script:ConnectionId) { '<ConnectionId>' + [Security.SecurityElement]::Escape($script:ConnectionId) + '</ConnectionId>' } else { '' }
    $body = '<?xml version="1.0" encoding="utf-8"?><Communication xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:xsd="http://www.w3.org/2001/XMLSchema">' +
        $id + '<Command SequenceId="' + $script:Sequence + '"><Type>Request</Type><Name>' + $name + '</Name><InputParams>' + $p + '</InputParams></Command></Communication>' + "`r`n`r`n"
    $bytes = [Text.Encoding]::UTF8.GetBytes($body)
    $req = [Net.HttpWebRequest]::Create($url)
    $req.Method = 'POST'; $req.ContentType = 'text/xml; charset=utf-8'; $req.Timeout = 30000; $req.ReadWriteTimeout = 30000
    $req.AllowAutoRedirect = $false; $req.KeepAlive = $true
    if ($AcceptUntrusted) { $req.ServerCertificateValidationCallback = [ProbeMobileTls]::AcceptAny }
    $s = $req.GetRequestStream(); $s.Write($bytes, 0, $bytes.Length); $s.Close()
    [Array]::Clear($bytes, 0, $bytes.Length)
    $body = $null
    try { $resp = $req.GetResponse() } catch [Net.WebException] {
        if (-not $_.Exception.Response) { throw "$name`: no answer ($($_.Exception.Status)): $($_.Exception.Message)" }
        $resp = $_.Exception.Response
    }
    $code = [int]$resp.StatusCode
    $reader = New-Object IO.StreamReader($resp.GetResponseStream(), [Text.Encoding]::UTF8)
    $text = $reader.ReadToEnd(); $reader.Close(); $resp.Close()
    if ($code -ne 200) { throw "$name`: HTTP $code" }
    $answer = $null
    foreach ($part in ($text -split "`r`n`r`n")) {
        if ($part.Trim() -eq '') { continue }
        $x = New-Object Xml.XmlDocument; $x.XmlResolver = $null
        $x.LoadXml($part)
        if ($x.SelectSingleNode('/Communication/Command/Type').InnerText -ne 'Processing') { $answer = $x }
    }
    if (-not $answer) { throw "$name`: the answer held no response" }
    $out = [ordered]@{}
    foreach ($n in $answer.SelectNodes('/Communication/Command/OutputParams/Param')) {
        $k = $n.GetAttribute('Name'); $v = $n.GetAttribute('Value')
        if ($k -eq 'Challenge') { $script:Challenges.Enqueue($v); $script:Secrets.Add($v); continue }
        if ($out.Contains($k)) { $out[$k] = @($out[$k]) + $v } else { $out[$k] = $v }
    }
    return [pscustomobject]@{ Xml = $answer; Out = $out
        Result = [string]$answer.SelectSingleNode('/Communication/Command/Result').InnerText
        Code = [string]$answer.SelectSingleNode('/Communication/Command/ErrorCode').InnerText
        Said = [string]$answer.SelectSingleNode('/Communication/Command/ErrorString').InnerText }
}

$Errors = @{ 12 = 'WrongID'; 13 = 'MissingInputParameter'; 14 = 'WrongInputParameter'; 15 = 'InvalidCredentials'; 16 = 'IncorrectPublicKey'
    17 = 'SurveillanceServerDown'; 18 = 'InvalidLicense'; 19 = 'SecurityError'; 23 = 'NotAllowedInThisState'; 24 = 'FeatureIsDisabled'
    25 = 'InsufficientUserRights'; 26 = 'TooManySessions'; 34 = 'SecondStepAuthenticationRequired'; 51 = 'ChallengesLimitReached'
    60 = 'ChangePassword'; 61 = 'AccountLockedOut' }
function Get-Why($r) {
    $n = 0; [void][int]::TryParse($r.Code, [ref]$n)
    $word = if ($Errors.ContainsKey($n)) { " ($($Errors[$n]))" } else { '' }
    "result '$($r.Result)', error code $($r.Code)$word, '$(Hide-Text $r.Said)'"
}

Write-Host "Mobile server: $(Hide-Text $Server), login: $LoginType"
if (-not $secure) { Write-Host 'Over http: the login goes encrypted by the key exchange, the rest of the session in plain text.' }
$user = Read-Host 'User name'
$password = Read-Host 'Password' -AsSecureString
if (-not $user) { throw 'No user name was given.' }

$secret = New-DhSecret
$connected = $false
try {
    $connect = [ordered]@{ PublicKey = (Get-ClientPublicKey $secret); PrimeLength = '2048'; EncryptionPadding = 'ISO10126'; ProcessingMessage = 'No' }
    $r = Send-Command 'Connect' $connect
    if ($r.Result -ne 'OK') { throw "Connect was refused: $(Get-Why $r)" }
    $script:ConnectionId = [string]$r.Out['ConnectionId']
    if (-not $script:ConnectionId) { throw 'Connect answered without a session id.' }
    $script:Secrets.Add($script:ConnectionId)
    $connected = $true
    $serverKey = [string]$r.Out['PublicKey']
    $script:Chap = ($r.Out['SecurityEnabled'] -eq 'Yes' -and $r.Out['CHAPSupported'] -eq 'Yes')
    $shown = ($r.Out.Keys | Where-Object { $_ -notin 'ConnectionId', 'PublicKey' } | ForEach-Object { "$_=$(Hide-Text ([string]($r.Out[$_] -join ',')))" }) -join ', '
    Write-Host "Connect: OK; $shown"
    if (-not $serverKey) { throw 'The mobile server answered Connect without a public key (encryption of the login is switched off); this probe does not send a password unencrypted.' }
    $script:SharedHex = Get-SharedHex $serverKey $secret
    $script:Secrets.Add($script:SharedHex)

    $chars = $null; $pwBytes = $null; $bstr = [IntPtr]::Zero
    try {
        $bstr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($password)
        $chars = New-Object char[] $password.Length
        [Runtime.InteropServices.Marshal]::Copy($bstr, $chars, 0, $chars.Length)
        $pwBytes = [Text.Encoding]::UTF8.GetBytes($chars)
        $login = [ordered]@{
            Username = (Protect-Bytes ([Text.Encoding]::UTF8.GetBytes($user)) $script:SharedHex)
            Password = (Protect-Bytes $pwBytes $script:SharedHex)
            LoginType = $(if ($LoginType -eq 'Windows') { 'ActiveDirectory' } else { 'Basic' })
        }
        if ($script:Chap) { $login['NumChallenges'] = '100' }
        $login['SupportsResampling'] = 'Yes'; $login['SupportsExtendedResamplingFactor'] = 'Yes'; $login['ClientType'] = 'WebClient'
    } finally {
        if ($bstr -ne [IntPtr]::Zero) { [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($bstr) }
        if ($chars) { [Array]::Clear($chars, 0, $chars.Length) }
        if ($pwBytes) { [Array]::Clear($pwBytes, 0, $pwBytes.Length) }
        $password.Dispose()
    }
    $script:Secrets.Add($login.Password); $script:Secrets.Add($login.Username)
    $r = Send-Command 'LogIn' $login
    $login = $null
    if ($r.Result -ne 'OK') { throw "LogIn was refused: $(Get-Why $r)" }
    Write-Host "LogIn: OK ($($script:Challenges.Count) challenges)"

    $r = Send-Command 'GetServerStatus' ([ordered]@{})
    if ($r.Result -ne 'OK') { Write-Host "GetServerStatus was refused: $(Get-Why $r)" }
    Show-Status $r.Xml

    if ($AskAllUsers) {
        $r = Send-Command 'GetServerStatus' ([ordered]@{ UserId = '00000000-0000-0000-0000-000000000000' })
        if ($r.Result -ne 'OK') { Write-Host "GetServerStatus with UserId was refused: $(Get-Why $r)" }
        else {
            $zero = '00000000-0000-0000-0000-000000000000'
            $users = @($r.Xml.SelectNodes('//*[local-name()="User"]'))
            $named = @($users | Where-Object { $_.GetAttribute('Name') -or $_.SelectSingleNode('*[local-name()="Name"]') }).Count
            $ids = @($users | Where-Object { $_.GetAttribute('Id') -and $_.GetAttribute('Id') -ne $zero }).Count
            $cams = @($r.Xml.SelectNodes('//*[local-name()="Connection"]') | Where-Object { $_.GetAttribute('CameraId') -and $_.GetAttribute('CameraId') -ne $zero }).Count
            Write-Host ''
            Write-Host "With UserId = zero GUID: $($users.Count) users, $named with a name, $ids with an id other than zero; $cams connections with a camera id"
            Show-Status $r.Xml
        }
    }
} finally {
    if ($connected) {
        try { $d = Send-Command 'Disconnect' ([ordered]@{}); Write-Host "Disconnect: $($d.Result)" } catch { Write-Host "Disconnect failed: $(Hide-Text $_.Exception.Message)" }
    }
    $script:SharedHex = $null; $script:ConnectionId = $null; $script:Challenges.Clear(); $secret = $null
}
