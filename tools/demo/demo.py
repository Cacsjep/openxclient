"""The demo server of OpenXClient: Modbus TCP, OPC UA, MQTT and SNMP in one program, with the values of an invented
plant, on this computer only. It also sets up an OpenXClient to show them (setup.py); what is there already stays.

    python tools\\demo\\demo.py                       asks for the sign-in of an administrator; Enter: servers only
    python tools\\demo\\demo.py --cred <file>         user name on line 1, password on line 2
    python tools\\demo\\demo.py --servers             servers only

Needs Python 3.10 and the package asyncua (python -m pip install asyncua)."""
import argparse, asyncio, getpass, importlib.util, sys, time

import modbus, mqtt, opcua, setup, snmp
from plant import Plant


def say(line):
    print(time.strftime('%H:%M:%S'), line, flush=True)


def sign_in(args):
    if args.servers:
        return None
    if args.cred:
        with open(args.cred, encoding='utf-8-sig') as f:
            lines = f.read().splitlines()
        if len(lines) < 2:
            sys.exit('The file of --cred holds the user name on line 1 and the password on line 2.')
        return lines[0], lines[1]
    user = input(f'Administrator of {args.oxc} (Enter: start the servers only): ').strip()
    return (user, getpass.getpass('Password: ')) if user else None


async def main(args, who):
    plant = Plant()
    running = []
    for name, port, start in (('Modbus TCP', args.modbus, lambda: modbus.start(plant, args.modbus)), ('SNMP', args.snmp, lambda: snmp.start(plant, args.snmp, args.traps)),
                              ('MQTT', args.mqtt, lambda: mqtt.start(plant, args.mqtt)), ('OPC UA', args.opcua, lambda: opcua.start(plant, args.opcua))):
        try:
            made = start()
            running.append(await made if asyncio.iscoroutine(made) else made)
        except OSError as e:
            sys.exit(f'{name} cannot start on port {port}: {e.strerror or e}. Does the demo server run already?')
        say(f'{name:<10} 127.0.0.1:{port}')

    async def live():
        while True:
            plant.tick()
            await asyncio.sleep(.5)

    async def put():
        try:
            await asyncio.to_thread(setup.run, args.oxc, *who, args, say)
        except setup.Refused as e:
            say(f'Not set up: {e}')
        say('The servers run. Ctrl+C stops them.')

    await asyncio.gather(live(), *([put()] if who else []), *(task for made in running if made for task in made[1:]))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--oxc', default='https://localhost:5291', help='address of OpenXClient (%(default)s)')
    parser.add_argument('--cred', help='file with the sign-in of an administrator')
    parser.add_argument('--servers', action='store_true', help='start the servers only')
    for name, port in (('modbus', 15020), ('opcua', 14840), ('mqtt', 11883), ('snmp', 11161), ('traps', 11162)):
        parser.add_argument(f'--{name}', type=int, default=port, metavar='PORT', help='%(default)s')
    args = parser.parse_args()
    if not importlib.util.find_spec('asyncua'):
        sys.exit('The package asyncua is missing: python -m pip install asyncua')
    try:
        asyncio.run(main(args, sign_in(args)))
    except (KeyboardInterrupt, EOFError):
        print('stopped')
