<#
.SYNOPSIS
  Asks a Milestone XProtect system a few questions, once, and writes down what it answers, so
  that the system status and the live view of OpenXClient are built on what the APIs
  really say. Only reads; nothing in Milestone is changed.

.DESCRIPTION
  Every step is on its own: when one fails, its status and the start of the answer are written
  down and the script goes on. No step uses a task of the configuration API, and none walks
  through all cameras or all roles: a step is a handful of requests.

  The steps (-Skip leaves some out):
    token          signs in (OAuth), then gets the token that recording servers accept (SOAP Login), twice
    recorders      the recording servers as the configuration API lists them
    inventory      cameras, hardware, sites, licence information, the storages of one recording server
    state-names    the event types and state groups that tell about communication, recording, storage
    recorder-soap  asks the first recording server itself: its status, its storages, a few cameras
    events-ws      the events WebSocket: subscribes, asks for the current states, listens 10 seconds
    alarms         alarm statistics and alarm states
    imageserver    opens a live stream of one camera for 6 seconds and says what arrives

  Tokens, passwords and the Authorization header are never shown or written: they appear as
  "<token, N chars>". The report goes to -Out as plain text. It names servers, cameras, users and
  addresses of the system: never publish it or commit it.

  Sign in with a Milestone basic user in the Administrators role. Run it where
  OpenXClient runs (or will run): the recording servers must be reachable from there.
  Works with Windows PowerShell 5.1 and PowerShell 7.

.EXAMPLE
  .\probe.ps1 -Server https://vms.example -User admin -AcceptUntrustedCertificate
  All steps, with the first camera of the first recording server. The report is .\probe-result.txt.

.EXAMPLE
  .\probe.ps1 -Server https://vms.example -User admin -CameraId 0f8e7d6c-... -MaskedCameraId 1a2b3c4d-...
  The video steps with a camera of your choice, and once more with a camera that has a privacy mask.

.EXAMPLE
  .\probe.ps1 -Server https://vms.example -User admin -Skip imageserver, events-ws
  Without the live stream and without the WebSocket.
#>
[CmdletBinding()]
param(
    [string]$Server = 'https://localhost',
    [string]$User,
    [System.Management.Automation.PSCredential]$Credential,
    [switch]$AcceptUntrustedCertificate,
    # The camera for the video steps. Without it: the first enabled camera of the first recording server.
    [string]$CameraId,
    # A camera with a privacy mask, to see what a recording server sends for it.
    [string]$MaskedCameraId,
    [string]$Out = '.\probe-result.txt',
    [ValidateSet('token', 'recorders', 'inventory', 'state-names', 'recorder-soap', 'events-ws', 'alarms', 'imageserver')][string[]]$Skip = @()
)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'

$ScriptVersion = '1.0'
$Server = $Server.Trim().TrimEnd('/')
if ($Server -notmatch '^https?://') { throw "The server address must start with https:// or http:// (got '$Server')." }
$Inv = [Globalization.CultureInfo]::InvariantCulture
$StepNames = @('token', 'recorders', 'inventory', 'state-names', 'recorder-soap', 'events-ws', 'alarms', 'imageserver')

# ---------- connection

[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
[Net.ServicePointManager]::Expect100Continue = $false
$Core = $PSVersionTable.PSVersion.Major -ge 6
Add-Type -AssemblyName System.Net.Http
if (-not $Core) { Add-Type -AssemblyName System.Web.Extensions }

# The names carry a number: a window that ran an older version of this script still has the older types.
if (-not ('ProbeReader1' -as [type])) {
    $source = @'
using System;
using System.IO;
using System.Net.Security;
using System.Security.Cryptography.X509Certificates;
using System.Text;
using System.Threading.Tasks;

public static class ProbeTls1 {
    static bool Accept(object sender, X509Certificate certificate, X509Chain chain, SslPolicyErrors errors) { return true; }
    public static readonly RemoteCertificateValidationCallback AcceptAny = new RemoteCertificateValidationCallback(Accept);
    public static void On() { System.Net.ServicePointManager.ServerCertificateValidationCallback = AcceptAny; }
}

// Reads the image server protocol: text blocks that end with CR LF CR LF, and bodies of a known length.
public class ProbeReader1 {
    readonly Stream stream;
    byte[] buffer = new byte[1 << 20];
    readonly byte[] chunk = new byte[65536];
    int start, end;
    Task<int> pending;
    public bool Closed;
    public long Total;

    public ProbeReader1(Stream s) { stream = s; }

    bool More(DateTime until) {
        if (Closed) return false;
        if (pending == null) pending = stream.ReadAsync(chunk, 0, chunk.Length);
        int ms = (int)Math.Max(0, Math.Min(600000, (until - DateTime.UtcNow).TotalMilliseconds));
        int n;
        try {
            if (!pending.Wait(ms)) return false;
            n = pending.Result;
        } catch (Exception) { Closed = true; pending = null; return false; }
        pending = null;
        if (n <= 0) { Closed = true; return false; }
        Total += n;
        if (end + n > buffer.Length) {
            int live = end - start;
            if (live + n > buffer.Length) {
                byte[] bigger = new byte[Math.Max(buffer.Length * 2, live + n)];
                Buffer.BlockCopy(buffer, start, bigger, 0, live);
                buffer = bigger;
            } else {
                Buffer.BlockCopy(buffer, start, buffer, 0, live);
            }
            start = 0;
            end = live;
        }
        Buffer.BlockCopy(chunk, 0, buffer, end, n);
        end += n;
        return true;
    }

    // The text up to the next CR LF CR LF, without it. Null when the time is up, the socket closed, or it gets longer than max.
    public string ReadHeader(DateTime until, int max) {
        int done = 0;
        while (true) {
            for (int i = start + Math.Max(0, done - 3); i + 3 < end; i++) {
                if (buffer[i] == 13 && buffer[i + 1] == 10 && buffer[i + 2] == 13 && buffer[i + 3] == 10) {
                    string text = Encoding.ASCII.GetString(buffer, start, i - start);
                    start = i + 4;
                    return text;
                }
            }
            done = end - start;
            if (done > max) return null;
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

    public int Buffered { get { return end - start; } }
}
'@
    Add-Type -TypeDefinition $source
}

$handler = New-Object System.Net.Http.HttpClientHandler
$handler.UseProxy = $false
if ($AcceptUntrustedCertificate) {
    if ($Core) { $handler.ServerCertificateCustomValidationCallback = [System.Net.Http.HttpClientHandler]::DangerousAcceptAnyServerCertificateValidator }
    else { [ProbeTls1]::On() }
}
$script:Http = New-Object System.Net.Http.HttpClient($handler)
$script:Http.Timeout = [TimeSpan]::FromSeconds(300)

if (-not $Credential) {
    if (-not $User) { $User = Read-Host 'Milestone user (basic user in the Administrators role)' }
    $Credential = New-Object System.Management.Automation.PSCredential($User, (Read-Host "Password of $User" -AsSecureString))
}

# ---------- the report. Nothing secret gets into it: every line passes Protect-Text.

$script:Report = New-Object System.Collections.Generic.List[string]
$script:Secrets = New-Object System.Collections.Generic.List[string]
$script:Results = @{}

function Add-Secret([string]$Value) {
    if ($Value -and $Value.Length -ge 6 -and -not $script:Secrets.Contains($Value)) { $script:Secrets.Add($Value) }
}

function Get-Mask([string]$Value) { return "<token, $($Value.Length) chars>" }

function Protect-Text([string]$Text) {
    if (-not $Text) { return '' }
    foreach ($secret in $script:Secrets) {
        $Text = $Text.Replace($secret, (Get-Mask $secret))
        $escaped = [Security.SecurityElement]::Escape($secret)
        if ($escaped -ne $secret) { $Text = $Text.Replace($escaped, (Get-Mask $secret)) }
    }
    $Text = [regex]::Replace($Text, '(?i)(Bearer\s+)[A-Za-z0-9\-\._~\+/=]{8,}', '$1<token>')
    $Text = [regex]::Replace($Text, '(?i)(connectiontoken=)[^<&\s"]+', '$1<token>')
    $Text = [regex]::Replace($Text, '(?i)("(?:access_token|refresh_token|id_token|password)"\s*:\s*")[^"]+', '$1<token>')
    $Text = [regex]::Replace($Text, '(?i)(<(?:\w+:)?(?:token|currentToken|password)>)[^<]+', '$1<token>')
    return $Text
}

function Say([string]$Text = '') { $script:Report.Add((Protect-Text $Text)) }

function Set-Result([string]$Step, [string]$Text) { $script:Results[$Step] = (Protect-Text $Text) }

# One line, cut to a length.
function Get-Short([string]$Text, [int]$Max = 300) {
    if (-not $Text) { return '' }
    $one = ([regex]::Replace($Text, '\s+', ' ')).Trim()
    if ($one.Length -gt $Max) { return $one.Substring(0, $Max) + '...' }
    return $one
}

function Get-Inner($Exception) {
    $e = $Exception
    while ($e.InnerException) { $e = $e.InnerException }
    return $e
}

# ---------- HTTP: every answer comes back with its status, time and size, also the failed ones.

function Invoke-Http([string]$Method, [string]$Url, [hashtable]$Headers = @{}, [string]$Body = '', [string]$ContentType = '', [int]$TimeoutSec = 60) {
    $result = @{ Status = 0; Body = ''; Ms = 0; Bytes = 0; Error = '' }
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $request = $null
    $response = $null
    $cancel = New-Object System.Threading.CancellationTokenSource
    try {
        $request = New-Object System.Net.Http.HttpRequestMessage((New-Object System.Net.Http.HttpMethod($Method)), $Url)
        foreach ($name in @($Headers.Keys)) { $null = $request.Headers.TryAddWithoutValidation($name, [string]$Headers[$name]) }
        if ($Body) {
            $content = New-Object System.Net.Http.ByteArrayContent(, [Text.Encoding]::UTF8.GetBytes($Body))
            if ($ContentType) { $content.Headers.ContentType = [System.Net.Http.Headers.MediaTypeHeaderValue]::Parse($ContentType) }
            $request.Content = $content
        }
        $cancel.CancelAfter($TimeoutSec * 1000)
        $response = $script:Http.SendAsync($request, $cancel.Token).GetAwaiter().GetResult()
        $bytes = $response.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult()
        $result.Status = [int]$response.StatusCode
        $result.Bytes = $bytes.Length
        $result.Body = [Text.Encoding]::UTF8.GetString($bytes)
    } catch {
        $inner = Get-Inner $_.Exception
        if ($inner -is [OperationCanceledException]) { $result.Error = "no answer within $TimeoutSec s" }
        else { $result.Error = $inner.Message }
    } finally {
        if ($response) { $response.Dispose() }
        if ($request) { $request.Dispose() }
        $cancel.Dispose()
    }
    $result.Ms = [int]$watch.ElapsedMilliseconds
    return $result
}

function Test-Ok($Call) { return (-not $Call.Error -and $Call.Status -ge 200 -and $Call.Status -lt 300) }

# "GET x -> HTTP 200 in 12 ms, 345 bytes"; a failed one with the first 300 characters of the answer.
function Get-CallText([string]$What, $Call) {
    if ($Call.Error) { return "$What -> no answer after $($Call.Ms) ms: $(Get-Short $Call.Error 300)" }
    $line = "$What -> HTTP $($Call.Status) in $($Call.Ms) ms, $($Call.Bytes) bytes"
    if (-not (Test-Ok $Call)) { $line += ': ' + (Get-Short $Call.Body 300) }
    return $line
}

# ---------- JSON as dictionaries and arrays (also answers of many megabytes, which ConvertFrom-Json of 5.1 refuses)

function ConvertFrom-JsonText([string]$Text) {
    if ($Core) { return , (ConvertFrom-Json -InputObject $Text -AsHashtable -NoEnumerate) }
    $reader = New-Object System.Web.Script.Serialization.JavaScriptSerializer
    $reader.MaxJsonLength = [int]::MaxValue
    $reader.RecursionLimit = 200
    return , $reader.DeserializeObject($Text)
}

function Test-Map($Value) { return ($Value -is [Collections.IDictionary]) }
function Test-List($Value) { return ($null -ne $Value -and $Value -isnot [string] -and $Value -isnot [Collections.IDictionary] -and $Value -is [Collections.IEnumerable]) }

# A property by name, whatever its case. Null when there is none.
function Get-P($Item, [string]$Name) {
    if (-not (Test-Map $Item)) { return $null }
    foreach ($key in @($Item.Keys)) { if ([string]$key -ceq $Name) { return , $Item[$key] } }
    foreach ($key in @($Item.Keys)) { if ([string]$key -ieq $Name) { return , $Item[$key] } }
    return $null
}

function Get-Text($Item, [string]$Name) {
    $value = Get-P $Item $Name
    if ($null -eq $value -or (Test-Map $value) -or (Test-List $value)) { return '' }
    return ([string]$value).Trim()
}

function ConvertTo-Line($Value, [int]$Max = 300) {
    try { return Get-Short (ConvertTo-Json -InputObject $Value -Depth 8 -Compress) $Max } catch { return "(cannot be shown: $($_.Exception.Message))" }
}

function Format-Value($Value, [switch]$ShapeOnly) {
    if ($null -eq $Value) { return 'null' }
    if (Test-Map $Value) {
        if ($ShapeOnly) { return '{ ' + ((@($Value.Keys) | ForEach-Object { [string]$_ }) -join ', ') + ' }' }
        return ConvertTo-Line $Value 300
    }
    if (Test-List $Value) {
        $items = @($Value)
        if (-not $items.Count) { return '[] (empty list)' }
        if ($ShapeOnly) {
            if (Test-Map $items[0]) { return "[$($items.Count) item(s)], each like { " + ((@($items[0].Keys) | ForEach-Object { [string]$_ }) -join ', ') + ' }' }
            return "[$($items.Count) item(s)]"
        }
        return "[$($items.Count) item(s)], first: " + (ConvertTo-Line $items[0] 200)
    }
    if ($Value -is [bool]) { return ([string]$Value).ToLower() }
    if ($Value -is [string]) { return '"' + (Get-Short $Value 200) + '"' }
    return [string]::Format($Inv, '{0}', $Value)
}

# Every property of an item with its value. Values of properties that match $MaskPattern are not shown.
function Write-Item($Item, [string]$Indent = '    ', [string]$MaskPattern = '', [switch]$ShapeOnly) {
    if (-not (Test-Map $Item)) { Say "$Indent(not an object: $(Format-Value $Item))"; return }
    foreach ($key in @($Item.Keys)) {
        $value = $Item[$key]
        if ($MaskPattern -and ([string]$key -match $MaskPattern) -and $null -ne $value -and -not (Test-Map $value) -and -not (Test-List $value) -and "$value" -ne '') { $text = "<not shown, $("$value".Length) chars>" }
        elseif ($MaskPattern -and ((Test-Map $value) -or (Test-List $value))) { $text = Format-Value $value -ShapeOnly }
        else { $text = Format-Value $value -ShapeOnly:$ShapeOnly }
        Say "$Indent$key = $text"
    }
}

# ---------- XML

function ConvertFrom-XmlText([string]$Text) {
    $settings = New-Object System.Xml.XmlReaderSettings
    $settings.DtdProcessing = [System.Xml.DtdProcessing]::Prohibit
    $settings.XmlResolver = $null
    $reader = [System.Xml.XmlReader]::Create((New-Object System.IO.StringReader($Text.TrimStart([char]0xFEFF).Trim())), $settings)
    $doc = New-Object System.Xml.XmlDocument
    $doc.XmlResolver = $null
    try { $doc.Load($reader) } finally { $reader.Close() }
    return , $doc
}

function Get-XmlNode($Node, [string]$LocalName) { return , $Node.SelectSingleNode(".//*[local-name()='$LocalName']") }

function Get-XmlText($Node, [string]$LocalName) {
    $found = $Node.SelectSingleNode(".//*[local-name()='$LocalName']")
    if ($null -eq $found) { return $null }
    return $found.get_InnerText()
}

function Get-XmlEscaped([string]$Text) { return [Security.SecurityElement]::Escape($Text) }

# Element names and values, indented. Of elements with the same name only the first two are shown.
function Write-XmlTree($Node, [string]$Indent) {
    if ($script:XmlLines -ge 160) { return }
    $children = @($Node.get_ChildNodes() | Where-Object { $_.get_NodeType() -eq [System.Xml.XmlNodeType]::Element })
    $attributes = @($Node.get_Attributes() | Where-Object { $_ -and $_.get_Name() -notmatch '^xmlns' -and $_.get_Prefix() -ne 'xmlns' } | ForEach-Object { "$($_.get_LocalName())=$(Get-Short $_.get_Value() 80)" })
    $extra = ''
    if ($attributes.Count) { $extra = ' [' + ($attributes -join ' ') + ']' }
    $script:XmlLines++
    if (-not $children.Count) { Say "$Indent$($Node.get_LocalName())$extra = $(Get-Short $Node.get_InnerText() 200)"; return }
    Say "$Indent$($Node.get_LocalName())$extra"
    $seen = @{}
    foreach ($child in $children) {
        $name = $child.get_LocalName()
        $seen[$name] = 1 + [int]$seen[$name]
        if ($seen[$name] -le 2) { Write-XmlTree $child "$Indent  " }
    }
    foreach ($name in @($seen.Keys)) { if ($seen[$name] -gt 2) { Say "$Indent  ... and $($seen[$name] - 2) more <$name>, $($seen[$name]) in all" } }
}

# The body of a SOAP reply as a tree, or what was wrong with it.
function Write-SoapReply([string]$Body, [string]$Indent = '    ') {
    try { $doc = ConvertFrom-XmlText $Body } catch { Say "$Indent(not XML: $(Get-Short $Body 300))"; return }
    $inside = $doc.SelectSingleNode("//*[local-name()='Body']")
    if ($null -eq $inside) { $inside = $doc.get_DocumentElement() }
    $script:XmlLines = 0
    foreach ($child in @($inside.get_ChildNodes() | Where-Object { $_.get_NodeType() -eq [System.Xml.XmlNodeType]::Element })) { Write-XmlTree $child $Indent }
    if ($script:XmlLines -ge 160) { Say "$Indent... (cut after 160 lines)" }
}

function Get-SoapFault([string]$Body) {
    try { $doc = ConvertFrom-XmlText $Body } catch { return '' }
    $fault = $doc.SelectSingleNode("//*[local-name()='Fault']")
    if ($null -eq $fault) { return '' }
    $said = Get-XmlText $fault 'faultstring'
    if (-not $said) { $said = Get-XmlText $fault 'Text' }
    if (-not $said) { $said = 'SOAP fault' }
    return (Get-Short $said 300)
}

# ---------- what several steps need. Each is asked for once; a failure is remembered, not tried again.

$script:Access = $null
$script:AccessWhy = ''
$script:AccessCall = $null
$script:AccessExpires = $null
function Get-Access {
    if ($script:Access) { return $script:Access }
    if ($script:AccessWhy) { throw $script:AccessWhy }
    $password = $Credential.GetNetworkCredential().Password
    Add-Secret $password
    $form = 'grant_type=password&client_id=GrantValidatorClient&username=' + [Uri]::EscapeDataString($Credential.UserName) + '&password=' + [Uri]::EscapeDataString($password)
    $call = Invoke-Http 'POST' "$Server/API/IDP/connect/token" @{} $form 'application/x-www-form-urlencoded' 30
    $token = $null
    if (Test-Ok $call) {
        try {
            $json = ConvertFrom-JsonText $call.Body
            $token = Get-Text $json 'access_token'
            $script:AccessExpires = Get-P $json 'expires_in'
        } catch { }
    }
    if ($token) { Add-Secret $token }
    $script:AccessCall = $call
    if (-not $token) {
        if ($call.Error) {
            $hint = ''
            if (-not $AcceptUntrustedCertificate -and $call.Error -match '(?i)certificate|trust|SSL|TLS') { $hint = ' The certificate of the server is not trusted by this computer: try -AcceptUntrustedCertificate.' }
            $script:AccessWhy = "No sign-in: $Server did not answer ($(Get-Short $call.Error 200)).$hint"
        }
        elseif ($call.Status -eq 400) { $script:AccessWhy = 'No sign-in: wrong user name or password (HTTP 400). Sign in with a Milestone basic user, not a Windows account.' }
        elseif (Test-Ok $call) { $script:AccessWhy = "No sign-in: $Server answered, but gave no token. Is this a Milestone management server with the API Gateway?" }
        else { $script:AccessWhy = "No sign-in: HTTP $($call.Status): $(Get-Short $call.Body 300)" }
        throw $script:AccessWhy
    }
    $script:Access = $token
    return $token
}

# GET on the configuration API. Answers the call, the parsed JSON and its `array` as a list.
function Get-Rest([string]$Path, [int]$TimeoutSec = 120) {
    $access = Get-Access
    $call = Invoke-Http 'GET' "$Server/api/rest/v1/$Path" @{ Authorization = "Bearer $access"; Accept = 'application/json' } '' '' $TimeoutSec
    $answer = @{ Call = $call; Json = $null; Items = @(); Text = (Get-CallText "GET $Path" $call) }
    if (Test-Ok $call) {
        try {
            $answer.Json = ConvertFrom-JsonText $call.Body
            $list = Get-P $answer.Json 'array'
            if (Test-List $list) { $answer.Items = @($list) }
        } catch { $answer.Text += " (the answer is not JSON: $(Get-Short $call.Body 200))" }
    }
    return $answer
}

$LoginNs = 'http://videoos.net/2/XProtectCSServerCommand'
$StatusNs = 'http://videoos.net/2/XProtectCSRecorderStatus2'
# The id a client signs in with. OpenXClient keeps one per installation; this script makes one per run.
$InstanceId = [guid]::NewGuid().ToString()

# One SOAP Login at the management server. Answers the call and, when it worked, the token and its lifetime.
function Invoke-Login([string]$Current) {
    $access = Get-Access
    $envelope = '<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><Login xmlns="' + $LoginNs + '"><instanceId>' + $InstanceId + '</instanceId><currentToken>' + (Get-XmlEscaped $Current) + '</currentToken></Login></s:Body></s:Envelope>'
    $call = Invoke-Http 'POST' "$Server/ManagementServer/ServerCommandServiceOAuth.svc" @{ Authorization = "Bearer $access"; SOAPAction = "$LoginNs/IServerCommandService/Login" } $envelope 'text/xml; charset=utf-8' 60
    $answer = @{ Call = $call; Token = $null; Minutes = $null; Registered = ''; Limited = ''; Fault = ''; Why = '' }
    if ($call.Error) { $answer.Why = "no answer: $(Get-Short $call.Error 200)"; return $answer }
    try {
        $doc = ConvertFrom-XmlText $call.Body
        $result = $doc.SelectSingleNode("//*[local-name()='LoginResult']")
        if ($null -ne $result) {
            $token = $result.SelectSingleNode("*[local-name()='Token']")
            if ($null -ne $token -and $token.get_InnerText()) { $answer.Token = $token.get_InnerText(); Add-Secret $answer.Token }
            $micro = $result.SelectSingleNode("*[local-name()='TimeToLive']/*[local-name()='MicroSeconds']")
            if ($null -ne $micro) { $number = 0L; if ([long]::TryParse($micro.get_InnerText(), [ref]$number)) { $answer.Minutes = [Math]::Round($number / 60000000.0, 1) } }
            $answer.Registered = [string](Get-XmlText $result 'RegistrationTime')
            $answer.Limited = [string](Get-XmlText $result 'TimeToLiveLimited')
        }
    } catch { }
    $answer.Fault = Get-SoapFault $call.Body
    if (-not $answer.Token) {
        if ($answer.Fault) { $answer.Why = "SOAP fault: $($answer.Fault)" }
        elseif (Test-Ok $call) { $answer.Why = "the reply has no LoginResult/Token: $(Get-Short $call.Body 300)" }
        else { $answer.Why = "HTTP $($call.Status): $(Get-Short $call.Body 300)" }
    }
    return $answer
}

$script:Vms = $null
$script:VmsWhy = ''
function Get-Vms {
    if ($script:Vms) { return $script:Vms }
    if ($script:VmsWhy) { throw $script:VmsWhy }
    $login = Invoke-Login ''
    if (-not $login.Token) { $script:VmsWhy = "No token for the recording servers: $($login.Why)"; throw $script:VmsWhy }
    $script:Vms = $login.Token
    return $script:Vms
}

# Where a recording server listens: activeWebServerUri, else webServerUri, else http://{hostName}:7563/.
function Get-RecorderAddress($Recorder) {
    foreach ($field in 'activeWebServerUri', 'webServerUri') {
        $raw = Get-Text $Recorder $field
        $uri = $null
        if ($raw -and [Uri]::TryCreate($raw, [UriKind]::Absolute, [ref]$uri) -and ($uri.Scheme -eq 'http' -or $uri.Scheme -eq 'https') -and $uri.Host) {
            $port = $uri.Port
            if ($uri.IsDefaultPort) { $port = 7563 }
            return @{ Host = $uri.Host; Port = $port; Tls = ($uri.Scheme -eq 'https'); Rule = "$field = $raw" }
        }
    }
    $name = Get-Text $Recorder 'hostName'
    if ($name -and $name -notmatch '[\s/\\@?#]') { return @{ Host = $name; Port = 7563; Tls = $false; Rule = "hostName = $name (no usable webServerUri), port 7563" } }
    return $null
}

function Get-BaseUri($Address) {
    $name = $Address.Host
    if ($name.Contains(':') -and -not $name.StartsWith('[')) { $name = "[$name]" }
    $scheme = 'http'
    if ($Address.Tls) { $scheme = 'https' }
    return "${scheme}://${name}:$($Address.Port)/"
}

# The address with the host to connect to: the management server's when the recording server's own name does not resolve here.
function Resolve-RecorderAddress($Address) {
    $Address.Connect = $Address.Host
    $Address.Note = ''
    $ip = $null
    if ([Net.IPAddress]::TryParse($Address.Host.Trim('[', ']'), [ref]$ip)) { return $Address }
    try { $null = [Net.Dns]::GetHostAddresses($Address.Host) }
    catch {
        $Address.Connect = ([Uri]$Server).Host
        $Address.Note = "the name '$($Address.Host)' does not resolve on this computer: the host of the management server ($($Address.Connect)) is used instead, same port"
    }
    return $Address
}

function Test-Enabled($Item) {
    $value = Get-P $Item 'enabled'
    return -not ($null -ne $value -and "$value" -ieq 'false')
}

$script:RecorderList = $null
$script:RecorderWhy = ''
$script:RecorderCall = $null
function Get-RecorderList {
    if ($null -ne $script:RecorderList) { return $script:RecorderList }
    if ($script:RecorderWhy) { throw $script:RecorderWhy }
    try { $answer = Get-Rest 'recordingServers' } catch { $script:RecorderWhy = $_.Exception.Message; throw }
    $script:RecorderCall = $answer
    if (-not (Test-Ok $answer.Call)) { $script:RecorderWhy = "The recording servers could not be listed: $($answer.Text)"; throw $script:RecorderWhy }
    $script:RecorderList = @($answer.Items)
    return $script:RecorderList
}

# The first enabled recording server that has an address, with that address.
function Get-FirstRecorder {
    foreach ($recorder in @(Get-RecorderList)) {
        if (-not (Test-Enabled $recorder)) { continue }
        $address = Get-RecorderAddress $recorder
        if ($address) { return @{ Item = $recorder; Id = (Get-Text $recorder 'id'); Name = (Get-Text $recorder 'name'); Address = (Resolve-RecorderAddress $address) } }
    }
    throw 'No enabled recording server with an address was found.'
}

$script:CameraList = $null
function Get-CameraList {
    if ($null -ne $script:CameraList) { return $script:CameraList }
    $answer = Get-Rest 'cameras'
    if (-not (Test-Ok $answer.Call)) { throw "The cameras could not be listed: $($answer.Text)" }
    $script:CameraList = @($answer.Items)
    return $script:CameraList
}

# At most five enabled cameras of one recording server: its hardware (one request), then the cameras of up to three of them.
$script:RecorderCameras = @{}
$script:CameraSource = ''
function Get-RecorderCameras([string]$RecorderId) {
    if ($script:RecorderCameras.ContainsKey($RecorderId)) { return $script:RecorderCameras[$RecorderId] }
    $ids = @()
    $how = ''
    try {
        $hardware = Get-Rest "recordingServers/$RecorderId/hardware"
        Say "  $($hardware.Text) ($($hardware.Items.Count) hardware)"
        foreach ($device in @($hardware.Items | Where-Object { Test-Enabled $_ } | Select-Object -First 3)) {
            $cameras = Get-Rest "hardware/$(Get-Text $device 'id')/cameras"
            Say "  $($cameras.Text) ($($cameras.Items.Count) camera(s))"
            foreach ($camera in @($cameras.Items | Where-Object { Test-Enabled $_ })) { if ($ids.Count -lt 5) { $ids += (Get-Text $camera 'id') } }
            if ($ids.Count -ge 5) { break }
        }
        if ($ids.Count) { $how = "recordingServers/{id}/hardware, then hardware/{id}/cameras" }
    } catch { Say "  Finding the cameras of the recording server failed: $($_.Exception.Message)" }
    if (-not $ids.Count) {
        try {
            $ids = @(@(Get-CameraList) | Where-Object { Test-Enabled $_ } | Select-Object -First 5 | ForEach-Object { Get-Text $_ 'id' })
            if ($ids.Count) { $how = 'the first enabled cameras of GET cameras (NOT known to be on this recording server)' }
        } catch { Say "  $($_.Exception.Message)" }
    }
    $ids = @($ids | Where-Object { $_ })
    $script:CameraSource = $how
    $script:RecorderCameras[$RecorderId] = $ids
    return $ids
}

# The recording server of a camera: camera -> relations.parent (hardware) -> relations.parent (recording server).
function Find-RecorderOfCamera([string]$Camera) {
    $parentOf = {
        param($path)
        $answer = Get-Rest $path
        Say "  $($answer.Text)"
        if (-not (Test-Ok $answer.Call)) { return $null }
        $data = Get-P $answer.Json 'data'
        if (-not (Test-Map $data)) { $data = $answer.Json }
        $parent = Get-P (Get-P $data 'relations') 'parent'
        if (Test-Map $parent) { return @{ Type = (Get-Text $parent 'type'); Id = (Get-Text $parent 'id') } }
        return $null
    }
    $hardware = & $parentOf "cameras/$Camera"
    if (-not $hardware -or -not $hardware.Id) { return $null }
    $recorder = & $parentOf "hardware/$($hardware.Id)"
    if (-not $recorder -or -not $recorder.Id) { return $null }
    foreach ($item in @(Get-RecorderList)) {
        if ((Get-Text $item 'id') -ieq $recorder.Id) {
            $address = Get-RecorderAddress $item
            if ($address) { return @{ Item = $item; Id = $recorder.Id; Name = (Get-Text $item 'name'); Address = (Resolve-RecorderAddress $address) } }
        }
    }
    return $null
}

function Invoke-Step([string]$Name, [scriptblock]$Body) {
    Say ''
    Say ('=' * 78)
    if ($Skip -contains $Name) { Say "STEP $Name : skipped (-Skip)"; Set-Result $Name 'skipped'; return }
    Say "STEP $Name"
    Say ('=' * 78)
    Write-Host "  $Name ..."
    $watch = [Diagnostics.Stopwatch]::StartNew()
    try {
        & $Body
        if (-not $script:Results.ContainsKey($Name)) { Set-Result $Name 'done' }
    } catch {
        $why = Get-Short (Get-Inner $_.Exception).Message 300
        Say "  STEP FAILED: $why"
        Set-Result $Name "FAILED: $why"
    }
    Say ("  (step took {0:N1} s)" -f $watch.Elapsed.TotalSeconds)
}

# ---------- the steps

$steps = [ordered]@{}

$steps['token'] = {
    $access = $null
    try { $access = Get-Access } catch { }
    $call = $script:AccessCall
    if (-not $access) {
        Say "  $(Get-CallText 'POST /API/IDP/connect/token (password grant, client GrantValidatorClient)' $call)"
        throw $script:AccessWhy
    }
    Say "  POST /API/IDP/connect/token (password grant, client GrantValidatorClient) -> HTTP $($call.Status) in $($call.Ms) ms"
    Say "    access_token = $(Get-Mask $access)"
    Say "    expires_in   = $($script:AccessExpires) (seconds)"
    Say "    looks like a JWT (three parts): $(@($access.Split('.')).Count -eq 3)"

    Say ''
    Say '  SOAP Login at /ManagementServer/ServerCommandServiceOAuth.svc, bearer = the access token, currentToken empty:'
    $first = Invoke-Login ''
    Say "    HTTP $($first.Call.Status) in $($first.Call.Ms) ms, $($first.Call.Bytes) bytes"
    if (-not $first.Token) { throw "The SOAP Login gave no token: $($first.Why)" }
    $script:Vms = $first.Token
    Say "    Token             = $(Get-Mask $first.Token)"
    Say "    token starts with 'TOKEN#': $($first.Token.StartsWith('TOKEN#')); has characters that need escaping in XML: $($first.Token -match '[<>&"'']')"
    Say "    TimeToLive        = $($first.Minutes) minutes"
    Say "    RegistrationTime  = $($first.Registered)"
    Say "    TimeToLiveLimited = $($first.Limited)"

    Say ''
    Say '  SOAP Login again, same instanceId, currentToken = the token just given (a renewal):'
    $second = Invoke-Login $first.Token
    Say "    HTTP $($second.Call.Status) in $($second.Call.Ms) ms, $($second.Call.Bytes) bytes"
    if (-not $second.Token) {
        Say "    NO TOKEN: $($second.Why)"
        Set-Result 'token' "sign-in ok (expires_in $($script:AccessExpires) s); Login ok, lives $($first.Minutes) min; the RENEWAL FAILED: $($second.Why)"
        return
    }
    $same = $second.Token -ceq $first.Token
    Say "    Token             = $(Get-Mask $second.Token)"
    if ($same) { Say '    -> the SAME token as before' } else { Say '    -> a NEW token (differs from the first)' }
    Say "    TimeToLive        = $($second.Minutes) minutes"
    Say "    RegistrationTime  = $($second.Registered)"
    $script:Vms = $second.Token
    Set-Result 'token' ("sign-in ok (expires_in $($script:AccessExpires) s); Login ok, token lives $($first.Minutes) min; the renewal gives " + $(if ($same) { 'the same token' } else { 'a new token' }))
}

$steps['recorders'] = {
    $list = @(Get-RecorderList)
    Say "  $($script:RecorderCall.Text)"
    Say "  recording servers: $($list.Count)"
    $shown = 0
    foreach ($recorder in $list) {
        if ($shown -ge 2) { break }
        $shown++
        Say ''
        Say "  recording server $shown, all properties:"
        foreach ($key in @($recorder.Keys)) { if ([string]$key -ine 'relations') { Say "    $key = $(Format-Value $recorder[$key])" } }
        Say "    relations = $(ConvertTo-Line (Get-P $recorder 'relations') 600)"
        $address = Get-RecorderAddress $recorder
        if ($address) { Say "    -> address by the rule: $(Get-BaseUri $address)   (from $($address.Rule))" } else { Say '    -> the rule finds NO address for it' }
    }
    if ($list.Count -gt 2) {
        Say ''
        Say "  the other $($list.Count - 2), address only:"
        foreach ($recorder in @($list | Select-Object -Skip 2 -First 20)) {
            $address = Get-RecorderAddress $recorder
            $where = '(no address)'
            if ($address) { $where = Get-BaseUri $address }
            Say "    $(Get-Text $recorder 'name'): $where, enabled $(Test-Enabled $recorder)"
        }
    }
    $withAddress = @($list | Where-Object { Get-RecorderAddress $_ }).Count
    Set-Result 'recorders' "$($list.Count) recording server(s), $withAddress with an address"
}

$steps['inventory'] = {
    $notes = @()
    foreach ($resource in 'cameras', 'hardware') {
        try {
            $answer = Get-Rest $resource
            Say "  $($answer.Text)"
            if (Test-Ok $answer.Call) {
                if ($resource -eq 'cameras') { $script:CameraList = @($answer.Items) }
                Say "    count: $($answer.Items.Count)"
                $notes += "$($answer.Items.Count) $resource in $($answer.Call.Ms) ms ($([Math]::Round($answer.Call.Bytes / 1024)) kB)"
                if ($answer.Items.Count) {
                    Say "    first item, all properties:"
                    $item = $answer.Items[0]
                    foreach ($key in @($item.Keys)) { if ([string]$key -ine 'relations') { Say "      $key = $(Format-Value $item[$key])" } }
                    Say "      relations = $(ConvertTo-Line (Get-P $item 'relations') 800)"
                }
            } else { $notes += "$resource FAILED" }
        } catch { Say "  GET $resource failed: $($_.Exception.Message)"; $notes += "$resource FAILED" }
        Say ''
    }

    try {
        $answer = Get-Rest 'sites'
        Say "  $($answer.Text)"
        if ($answer.Items.Count) { Say '    first site, all properties:'; Write-Item $answer.Items[0] '      ' }
    } catch { Say "  GET sites failed: $($_.Exception.Message)" }
    Say ''

    try {
        $answer = Get-Rest 'licenseInformations'
        Say "  $($answer.Text)"
        $item = $null
        if ($answer.Items.Count) { $item = $answer.Items[0] } elseif (Test-Map (Get-P $answer.Json 'data')) { $item = Get-P $answer.Json 'data' }
        if ($item) {
            Say '    first item (licence codes are not shown; of nested values only the names):'
            Write-Item $item '      ' '(?i)slc|sku|code|key|serial|activation'
        }
    } catch { Say "  GET licenseInformations failed: $($_.Exception.Message)" }
    Say ''

    try {
        $recorder = Get-FirstRecorder
        $answer = Get-Rest "recordingServers/$($recorder.Id)/storages"
        Say "  $($answer.Text)   (recording server '$($recorder.Name)')"
        if (Test-Ok $answer.Call) {
            Say "    storages: $($answer.Items.Count)"
            if ($answer.Items.Count) {
                $storage = $answer.Items[0]
                Say '    first storage, all properties:'
                foreach ($key in @($storage.Keys)) { if ([string]$key -ine 'relations') { Say "      $key = $(Format-Value $storage[$key])" } }
                Say "      relations = $(ConvertTo-Line (Get-P $storage 'relations') 600)"
                $nested = @(@($storage.Keys) | Where-Object { [string]$_ -match '(?i)archive' })
                if ($nested.Count) { Say "    -> archive storages are NESTED in the storage: properties $($nested -join ', ')" }
                else { Say '    -> no property of the storage names archives: they are not nested' }
                $archives = Get-Rest "storages/$(Get-Text $storage 'id')/archiveStorages"
                Say "  $($archives.Text)"
                if (Test-Ok $archives.Call) {
                    Say "    archive storages as a child resource: $($archives.Items.Count)"
                    if ($archives.Items.Count) { Say '    first archive storage, all properties:'; Write-Item $archives.Items[0] '      ' }
                }
            }
        }
    } catch { Say "  The storages could not be read: $($_.Exception.Message)" }
    Set-Result 'inventory' ($notes -join '; ')
}

$steps['state-names'] = {
    $words = 'Communication', 'Recording', 'Motion', 'Storage', 'Disk', 'Archive', 'Failover'
    $notes = @()
    try {
        $groups = Get-Rest 'stateGroups'
        Say "  $($groups.Text)"
        if (Test-Ok $groups.Call) {
            Say "    state groups: $($groups.Items.Count)"
            $notes += "$($groups.Items.Count) state groups"
            if ($groups.Items.Count) { Say "    properties of a state group: $((@($groups.Items[0].Keys) | ForEach-Object { [string]$_ }) -join ', ')" }
            foreach ($group in @($groups.Items | Select-Object -First 200)) {
                $rest = @(@($group.Keys) | Where-Object { [string]$_ -notmatch '^(?i)(id|name|displayName|relations)$' } | ForEach-Object { "$_ = $(Format-Value $group[$_])" }) -join '; '
                Say "    $(Get-Text $group 'id')  $(Get-Text $group 'name')  | $(Get-Text $group 'displayName')  | $(Get-Short $rest 300)"
            }
        } else { $notes += 'stateGroups FAILED' }
    } catch { Say "  GET stateGroups failed: $($_.Exception.Message)"; $notes += 'stateGroups FAILED' }
    Say ''
    try {
        $types = Get-Rest 'eventTypes'
        Say "  $($types.Text)"
        if (Test-Ok $types.Call) {
            Say "    event types: $($types.Items.Count)"
            if ($types.Items.Count) { Say "    properties of an event type: $((@($types.Items[0].Keys) | ForEach-Object { [string]$_ }) -join ', ')" }
            $pattern = '(?i)' + ($words -join '|')
            $found = @($types.Items | Where-Object { ((Get-Text $_ 'name') + ' ' + (Get-Text $_ 'displayName')) -match $pattern })
            $notes += "$($types.Items.Count) event types, $($found.Count) about communication, recording, motion or storage"
            Say "    event types whose name contains one of: $($words -join ', ') ($($found.Count)):"
            foreach ($type in @($found | Select-Object -First 80)) {
                $rest = @(@($type.Keys) | Where-Object { [string]$_ -notmatch '^(?i)(id|name|displayName|relations|description)$' } | ForEach-Object { "$_ = $(Format-Value $type[$_])" }) -join '; '
                Say "    $(Get-Text $type 'id')  $(Get-Text $type 'name')  | $(Get-Text $type 'displayName')  | $(Get-Short $rest 300)"
            }
            if ($found.Count -gt 80) { Say "    ... and $($found.Count - 80) more" }
        } else { $notes += 'eventTypes FAILED' }
    } catch { Say "  GET eventTypes failed: $($_.Exception.Message)"; $notes += 'eventTypes FAILED' }
    Set-Result 'state-names' ($notes -join '; ')
}

# One call of RecorderStatusService2. With $Bearer the access token goes along in the Authorization header.
function Invoke-RecorderSoap($Address, [string]$Operation, [string]$Inner, [string]$Bearer = '') {
    # The address carries the name the recording server publishes; a name that does not resolve is replaced by the stand-in.
    $target = @{ Host = $Address.Connect; Port = $Address.Port; Tls = $Address.Tls }
    $url = (Get-BaseUri $target) + 'RecorderStatusService/RecorderStatusService2.asmx'
    $envelope = '<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><' + $Operation + ' xmlns="' + $StatusNs + '">' + $Inner + '</' + $Operation + '></soap:Body></soap:Envelope>'
    $headers = @{ SOAPAction = "`"$StatusNs/$Operation`"" }
    if ($Bearer) { $headers.Authorization = "Bearer $Bearer" }
    return (Invoke-Http 'POST' $url $headers $envelope 'text/xml; charset=utf-8' 10)
}

$steps['recorder-soap'] = {
    $recorder = Get-FirstRecorder
    $address = $recorder.Address
    Say "  recording server: '$($recorder.Name)' ($($recorder.Id))"
    Say "  address by the rule: $(Get-BaseUri $address)   (from $($address.Rule))"
    if ($address.Note) { Say "  NOTE: $($address.Note)" }
    $token = Get-Vms
    $tokenXml = '<token>' + (Get-XmlEscaped $token) + '</token>'

    Say ''
    $call = Invoke-RecorderSoap $address 'GetRecorderStatus' $tokenXml
    Say "  $(Get-CallText 'GetRecorderStatus, token in the body only' $call)"
    $bearer = ''
    $way = 'the token in the body only'
    if (-not (Test-Ok $call) -and -not $call.Error) {
        $fault = Get-SoapFault $call.Body
        if ($fault) { Say "    fault: $fault" }
        $again = Invoke-RecorderSoap $address 'GetRecorderStatus' $tokenXml (Get-Access)
        Say "  $(Get-CallText 'GetRecorderStatus, token in the body AND Authorization: Bearer <access token>' $again)"
        if (Test-Ok $again) { $call = $again; $bearer = Get-Access; $way = 'the token in the body plus an Authorization: Bearer header (the body alone was refused)' }
        else { $way = 'neither the body alone nor the added header' }
    }
    Say "  -> GetRecorderStatus works with: $way"
    if (-not (Test-Ok $call)) {
        Set-Result 'recorder-soap' "GetRecorderStatus FAILED at $(Get-BaseUri $address): $(Get-CallText '' $call)"
        Say '  The other calls are not tried.'
        return
    }
    Write-SoapReply $call.Body
    $state = ''
    try { $doc = ConvertFrom-XmlText $call.Body; $state = "$(Get-XmlText $doc 'AttachState') / $(Get-XmlText $doc 'ConnectionState')" } catch { }

    foreach ($operation in 'GetRecordingStorageStatus', 'GetArchiveStorageStatus') {
        Say ''
        $call = Invoke-RecorderSoap $address $operation $tokenXml $bearer
        Say "  $(Get-CallText $operation $call)"
        if (-not $call.Error -and $call.Body) { if (Test-Ok $call) { Write-SoapReply $call.Body } else { $fault = Get-SoapFault $call.Body; if ($fault) { Say "    fault: $fault" } } }
    }

    Say ''
    Say '  cameras of this recording server (at most 5):'
    $ids = @(Get-RecorderCameras $recorder.Id)
    Say "  -> $($ids.Count) camera id(s), found through: $($script:CameraSource)"
    $devices = 0
    if ($ids.Count) {
        $guids = '<deviceIds>' + ((@($ids) | ForEach-Object { "<guid>$(Get-XmlEscaped $_)</guid>" }) -join '') + '</deviceIds>'
        # The request of GetCurrentDeviceStatus is written like that of GetVideoDeviceStatistics.
        foreach ($operation in 'GetCurrentDeviceStatus', 'GetVideoDeviceStatistics') {
            Say ''
            $call = Invoke-RecorderSoap $address $operation ($tokenXml + $guids) $bearer
            Say "  $(Get-CallText "$operation for $($ids.Count) camera(s)" $call)"
            if (-not $call.Error -and $call.Body) { if (Test-Ok $call) { $devices++; Write-SoapReply $call.Body } else { $fault = Get-SoapFault $call.Body; if ($fault) { Say "    fault: $fault" } } }
        }
    } else { Say '  No camera id: GetCurrentDeviceStatus and GetVideoDeviceStatistics are not tried.' }
    Set-Result 'recorder-soap' "GetRecorderStatus ok ($state), accepted with $way; $devices of 2 device calls answered"
}

# ---------- the events WebSocket

$script:WsPending = $null
$script:WsBuffer = New-Object byte[] 65536
$script:WsSegment = New-Object 'System.ArraySegment[byte]' -ArgumentList (, $script:WsBuffer)
$script:WsMessage = New-Object System.IO.MemoryStream
$script:WsClosed = $false

# The next whole message as bytes, or null when the time is up or the server closed.
function Receive-Ws($Socket, [datetime]$Until) {
    while ($true) {
        if ($script:WsClosed) { return $null }
        if ($null -eq $script:WsPending) { $script:WsPending = $Socket.ReceiveAsync($script:WsSegment, [Threading.CancellationToken]::None) }
        $left = [int][Math]::Max(0, ($Until - [datetime]::UtcNow).TotalMilliseconds)
        if (-not $script:WsPending.Wait($left)) { return $null }
        $got = $script:WsPending.Result
        $script:WsPending = $null
        if ($got.MessageType -eq [Net.WebSockets.WebSocketMessageType]::Close) { $script:WsClosed = $true; return $null }
        $script:WsMessage.Write($script:WsBuffer, 0, $got.Count)
        if ($got.EndOfMessage) {
            $bytes = $script:WsMessage.ToArray()
            $script:WsMessage.SetLength(0)
            return , $bytes
        }
    }
}

function Send-Ws($Socket, [string]$Text) {
    $bytes = [Text.Encoding]::UTF8.GetBytes($Text)
    $segment = New-Object 'System.ArraySegment[byte]' -ArgumentList (, $bytes)
    if (-not $Socket.SendAsync($segment, [Net.WebSockets.WebSocketMessageType]::Text, $true, [Threading.CancellationToken]::None).Wait(5000)) { throw 'the message could not be sent within 5 s' }
}

$steps['events-ws'] = {
    $access = Get-Access
    $url = ($Server -replace '^http', 'ws') + '/api/ws/events/v1'
    $until = [datetime]::UtcNow.AddSeconds(30)
    $script:Pushed = 0
    $script:PushedEvents = 0
    $script:FirstPush = ''
    $socket = New-Object System.Net.WebSockets.ClientWebSocket
    $note = ''
    try {
        $socket.Options.SetRequestHeader('Authorization', "Bearer $access")
        if ($AcceptUntrustedCertificate -and $Core) { $socket.Options.RemoteCertificateValidationCallback = [ProbeTls1]::AcceptAny }
        $watch = [Diagnostics.Stopwatch]::StartNew()
        $connect = $socket.ConnectAsync([Uri]$url, [Threading.CancellationToken]::None)
        if (-not $connect.Wait(10000)) { throw "no connection to $url within 10 s" }
        Say "  connected to $url in $($watch.ElapsedMilliseconds) ms (Authorization: Bearer <access token>)"

        # A message that is not the reply to the command is an event that was pushed: counted, the first one kept.
        $count = {
            param($message)
            $script:Pushed++
            $events = Get-P $message 'events'
            if (Test-List $events) { $script:PushedEvents += @($events).Count }
            if (-not $script:FirstPush) { $script:FirstPush = ConvertTo-Line $message 600 }
        }
        $ask = {
            param([string]$json, [int]$id)
            Send-Ws $socket $json
            $sent = [Diagnostics.Stopwatch]::StartNew()
            while ($true) {
                $bytes = Receive-Ws $socket $until
                if ($null -eq $bytes) { if ($script:WsClosed) { throw 'the server closed the socket' } else { throw "no reply to command $id before the 30 s of this step were over" } }
                $text = [Text.Encoding]::UTF8.GetString($bytes)
                $message = $null
                try { $message = ConvertFrom-JsonText $text } catch { Say "    (a message that is not JSON, $($bytes.Length) bytes: $(Get-Short $text 200))"; continue }
                $reply = Get-P $message 'commandId'
                if ($null -ne $reply -and "$reply" -eq "$id") { return @{ Message = $message; Bytes = $bytes.Length; Ms = [int]$sent.ElapsedMilliseconds; Text = $text } }
                & $count $message
            }
        }

        $start = & $ask '{"command":"startSession","commandId":1,"sessionId":"","eventId":""}' 1
        Say "  startSession -> status $(Format-Value (Get-P $start.Message 'status')) in $($start.Ms) ms, $($start.Bytes) bytes: $(Get-Short $start.Text 300)"

        $filters = '[{"modifier":"include","resourceTypes":["cameras","hardware","recordingServers"],"sourceIds":["*"],"eventTypes":["*"]}]'
        $subscribe = & $ask ('{"command":"addSubscription","commandId":2,"filters":' + $filters + '}') 2
        Say "  addSubscription (cameras, hardware, recordingServers; all sources; all event types) -> status $(Format-Value (Get-P $subscribe.Message 'status')) in $($subscribe.Ms) ms, $($subscribe.Bytes) bytes: $(Get-Short $subscribe.Text 300)"

        $state = & $ask '{"command":"getState","commandId":3}' 3
        $states = @()
        $list = Get-P $state.Message 'states'
        if (Test-List $list) { $states = @($list) }
        Say "  getState -> status $(Format-Value (Get-P $state.Message 'status')) in $($state.Ms) ms, message size $($state.Bytes) bytes"
        Say "    properties of the reply: $((@($state.Message.Keys) | ForEach-Object { [string]$_ }) -join ', ')"
        Say "    states: $($states.Count)"
        if ($states.Count) {
            Say "    properties of a state: $((@($states[0].Keys) | ForEach-Object { [string]$_ }) -join ', ')"
            $byGroup = @{}
            $byPrefix = @{}
            foreach ($one in $states) {
                $group = Get-Text $one 'stategroupid'
                if (-not $group) { $group = '(none)' }
                $byGroup[$group] = 1 + [int]$byGroup[$group]
                $source = Get-Text $one 'source'
                $prefix = '(no source)'
                if ($source) { $prefix = ($source -split '/')[0] + '/' }
                $byPrefix[$prefix] = 1 + [int]$byPrefix[$prefix]
            }
            Say "    distinct stategroupid values ($($byGroup.Count)):"
            foreach ($key in @($byGroup.Keys | Sort-Object)) { Say "      $key  x $($byGroup[$key])" }
            Say '    sources by kind:'
            foreach ($key in @($byPrefix.Keys | Sort-Object)) { Say "      $key  x $($byPrefix[$key])" }
            Say '    the first 3 states:'
            foreach ($one in @($states | Select-Object -First 3)) { Say "      $(ConvertTo-Line $one 500)" }
        } else { Say "    the reply: $(Get-Short $state.Text 400)" }

        $listen = [datetime]::UtcNow.AddSeconds(10)
        if ($listen -gt $until) { $listen = $until }
        $seconds = [Math]::Round(($listen - [datetime]::UtcNow).TotalSeconds)
        while ($true) {
            $bytes = Receive-Ws $socket $listen
            if ($null -eq $bytes) { break }
            try { & $count (ConvertFrom-JsonText ([Text.Encoding]::UTF8.GetString($bytes))) } catch { $script:Pushed++ }
        }
        Say "  listened $seconds s more: $($script:Pushed) message(s) pushed since startSession, $($script:PushedEvents) event(s) in them"
        if ($script:FirstPush) { Say "    the first pushed message: $($script:FirstPush)" }
        if ($script:WsClosed) { Say '    (the server closed the socket while listening)' }
        $note = "getState: $($states.Count) state(s) in $($state.Bytes) bytes; $($script:PushedEvents) event(s) pushed in $seconds s"
    } finally {
        try {
            if ($socket.State -eq [Net.WebSockets.WebSocketState]::Open) {
                if ($socket.CloseOutputAsync([Net.WebSockets.WebSocketCloseStatus]::NormalClosure, 'done', [Threading.CancellationToken]::None).Wait(3000)) { Say '  closed cleanly' } else { $socket.Abort() }
            }
        } catch { }
        $socket.Dispose()
    }
    Set-Result 'events-ws' $note
}

$steps['alarms'] = {
    $notes = @()
    foreach ($path in 'alarmStatistics?include=byState', 'alarmStates') {
        $answer = Get-Rest $path 60
        Say "  $($answer.Text)"
        if (Test-Ok $answer.Call) { Say "    $(Get-Short $answer.Call.Body 900)"; $notes += "$($path.Split('?')[0]) ok" }
        else { $notes += "$($path.Split('?')[0]) FAILED ($($answer.Call.Status))" }
    }
    Set-Result 'alarms' ($notes -join '; ')
}

# ---------- the image server: the protocol of the live video (AGENTS.md 6.12)

function Get-BigEndian([byte[]]$Bytes, [int]$Offset, [int]$Count) {
    [uint64]$value = 0
    for ($i = 0; $i -lt $Count; $i++) { $value = ($value * 256) + $Bytes[$Offset + $i] }
    return $value
}

function Get-Hex([byte[]]$Bytes, [int]$Max) {
    $take = [Math]::Min($Max, $Bytes.Length)
    $text = (@($Bytes[0..($take - 1)]) | ForEach-Object { $_.ToString('X2') }) -join ' '
    if ($Bytes.Length -gt $Max) { $text += ' ...' }
    return $text
}

function Get-Time([uint64]$Milliseconds) {
    if ($Milliseconds -eq 0) { return '0' }
    try { return "$Milliseconds (" + ([datetime]'1970-01-01T00:00:00Z').ToUniversalTime().AddMilliseconds([double]$Milliseconds).ToString('yyyy-MM-dd HH:mm:ss.fff', $Inv) + ' UTC)' } catch { return "$Milliseconds" }
}

function Get-MethodCall([int]$Id, [string]$Method, [string]$Body) {
    return '<?xml version="1.0" encoding="utf-8"?><methodcall><requestid>' + $Id + '</requestid><methodname>' + $Method + '</methodname>' + $Body + "</methodcall>`r`n`r`n"
}

# Connects with a token and, unless -ConnectOnly, reads the live stream for $Seconds. Says what arrives; answers the totals.
function Invoke-ImageProbe($Address, [string]$Camera, [string]$Token, [string]$TokenName, [int]$Seconds = 6, [switch]$ConnectOnly) {
    $result = @{ Connected = ''; Reason = ''; Frames = 0; Key = 0; Bytes = 0; Jpeg = 0; Raw = 0; Other = 0; Status = 0; Codecs = @{}; Failed = '' }
    $scheme = 'tcp'
    if ($Address.Tls) { $scheme = 'tls' }
    Say "  ${scheme}://$($Address.Connect):$($Address.Port), camera $Camera, connectiontoken = the $TokenName"
    $client = New-Object System.Net.Sockets.TcpClient
    $stream = $null
    try {
        $watch = [Diagnostics.Stopwatch]::StartNew()
        try {
            if (-not $client.ConnectAsync([string]$Address.Connect, [int]$Address.Port).Wait(5000)) { throw "no TCP connection within 5 s" }
        } catch { throw "Cannot reach $($Address.Connect):$($Address.Port): $((Get-Inner $_.Exception).Message)" }
        $client.NoDelay = $true
        $client.ReceiveTimeout = 10000
        $client.SendTimeout = 10000
        $stream = $client.GetStream()
        if ($Address.Tls) {
            if ($AcceptUntrustedCertificate) { $secure = New-Object System.Net.Security.SslStream($stream, $false, [ProbeTls1]::AcceptAny) }
            else { $secure = New-Object System.Net.Security.SslStream($stream, $false) }
            try { $secure.AuthenticateAsClient([string]$Address.Host, $null, [Security.Authentication.SslProtocols]::Tls12, $false) }
            catch { throw "The TLS handshake with $($Address.Host) failed: $((Get-Inner $_.Exception).Message)" }
            $stream = $secure
            Say "    TLS: $($secure.SslProtocol), certificate subject: $($secure.RemoteCertificate.Subject)"
        }
        Say "    connected in $($watch.ElapsedMilliseconds) ms"
        $reader = New-Object ProbeReader1($stream)
        $send = {
            param([string]$xml)
            $bytes = [Text.Encoding]::ASCII.GetBytes($xml)
            $stream.Write($bytes, 0, $bytes.Length)
            $stream.Flush()
        }

        $escaped = $Token.Replace('&', '&amp;').Replace('<', '&lt;').Replace('>', '&gt;').Replace('"', '&quot;')
        & $send (Get-MethodCall 0 'connect' ("<username>a</username><password>a</password><cameraid>$Camera</cameraid><alwaysstdjpeg>no</alwaysstdjpeg><connectparam>id=$Camera&amp;connectiontoken=$escaped</connectparam>"))
        $reply = $reader.ReadHeader([datetime]::UtcNow.AddSeconds(10), 262144)
        if ($null -eq $reply) {
            $result.Failed = "no reply to connect within 10 s (socket closed: $($reader.Closed), $($reader.Total) bytes came)"
            Say "    $($result.Failed)"
            return $result
        }
        Say "    connect reply ($($reply.Length) chars): $(Get-Short $reply 700)"
        if ($reply -match '(?is)<connected>\s*(.*?)\s*</connected>') { $result.Connected = $Matches[1].ToLower() }
        if ($reply -match '(?is)<errorreason>\s*(.*?)\s*</errorreason>') { $result.Reason = $Matches[1] }
        Say "    -> connected: '$($result.Connected)'  errorreason: '$($result.Reason)'"
        if ($ConnectOnly -or $result.Connected -ne 'yes') { return $result }

        & $send (Get-MethodCall 1 'live' '<compressionrate>100</compressionrate><sendinitialimage>yes</sendinitialimage><attributes framerate="full" motiononly="no"/>')
        Say "    live requested (native video: compressionrate 100, alwaysstdjpeg no); reading for $Seconds s"
        $until = [datetime]::UtcNow.AddSeconds($Seconds)
        $live = [Diagnostics.Stopwatch]::StartNew()
        $responses = 0
        $firstImage = -1
        $statusItems = @{}
        while ([datetime]::UtcNow -lt $until) {
            $header = $reader.ReadHeader($until, 262144)
            if ($null -eq $header) { break }
            $text = $header.Trim()
            if (-not $text) { continue }
            if ($text.StartsWith('<')) {
                $result.Status++
                foreach ($item in [regex]::Matches($text, '(?i)<statusitem\b[^>]*>')) {
                    $key = Get-Short $item.Value 120
                    $statusItems[$key] = 1 + [int]$statusItems[$key]
                }
                if ($result.Status -le 4) { Say ("    [{0,5} ms] XML: {1}" -f $live.ElapsedMilliseconds, (Get-Short $text 500)) }
                continue
            }
            if (-not $text.StartsWith('I')) {
                $result.Other++
                if ($result.Other -le 3) { Say ("    [{0,5} ms] something else: {1}" -f $live.ElapsedMilliseconds, (Get-Short $text 200)) }
                continue
            }
            $responses++
            $length = 0
            foreach ($line in ($text -split "`r?`n")) { if ($line -match '^(?i)\s*content-length\s*:\s*(\d+)') { $length = [int]$Matches[1] } }
            $show = $responses -le 8
            if ($show) {
                Say ("    [{0,5} ms] response {1}:" -f $live.ElapsedMilliseconds, $responses)
                foreach ($line in ($text -split "`r?`n")) { if ($line.Trim()) { Say "        $($line.Trim())" } }
            }
            if ($length -le 0) { if ($show) { Say '        (no body)' }; continue }
            if ($length -gt 67108864) { Say "    a body of $length bytes is not believed: stopped reading"; break }
            $body = $reader.ReadBytes($length, $until.AddSeconds(3))
            if ($null -eq $body) { Say "    the body of response $responses ($length bytes) did not arrive whole before the time was up"; break }
            $result.Frames++
            $result.Bytes += $length
            if ($firstImage -lt 0) { $firstImage = $live.ElapsedMilliseconds }
            $kind = 'unknown'
            if ($length -ge 2 -and $body[0] -eq 0xFF -and $body[1] -eq 0xD8) {
                $kind = 'JPEG'
                $result.Jpeg++
                $result.Key++
            } elseif ($length -ge 32 -and $body[0] -eq 0x00 -and $body[1] -eq 0x10) {
                $codec = [int](Get-BigEndian $body 6 2)
                $flags = [int](Get-BigEndian $body 10 2)
                $name = 'codec 0x' + $codec.ToString('X4')
                if ($codec -eq 0x000A) { $name += ' (H.264)' } elseif ($codec -eq 0x000E) { $name += ' (H.265)' } elseif ($codec -eq 0x0001) { $name += ' (JPEG)' }
                $kind = "raw video, $name"
                $result.Raw++
                if ($flags -band 1) { $result.Key++ }
                $result.Codecs[$name] = 1 + [int]$result.Codecs[$name]
                if ($show) {
                    Say ("        GenericByteData: type 0x0010, length {0}, codec 0x{1:X4}, sequence {2}, flags 0x{3:X4} (key frame: {4}), reserved 0x{5:X8}" -f (Get-BigEndian $body 2 4), $codec, (Get-BigEndian $body 8 2), $flags, [bool]($flags -band 1), (Get-BigEndian $body 28 4))
                    Say "        sync time {$(Get-Time (Get-BigEndian $body 12 8))}, picture time {$(Get-Time (Get-BigEndian $body 20 8))}"
                }
            } else {
                $name = 'body starting ' + $body[0].ToString('X2') + ' ' + $(if ($length -ge 2) { $body[1].ToString('X2') } else { '' })
                $result.Codecs[$name] = 1 + [int]$result.Codecs[$name]
            }
            if ($show) { Say "        body $length bytes ($kind): $(Get-Hex $body 48)" }
        }
        if ($responses -gt 8) { Say "    ... $($responses - 8) more responses, not shown" }
        if ($statusItems.Count) {
            Say '    livepackage status items:'
            foreach ($key in @($statusItems.Keys | Sort-Object)) { Say "      $key  x $($statusItems[$key])" }
        }
        $codecs = (@($result.Codecs.Keys | Sort-Object) | ForEach-Object { "$_ x $($result.Codecs[$_])" }) -join ', '
        if (-not $codecs) { $codecs = 'none' }
        Say ("    totals after {0:N1} s: {1} response(s), {2} frame(s) with a body ({3} key frames), {4} bytes, {5} JPEG, {6} raw video, {7} XML block(s); codecs: {8}; first image after {9} ms; socket closed by the server: {10}" -f $live.Elapsed.TotalSeconds, $responses, $result.Frames, $result.Key, $result.Bytes, $result.Jpeg, $result.Raw, $result.Status, $codecs, $firstImage, $reader.Closed)
        return $result
    } catch {
        $result.Failed = Get-Short (Get-Inner $_.Exception).Message 300
        Say "    FAILED: $($result.Failed)"
        return $result
    } finally {
        if ($stream) { try { $stream.Dispose() } catch { } }
        try { $client.Close() } catch { }
        Say '    socket closed'
    }
}

function Get-ProbeText($Result) {
    if ($Result.Failed) { return "FAILED: $($Result.Failed)" }
    if ($Result.Connected -ne 'yes') { return "connect refused ('$($Result.Connected)' $($Result.Reason))" }
    if (-not $Result.Frames) { return "connected, but no image in the time ($($Result.Status) status block(s))" }
    $codecs = (@($Result.Codecs.Keys | Sort-Object)) -join ', '
    if ($Result.Jpeg -and -not $Result.Raw) { return "$($Result.Frames) frame(s), all JPEG" }
    return "$($Result.Frames) frame(s), $($Result.Key) key, $($Result.Jpeg) JPEG, $codecs"
}

$steps['imageserver'] = {
    $recorder = $null
    $camera = $CameraId.Trim()
    if ($camera) {
        Say "  camera given with -CameraId: $camera. Looking for its recording server:"
        try { $recorder = Find-RecorderOfCamera $camera } catch { Say "  $($_.Exception.Message)" }
        if (-not $recorder) { Say '  -> not found through relations.parent: the first enabled recording server is used instead' }
        else { Say "  -> it is on '$($recorder.Name)'" }
    }
    if (-not $recorder) { $recorder = Get-FirstRecorder }
    if (-not $camera) {
        Say "  no -CameraId: taking the first enabled camera of '$($recorder.Name)'"
        $ids = @(Get-RecorderCameras $recorder.Id)
        if (-not $ids.Count) { throw 'No enabled camera was found. Give one with -CameraId.' }
        $camera = $ids[0]
        Say "  -> camera $camera (found through: $($script:CameraSource))"
    }
    $address = $recorder.Address
    Say "  recording server '$($recorder.Name)': $(Get-BaseUri $address)   (from $($address.Rule))"
    if ($address.Note) { Say "  NOTE: $($address.Note)" }
    $token = Get-Vms

    Say ''
    Say '  1. connect and live with the token of the SOAP Login:'
    $main = Invoke-ImageProbe $address $camera $token 'token of the SOAP Login' 6
    $notes = @("live: $(Get-ProbeText $main)")

    Say ''
    Say '  2. connect only, with the OAuth access token as connectiontoken:'
    $oauth = Invoke-ImageProbe $address $camera (Get-Access) 'OAuth access token' 0 -ConnectOnly
    if ($oauth.Failed) { Say "  -> not answered: $($oauth.Failed)"; $notes += 'OAuth token as connectiontoken: no answer' }
    else { Say "  -> with the OAuth access token, connected is '$($oauth.Connected)'"; $notes += "OAuth token as connectiontoken: connected '$($oauth.Connected)'" }

    $masked = $MaskedCameraId.Trim()
    if ($masked) {
        Say ''
        Say "  3. the camera with a privacy mask (-MaskedCameraId $masked), same request (native video asked for):"
        $maskedRecorder = $null
        try { $maskedRecorder = Find-RecorderOfCamera $masked } catch { Say "  $($_.Exception.Message)" }
        if (-not $maskedRecorder) { $maskedRecorder = $recorder; Say "  its recording server was not found through relations.parent: '$($recorder.Name)' is asked" }
        $probe = Invoke-ImageProbe $maskedRecorder.Address $masked $token 'token of the SOAP Login' 6
        if ($probe.Failed) { $verdict = "nothing could be read ($($probe.Failed))" }
        elseif ($probe.Connected -ne 'yes') { $verdict = "the recording server refused the camera (connected '$($probe.Connected)', reason '$($probe.Reason)')" }
        elseif (-not $probe.Frames) { $verdict = 'connected, but NO image arrived in 6 s' }
        elseif ($probe.Raw -and -not $probe.Jpeg) { $verdict = "RAW VIDEO arrived ($((@($probe.Codecs.Keys)) -join ', ')): the camera's own stream, which cannot carry a mask that the recording server adds" }
        elseif ($probe.Jpeg -and -not $probe.Raw) {
            if ($probe.Frames -le 2) { $verdict = "only $($probe.Jpeg) JPEG image(s) arrived although native video was asked for: this looks like a DUMMY or substituted image" }
            else { $verdict = "JPEG images arrived ($($probe.Jpeg)) although native video was asked for: the recording server transcodes this camera (the mask may be burnt in)" }
        }
        else { $verdict = "a mix arrived: $($probe.Jpeg) JPEG and $($probe.Raw) raw video frames" }
        Say "  -> for the masked camera: $verdict"
        Say "     (compare with the camera above: $(Get-ProbeText $main))"
        $notes += "masked camera: $verdict"
    } else {
        Say ''
        Say '  3. no -MaskedCameraId given: what a camera with a privacy mask sends was not looked at.'
    }
    Set-Result 'imageserver' ($notes -join '; ')
}

# ---------- run

$started = Get-Date
Write-Host "probe.ps1 $ScriptVersion against $Server (only reads). Steps: $((@($StepNames | Where-Object { $Skip -notcontains $_ })) -join ', ')"
$version = 'unknown'
$siteName = ''
try {
    $sites = Get-Rest 'sites' 30
    if ($sites.Items.Count) { $version = Get-Text $sites.Items[0] 'version'; $siteName = Get-Text $sites.Items[0] 'name' }
    elseif (-not (Test-Ok $sites.Call)) { $version = "unknown ($($sites.Text))" }
} catch { $version = "unknown ($(Get-Short $_.Exception.Message 200))" }

Say "OpenXClient probe, script version $ScriptVersion"
Say "Date:            $($started.ToString('yyyy-MM-dd HH:mm:ss zzz', $Inv))"
Say "Server:          $Server"
Say "Server version:  $version   site: $siteName"
Say "Signed in as:    $($Credential.UserName)"
Say "PowerShell:      $($PSVersionTable.PSVersion) on $([Environment]::OSVersion.VersionString)"
Say "Untrusted certificates accepted: $([bool]$AcceptUntrustedCertificate)"
Say "Skipped:         $(if ($Skip.Count) { $Skip -join ', ' } else { 'nothing' })"
Say 'Tokens and passwords are not in this file: they are written as <token, N chars>.'

$path = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
try {
    foreach ($name in $StepNames) { Invoke-Step $name $steps[$name] }
} finally {
    Say ''
    Say ('=' * 78)
    Say 'SUMMARY'
    Say ('=' * 78)
    foreach ($name in $StepNames) { Say ("  {0,-14} {1}" -f $name, $(if ($script:Results.ContainsKey($name)) { $script:Results[$name] } else { 'not run' })) }
    Say ''
    Say 'WHAT THIS DECIDES'
    Say '  token          Whether the service can get the token for the recording servers with its own login (SOAP Login'
    Say '                 with the OAuth token), how long it lives, and whether a renewal changes it: when OpenXClient renews,'
    Say '                 and whether open video connections must be told a new token.'
    Say '  recorders      The real property names of a recording server and which address is filled in: whether the rule'
    Say '                 activeWebServerUri, webServerUri, hostName:7563 holds, and whether recording servers encrypt (https).'
    Say '  inventory      How a camera is linked to its hardware and its recording server, and what reading all cameras and'
    Say '                 hardware costs: how the status page builds its tree and how often it may read it. Also what sites,'
    Say '                 licence information and storages offer for that page.'
    Say '  state-names    Which state groups and event types tell about communication, recording, motion and storage: the'
    Say '                 names the status page maps to "camera not reachable", "not recording", "storage full".'
    Say '  recorder-soap  Whether a recording server accepts the token in the body alone or wants a header, and what the'
    Say '                 status, storage and device calls really return: the source of recorder state, disk space and'
    Say '                 per-camera figures.'
    Say '  events-ws      Whether one getState gives the current state of every camera, hardware and recording server, how'
    Say '                 big that answer is, and how many events are pushed: whether the status page can follow the system'
    Say '                 without polling.'
    Say '  alarms         Whether alarm counts are to be had with one cheap request.'
    Say '  imageserver    What live video arrives as (codec, key frames, bit rate, JPEG or raw), whether TLS is used, whether'
    Say '                 the OAuth token alone would do as connectiontoken (then the SOAP Login is not needed), and what a'
    Say '                 camera with a privacy mask sends: whether OpenXClient may relay raw video at all.'
    Say ''
    Say "Finished $((Get-Date).ToString('yyyy-MM-dd HH:mm:ss', $Inv)), after $([int]((Get-Date) - $started).TotalSeconds) s."
    $lines = @($script:Report | ForEach-Object { Protect-Text $_ })
    try {
        [IO.File]::WriteAllLines($path, [string[]]$lines, (New-Object System.Text.UTF8Encoding($true)))
        $written = $true
    } catch {
        $written = $false
        Write-Warning "The report could not be written to $path : $($_.Exception.Message)"
    }
    $script:Http.Dispose()
}

Write-Host ''
Write-Host "Server version: $(Protect-Text $version)"
foreach ($name in $StepNames) { Write-Host ("  {0,-14} {1}" -f $name, $(if ($script:Results.ContainsKey($name)) { $script:Results[$name] } else { 'not run' })) }
Write-Host ''
if ($written) { Write-Host "The report is in $path ($($script:Report.Count) lines). It holds no token and no password." }
if (-not $script:Access) { exit 1 }
exit 0
