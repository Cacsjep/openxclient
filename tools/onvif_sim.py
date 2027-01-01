"""ONVIF test device with metadata streams only: no video (unless --video), no audio, no inputs. It answers the ONVIF calls a
video system makes when it adds a device (device, media and event service over HTTP) and serves each metadata
stream over RTSP: an ONVIF MetadataStream with one box that moves, five times a second. It checks no login,
says every call it gets and never the login that came with one. Touches no Milestone.
With --video every stream names a video source too (H.264, 640 x 360) of which no picture is ever sent: for a
video system that takes no device without one. --audio does the same with a microphone (G.711) of which no sound is
sent, --io names one relay output and one digital input, as an intercom or an I/O module has them. A second device
beside a first needs ports and a MAC address of its own. --media2 offers the Media 2 service too, with the metadata
alone in its profiles.

    python tools\\onvif_sim.py [--host 127.0.0.1] [--port 8899] [--rtsp 8554] [--channels 1] [--video] [--audio] [--io] [--media2] [--mac 02:00:00:4f:58:43]
"""
import argparse, math, os, re, socket, socketserver, struct, threading, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

args = argparse.ArgumentParser()
args.add_argument('--host', default='127.0.0.1')
args.add_argument('--port', type=int, default=8899)
args.add_argument('--rtsp', type=int, default=8554)
args.add_argument('--channels', type=int, default=1)
args.add_argument('--video', action='store_true')
args.add_argument('--audio', action='store_true')
args.add_argument('--io', action='store_true')
args.add_argument('--media2', action='store_true')
args.add_argument('--mac', default='02:00:00:4f:58:43')      # locally administered, invented
args = args.parse_args()
N = max(1, min(args.channels, 64))
MAC = args.mac
KINDS = ['Human', 'Vehicle', 'Animal', 'Face']
start = time.time()

def say(*a): print(time.strftime('%H:%M:%S'), *a, flush=True)
def now(plus=0): return time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime(time.time() + plus))

NS = ('xmlns:s="http://www.w3.org/2003/05/soap-envelope" xmlns:tt="http://www.onvif.org/ver10/schema" '
      'xmlns:tds="http://www.onvif.org/ver10/device/wsdl" xmlns:trt="http://www.onvif.org/ver10/media/wsdl" '
      'xmlns:tev="http://www.onvif.org/ver10/events/wsdl" xmlns:wsnt="http://docs.oasis-open.org/wsn/b-2" '
      'xmlns:wstop="http://docs.oasis-open.org/wsn/t-1" xmlns:wsa="http://www.w3.org/2005/08/addressing" '
      'xmlns:ter="http://www.onvif.org/ver10/error" xmlns:tmd="http://www.onvif.org/ver10/deviceIO/wsdl" xmlns:tns1="http://www.onvif.org/ver10/topics" '
      'xmlns:tr2="http://www.onvif.org/ver20/media/wsdl"')

def envelope(body): return f'<?xml version="1.0" encoding="UTF-8"?><s:Envelope {NS}><s:Body>{body}</s:Body></s:Envelope>'

def fault(action):
    return envelope('<s:Fault><s:Code><s:Value>s:Receiver</s:Value><s:Subcode><s:Value>ter:ActionNotSupported</s:Value></s:Subcode></s:Code>'
                    f'<s:Reason><s:Text xml:lang="en">{action} is not supported</s:Text></s:Reason></s:Fault>')

def metadata_configuration(n, tag):
    return (f'<{tag} token="metadata{n}"><tt:Name>Metadata {n}</tt:Name><tt:UseCount>1</tt:UseCount><tt:Analytics>true</tt:Analytics>'
            f'{MULTICAST}</{tag}>')

SIZE = '<tt:Width>640</tt:Width><tt:Height>360</tt:Height>'
MULTICAST = ('<tt:Multicast><tt:Address><tt:Type>IPv4</tt:Type><tt:IPv4Address>0.0.0.0</tt:IPv4Address></tt:Address><tt:Port>0</tt:Port>'
             '<tt:TTL>1</tt:TTL><tt:AutoStart>false</tt:AutoStart></tt:Multicast><tt:SessionTimeout>PT60S</tt:SessionTimeout>')

def video_source_configuration(n, tag):
    return (f'<{tag} token="videosource{n}"><tt:Name>Video source {n}</tt:Name><tt:UseCount>1</tt:UseCount><tt:SourceToken>video{n}</tt:SourceToken>'
            f'<tt:Bounds x="0" y="0" width="640" height="360"/></{tag}>')

def video_encoder_configuration(n, tag):
    return (f'<{tag} token="videoencoder{n}"><tt:Name>Video encoder {n}</tt:Name><tt:UseCount>1</tt:UseCount><tt:Encoding>H264</tt:Encoding>'
            f'<tt:Resolution>{SIZE}</tt:Resolution><tt:Quality>5</tt:Quality>'
            '<tt:RateControl><tt:FrameRateLimit>5</tt:FrameRateLimit><tt:EncodingInterval>1</tt:EncodingInterval><tt:BitrateLimit>512</tt:BitrateLimit></tt:RateControl>'
            f'<tt:H264><tt:GovLength>5</tt:GovLength><tt:H264Profile>Baseline</tt:H264Profile></tt:H264>{MULTICAST}</{tag}>')

def audio_source_configuration(n, tag):
    return f'<{tag} token="audiosource{n}"><tt:Name>Audio source {n}</tt:Name><tt:UseCount>1</tt:UseCount><tt:SourceToken>audio{n}</tt:SourceToken></{tag}>'

def audio_encoder_configuration(n, tag):
    return (f'<{tag} token="audioencoder{n}"><tt:Name>Audio encoder {n}</tt:Name><tt:UseCount>1</tt:UseCount><tt:Encoding>G711</tt:Encoding>'
            f'<tt:Bitrate>64</tt:Bitrate><tt:SampleRate>8</tt:SampleRate>{MULTICAST}</{tag}>')

def profile(n, tag):
    video = video_source_configuration(n, 'tt:VideoSourceConfiguration') if args.video else ''
    audio = audio_source_configuration(n, 'tt:AudioSourceConfiguration') if args.audio else ''
    video_encoder = video_encoder_configuration(n, 'tt:VideoEncoderConfiguration') if args.video else ''
    audio_encoder = audio_encoder_configuration(n, 'tt:AudioEncoderConfiguration') if args.audio else ''
    return f'<{tag} token="profile{n}" fixed="true"><tt:Name>Metadata {n}</tt:Name>{video}{audio}{video_encoder}{audio_encoder}{metadata_configuration(n, "tt:MetadataConfiguration")}</{tag}>'

def number(text, default=1):
    found = re.search(r'(?:profile|metadata|videosource|videoencoder|video|audiosource|audioencoder|audio)(\d+)', text)
    n = int(found.group(1)) if found else default
    return n if 1 <= n <= N else default

def device(action, text, at):
    if action == 'GetSystemDateAndTime':
        t = time.gmtime()
        return ('<tds:GetSystemDateAndTimeResponse><tds:SystemDateAndTime><tt:DateTimeType>NTP</tt:DateTimeType><tt:DaylightSavings>false</tt:DaylightSavings>'
                '<tt:TimeZone><tt:TZ>UTC0</tt:TZ></tt:TimeZone><tt:UTCDateTime>'
                f'<tt:Time><tt:Hour>{t.tm_hour}</tt:Hour><tt:Minute>{t.tm_min}</tt:Minute><tt:Second>{t.tm_sec}</tt:Second></tt:Time>'
                f'<tt:Date><tt:Year>{t.tm_year}</tt:Year><tt:Month>{t.tm_mon}</tt:Month><tt:Day>{t.tm_mday}</tt:Day></tt:Date>'
                '</tt:UTCDateTime></tds:SystemDateAndTime></tds:GetSystemDateAndTimeResponse>')
    if action == 'GetDeviceInformation':
        return ('<tds:GetDeviceInformationResponse><tds:Manufacturer>OpenXClient</tds:Manufacturer><tds:Model>Metadata test device</tds:Model>'
                '<tds:FirmwareVersion>1.0</tds:FirmwareVersion><tds:SerialNumber>OXC-SIM-1</tds:SerialNumber><tds:HardwareId>onvif-sim</tds:HardwareId></tds:GetDeviceInformationResponse>')
    if action == 'GetCapabilities':
        return ('<tds:GetCapabilitiesResponse><tds:Capabilities>'
                f'<tt:Device><tt:XAddr>{at}/onvif/device_service</tt:XAddr>'
                '<tt:Network><tt:IPFilter>false</tt:IPFilter><tt:ZeroConfiguration>false</tt:ZeroConfiguration><tt:IPVersion6>false</tt:IPVersion6><tt:DynDNS>false</tt:DynDNS></tt:Network>'
                '<tt:System><tt:DiscoveryResolve>false</tt:DiscoveryResolve><tt:DiscoveryBye>false</tt:DiscoveryBye><tt:RemoteDiscovery>false</tt:RemoteDiscovery>'
                '<tt:SystemBackup>false</tt:SystemBackup><tt:SystemLogging>false</tt:SystemLogging><tt:FirmwareUpgrade>false</tt:FirmwareUpgrade>'
                '<tt:SupportedVersions><tt:Major>2</tt:Major><tt:Minor>60</tt:Minor></tt:SupportedVersions></tt:System>'
                f'<tt:IO><tt:InputConnectors>{int(args.io)}</tt:InputConnectors><tt:RelayOutputs>{int(args.io)}</tt:RelayOutputs></tt:IO>'
                '<tt:Security><tt:TLS1.1>false</tt:TLS1.1><tt:TLS1.2>false</tt:TLS1.2><tt:OnboardKeyGeneration>false</tt:OnboardKeyGeneration><tt:AccessPolicyConfig>false</tt:AccessPolicyConfig>'
                '<tt:X.509Token>false</tt:X.509Token><tt:SAMLToken>false</tt:SAMLToken><tt:KerberosToken>false</tt:KerberosToken><tt:RELToken>false</tt:RELToken></tt:Security></tt:Device>'
                f'<tt:Events><tt:XAddr>{at}/onvif/event_service</tt:XAddr><tt:WSSubscriptionPolicySupport>false</tt:WSSubscriptionPolicySupport>'
                '<tt:WSPullPointSupport>true</tt:WSPullPointSupport><tt:WSPausableSubscriptionManagerInterfaceSupport>false</tt:WSPausableSubscriptionManagerInterfaceSupport></tt:Events>'
                f'<tt:Media><tt:XAddr>{at}/onvif/media_service</tt:XAddr><tt:StreamingCapabilities><tt:RTPMulticast>false</tt:RTPMulticast>'
                '<tt:RTP_TCP>true</tt:RTP_TCP><tt:RTP_RTSP_TCP>true</tt:RTP_RTSP_TCP></tt:StreamingCapabilities></tt:Media>'
                + (f'<tt:Extension><tt:DeviceIO><tt:XAddr>{at}/onvif/deviceio_service</tt:XAddr><tt:VideoSources>0</tt:VideoSources><tt:VideoOutputs>0</tt:VideoOutputs>'
                   '<tt:AudioSources>0</tt:AudioSources><tt:AudioOutputs>0</tt:AudioOutputs><tt:RelayOutputs>1</tt:RelayOutputs></tt:DeviceIO></tt:Extension>' if args.io else '') +
                '</tds:Capabilities></tds:GetCapabilitiesResponse>')
    if action == 'GetServices':
        one = lambda ns, path, ver='ver10': f'<tds:Service><tds:Namespace>http://www.onvif.org/{ver}/{ns}/wsdl</tds:Namespace><tds:XAddr>{at}/onvif/{path}</tds:XAddr><tds:Version><tt:Major>2</tt:Major><tt:Minor>60</tt:Minor></tds:Version></tds:Service>'
        return f'<tds:GetServicesResponse>{one("device", "device_service")}{one("media", "media_service")}{one("events", "event_service")}{one("deviceIO", "deviceio_service") if args.io else ""}{one("media", "media2_service", "ver20") if args.media2 else ""}</tds:GetServicesResponse>'
    if action == 'GetServiceCapabilities':
        return ('<tds:GetServiceCapabilitiesResponse><tds:Capabilities><tds:Network/><tds:Security UsernameToken="true" HttpDigest="true"/><tds:System/></tds:Capabilities></tds:GetServiceCapabilitiesResponse>')
    if action == 'GetNetworkInterfaces':
        return (f'<tds:GetNetworkInterfacesResponse><tds:NetworkInterfaces token="eth0"><tt:Enabled>true</tt:Enabled><tt:Info><tt:Name>eth0</tt:Name>'
                f'<tt:HwAddress>{MAC}</tt:HwAddress><tt:MTU>1500</tt:MTU></tt:Info></tds:NetworkInterfaces></tds:GetNetworkInterfacesResponse>')
    if args.io and action == 'GetRelayOutputs':
        return f'<tds:GetRelayOutputsResponse>{RELAY.format("tds")}</tds:GetRelayOutputsResponse>'
    if args.io and action in ('SetRelayOutputState', 'SetRelayOutputSettings'):
        return f'<tds:{action}Response/>'
    if action == 'GetHostname':
        return '<tds:GetHostnameResponse><tds:HostnameInformation><tt:FromDHCP>false</tt:FromDHCP><tt:Name>onvif-sim</tt:Name></tds:HostnameInformation></tds:GetHostnameResponse>'
    if action == 'GetScopes':
        scope = lambda item: f'<tds:Scopes><tt:ScopeDef>Fixed</tt:ScopeDef><tt:ScopeItem>onvif://www.onvif.org/{item}</tt:ScopeItem></tds:Scopes>'
        return f'<tds:GetScopesResponse>{scope("name/OpenXClient-sim")}{scope("hardware/onvif-sim")}{scope("Profile/Streaming")}{scope("type/video_analytics")}</tds:GetScopesResponse>'
    return None

RELAY = '<{0}:RelayOutputs token="relay1"><tt:Properties><tt:Mode>Bistable</tt:Mode><tt:DelayTime>PT0S</tt:DelayTime><tt:IdleState>open</tt:IdleState></tt:Properties></{0}:RelayOutputs>'

def deviceio(action, text, at):
    if action == 'GetServiceCapabilities':
        return '<tmd:GetServiceCapabilitiesResponse><tmd:Capabilities VideoSources="0" VideoOutputs="0" AudioSources="0" AudioOutputs="0" RelayOutputs="1" SerialPorts="0" DigitalInputs="1"/></tmd:GetServiceCapabilitiesResponse>'
    if action == 'GetRelayOutputs':
        return f'<tmd:GetRelayOutputsResponse>{RELAY.format("tmd")}</tmd:GetRelayOutputsResponse>'
    if action == 'GetDigitalInputs':
        return '<tmd:GetDigitalInputsResponse><tmd:DigitalInputs token="input1"/></tmd:GetDigitalInputsResponse>'
    if action in ('SetRelayOutputState', 'SetRelayOutputSettings'):
        return f'<tmd:{action}Response/>'
    return None

def media(action, text, at):
    host = re.sub(r'^https?://', '', at).rsplit(':', 1)[0]
    if action == 'GetServiceCapabilities':
        return (f'<trt:GetServiceCapabilitiesResponse><trt:Capabilities SnapshotUri="false" Rotation="false"><trt:ProfileCapabilities MaximumNumberOfProfiles="{N}"/>'
                '<trt:StreamingCapabilities RTPMulticast="false" RTP_TCP="true" RTP_RTSP_TCP="true"/></trt:Capabilities></trt:GetServiceCapabilitiesResponse>')
    if action == 'GetProfiles':
        return '<trt:GetProfilesResponse>' + ''.join(profile(n, 'trt:Profiles') for n in range(1, N + 1)) + '</trt:GetProfilesResponse>'
    if action == 'GetProfile':
        return f'<trt:GetProfileResponse>{profile(number(text), "trt:Profile")}</trt:GetProfileResponse>'
    if action in ('GetMetadataConfigurations', 'GetCompatibleMetadataConfigurations'):
        return f'<trt:{action}Response>' + ''.join(metadata_configuration(n, 'trt:Configurations') for n in range(1, N + 1)) + f'</trt:{action}Response>'
    if action == 'GetMetadataConfiguration':
        return f'<trt:GetMetadataConfigurationResponse>{metadata_configuration(number(text), "trt:Configuration")}</trt:GetMetadataConfigurationResponse>'
    if action == 'GetMetadataConfigurationOptions':
        return ('<trt:GetMetadataConfigurationOptionsResponse><trt:Options><tt:PTZStatusFilterOptions><tt:PanTiltStatusSupported>false</tt:PanTiltStatusSupported>'
                '<tt:ZoomStatusSupported>false</tt:ZoomStatusSupported></tt:PTZStatusFilterOptions></trt:Options></trt:GetMetadataConfigurationOptionsResponse>')
    if action == 'SetMetadataConfiguration':
        return '<trt:SetMetadataConfigurationResponse/>'
    if args.video:
        every = lambda tag, one: f'<trt:{action}Response>' + ''.join(one(n, tag) for n in range(1, N + 1)) + f'</trt:{action}Response>'
        if action == 'GetVideoSources':
            return every('trt:VideoSources', lambda n, tag: f'<{tag} token="video{n}"><tt:Framerate>5</tt:Framerate><tt:Resolution>{SIZE}</tt:Resolution></{tag}>')
        if action in ('GetVideoSourceConfigurations', 'GetCompatibleVideoSourceConfigurations'):
            return every('trt:Configurations', video_source_configuration)
        if action in ('GetVideoEncoderConfigurations', 'GetCompatibleVideoEncoderConfigurations'):
            return every('trt:Configurations', video_encoder_configuration)
        if action == 'GetVideoSourceConfiguration':
            return f'<trt:{action}Response>{video_source_configuration(number(text), "trt:Configuration")}</trt:{action}Response>'
        if action == 'GetVideoEncoderConfiguration':
            return f'<trt:{action}Response>{video_encoder_configuration(number(text), "trt:Configuration")}</trt:{action}Response>'
        if action == 'GetVideoSourceConfigurationOptions':
            bounds = ''.join(f'<tt:{k}><tt:Min>{v}</tt:Min><tt:Max>{v}</tt:Max></tt:{k}>' for k, v in (('XRange', 0), ('YRange', 0), ('WidthRange', 640), ('HeightRange', 360)))
            return f'<trt:{action}Response><trt:Options><tt:BoundsRange>{bounds}</tt:BoundsRange><tt:VideoSourceTokensAvailable>video{number(text)}</tt:VideoSourceTokensAvailable></trt:Options></trt:{action}Response>'
        if action == 'GetVideoEncoderConfigurationOptions':
            span = lambda k, a, b: f'<tt:{k}><tt:Min>{a}</tt:Min><tt:Max>{b}</tt:Max></tt:{k}>'
            return (f'<trt:{action}Response><trt:Options>{span("QualityRange", 1, 10)}<tt:H264><tt:ResolutionsAvailable>{SIZE}</tt:ResolutionsAvailable>'
                    f'{span("GovLengthRange", 1, 50)}{span("FrameRateRange", 1, 5)}{span("EncodingIntervalRange", 1, 1)}<tt:H264ProfilesSupported>Baseline</tt:H264ProfilesSupported></tt:H264>'
                    f'</trt:Options></trt:{action}Response>')
        if action in ('SetVideoEncoderConfiguration', 'SetVideoSourceConfiguration'):
            return f'<trt:{action}Response/>'
    if args.audio:
        every = lambda tag, one: f'<trt:{action}Response>' + ''.join(one(n, tag) for n in range(1, N + 1)) + f'</trt:{action}Response>'
        if action == 'GetAudioSources':
            return every('trt:AudioSources', lambda n, tag: f'<{tag} token="audio{n}"><tt:Channels>1</tt:Channels></{tag}>')
        if action in ('GetAudioSourceConfigurations', 'GetCompatibleAudioSourceConfigurations'):
            return every('trt:Configurations', audio_source_configuration)
        if action in ('GetAudioEncoderConfigurations', 'GetCompatibleAudioEncoderConfigurations'):
            return every('trt:Configurations', audio_encoder_configuration)
        if action == 'GetAudioEncoderConfigurationOptions':
            return (f'<trt:{action}Response><trt:Options><tt:Options><tt:Encoding>G711</tt:Encoding><tt:BitrateList><tt:Items>64</tt:Items></tt:BitrateList>'
                    f'<tt:SampleRateList><tt:Items>8</tt:Items></tt:SampleRateList></tt:Options></trt:Options></trt:{action}Response>')
    if action == 'GetStreamUri':
        return (f'<trt:GetStreamUriResponse><trt:MediaUri><tt:Uri>rtsp://{host}:{args.rtsp}/metadata{number(text)}</tt:Uri><tt:InvalidAfterConnect>false</tt:InvalidAfterConnect>'
                '<tt:InvalidAfterReboot>false</tt:InvalidAfterReboot><tt:Timeout>PT0S</tt:Timeout></trt:MediaUri></trt:GetStreamUriResponse>')
    return None

TOPICS = ('<wstop:TopicSet><tns1:Device><Trigger><DigitalInput wstop:topic="true"><tt:MessageDescription IsProperty="true"><tt:Source>'
          '<tt:SimpleItemDescription Name="InputToken" Type="tt:ReferenceToken"/></tt:Source><tt:Data><tt:SimpleItemDescription Name="LogicalState" Type="xs:boolean"/></tt:Data>'
          '</tt:MessageDescription></DigitalInput></Trigger></tns1:Device></wstop:TopicSet>')

def media2(action, text, at):
    host = re.sub(r'^https?://', '', at).rsplit(':', 1)[0]
    if action == 'GetServiceCapabilities':
        return (f'<tr2:GetServiceCapabilitiesResponse><tr2:Capabilities SnapshotUri="false" Rotation="false" VideoSourceMode="false" OSD="false" Mask="false">'
                f'<tr2:ProfileCapabilities MaximumNumberOfProfiles="{N}" ConfigurationsSupported="Metadata"/>'
                '<tr2:StreamingCapabilities RTSPStreaming="true" RTPMulticast="false" RTP_RTSP_TCP="true" NonAggregateControl="true"/></tr2:Capabilities></tr2:GetServiceCapabilitiesResponse>')
    if action == 'GetProfiles':
        return '<tr2:GetProfilesResponse>' + ''.join(f'<tr2:Profiles token="profile{n}" fixed="true"><tr2:Name>Metadata {n}</tr2:Name><tr2:Configurations>'
                                                     f'{metadata_configuration(n, "tr2:Metadata")}</tr2:Configurations></tr2:Profiles>' for n in range(1, N + 1)) + '</tr2:GetProfilesResponse>'
    if action == 'GetMetadataConfigurations':
        return '<tr2:GetMetadataConfigurationsResponse>' + ''.join(metadata_configuration(n, 'tr2:Configurations') for n in range(1, N + 1)) + '</tr2:GetMetadataConfigurationsResponse>'
    if action == 'GetMetadataConfigurationOptions':
        return ('<tr2:GetMetadataConfigurationOptionsResponse><tr2:Options><tt:PTZStatusFilterOptions><tt:PanTiltStatusSupported>false</tt:PanTiltStatusSupported>'
                '<tt:ZoomStatusSupported>false</tt:ZoomStatusSupported></tt:PTZStatusFilterOptions></tr2:Options></tr2:GetMetadataConfigurationOptionsResponse>')
    if action == 'SetMetadataConfiguration':
        return '<tr2:SetMetadataConfigurationResponse/>'
    if action == 'GetStreamUri':
        return f'<tr2:GetStreamUriResponse><tr2:Uri>rtsp://{host}:{args.rtsp}/metadata{number(text)}</tr2:Uri></tr2:GetStreamUriResponse>'
    return None

def events(action, text, at):
    if action == 'GetServiceCapabilities':
        return ('<tev:GetServiceCapabilitiesResponse><tev:Capabilities WSSubscriptionPolicySupport="false" WSPullPointSupport="true" '
                'WSPausableSubscriptionManagerInterfaceSupport="false" MaxPullPoints="4"/></tev:GetServiceCapabilitiesResponse>')
    if action == 'GetEventProperties':
        return ('<tev:GetEventPropertiesResponse><tev:TopicNamespaceLocation>http://www.onvif.org/onvif/ver10/topics/topicns.xml</tev:TopicNamespaceLocation>'
                f'<wsnt:FixedTopicSet>true</wsnt:FixedTopicSet>{TOPICS if args.io else "<wstop:TopicSet/>"}'
                '<wsnt:TopicExpressionDialect>http://www.onvif.org/ver10/tev/topicExpression/ConcreteSet</wsnt:TopicExpressionDialect>'
                '<tev:MessageContentFilterDialect>http://www.onvif.org/ver10/tev/messageContentFilter/ItemFilter</tev:MessageContentFilterDialect>'
                '<tev:MessageContentSchemaLocation>http://www.onvif.org/onvif/ver10/schema/onvif.xsd</tev:MessageContentSchemaLocation></tev:GetEventPropertiesResponse>')
    times = f'<wsnt:CurrentTime>{now()}</wsnt:CurrentTime><wsnt:TerminationTime>{now(600)}</wsnt:TerminationTime>'
    if action == 'CreatePullPointSubscription':
        return f'<tev:CreatePullPointSubscriptionResponse><tev:SubscriptionReference><wsa:Address>{at}/onvif/event_service</wsa:Address></tev:SubscriptionReference>{times}</tev:CreatePullPointSubscriptionResponse>'
    if action == 'PullMessages':
        time.sleep(5)               # nothing ever happens here
        return f'<tev:PullMessagesResponse><tev:CurrentTime>{now()}</tev:CurrentTime><tev:TerminationTime>{now(600)}</tev:TerminationTime></tev:PullMessagesResponse>'
    if action == 'Renew':
        return f'<wsnt:RenewResponse>{times}</wsnt:RenewResponse>'
    if action == 'Unsubscribe':
        return '<wsnt:UnsubscribeResponse/>'
    if action == 'SetSynchronizationPoint':
        return '<tev:SetSynchronizationPointResponse/>'
    return None

SERVICES = {'device_service': ('tds', device), 'media_service': ('trt', media), 'event_service': ('tev', events), 'deviceio_service': ('tmd', deviceio), 'media2_service': ('tr2', media2)}

class Onvif(BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'
    def log_message(self, *a): pass

    def do_GET(self):
        say('http GET', self.path, '-> 404')
        self.send_response(404); self.send_header('Content-Length', '0'); self.end_headers()

    def do_POST(self):
        try: length = min(int(self.headers.get('Content-Length', '0')), 1 << 20)
        except ValueError: length = 0
        text = self.rfile.read(length).decode('utf-8', 'replace')
        found = re.search(r'<(?:[\w.-]+:)?Body[^>]*>\s*<(?:[\w.-]+:)?([\w.-]+)', text)
        action = found.group(1) if found else '?'
        name = self.path.rstrip('/').rsplit('/', 1)[-1]
        prefix, service = SERVICES.get(name, ('tds', device))
        at = 'http://' + self.headers.get('Host', f'{args.host}:{args.port}')
        login = 'token' if 'UsernameToken' in text else 'digest' if self.headers.get('Authorization') else 'no login'
        body = service(action, text, at)
        if body is not None: how = 'ok'
        elif action.startswith('Get'): body, how = f'<{prefix}:{action}Response/>', 'answered empty'      # "I have none of these"
        else: how = 'NOT SUPPORTED'
        say(f'onvif {name} {action} ({login}) -> {how}')
        out = envelope(body).encode() if body is not None else fault(action).encode()
        self.send_response(200 if body is not None else 500)
        self.send_header('Content-Type', 'application/soap+xml; charset=utf-8')
        self.send_header('Content-Length', str(len(out)))
        self.end_headers()
        self.wfile.write(out)

def frame(n):
    """One ONVIF MetadataStream document: a box that swings from left to right, in ONVIF's -1 to 1 with y upwards."""
    t = time.time()
    x = 0.6 * math.sin((t - start) / 3 + n)
    stamp = time.strftime('%Y-%m-%dT%H:%M:%S', time.gmtime(t)) + '.%03dZ' % (t % 1 * 1000)
    return ('<?xml version="1.0" encoding="UTF-8"?><tt:MetadataStream xmlns:tt="http://www.onvif.org/ver10/schema"><tt:VideoAnalytics>'
            f'<tt:Frame UtcTime="{stamp}"><tt:Object ObjectId="{n}"><tt:Appearance><tt:Shape>'
            f'<tt:BoundingBox left="{x - 0.15:.3f}" top="0.400" right="{x + 0.15:.3f}" bottom="-0.400"/><tt:CenterOfGravity x="{x:.3f}" y="0.000"/>'
            f'</tt:Shape><tt:Class><tt:Type Likelihood="0.90">{KINDS[(n - 1) % len(KINDS)]}</tt:Type></tt:Class></tt:Appearance></tt:Object></tt:Frame>'
            '</tt:VideoAnalytics></tt:MetadataStream>').encode()

class Rtsp(socketserver.BaseRequestHandler):
    def handle(self):
        sock, who = self.request, '%s:%d' % self.client_address
        self.lock, self.stop, self.channel, self.udp, self.n = threading.Lock(), threading.Event(), 0, None, 1
        session, buffer = os.urandom(4).hex(), b''
        say('rtsp open', who)
        try:
            while True:
                # What the client sends between requests over the same connection (its RTCP reports) is skipped.
                while buffer[:1] == b'$' and len(buffer) >= 4 and len(buffer) >= 4 + struct.unpack('>H', buffer[2:4])[0]:
                    buffer = buffer[4 + struct.unpack('>H', buffer[2:4])[0]:]
                end = buffer.find(b'\r\n\r\n')
                if buffer[:1] == b'$' or end < 0:
                    more = sock.recv(4096)
                    if not more or len(buffer) > 65536: break
                    buffer += more
                    continue
                head, buffer = buffer[:end].decode('latin-1'), buffer[end + 4:]
                lines = head.split('\r\n')
                method, url = (lines[0].split(' ') + ['', ''])[:2]
                headers = {k.strip().lower(): v.strip() for k, v in (line.split(':', 1) for line in lines[1:] if ':' in line)}
                body = int(headers.get('content-length', '0') or 0)
                while len(buffer) < body:
                    more = sock.recv(4096)
                    if not more: return
                    buffer += more
                buffer = buffer[body:]
                self.n = number(url, self.n)
                out, extra = [f'CSeq: {headers.get("cseq", "0")}'], b''
                status = '200 OK'
                if method == 'OPTIONS':
                    out.append('Public: OPTIONS, DESCRIBE, SETUP, PLAY, TEARDOWN, GET_PARAMETER, SET_PARAMETER')
                elif method == 'DESCRIBE':
                    base = url.rstrip('/') + '/'
                    video = 'm=video 0 RTP/AVP 96\r\na=rtpmap:96 H264/90000\r\na=fmtp:96 packetization-mode=1\r\na=control:video\r\n' if args.video else ''
                    video += 'm=audio 0 RTP/AVP 0\r\na=control:audio\r\n' if args.audio else ''
                    extra = (f'v=0\r\no=- {int(start)} 1 IN IP4 {args.host}\r\ns=ONVIF metadata {self.n}\r\nt=0 0\r\na=control:*\r\n{video}'
                             'm=application 0 RTP/AVP 107\r\na=rtpmap:107 vnd.onvif.metadata/90000\r\na=control:track1\r\n').encode()
                    out += [f'Content-Base: {base}', 'Content-Type: application/sdp']
                elif method == 'SETUP':
                    transport = headers.get('transport', '')
                    interleaved, ports = re.search(r'interleaved=(\d+)', transport), re.search(r'client_port=(\d+)', transport)
                    if url.rstrip('/').endswith(('/video', '/audio')):      # taken, and nothing is ever sent
                        out.append('Transport: ' + transport)
                    elif interleaved:
                        self.channel = int(interleaved.group(1))
                        out.append(f'Transport: RTP/AVP/TCP;unicast;interleaved={self.channel}-{self.channel + 1}')
                    elif ports:
                        self.udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
                        self.udp.bind((args.host, 0))
                        self.to = (self.client_address[0], int(ports.group(1)))
                        mine = self.udp.getsockname()[1]
                        out.append(f'Transport: RTP/AVP;unicast;client_port={ports.group(1)}-{int(ports.group(1)) + 1};server_port={mine}-{mine + 1}')
                    else:
                        status = '461 Unsupported Transport'
                    out.append(f'Session: {session};timeout=60')
                elif method == 'PLAY':
                    out += [f'Session: {session}', 'Range: npt=0.000-']
                elif method in ('GET_PARAMETER', 'SET_PARAMETER', 'TEARDOWN', 'PAUSE'):
                    out.append(f'Session: {session}')
                else:
                    status = '501 Not Implemented'
                say(f'rtsp {method} metadata{self.n} -> {status}' + (' (over this connection)' if method == 'SETUP' and self.udp is None else ' (UDP)' if method == 'SETUP' else ''))
                if extra: out.append(f'Content-Length: {len(extra)}')
                with self.lock:
                    sock.sendall(('RTSP/1.0 ' + status + '\r\n' + '\r\n'.join(out) + '\r\n\r\n').encode() + extra)
                if method == 'PLAY':
                    threading.Thread(target=self.play, daemon=True).start()
                if method == 'TEARDOWN': break
        except OSError:
            pass
        finally:
            self.stop.set()
            if self.udp: self.udp.close()
            say('rtsp closed', who)

    def play(self):
        seq, ssrc, sent = 0, struct.unpack('>I', os.urandom(4))[0], 0
        try:
            while not self.stop.wait(0.2):
                # A whole document in one packet, with the marker, as Milestone's page on metadata asks.
                packet = struct.pack('>BBHII', 0x80, 0x80 | 107, seq & 0xffff, int((time.time() - start) * 90000) & 0xffffffff, ssrc) + frame(self.n)
                if self.udp: self.udp.sendto(packet, self.to)
                else:
                    with self.lock: self.request.sendall(b'$' + struct.pack('>BH', self.channel, len(packet)) + packet)
                seq, sent = seq + 1, sent + 1
                if sent % 150 == 0: say(f'rtsp metadata{self.n}: {sent} documents sent')
        except OSError:
            pass

class Threads(socketserver.ThreadingTCPServer):
    allow_reuse_address, daemon_threads = True, True

if __name__ == '__main__':
    http = ThreadingHTTPServer((args.host, args.port), Onvif)
    http.daemon_threads = True
    rtsp = Threads((args.host, args.rtsp), Rtsp)
    threading.Thread(target=http.serve_forever, daemon=True).start()
    threading.Thread(target=rtsp.serve_forever, daemon=True).start()
    say(f'ONVIF at http://{args.host}:{args.port}/onvif/device_service, RTSP at {args.host}:{args.rtsp}, {N} metadata stream(s), ' + ', '.join(['a video source without pictures each' if args.video else 'no video'] + ['a silent microphone each'] * args.audio + ['one output and one input'] * args.io) + '. Ctrl+C ends.')
    try:
        while True: time.sleep(1)
    except KeyboardInterrupt:
        say('ended')
