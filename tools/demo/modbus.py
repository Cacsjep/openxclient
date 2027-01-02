"""Modbus TCP: the energy meter. Functions 1 to 6, 15 and 16; addresses are zero-based, 0 to 99."""
import socketserver, struct, threading

N = 100


def tables(plant):
    """Coils, discrete inputs, holding and input registers as they are now."""
    coils, inputs, holding, registers = ([0] * N for _ in range(4))
    coils[0], inputs[0], inputs[1] = int(plant.light), int(plant.door), int(plant.light)
    holding[0] = round(plant.setpoint)

    def put(at, kind, value):
        words = struct.unpack('>%dH' % (struct.calcsize(kind) // 2), struct.pack(kind, value))
        registers[at:at + len(words)] = words
    put(0, '>H', round(plant.power * 10))
    put(1, '>H', round(plant.voltage * 10))
    put(2, '>I', round(plant.energy * 10))
    put(4, '>f', plant.power * 1000 / (plant.voltage * 3))
    return {1: coils, 2: inputs, 3: holding, 4: registers}


def answer(plant, body):
    function = body[0]
    refuse = lambda code: bytes([function | 128, code])
    if function not in (1, 2, 3, 4, 5, 6, 15, 16):
        return refuse(1)
    if len(body) < 5:
        return refuse(3)
    at, x = struct.unpack('>HH', body[1:5])
    if function <= 4:
        if not 1 <= x <= N:
            return refuse(3)
        if at + x > N:
            return refuse(2)
        values = tables(plant)[function][at:at + x]
        if function <= 2:
            out = bytearray((x + 7) // 8)
            for i, bit in enumerate(values):
                out[i // 8] |= bit << i % 8
        else:
            out = struct.pack('>%dH' % x, *values)
        return bytes([function, len(out)]) + bytes(out)
    # Only the coil and the holding register 0 are written.
    if at != 0 or (function > 6 and x != 1):
        return refuse(2)
    if function > 6 and len(body) < (7 if function == 15 else 8):
        return refuse(3)
    if function in (5, 15):
        plant.light = x == 0xFF00 if function == 5 else bool(body[6] & 1)
    else:
        value = x if function == 6 else struct.unpack('>H', body[6:8])[0]
        if value > 200:
            return refuse(3)
        plant.setpoint = float(value)
    return body[:5]


def start(plant, port):
    class Client(socketserver.StreamRequestHandler):
        def handle(self):
            try:
                while len(head := self.rfile.read(7)) == 7:
                    number, protocol, length, unit = struct.unpack('>HHHB', head)
                    if protocol or not 3 <= length <= 254 or len(body := self.rfile.read(length - 1)) < length - 1:
                        return
                    said = answer(plant, body)
                    self.wfile.write(struct.pack('>HHHB', number, 0, len(said) + 1, unit) + said)
            except OSError:
                pass

    class Server(socketserver.ThreadingTCPServer):
        daemon_threads = True

    server = Server(('127.0.0.1', port), Client)
    threading.Thread(target=server.serve_forever, daemon=True).start()
