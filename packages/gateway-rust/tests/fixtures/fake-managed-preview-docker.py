#!/usr/bin/python3
"""Local Docker protocol fixture for the managed preview binary test."""
import hashlib
import json
from pathlib import Path
import socket
import sys

config_flag, config, host_flag, host, command, *args = sys.argv[1:]
assert (config_flag, host_flag, host) == ('--config', '--host', 'unix:///run/jait-preview-fixture.sock')
assert Path(config) == Path.cwd()


def report_file(container_id):
    return Path(f'{container_id}.json')


def receive_cdp_message():
    message = bytearray()
    while True:
        char = sys.stdin.buffer.read(1)
        if not char:
            return None
        if char == b'\x00':
            return json.loads(message)
        message.extend(char)


if command == 'create':
    name = args[args.index('--name') + 1]
    attempt = name.removeprefix('jait-preview-browser-')
    container_id = hashlib.sha256(attempt.encode()).hexdigest()
    assert f'dev.jait.preview-attempt={attempt}' in args
    assert {'--network=none', '--pull=never', '--read-only'} <= set(args)
    assert not any(arg.startswith('--publish') for arg in args)
    mount = args[args.index('--mount') + 1]
    source, target = mount.removeprefix('type=bind,source=').split(',target=')
    assert target == '/run/jait-preview-origin.sock,readonly'
    entrypoint, image, *cmd = args[args.index('--entrypoint') + 1:]
    report = {
        'id': container_id, 'name': '/' + name, 'attempt': attempt,
        'running': False, 'ports': None, 'networks': {},
        'config': {
            'Image': image, 'User': args[args.index('--user') + 1], 'Tty': False,
            'OpenStdin': True, 'Entrypoint': [entrypoint], 'Cmd': cmd,
        },
        'host': {
            'NetworkMode': 'none', 'IpcMode': 'private', 'PidMode': '',
            'ReadonlyRootfs': True, 'Privileged': False, 'CapDrop': ['ALL'],
            'SecurityOpt': ['no-new-privileges'], 'PublishAllPorts': False,
            'Tmpfs': {'/tmp': 'rw,nosuid,nodev,size=128m,mode=1777'},
        },
        'mounts': [{
            'Type': 'bind', 'Source': source, 'Destination': '/run/jait-preview-origin.sock',
            'Propagation': 'rprivate', 'RW': False,
        }],
    }
    report_file(container_id).write_text(json.dumps(report))
    Path(name).write_text(container_id)
    print(container_id)
elif command == 'inspect':
    reference = args[-1]
    container_id = Path(reference).read_text() if reference.startswith('jait-preview-browser-') else reference
    print(report_file(container_id).read_text())
elif command == 'start':
    assert args[:2] == ['--attach', '--interactive']
    state = report_file(args[2])
    report = json.loads(state.read_text())
    # The isolated browser can reach the admitted origin through the sole bind.
    with socket.socket(socket.AF_UNIX) as relay:
        relay.settimeout(3)
        relay.connect(report['mounts'][0]['Source'])
        port = report['config']['Cmd'][-1]
        relay.sendall(f'GET /fixture HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n'.encode())
        with relay.makefile('rb') as response:
            assert b'preview-ok:/fixture' in response.read(4096)
    report['running'] = True
    state.write_text(json.dumps(report))
    while (request := receive_cdp_message()) is not None:
        if request['method'] == 'Browser.getVersion':
            result = {'protocolVersion': '1.3'}
        else:
            assert request['method'] == 'Target.getTargets'
            with Path.cwd().parent.joinpath('metrics-requests').open('a') as log:
                log.write(f"{request['id']}\n")
            sample = request['id']
            location = f'http://127.0.0.1:{port}/'
            url, title = {
                2: (location, 'Fixture'),
                3: (location, 'Same URL, new title'),
                4: ('file:///private/fixture.html', 'Internal'),
                5: (location + 'popup', 'Ambiguous'),
            }.get(sample, (location + 'next#history', 'Next page'))
            pages = [{'type': 'page', 'url': url, 'title': title}, {'type': 'worker'}]
            if sample == 5:
                pages.append({'type': 'page', 'url': location, 'title': 'Original'})
            result = {'targetInfos': pages}
        response = {'id': request['id'], 'result': result}
        sys.stdout.buffer.write(json.dumps(response).encode() + b'\x00')
        sys.stdout.buffer.flush()
elif command == 'exec':
    assert args[:3] == ['--interactive', '--user', '65534:65534']
    assert args[4:] == ['/usr/bin/socat', '-t', '1', 'STDIO', 'UNIX-CONNECT:/tmp/jait-preview-control/rfb.sock']
    assert json.loads(report_file(args[3]).read_text())['running']
    sys.stdout.buffer.write(b'RFB 003.008\n')
    sys.stdout.buffer.flush()
    assert sys.stdin.buffer.read(12) == b'RFB 003.008\n'
    sys.stdout.buffer.write(b'\x01\x01')
    sys.stdout.buffer.flush()
    sys.stdin.buffer.read()
elif command == 'rm':
    flag, container_id = args
    assert flag == '-f'
    report = json.loads(report_file(container_id).read_text())
    report_file(container_id).unlink()
    Path(report['name'][1:]).unlink()
    Path.cwd().parent.joinpath(f'removed-{container_id}').touch()
else:
    raise AssertionError(f'Unexpected Docker command {command}')
