"""MQTT 3.1.1: a small broker with the building's sensors on it. What it sends goes with QoS 0; it takes QoS 0 and 1."""
import asyncio, json, struct

USER, PASSWORD = 'demo', 'demo'
AT_MOST = 128 * 1024


def text(value):
    raw = value.encode()
    return struct.pack('>H', len(raw)) + raw


def packet(head, body):
    size, out = len(body), bytearray([head])
    while True:
        size, low = size >> 7, size & 127
        out.append(low | (128 if size else 0))
        if not size:
            return bytes(out) + body


def fits(wanted, topic):
    wanted, topic = wanted.split('/'), topic.split('/')
    for i, part in enumerate(wanted):
        if part == '#':
            return True
        if i >= len(topic) or part not in ('+', topic[i]):
            return False
    return len(wanted) == len(topic)


class Cursor:
    def __init__(self, data):
        self.data, self.at = data, 0

    def take(self, count):
        if self.at + count > len(self.data):
            raise ValueError
        self.at += count
        return self.data[self.at - count:self.at]

    def number(self):
        return struct.unpack('>H', self.take(2))[0]

    def field(self):
        return self.take(self.number())

    @property
    def more(self):
        return self.at < len(self.data)


class Broker:
    def __init__(self, heard):
        self.clients, self.kept, self.heard = {}, {}, heard

    def publish(self, topic, payload, retain=False):
        if retain:
            self.kept[topic] = payload
        for writer, wanted in list(self.clients.items()):
            if any(fits(w, topic) for w in wanted) and writer.transport.get_write_buffer_size() < AT_MOST:
                writer.write(packet(0x30, text(topic) + payload))

    async def read(self, reader):
        head, size = (await reader.readexactly(1))[0], 0
        for shift in range(0, 28, 7):
            b = (await reader.readexactly(1))[0]
            size |= (b & 127) << shift
            if not b & 128:
                break
        if size > AT_MOST:
            raise ValueError
        return head, Cursor(await reader.readexactly(size))

    async def serve(self, reader, writer):
        will = None
        try:
            head, c = await asyncio.wait_for(self.read(reader), 10)
            if head != 0x10 or c.field() != b'MQTT' or c.take(1) != b'\x04':
                return
            flags = c.take(1)[0]
            c.number(), c.field()
            if flags & 4:
                will = (c.field().decode(), c.field(), bool(flags & 32))
            user = c.field().decode() if flags & 128 else ''
            password = c.field().decode() if flags & 64 else ''
            if (user, password) != (USER, PASSWORD):
                will = None
                writer.write(packet(0x20, b'\x00\x04'))
                return
            self.clients[writer] = set()
            writer.write(packet(0x20, b'\x00\x00'))
            while True:
                head, c = await self.read(reader)
                kind = head >> 4
                if kind == 3:
                    topic, qos = c.field().decode(), head >> 1 & 3
                    number = c.number() if qos else 0
                    payload = c.data[c.at:]
                    if qos:
                        writer.write(packet(0x40, struct.pack('>H', number)))
                    self.publish(topic, payload, bool(head & 1))
                    self.heard(topic, payload)
                elif kind == 8:
                    number, asked = c.number(), []
                    while c.more:
                        asked.append(c.field().decode())
                        c.take(1)
                    self.clients[writer].update(asked)
                    writer.write(packet(0x90, struct.pack('>H', number) + bytes(len(asked))))
                    for topic, payload in self.kept.items():
                        if any(fits(w, topic) for w in asked):
                            writer.write(packet(0x31, text(topic) + payload))
                elif kind == 10:
                    number = c.number()
                    while c.more:
                        self.clients[writer].discard(c.field().decode())
                    writer.write(packet(0xB0, struct.pack('>H', number)))
                elif kind == 12:
                    writer.write(packet(0xD0, b''))
                elif kind == 14:
                    will = None
                    return
        except (OSError, EOFError, ValueError, asyncio.TimeoutError):
            pass
        finally:
            self.clients.pop(writer, None)
            writer.close()
            if will:
                self.publish(*will)


async def start(plant, port):
    def heard(topic, payload):
        if topic == 'plant/gate/set' and payload.decode(errors='replace') in ('open', 'closed'):
            plant.set_gate(payload == b'open')

    broker = Broker(heard)
    server = await asyncio.start_server(broker.serve, '127.0.0.1', port)

    async def sensors():
        gate = None
        while True:
            say = lambda topic, value: broker.publish(topic, (value if isinstance(value, str) else json.dumps(value)).encode(), True)
            say('plant/vehicle', {'at': {'lat': round(plant.lat, 6), 'lon': round(plant.lon, 6)}, 'speed': round(plant.vehicle_speed, 1)})
            if gate != plant.gate:
                gate = plant.gate
                say('plant/gate/state', 'open' if gate else 'closed')
            if int(plant.last) % 3 == 0:
                say('plant/hall/climate', {'temperature': round(plant.temperature, 2), 'humidity': round(plant.humidity, 1), 'co2': round(plant.co2)})
                say('plant/hall/people', {'count': plant.people})
                say('plant/message', plant.message)
            await asyncio.sleep(1)

    return server, asyncio.create_task(sensors())
