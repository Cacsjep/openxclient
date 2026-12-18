<#
.SYNOPSIS
  One question, for OpenXClient: when a client connects to a camera WITHOUT declaring the
  `privacymask` client capability, does the recording server send pictures that are already
  masked, and what does the `PrivacyMask` header say? Only reads; nothing in Milestone is changed.

.DESCRIPTION
  Sends, in this order and nothing else:
    1. POST /API/IDP/connect/token          the OAuth token (password grant, GrantValidatorClient)
    2. POST /ManagementServer/ServerCommandServiceOAuth.svc   SOAP Login, for the TOKEN#... of the recording server
    3. GET  cameras/<id>, hardware/<id>, recordingServers/<id>   to find the recording server's address
    4. GET  cameras/<id>/privacyProtections?disabled   the mask as Milestone stores it (saved)
    5. ImageServer (TCP, TLS when the address is https): connect and live, twice, on two connections:
       a) alwaysstdjpeg yes: the first 3 pictures as .jpg
       b) alwaysstdjpeg no: the first key frame as delivered (.h264 / .h265 / .av1), or a JPEG
       Never the capability `privacymask`. At most 10 pictures a connection, 30 s in all.
  For every picture the header lines before it are saved as a .txt.

  The password is asked, never taken on the command line, and never shown or written; no token is
  shown or written (a token in a saved text is ***). The files in -Out show pictures and names of
  the system: never publish or commit them.

.EXAMPLE
  .\probe-mask.ps1 -Server https://vms.example -Camera 0f8e7d6c-1a2b-4c3d-9e8f-001122334455 -AcceptUntrusted
#>
param(
    [Parameter(Mandatory = $true)][string]$Server,
    [Parameter(Mandatory = $true)][string]$Camera,
    [string]$Out = (Join-Path $env:TEMP ('probe-mask-' + (Get-Date -Format 'yyyyMMdd-HHmmss'))),
    [switch]$AcceptUntrusted
)
Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'
$Server = $Server.Trim().TrimEnd('/')
if ($Server -notmatch '^https?://') { throw "The server address must start with https:// or http://." }
$guid = [guid]::Empty
if (-not [guid]::TryParse($Camera, [ref]$guid)) { throw 'The camera must be its id (a GUID).' }
$Camera = $guid.ToString()
$Core = $PSVersionTable.PSVersion.Major -ge 6
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

if (-not ('ProbeMaskReader1' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.Net.Security;
using System.Security.Cryptography.X509Certificates;
using System.Text;
using System.Threading.Tasks;
public static class ProbeMaskTls1 {
    static bool Accept(object s, X509Certificate c, X509Chain h, SslPolicyErrors e) { return true; }
    public static readonly RemoteCertificateValidationCallback AcceptAny = new RemoteCertificateValidationCallback(Accept);
    public static void On() { System.Net.ServicePointManager.ServerCertificateValidationCallback = AcceptAny; }
}
// Text blocks that end with CR LF CR LF, and bodies of a known length.
public class ProbeMaskReader1 {
    readonly Stream stream;
    byte[] buffer = new byte[1 << 20];
    readonly byte[] chunk = new byte[65536];
    int start, end;
    Task<int> pending;
    public bool Closed;
    public ProbeMaskReader1(Stream s) { stream = s; }
    bool More(DateTime until) {
        if (Closed) return false;
        if (pending == null) pending = stream.ReadAsync(chunk, 0, chunk.Length);
        int ms = (int)Math.Max(0, Math.Min(60000, (until - DateTime.UtcNow).TotalMilliseconds));
        int n;
        try { if (!pending.Wait(ms)) return false; n = pending.Result; }
        catch (Exception) { Closed = true; pending = null; return false; }
        pending = null;
        if (n <= 0) { Closed = true; return false; }
        if (end + n > buffer.Length) {
            int live = end - start;
            byte[] next = live + n > buffer.Length ? new byte[Math.Max(buffer.Length * 2, live + n)] : buffer;
            Buffer.BlockCopy(buffer, start, next, 0, live);
            buffer = next; start = 0; end = live;
        }
        Buffer.BlockCopy(chunk, 0, buffer, end, n);
        end += n;
        return true;
    }
    // Stray CR LF between blocks are passed over, as the service does.
    public string ReadHeader(DateTime until, int max) {
        while (true) {
            while (start < end && (buffer[start] == 13 || buffer[start] == 10)) start++;
            for (int i = start; i + 3 < end; i++) {
                if (buffer[i] == 13 && buffer[i + 1] == 10 && buffer[i + 2] == 13 && buffer[i + 3] == 10) {
                    string text = Encoding.UTF8.GetString(buffer, start, i - start);
                    start = i + 4;
                    return text;
                }
            }
            if (end - start > max) return null;
            if (!More(until)) return null;
        }
    }
    public byte[] ReadBytes(int count, DateTime until) {
        while (end - start < count) if (!More(until)) return null;
        byte[] bytes = new byte[count];
        Buffer.BlockCopy(buffer, start, bytes, 0, count);
        start += count;
        return bytes;
    }
}
'@
}
$Web = @{ UseBasicParsing = $true; TimeoutSec = 20 }
if ($AcceptUntrusted) { if ($Core) { $Web.SkipCertificateCheck = $true } else { [ProbeMaskTls1]::On() } }

New-Item -ItemType Directory -Force -Path $Out | Out-Null
$Secrets = New-Object System.Collections.Generic.List[string]
# Every text that is shown or saved goes through here.
function Hide([string]$Text) {
    foreach ($s in $Secrets) { if ($s) { $Text = $Text.Replace($s, '***') } }
    return [regex]::Replace($Text, '(?i)(TOKEN#)[^\s<&"]*|(bearer\s+)\S+|("[^"]*(?:password|secret|token)[^"]*"\s*:\s*)"[^"]*"', { param($m) if ($m.Groups[1].Success) { 'TOKEN#***' } elseif ($m.Groups[2].Success) { $m.Groups[2].Value + '***' } else { $m.Groups[3].Value + '"***"' } })
}
function Save-Text([string]$Name, [string]$Text) { [IO.File]::WriteAllText((Join-Path $Out $Name), (Hide $Text), (New-Object Text.UTF8Encoding($false))) }
function Get-Xml([string]$Text) { return $Text.Replace('&', '&amp;').Replace('<', '&lt;').Replace('>', '&gt;').Replace('"', '&quot;').Replace("'", '&apos;') }
function Get-BE([byte[]]$B, [int]$At, [int]$Count) { [uint64]$v = 0; for ($i = 0; $i -lt $Count; $i++) { $v = $v * 256 + $B[$At + $i] }; return $v }

# ---------- tokens
$user = Read-Host 'Milestone user (basic user in the Administrators role)'
$password = Read-Host "Password of $user" -AsSecureString
$Access = $null
$Token = $null
try {
    $plain = (New-Object System.Management.Automation.PSCredential($user, $password)).GetNetworkCredential().Password
    $form = 'grant_type=password&client_id=GrantValidatorClient&username=' + [Uri]::EscapeDataString($user) + '&password=' + [Uri]::EscapeDataString($plain)
    try { $Access = (Invoke-RestMethod @Web -Method Post -Uri "$Server/API/IDP/connect/token" -Body $form -ContentType 'application/x-www-form-urlencoded').access_token }
    catch { Write-Host 'Sign-in failed: Milestone did not give a token (wrong user name or password, or the address).'; exit 1 }
} finally {
    $plain = $null; $form = $null; $password.Dispose(); $password = $null; [GC]::Collect()
}
$Secrets.Add($Access)
$Auth = @{ Authorization = "Bearer $Access" }

$ns = 'http://videoos.net/2/XProtectCSServerCommand'
$envelope = '<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><Login xmlns="' + $ns + '"><instanceId>' + [guid]::NewGuid() + '</instanceId><currentToken></currentToken></Login></s:Body></s:Envelope>'
try {
    $r = Invoke-WebRequest @Web -Method Post -Uri "$Server/ManagementServer/ServerCommandServiceOAuth.svc" -Headers @{ Authorization = "Bearer $Access"; SOAPAction = "$ns/IServerCommandService/Login" } -Body $envelope -ContentType 'text/xml; charset=utf-8'
    $Token = ([xml]$r.Content).SelectSingleNode("//*[local-name()='Token']").InnerText.Trim()
} catch { Write-Host "SOAP Login failed: $(Hide $_.Exception.Message)"; exit 1 }
if (-not $Token) { Write-Host 'SOAP Login answered without a token.'; exit 1 }
$Secrets.Add($Token)
$Secrets.Add((Get-Xml $Token))
Write-Host 'Signed in; the token of the recording server was given.'

# ---------- the camera and its recording server (GET only)
function Get-Rest([string]$Path) { return Invoke-RestMethod @Web -Uri "$Server/api/rest/v1/$Path" -Headers $Auth }
try {
    $cam = (Get-Rest "cameras/$Camera").data
    $hardware = (Get-Rest "hardware/$($cam.relations.parent.id)").data
    $recorder = (Get-Rest "recordingServers/$($hardware.relations.parent.id)").data
} catch { Write-Host "The camera or its recording server could not be read: $(Hide $_.Exception.Message)"; exit 1 }
Write-Host "Camera '$($cam.name)' on recording server '$($recorder.name)'"
try {
    $pp = Invoke-WebRequest @Web -Uri "$Server/api/rest/v1/cameras/$Camera/privacyProtections?disabled" -Headers $Auth
    Save-Text 'privacyProtections.json' $pp.Content
    try { Save-Text 'privacyMask.xml' ([string](($pp.Content | ConvertFrom-Json).data.privacyMaskXml)) } catch { }
} catch { Write-Host "privacyProtections could not be read: $(Hide $_.Exception.Message)" }

# activeWebServerUri, else webServerUri, else http://{hostName}:7563/ (AGENTS.md 6.11).
$address = $null
foreach ($field in 'activeWebServerUri', 'webServerUri') {
    $raw = "$($recorder.$field)".Trim()
    $uri = $null
    if ($raw -and [Uri]::TryCreate($raw, [UriKind]::Absolute, [ref]$uri) -and $uri.Scheme -match '^https?$' -and $uri.Host) {
        $port = $uri.Port; if ($uri.IsDefaultPort) { $port = 7563 }
        $address = @{ Host = $uri.Host; Port = $port; Tls = ($uri.Scheme -eq 'https') }
        break
    }
}
if (-not $address -and "$($recorder.hostName)".Trim()) { $address = @{ Host = "$($recorder.hostName)".Trim(); Port = 7563; Tls = $false } }
if (-not $address) { Write-Host 'The recording server has no address.'; exit 1 }
$address.Connect = $address.Host
$ip = $null
if (-not [Net.IPAddress]::TryParse($address.Host.Trim('[', ']'), [ref]$ip)) {
    try { $null = [Net.Dns]::GetHostAddresses($address.Host) } catch { $address.Connect = ([Uri]$Server).Host; Write-Host "'$($address.Host)' does not resolve here: the host of the management server is used." }
}

# ---------- ImageServer
function Get-Call([int]$Id, [string]$Method, [string]$Body) {
    return '<?xml version="1.0" encoding="utf-8"?><methodcall><requestid>' + $Id + '</requestid><methodname>' + $Method + '</methodname>' + $Body + "</methodcall>`r`n`r`n"
}
$Masks = New-Object System.Collections.Generic.List[string]
$Codecs = @{}

# One connection: connect (no client capabilities), live, then up to 10 pictures.
function Read-Live([string]$Tag, [bool]$Jpeg) {
    $until = [datetime]::UtcNow.AddSeconds(14)
    if ($until -gt $Deadline) { $until = $Deadline }
    $client = New-Object System.Net.Sockets.TcpClient
    $stream = $null
    try {
        if (-not $client.ConnectAsync($address.Connect, [int]$address.Port).Wait(5000)) { throw 'no TCP connection within 5 s' }
        $client.ReceiveTimeout = 10000; $client.SendTimeout = 10000
        $stream = $client.GetStream()
        if ($address.Tls) {
            if ($AcceptUntrusted) { $tls = New-Object System.Net.Security.SslStream($stream, $false, [ProbeMaskTls1]::AcceptAny) } else { $tls = New-Object System.Net.Security.SslStream($stream, $false) }
            $tls.AuthenticateAsClient($address.Host, $null, [Security.Authentication.SslProtocols]::Tls12, $false)
            $stream = $tls
        }
        $reader = New-Object ProbeMaskReader1($stream)
        $how = '<alwaysstdjpeg>no</alwaysstdjpeg>'
        if ($Jpeg) { $how = '<alwaysstdjpeg>yes</alwaysstdjpeg><transcode><allframes>yes</allframes><width>3840</width><height>3840</height><keepaspectratio>yes</keepaspectratio><allowupsizing>no</allowupsizing></transcode>' }
        $connect = Get-Call 0 'connect' ("<username>a</username><password>a</password><cameraid>$Camera</cameraid>$how<connectparam>id=$Camera&amp;connectiontoken=$(Get-Xml $Token)</connectparam>")
        $bytes = [Text.Encoding]::UTF8.GetBytes($connect); $stream.Write($bytes, 0, $bytes.Length); $stream.Flush()
        $reply = $reader.ReadHeader($until, 16384)
        if ($null -eq $reply) { throw 'no reply to connect' }
        Save-Text "$Tag-connect-reply.txt" $reply
        if ($reply -notmatch '(?is)<connected>\s*yes\s*</connected>') { throw "connect refused: $(Hide ([regex]::Match($reply, '(?is)<errorreason>(.*?)</errorreason>').Groups[1].Value))" }
        $rate = 100; if ($Jpeg) { $rate = 75 }
        $bytes = [Text.Encoding]::UTF8.GetBytes((Get-Call 1 'live' "<compressionrate>$rate</compressionrate><sendinitialimage>yes</sendinitialimage><attributes framerate=`"full`" motiononly=`"no`"/>"))
        $stream.Write($bytes, 0, $bytes.Length); $stream.Flush()
        $pictures = 0; $jpegs = 0; $keySaved = $false
        while ($pictures -lt 10 -and [datetime]::UtcNow -lt $until) {
            $head = $reader.ReadHeader($until, 16384)
            if ($null -eq $head) { break }
            if (-not $head.StartsWith('ImageResponse')) { continue }  # status (livepackage) and other XML
            $length = 0
            $mask = '(no PrivacyMask header)'
            foreach ($line in $head -split "`r?`n") {
                if ($line -match '^\s*content-length\s*:\s*(\d+)\s*$') { $length = [int]$Matches[1] }
                if ($line -match '^\s*privacymask\s*:(.*)$') { $mask = $Matches[1].Trim() }
            }
            if ($length -le 1 -or $length -gt 16MB) { continue }
            $body = $reader.ReadBytes($length, $until.AddSeconds(3))
            if ($null -eq $body) { break }
            $pictures++
            $Masks.Add("$Tag picture ${pictures}: $mask")
            $name = '{0}-{1:D2}' -f $Tag, $pictures
            $notes = "`r`n`r`n(body $length bytes"
            $data = $body; $ext = $null; $key = $false
            if ($body[0] -eq 0xFF -and $body[1] -eq 0xD8) { $ext = 'jpg'; $key = $true }
            elseif ($length -ge 32 -and (Get-BE $body 0 2) -eq 0x0010) {
                $total = Get-BE $body 2 4
                $payload = $length - 32; if ($total -gt 32 -and $total -le $length) { $payload = [int]$total - 32 }
                $code = [int](Get-BE $body 6 2); $flags = [int](Get-BE $body 10 2)
                $data = New-Object byte[] $payload; [Array]::Copy($body, 32, $data, 0, $payload)
                $notes += (", GenericByteData codec 0x{0:X4}, flags 0x{1:X4}, payload {2} bytes" -f $code, $flags, $payload)
                if ($code -eq 0x0001 -or ($payload -ge 2 -and $data[0] -eq 0xFF -and $data[1] -eq 0xD8)) { $ext = 'jpg'; $key = $true }
                elseif ($code -eq 0x000A) { $ext = 'h264' } elseif ($code -eq 0x000E) { $ext = 'h265' } elseif ($code -eq 0x000F) { $ext = 'av1' }
                if ($ext -eq 'h264' -or $ext -eq 'h265') {
                    # A key frame: a parameter set or an IRAP picture among its NAL units, or the flag.
                    $key = ($flags -band 1) -eq 1
                    for ($i = 0; $i + 3 -lt $payload -and -not $key; $i++) {
                        if ($data[$i] -eq 0 -and $data[$i + 1] -eq 0 -and $data[$i + 2] -eq 1) {
                            $n = $data[$i + 3]
                            if ($ext -eq 'h264') { $t = $n -band 0x1F; $key = ($t -eq 5 -or $t -eq 7) } else { $t = ($n -shr 1) -band 0x3F; $key = (($t -ge 16 -and $t -le 21) -or ($t -ge 32 -and $t -le 34)) }
                        }
                    }
                } elseif ($ext -eq 'av1') { $key = ($flags -band 1) -eq 1 }
                if (-not $ext) { $notes += ', not a codec this probe knows' }
            } else { $notes += (', starts 0x{0:X2}{1:X2}' -f $body[0], $body[1]) }
            if ($ext) { $Codecs["$Tag $ext"] = 1 + [int]$Codecs["$Tag $ext"] }
            Save-Text "$name-header.txt" ($head + $notes + ", key frame: $key)")
            $want = $false
            if ($ext -eq 'jpg') { $jpegs++; $want = ($Jpeg -and $jpegs -le 3) -or (-not $Jpeg -and $jpegs -eq 1) }
            elseif ($ext -and -not $Jpeg -and $key -and -not $keySaved) { $want = $true; $keySaved = $true }
            if ($want) { [IO.File]::WriteAllBytes((Join-Path $Out "$name.$ext"), $data) }
            if ($Jpeg -and $jpegs -ge 3) { break }
        }
        Write-Host "  ${Tag}: $pictures picture(s)"
    } catch {
        Write-Host "  ${Tag}: $(Hide $_.Exception.Message)"
    } finally {
        if ($stream) { try { $stream.Dispose() } catch { } }
        try { $client.Close() } catch { }
    }
}

$Deadline = [datetime]::UtcNow.AddSeconds(30)
Write-Host "ImageServer at $(if ($address.Tls) { 'tls' } else { 'tcp' })://$($address.Connect):$($address.Port), without the capability privacymask:"
Read-Live 'a-jpeg' $true
Read-Live 'b-raw' $false
$Token = $null; $Access = $null; $Auth = $null; $Secrets.Clear(); [GC]::Collect()

# ---------- summary
Write-Host ''
Write-Host 'PrivacyMask headers seen:'
if ($Masks.Count) { foreach ($m in $Masks) { Write-Host "  $(Hide $m)" } } else { Write-Host '  none (no picture came)' }
Write-Host "Codecs: $(if ($Codecs.Count) { (@($Codecs.Keys | Sort-Object) | ForEach-Object { "$_ x $($Codecs[$_])" }) -join ', ' } else { 'none' })"
Write-Host "Files in ${Out}:"
foreach ($f in @(Get-ChildItem -LiteralPath $Out | Sort-Object Name)) { Write-Host "  $($f.Name) ($($f.Length) bytes)" }
Write-Host 'Look at the .jpg files, and at the key frame (for example: ffmpeg -i b-raw-NN.h264 key.png), for the masked areas.'
