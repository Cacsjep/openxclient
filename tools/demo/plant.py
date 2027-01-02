"""The invented plant behind the demo server: every protocol shows a part of the same values."""
import math, random, time

# A loop the vehicle drives, in a public park: middle and half axes in degrees.
MIDDLE, HALF = (48.2100, 16.4200), (0.0022, 0.0048)
ROUND = 120  # seconds of one round
GATE_OPEN_FOR = 15


def near(value, goal, share):
    """A step from a value towards its goal."""
    return value + (goal - value) * share


class Plant:
    def __init__(self):
        self.start = self.last = time.time()
        # What a client may write.
        self.light, self.gate, self.setpoint, self.battery_limit = True, False, 120.0, 30
        # What follows from it and from time.
        self.power, self.voltage, self.energy, self.door = 38.0, 230.0, 48210.0, False
        self.state, self.speed, self.oven, self.pieces, self.rejects = 'Running', 115.0, 178.0, 1840.0, 21
        self.temperature, self.humidity, self.co2, self.people = 21.5, 45.0, 620.0, 9
        self.mains, self.battery, self.load = True, 100.0, 34.0
        self.gate_since = self.last
        self.message, self.lat, self.lon, self.vehicle_speed = '', *MIDDLE, 0.0

    @property
    def running(self):
        return self.state == 'Running'

    @property
    def ups(self):
        if self.mains:
            return 'On mains' if self.battery > 99 else 'Charging'
        return 'Battery low' if self.battery < self.battery_limit else 'On battery'

    def set_gate(self, open_):
        self.gate, self.gate_since = open_, time.time()

    def tick(self):
        now = time.time()
        dt, self.last = min(now - self.last, 5), now
        t, wave = now - self.start, lambda seconds: math.sin(now * 2 * math.pi / seconds)
        noise = lambda size: random.gauss(0, size)

        # The line: seven minutes, with a fault and a setup in them.
        at = t % 420
        self.state = 'Fault' if 230 <= at < 265 else 'Setup' if 265 <= at < 300 else 'Running'
        self.speed = max(0, near(self.speed, self.setpoint if self.running else 0, min(1, dt / 6)) + (noise(.5) if self.running else 0))
        self.oven = near(self.oven, (150 + self.setpoint / 4) if self.running else 120, min(1, dt / 40)) + noise(.15)
        self.pieces += self.speed * dt / 60
        if random.random() < self.speed * dt / 60 * .01:
            self.rejects += 1

        # The building: people come and go, and the air follows them.
        self.people = max(0, round(12 + 9 * wave(600) + 2 * wave(97)))
        self.co2 = near(self.co2, 450 + 45 * self.people, min(1, dt / 45)) + noise(2)
        self.temperature = near(self.temperature, 20 + self.people * .12 + self.speed / 60, min(1, dt / 90)) + noise(.01)
        self.humidity = min(90, max(20, near(self.humidity, 42 + 8 * wave(900), min(1, dt / 60)) + noise(.05)))
        self.door = t % 75 < 12
        if self.gate and now - self.gate_since > GATE_OPEN_FOR:
            self.set_gate(False)
        elif not self.gate and now - self.gate_since > 50:
            self.set_gate(True)

        # Energy, and a mains failure of 50 seconds every eight minutes.
        self.mains = not 300 <= t % 480 < 350
        self.battery = min(100, max(5, self.battery + (dt * .5 if self.mains else -dt * 1.7)))
        self.load = 32 + 4 * wave(180) + self.people * .4
        self.power = max(0, near(self.power, 14 + self.speed * .22 + (4 if self.light else 0) + self.people * .2, min(1, dt / 4)) + noise(.25))
        self.voltage = 230 + 2.5 * wave(140) + noise(.2)
        self.energy += self.power * dt / 3600

        turn = t * 2 * math.pi / ROUND
        self.lat, self.lon = MIDDLE[0] + HALF[0] * math.sin(turn), MIDDLE[1] + HALF[1] * math.cos(turn)
        self.vehicle_speed = 35 + 6 * math.sin(2 * turn) + noise(.4)
        self.message = ('Mains failure, the UPS carries the plant' if not self.mains
                        else 'Line stopped: jam at station 3' if self.state == 'Fault'
                        else 'Line is being set up' if self.state == 'Setup'
                        else 'Air in the hall is used up' if self.co2 > 1200
                        else 'All good')
