"""Modbus TCP test device on loopback. Addresses are zero-based, 0 to 99; others answer "no such address"."""
import ctypes, math, os, signal, socketserver, struct, sys, threading, time
PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 5020
N = 100
coils, inputs, holding, inreg = [0]*N, [0]*N, [0]*N, [0]*N
lock, start = threading.RLock(), time.time()
door_by_hand = False

def put(table, a, fmt, v, low=False):
    w = list(struct.unpack('>%dH' % (struct.calcsize(fmt)//2), struct.pack(fmt, v)))
    table[a:a+len(w)] = w[::-1] if low else w

put(holding, 0, '>H', 215); put(holding, 1, '>h', -50); put(holding, 2, '>I', 100000)
put(holding, 4, '>f', 21.5); put(holding, 6, '>f', 21.5, low=True)

def tick():
    t = time.time() - start
    put(inreg, 0, '>H', int(t) % 65536)                       # seconds since the start
    put(inreg, 1, '>h', round(200 + 100*math.sin(t/10)))      # 10.0 to 30.0 with factor 0.1
    put(inreg, 2, '>I', 123456 + int(t))                      # an energy meter
    put(inreg, 4, '>f', 230 + 5*math.sin(t/7))                # a voltage
    if not door_by_hand: inputs[0] = int(t) // 20 % 2         # a door, every 20 s
    inputs[1] = coils[0]                                      # feedback of coil 0

def say(*a): print(time.strftime('%H:%M:%S'), *a, flush=True)

def answer(b):
    f = b[0]
    err = lambda c: bytes([f | 128, c])
    if f not in (1, 2, 3, 4, 5, 6, 15, 16): return err(1)
    a, x = struct.unpack('>HH', b[1:5])
    with lock:
        tick()
        if f <= 4:
            if not 1 <= x <= N: return err(3)
            if a + x > N: return err(2)
            v = {1: coils, 2: inputs, 3: holding, 4: inreg}[f][a:a+x]
            if f <= 2:
                o = bytearray((x+7)//8)
                for i, bit in enumerate(v): o[i//8] |= bit << i % 8
            else: o = struct.pack('>%dH' % x, *v)
            return bytes([f, len(o)]) + bytes(o)
        if a + (x if f > 6 else 1) > N: return err(2)
        if f == 5:
            if x not in (0, 0xFF00): return err(3)
            coils[a] = int(x > 0); say('WRITE coil', a, '=', 'on' if x else 'off')
        elif f == 6: holding[a] = x; say('WRITE holding', a, '=', x)
        elif f == 16:
            if len(b) != 6 + 2*x or b[5] != 2*x or not x: return err(3)
            holding[a:a+x] = struct.unpack('>%dH' % x, b[6:])
            say('WRITE holding', a, '=', list(holding[a:a+x]), 'float %g' % struct.unpack('>f', b[6:10])[0] if x == 2 else '')
        else:
            if len(b) != 6 + (x+7)//8 or not x: return err(3)
            for i in range(x): coils[a+i] = b[6+i//8] >> i % 8 & 1
            say('WRITE coils', a, '=', coils[a:a+x])
        return b[:5]

class H(socketserver.StreamRequestHandler):
    def handle(self):
        say('connected', self.client_address[1])
        try:
            while True:
                h = self.rfile.read(7)
                if len(h) < 7: break
                t, p, l, u = struct.unpack('>HHHB', h)
                if p or not 6 <= l <= 254: break
                b = self.rfile.read(l-1)
                if len(b) < l-1: break
                r = answer(b)
                self.wfile.write(struct.pack('>HHHB', t, 0, len(r)+1, u) + r)
        except OSError: pass
        say('closed', self.client_address[1])

class S(socketserver.ThreadingTCPServer): daemon_threads = True

POINTS = """
  Name           Table              Address  Type     Word order  Factor  Writable  You should see
  -------------  -----------------  -------  -------  ----------  ------  --------  -------------------------
  Seconds        Input register     0        uint16   -           1       no        counts up
  Temperature    Input register     1        int16    -           0.1     no        10 to 30, moving
  Energy         Input register     2        uint32   High first  1       no        123456, rising
  Voltage        Input register     4        float32  High first  1       no        225 to 235, moving
  Door           Discrete input     0        -        -           -       no        changes every 20 s
  Lamp feedback  Discrete input     1        -        -           -       no        follows Lamp
  Lamp           Coil               0        -        -           -       yes       off
  Counter        Holding register   0        uint16   -           1       yes       215
  Negative       Holding register   1        int16    -           1       yes       -50
  Big number     Holding register   2        uint32   High first  1       yes       100000
  Setpoint       Holding register   4        float32  High first  1       yes       21.5
  Setpoint low   Holding register   6        float32  Low first   1       yes       21.5
"""
HELP = 'Type: door on | door off | door auto | set <holding address> <0-65535> | show | points | quit   (Ctrl+C stops too)'

def stop(*_):
    os.write(1, b'stopped\n')
    os._exit(0)  # at once, whatever a connection or the console is waiting for

def commands():
    global door_by_hand
    for line in sys.stdin:
        w = line.split()
        try:
            with lock:
                if w[:1] == ['door'] and w[1] in ('on', 'off', 'auto'):
                    door_by_hand = w[1] != 'auto'
                    if door_by_hand: inputs[0] = int(w[1] == 'on')
                elif w[:1] == ['set']:
                    a, v = int(w[1]), int(w[2])
                    if not (0 <= v <= 65535 and 0 <= a < N): raise ValueError
                    holding[a] = v
                elif w == ['show']:
                    tick(); print('coils', coils[:8], 'inputs', inputs[:2], 'holding', holding[:8], 'input registers', inreg[:6])
                elif w == ['points']: print(POINTS)
                elif w and w[0] in ('quit', 'exit', 'stop', 'q'): stop()
                elif w: raise ValueError
        except (ValueError, IndexError): print('Not understood.', HELP)

if __name__ == '__main__':
    ctypes.windll.kernel32.SetConsoleCtrlHandler(None, False)  # a starting program may hand down "ignore Ctrl+C"
    signal.signal(signal.SIGINT, stop)
    signal.signal(signal.SIGBREAK, stop)
    try: server = S(('127.0.0.1', PORT), H)
    except OSError: sys.exit(f'Port {PORT} is in use: the simulator already runs in another window.')
    threading.Thread(target=server.serve_forever, daemon=True).start()
    print(f'Modbus test device.  Connector: host 127.0.0.1, port {PORT}.  Unit of every point: 1')
    print(POINTS); print(HELP, flush=True)
    threading.Thread(target=commands, daemon=True).start()
    while True: time.sleep(0.5)
