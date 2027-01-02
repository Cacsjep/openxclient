"""SNMP 1 and 2c: a UPS (UPS-MIB, RFC 1628) with GET, GETNEXT, GETBULK, SET and traps. No crate, no MIB files.
What UPS-MIB has no value for stands under 32473, the enterprise number kept for examples (RFC 5612)."""
import bisect, socket, threading, time

COMMUNITY = b'demo'
INTEGER, OCTETS, NULL, OID, GAUGE, TICKS = 2, 4, 5, 6, 0x42, 0x43
GET, NEXT, RESPONSE, SET, BULK, TRAP = 0xA0, 0xA1, 0xA2, 0xA3, 0xA5, 0xA7
NO_SUCH, END = 0x80, 0x82
UPS, OWN = (1, 3, 6, 1, 2, 1, 33), (1, 3, 6, 1, 4, 1, 32473)
LIMIT = OWN + (1, 2, 0)


def tlv(tag, body):
    size = len(body)
    if size < 128:
        return bytes([tag, size]) + body
    long = size.to_bytes((size.bit_length() + 7) // 8, 'big')
    return bytes([tag, 128 | len(long)]) + long + body


def integer(value, tag=INTEGER):
    return tlv(tag, value.to_bytes(value.bit_length() // 8 + 1, 'big', signed=True))


def oid(numbers):
    out = bytearray()
    for n in (numbers[0] * 40 + numbers[1], *numbers[2:]):
        part = [n & 127]
        while n := n >> 7:
            part.append(n & 127 | 128)
        out += bytes(reversed(part))
    return tlv(OID, bytes(out))


def read(data, at=0):
    """(tag, body, where the next begins); raises on what is cut off."""
    tag, size, at = data[at], data[at + 1], at + 2
    if size & 128:
        count = size & 127
        size, at = int.from_bytes(data[at:at + count], 'big'), at + count
    if at + size > len(data):
        raise ValueError
    return tag, data[at:at + size], at + size


def each(data):
    at = 0
    while at < len(data):
        tag, body, at = read(data, at)
        yield tag, body


def numbers(body):
    out, n = [], 0
    for b in body:
        n = n << 7 | b & 127
        if not b & 128:
            out.append(n)
            n = 0
    first = min(out[0] // 40, 2)
    return (first, out[0] - first * 40, *out[1:])


def ticks(plant):
    return integer(int((time.time() - plant.start) * 100) % 2 ** 32, TICKS)


def values(plant):
    """Every value as it is now, by its OID."""
    system = (1, 3, 6, 1, 2, 1, 1)
    return {
        system + (1, 0): tlv(OCTETS, b'Demo UPS of the OpenXClient demo server'),
        system + (3, 0): ticks(plant),
        system + (5, 0): tlv(OCTETS, b'demo-ups'),
        UPS + (1, 2, 4, 0): integer(round(plant.battery)),
        UPS + (1, 2, 7, 0): integer(round(24 + plant.load / 12)),
        UPS + (1, 3, 3, 1, 3, 1): integer(round(plant.voltage) if plant.mains else 0),
        UPS + (1, 4, 4, 1, 5, 1): integer(round(plant.load)),
        OWN + (1, 1, 0): tlv(OCTETS, plant.ups.encode()),
        LIMIT: integer(plant.battery_limit),
    }


def message(version, community, pdu, request, error, index, binds):
    body = integer(request) + integer(error) + integer(index) + tlv(0x30, b''.join(tlv(0x30, oid(o) + v) for o, v in binds))
    return tlv(0x30, integer(version) + tlv(OCTETS, community) + tlv(pdu, body))


def reply(plant, packet):
    _, whole, _ = read(packet)
    (_, version), (_, community), (pdu, body) = each(whole)
    version = int.from_bytes(version, 'big')
    if community != COMMUNITY or version not in (0, 1) or pdu not in (GET, NEXT, SET, BULK) or (pdu == BULK and not version):
        return None
    (_, request), (_, first), (_, second), (_, binds) = each(body)
    request, first, second = (int.from_bytes(x, 'big', signed=True) for x in (request, first, second))
    asked = []
    for _, bind in each(binds):
        (_, name), (tag, value) = each(bind)
        asked.append((numbers(name), tag, value))
    known = values(plant)
    order = sorted(known)

    def after(name):
        at = bisect.bisect_right(order, name)
        return (order[at], known[order[at]]) if at < len(order) else (name, tlv(END, b''))

    out, error, index = [], 0, 0
    if pdu == BULK:
        out = [after(name) for name, *_ in asked[:max(0, first)]]
        row = [name for name, *_ in asked[max(0, first):]]
        for _ in range(min(max(0, second), 50)):
            found = [after(name) for name in row]
            out += found
            row = [name for name, _ in found]
    for at, (name, tag, value) in enumerate(asked if pdu != BULK else [], 1):
        if pdu == SET:
            number = int.from_bytes(value, 'big', signed=True) if tag in (INTEGER, GAUGE) else -1
            if name != LIMIT or not 0 <= number <= 100:
                # notWritable or wrongValue; version 1 knows noSuchName and badValue.
                error, index = ((17, 2) if name != LIMIT else (10, 3))[not version], at
                break
            plant.battery_limit = number
            out.append((name, integer(number)))
        else:
            out.append(after(name) if pdu == NEXT else (name, known.get(name, tlv(NO_SUCH, b''))))
            if not version and out[-1][1][0] in (NO_SUCH, END):
                error, index = 2, at
                break
    if error:
        out = [(name, tlv(tag, value)) for name, tag, value in asked]
    return message(version, community, RESPONSE, request, error, index, out)


def start(plant, port, trap_port):
    server = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    server.bind(('127.0.0.1', port))

    def serve():
        while True:
            try:
                packet, whence = server.recvfrom(8192)
                if said := reply(plant, packet):
                    server.sendto(said, whence)
            except (OSError, ValueError, IndexError):
                continue  # a client that is gone, or a packet that is none

    def traps():
        sender, was, number = socket.socket(socket.AF_INET, socket.SOCK_DGRAM), plant.mains, 0
        while True:
            time.sleep(.5)
            if plant.mains != was:
                was, number = plant.mains, number + 1
                # upsTrapOnBattery, and upsTrapAlarmEntryRemoved when the mains are back.
                what = UPS + (2, 0, 4 if was else 1)
                binds = [((1, 3, 6, 1, 2, 1, 1, 3, 0), ticks(plant)), ((1, 3, 6, 1, 6, 3, 1, 1, 4, 1, 0), oid(what)),
                         (UPS + (1, 2, 4, 0), integer(round(plant.battery))), (OWN + (1, 1, 0), tlv(OCTETS, plant.ups.encode()))]
                try:
                    sender.sendto(message(1, COMMUNITY, TRAP, number, 0, 0, binds), ('127.0.0.1', trap_port))
                except OSError:
                    pass

    for work in (serve, traps):
        threading.Thread(target=work, daemon=True).start()
