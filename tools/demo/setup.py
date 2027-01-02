"""Puts the demo into an OpenXClient, through its own routes: connectors, data points, their storage, a map and a
dashboard. Only what is missing is made, known by its name; nothing is deleted and nothing goes to Milestone."""
import base64, http.cookiejar, json, pathlib, ssl, urllib.error, urllib.parse, urllib.request

import mqtt, plant, snmp

NAME = 'Demo plant'
ICON = pathlib.Path(__file__).resolve().parents[2] / 'web' / 'icons' / 'icon-192.png'


class Refused(Exception):
    pass


class Oxc:
    def __init__(self, base):
        at = urllib.parse.urlsplit(base)
        here = at.hostname in ('localhost', '127.0.0.1', '::1')
        if at.scheme != 'https' and not here:
            raise Refused('The address of OpenXClient begins with https://')
        # A self-signed certificate is taken from this computer only.
        tls = ssl._create_unverified_context() if here else ssl.create_default_context()
        # Windows tries "localhost" at ::1 first, which takes two seconds a request where nothing listens there.
        self.base = base.rstrip('/').replace('//localhost', '//127.0.0.1', 1)
        self.opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), urllib.request.HTTPSHandler(context=tls),
                                                  urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))

    def ask(self, method, path, body=None):
        data = None if body is None else json.dumps(body).encode()
        request = urllib.request.Request(f'{self.base}/api/{path}', data, {'Content-Type': 'application/json'}, method=method)
        try:
            with self.opener.open(request, timeout=40) as answer:
                return json.loads(answer.read() or b'null')
        except urllib.error.HTTPError as e:
            try:
                said = json.loads(e.read())['error']
            except (ValueError, KeyError, TypeError):
                said = f'status {e.code}'
            raise Refused(f'{method} {path}: {said}') from None
        except OSError as e:
            raise Refused(f'{self.base} does not answer: {getattr(e, "reason", e)}') from None


def connectors(ports):
    """Name, connector and data points: {key: (name, kind, unit, what it reads)}."""
    register = lambda table, address, kind='uint16', factor=1, **more: {'modbus': {'unit': 1, 'table': table, 'address': address, 'type': kind, 'order': 'high', 'factor': factor, 'every': 2, **more}}
    topic = lambda name, path='', **more: {'mqtt': {'topic': f'plant/{name}', 'path': path, 'stale': 2, **more}}
    node = lambda name, **more: {'opcua': {'node': f'ns=2;s=Line.{name}', **more}}
    item = lambda numbers, **more: {'snmp': {'oid': '.'.join(map(str, numbers)), 'every': 5, **more}}
    here = '127.0.0.1'
    return [
        ('Demo energy meter', {'kind': 'modbus', 'host': here, 'port': ports.modbus}, {
            'power': ('Power', 'number', 'kW', register('inputRegister', 0, factor=.1)),
            'voltage': ('Voltage', 'number', 'V', register('inputRegister', 1, factor=.1)),
            'energy': ('Energy', 'number', 'kWh', register('inputRegister', 2, 'uint32', .1)),
            'current': ('Current', 'number', 'A', register('inputRegister', 4, 'float32')),
            'door': ('Cabinet door', 'switch', '', register('input', 0)),
            'light': ('Hall light', 'switch', '', register('coil', 0, writable=True)),
        }),
        ('Demo production line', {'kind': 'opcUa', 'address': f'opc.tcp://{here}:{ports.opcua}/demo', 'security': 'none'}, {
            'speed': ('Speed', 'number', '/min', node('Speed')),
            'setpoint': ('Speed setpoint', 'number', '/min', node('Setpoint', writable=True)),
            'oven': ('Oven', 'number', '°C', node('Oven')),
            'pieces': ('Pieces', 'number', '', node('Pieces')),
            'rejects': ('Rejects', 'number', '', node('Rejects')),
            'running': ('Running', 'switch', '', node('Running')),
            'state': ('State', 'text', '', node('State')),
        }),
        ('Demo building', {'kind': 'mqtt', 'host': here, 'port': ports.mqtt, 'user': mqtt.USER, 'secret': {'value': mqtt.PASSWORD}}, {
            'temperature': ('Temperature', 'number', '°C', topic('hall/climate', 'temperature')),
            'humidity': ('Humidity', 'number', '%', topic('hall/climate', 'humidity')),
            'co2': ('CO2', 'number', 'ppm', topic('hall/climate', 'co2')),
            'people': ('People', 'number', '', topic('hall/people', 'count')),
            'gate': ('Gate', 'switch', '', topic('gate/state', on='open', off='closed', to='plant/gate/set', stale=0)),
            'message': ('Message', 'text', '', topic('message')),
            'vehicle': ('Vehicle', 'position', '', topic('vehicle', paths=['at.lat', 'at.lon'])),
        }),
        ('Demo UPS', {'kind': 'snmp', 'host': here, 'port': ports.snmp, 'version': '2c', 'secret': {'value': snmp.COMMUNITY.decode()}, 'trapPort': ports.traps}, {
            'battery': ('Battery', 'number', '%', item(snmp.UPS + (1, 2, 4, 0))),
            'load': ('Load', 'number', '%', item(snmp.UPS + (1, 4, 4, 1, 5, 1))),
            'mains': ('Mains voltage', 'number', 'V', item(snmp.UPS + (1, 3, 3, 1, 3, 1))),
            'ups': ('Status', 'text', '', item(snmp.OWN + (1, 1, 0))),
            'limit': ('Low battery limit', 'number', '%', item(snmp.LIMIT, writable=True)),
        }),
    ]


# Kept over time, numbers every 10 seconds so that a chart has something to show soon.
STORED = ['power', 'speed', 'oven', 'temperature', 'humidity', 'co2', 'people', 'battery', 'load', 'door', 'light', 'gate', 'running', 'state', 'ups', 'message', 'vehicle']
EVERY = 10


def ranges(*pairs):
    return [{'from': start, 'colour': colour} for start, colour in pairs]


def widgets(ids):
    """The dashboard on its 48 x 48 squares. Each widget has an id of ours, by which a later run knows it again."""
    def place(name, kind, x, y, w, h, **more):
        return {'id': f'demo-{name}', 'kind': kind, 'x': x, 'y': y, 'w': w, 'h': h, **more}

    def point(key, label, x, y, w, h, look, **more):
        return place(key, 'point', x, y, w, h, point=ids[key], label=label, look=look, **more)

    def chart(name, label, x, y, w, h, look, *keys, **more):
        return place(name, 'chart', x, y, w, h, points=[ids[k] for k in keys], label=label, look=look, range='hour', **more)

    picture = 'data:image/png;base64,' + base64.b64encode(ICON.read_bytes()).decode()
    return [
        place('logo', 'image', 0, 0, 6, 6, picture=picture, title=''),
        place('clock', 'clock', 6, 0, 10, 6, note=NAME, size='medium', seconds=True, date=True),
        point('state', 'Production line', 16, 0, 10, 6, 'text'),
        point('ups', 'UPS', 26, 0, 10, 6, 'text'),
        point('message', 'Message', 36, 0, 12, 6, 'text'),

        point('power', 'Power', 0, 6, 8, 11, 'gauge', decimals=1, least=0, most=80, ranges=ranges((0, 'green'), (45, 'amber'), (60, 'red'))),
        point('speed', 'Line speed', 8, 6, 8, 11, 'gauge', least=0, most=200, ranges=ranges((0, 'red'), (40, 'amber'), (90, 'green'))),
        point('oven', 'Oven', 16, 6, 8, 11, 'gauge', least=0, most=250, ranges=ranges((0, 'blue'), (160, 'green'), (200, 'red'))),
        point('co2', 'CO2 in the hall', 24, 6, 8, 11, 'gauge', least=400, most=2000, ranges=ranges((400, 'green'), (1000, 'amber'), (1400, 'red'))),
        point('battery', 'UPS battery', 32, 6, 8, 11, 'gauge', least=0, most=100, ranges=ranges((0, 'red'), (30, 'amber'), (60, 'green'))),
        point('load', 'UPS load', 40, 6, 8, 11, 'gauge', least=0, most=100, ranges=ranges((0, 'green'), (60, 'amber'), (80, 'red'))),

        chart('climate', 'Climate', 0, 17, 12, 13, 'line', 'temperature', 'humidity'),
        chart('energy-chart', 'Power', 12, 17, 12, 13, 'area', 'power'),
        chart('people-chart', 'People in the hall', 24, 17, 12, 13, 'bars', 'people'),
        chart('switches', 'Door, gate and line', 36, 17, 12, 13, 'step', 'door', 'gate', 'running'),

        point('running', 'Line', 0, 30, 8, 7, 'lamp', onColour='green', offColour='red', onWord='Running', offWord='Stopped'),
        point('door', 'Cabinet door', 8, 30, 8, 7, 'icon', icon='door', onColour='amber', offColour='green', onWord='Open', offWord='Closed'),
        point('gate', 'Gate', 16, 30, 8, 7, 'icon', icon='barrier', onColour='amber', offColour='grey', onWord='Open', offWord='Closed'),
        point('light', 'Hall light', 24, 30, 8, 7, 'icon', icon='lamp', onColour='amber', offColour='grey'),
        point('people', 'People', 32, 30, 8, 7, 'number'),
        point('pieces', 'Pieces', 40, 30, 8, 7, 'number'),

        point('temperature', 'Temperature', 0, 37, 10, 6, 'bar', decimals=1, least=10, most=35, ranges=ranges((10, 'blue'), (18, 'green'), (26, 'red'))),
        point('humidity', 'Humidity', 0, 43, 10, 5, 'bar', least=0, most=100, ranges=ranges((0, 'amber'), (30, 'green'), (60, 'blue'))),
        point('energy', 'Energy', 10, 37, 8, 6, 'number', decimals=1),
        point('rejects', 'Rejects', 10, 43, 8, 5, 'number'),
        place('service', 'chart', 18, 37, 10, 11, stats=[{'what': 'cpu', 'of': None}], label='OpenXClient, processor', look='line', range='hour'),
        place('recorders', 'state', 28, 37, 8, 11, of='recorders'),
        place('alarms', 'alarms', 36, 37, 12, 11, most=6),
    ]


def items(ids):
    """The geographic map: the plant as an area, badges beside it and the vehicle that drives round it."""
    (lat, lon), (high, wide) = plant.MIDDLE, plant.HALF
    corner = lambda y, x: [round(lon + wide * x, 6), round(lat + high * y, 6)]

    def point(key, y, x, **more):
        x, y = corner(y, x)
        return {'id': f'demo-{key}', 'point': ids[key], 'x': x, 'y': y, **more}

    return {
        'areas': [{'id': 'demo-area', 'name': NAME, 'colour': '#4aa3ff', 'shape': 'polygon', 'points': [corner(1.2, -1.2), corner(1.2, 1.2), corner(-1.2, 1.2), corner(-1.2, -1.2)]}],
        'points': [
            point('power', 1, -1.2, icon='power', ranges=ranges((0, 'green'), (45, 'amber'), (60, 'red'))),
            point('co2', 1, .7, look='bar', least=400, most=2000, ranges=ranges((400, 'green'), (1000, 'amber'), (1400, 'red'))),
            point('running', -1, -1.2, look='lamp', onColour='green', offColour='red'),
            point('gate', -1.2, .1, look='icon', icon='barrier', onColour='amber', offColour='grey'),
        ],
        'movers': [{'id': 'demo-vehicle', 'point': ids['vehicle'], 'icon': 'car', 'tail': 1}],
    }


def mended(there, wanted, known):
    """Gives items of ours whose data points are gone the ones there are now; whether one was."""
    wanted, any_ = {w['id']: w for w in wanted}, False
    for w in there:
        ours = wanted.get(w['id'], {})
        for key in ('point', 'points'):
            named = w.get(key) or []
            if key in ours and not known.issuperset([named] if isinstance(named, str) else named):
                w[key], any_ = ours[key], True
    return any_


def run(base, user, password, ports, say):
    oxc = Oxc(base)
    oxc.ask('POST', 'login', {'username': user, 'password': password})
    try:
        put(oxc, ports, say)
    finally:
        oxc.ask('POST', 'logout', {})


def put(oxc, ports, say):
    ids, new = {}, 0
    for name, fields, wanted in connectors(ports):
        there = next((c for c in oxc.ask('GET', 'connectors')['connectors'] if c['name'].lower() == name.lower()), None)
        if there and there['kind'] != fields['kind']:
            raise Refused(f'A connector named "{name}" exists already and is of another kind. Rename it first.')
        if not there:
            there = oxc.ask('POST', 'connectors', {'name': name, **fields})
            say(f'Connector made: {name}')
            new += 1
        points = {p['name'].lower(): p['id'] for p in oxc.ask('GET', 'points')['points'] if (p.get('source') or {}).get('connector') == there['id']}
        missing = [{'name': n, 'kind': kind, 'unit': unit, **reads} for n, kind, unit, reads in wanted.values() if n.lower() not in points]
        if missing:
            made = oxc.ask('POST', f'connectors/{there["id"]}/points/many', {'add': missing})['points']
            points.update({p['name'].lower(): p['id'] for p in made})
            say(f'Data points made: {len(made)} of {name}')
            new += len(made)
        ids.update({key: points[n.lower()] for key, (n, *_) in wanted.items()})

    kept = oxc.ask('GET', 'xrules/storage')
    stored = {p['id'] for p in kept['points']}
    adding = [ids[key] for key in STORED if ids[key] not in stored]
    if adding:
        kept = oxc.ask('POST', 'xrules/storage/points', {'rev': kept['rev'], 'ids': adding})
        for p in [p for p in kept['points'] if p['id'] in adding and p['kind'] == 'number']:
            kept = oxc.ask('PUT', f'xrules/storage/points/{p["id"]}', {'rev': kept['rev'], 'every': EVERY})
        say(f'History kept of {len(adding)} data points')
        new += len(adding)

    known = {p['id'] for p in oxc.ask('GET', 'points')['points']}
    drawn = {'items': items(ids), 'widgets': widgets(ids)}
    for what, path, key, more in (('map', 'viewitems/maps', 'items', {'kind': 'geo'}), ('dashboard', 'viewitems/dashboards', 'widgets', {})):
        there = next((d for d in oxc.ask('GET', path)['items'] if d['name'].lower() == NAME.lower()), None)
        if not there:
            oxc.ask('POST', path, {'name': NAME, 'roles': [], key: drawn[key], **more})
            say(f'{what.capitalize()} made: {NAME}')
            new += 1
            continue
        whole = oxc.ask('GET', f'{path}/{there["id"]}')[what]
        has, ours = whole[key], drawn[key]
        pairs = [(has, ours)] if what == 'dashboard' else [(has.get(k, []), ours[k]) for k in ('points', 'movers')]
        if any([mended(a, b, known) for a, b in pairs]):
            oxc.ask('PUT', f'{path}/{there["id"]}', {'modified': whole['modified'], key: has})
            say(f'{what.capitalize()} given the new data points: {NAME}')
            new += 1
    say('OpenXClient is set up.' if new else 'OpenXClient has everything already.')
