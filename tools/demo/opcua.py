"""OPC UA: the production line, without security and sign-in. Needs the package asyncua."""
import asyncio, logging

NAMESPACE = 'urn:openxclient:demo'


async def start(plant, port):
    from asyncua import Server, ua
    logging.getLogger('asyncua').setLevel(logging.CRITICAL)
    server = Server()
    await server.init()
    server.set_endpoint(f'opc.tcp://127.0.0.1:{port}/demo')
    server.set_server_name('OpenXClient demo line')
    server.set_security_policy([ua.SecurityPolicyType.NoSecurity])
    space = await server.register_namespace(NAMESPACE)
    line = await server.nodes.objects.add_object(ua.NodeId('Line', space), ua.QualifiedName('Line', space))
    kinds, nodes = ua.VariantType, {}
    now = {
        'Speed': (kinds.Double, lambda: round(plant.speed, 1)), 'Oven': (kinds.Double, lambda: round(plant.oven, 1)),
        'Pieces': (kinds.Int64, lambda: int(plant.pieces)), 'Rejects': (kinds.Int64, lambda: plant.rejects),
        'Running': (kinds.Boolean, lambda: plant.running), 'State': (kinds.String, lambda: plant.state),
        'Setpoint': (kinds.Double, lambda: plant.setpoint),
    }
    for name, (kind, value) in now.items():
        nodes[name] = await line.add_variable(ua.NodeId(f'Line.{name}', space), ua.QualifiedName(name, space), value(), kind)
    await nodes['Setpoint'].set_writable()
    await server.start()

    async def follow():
        told = plant.setpoint
        while True:
            # A client writes the setpoint here, a Modbus one at the plant.
            written = await nodes['Setpoint'].read_value()
            if written != told:
                plant.setpoint = min(200.0, max(0.0, float(written)))
            told = plant.setpoint
            for name, (kind, value) in now.items():
                await nodes[name].write_value(value(), kind)
            await asyncio.sleep(1)

    return server, asyncio.create_task(follow())
