#!/usr/bin/python3
"""Local Docker protocol fixture for the managed preview binary test."""
import base64
import hashlib
import json
from pathlib import Path
import select
import socket
import sys
import time
import random
import struct
import zlib
from urllib.parse import urlsplit

config_flag, config, host_flag, host, command, *args = sys.argv[1:]
assert (config_flag, host_flag) == ('--config', '--host')
assert host.startswith('unix://') and host.endswith('.sock'), host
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


def send_cdp(message):
    sys.stdout.buffer.write(json.dumps(message).encode() + b'\x00')
    sys.stdout.buffer.flush()


def screenshot_png():
    def chunk(tag, data):
        return struct.pack('>I', len(data)) + tag + data + struct.pack('>I', zlib.crc32(tag + data))

    width = height = 320
    noise = random.Random(1)
    rows = b''.join(b'\x00' + noise.randbytes(width * 3) for _ in range(height))
    png = b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', width, height, 8, 2, 0, 0, 0))
    png += chunk(b'IDAT', zlib.compress(rows)) + chunk(b'IEND', b'')
    return base64.b64encode(png).decode()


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
    port = report['config']['Cmd'][-1]
    location = f'http://127.0.0.1:{port}/'
    startup = location + 'fixture?startup=1'
    history = [
        'about:blank', startup, location + 'redirect', startup + '#visible',
        startup + '#noise', startup + '#noise', startup + '#anchor', 'http://127.0.0.1:1/',
    ]
    history_index = 0
    history_moves = []
    partial_history_event = b''
    current_url = 'about:blank'
    attached = False
    lifecycle = False
    sample = 0
    controlled = False
    pending_click = None
    loader = 'startup-loader'
    reloaded = False
    idle_tail = b''
    report['running'] = True
    state.write_text(json.dumps(report))
    while (request := receive_cdp_message()) is not None:
        if idle_tail:
            sys.stdout.buffer.write(idle_tail)
            sys.stdout.buffer.flush()
            idle_tail = b''
        send_idle_events = False
        method = request['method']
        params = request.get('params', {})
        session = request.get('sessionId')
        event = None
        bounce = None
        if method == 'Browser.getVersion':
            result = {'protocolVersion': '1.3'}
        elif method == 'Target.attachToTarget':
            assert params == {'targetId': 'preview-page', 'flatten': True}
            assert not attached
            attached = True
            with Path.cwd().parent.joinpath("page-attachments").open("a") as log:
                log.write("attached\n")
            result = {'sessionId': 'preview-session'}
        elif method == 'Page.enable':
            assert attached and session == 'preview-session'
            result = {}
        elif method == 'Page.setLifecycleEventsEnabled':
            assert attached and session == 'preview-session' and params == {'enabled': True}
            lifecycle = True
            result = {}
        elif method in ('Network.enable', 'Runtime.enable'):
            assert attached and session == 'preview-session'
            result = {}
        elif method == 'Page.navigate':
            assert attached and lifecycle and session == 'preview-session'
            if report['config']['Cmd'][-2:] == ['public-socks', '1080']:
                # Simulate the document start entirely offline. No real DNS or site requests.
                # Exercise the actual mounted relay. This loopback destination
                # is rejected by policy during parsing, before DNS or TCP.
                with socket.socket(socket.AF_UNIX) as proxy:
                    proxy.settimeout(2)
                    proxy.connect(report['mounts'][0]['Source'])
                    proxy.sendall(b'\x05\x01\x00')
                    assert proxy.recv(2, socket.MSG_WAITALL) == b'\x05\x00'
                    proxy.sendall(b'\x05\x01\x00\x01\x7f\x00\x00\x01\x00\x50')
                    assert proxy.recv(10, socket.MSG_WAITALL) == b'\x05\x02\x00\x01' + bytes(6)
                current_url = params['url']
                site = urlsplit(current_url)
                assert site.scheme == 'https' and site.netloc in ('public.example.test', 'another.example.test')
                with (Path.cwd().parent / 'public-navigations').open('a') as log:
                    log.write(current_url + '\n')
                controlled = True
                loader = 'public-' + str(request['id'])
                send_cdp({'method': 'Network.requestWillBeSent', 'sessionId': session, 'params': {
                    'requestId': loader, 'wallTime': time.time(), 'type': 'Document',
                    'request': {'url': current_url + '?token=private', 'method': 'GET'},
                }})
                send_cdp({'method': 'Network.responseReceived', 'sessionId': session, 'params': {
                    'requestId': loader, 'response': {'url': current_url + '?token=private', 'status': 200},
                }})
                send_cdp({'method': 'Runtime.executionContextsCleared', 'sessionId': session, 'params': {}})
                send_cdp({'method': 'Runtime.executionContextCreated', 'sessionId': session, 'params': {
                    'context': {'id': 42, 'uniqueId': 'context-' + loader, 'origin': 'https://' + site.netloc,
                                'auxData': {'isDefault': True, 'frameId': 'main-frame'}},
                }})
                send_cdp({'method': 'Runtime.consoleAPICalled', 'sessionId': session, 'params': {
                    'executionContextId': 42, 'timestamp': time.time() * 1000, 'type': 'log',
                    'args': [{'type': 'string', 'value': 'shared fixture event'}],
                }})
                result = {'frameId': 'main-frame', 'loaderId': loader}
                event = {'method': 'Page.lifecycleEvent', 'sessionId': session, 'params': {
                    'frameId': 'main-frame', 'loaderId': loader, 'name': 'DOMContentLoaded',
                }}
            elif current_url == 'about:blank':
                current_url = params['url']
                assert current_url == location + 'fixture?startup=1'
                target = urlsplit(current_url)
                # The approved request travels through the browser's sole origin relay.
                with socket.socket(socket.AF_UNIX) as relay:
                    relay.settimeout(3)
                    relay.connect(report['mounts'][0]['Source'])
                    relay.sendall(f'GET {target.path}?{target.query} HTTP/1.1\r\nHost: {target.netloc}\r\nConnection: close\r\n\r\n'.encode())
                    with relay.makefile('rb') as response:
                        assert b'preview-ok:/fixture?startup=1' in response.read(4096)
                def network(method, request_id, session_id=session, **params):
                    send_cdp({'method': 'Network.' + method, 'sessionId': session_id,
                              'params': {'requestId': request_id, **params}})

                network('requestWillBeSent', 'document', request={'url': current_url, 'method': 'GET'})
                network('responseReceived', 'document', response={'url': current_url, 'status': 200})
                network('loadingFinished', 'document')
                missing_url = location + 'missing'
                network('requestWillBeSent', 'fetch', request={'url': missing_url, 'method': 'POST'})
                network('loadingFailed', 'fetch', errorText='net::ERR_ABORTED')
                foreign_url = 'https://fixture.invalid/unapproved'
                network('requestWillBeSent', 'cross', request={'url': foreign_url, 'method': 'GET'})
                network('responseReceived', 'cross', response={'url': foreign_url, 'status': 499})
                network('requestWillBeSent', 'foreign', 'other-session', request={'url': current_url, 'method': 'GET'})
                network('responseReceived', 'foreign', 'other-session', response={'url': current_url, 'status': 499})
                def runtime(method, **params):
                    send_cdp({'method': 'Runtime.' + method, 'sessionId': session, 'params': params})

                origin = target.scheme + '://' + target.netloc
                runtime('executionContextCreated', context={
                    'id': 42, 'origin': origin, 'auxData': {'isDefault': True},
                })
                runtime('consoleAPICalled', executionContextId=42, type='warning', args=[
                    {'type': 'string', 'value': 'preview warning'}, {'type': 'number', 'value': 42},
                ])
                runtime('exceptionThrown', exceptionDetails={
                    'executionContextId': 42, 'text': 'Uncaught',
                    'exception': {'description': 'TypeError: fixture failed\n    at main (script.js:1)'},
                })
                runtime('executionContextDestroyed', executionContextId=42)
                runtime('consoleAPICalled', executionContextId=42, type='error', args=[{'value': 'closed'}])
                runtime('executionContextCreated', context={
                    'id': 43, 'origin': 'https://fixture.invalid', 'auxData': {'isDefault': True},
                })
                runtime('consoleAPICalled', executionContextId=43, type='error', args=[{'value': 'foreign'}])
                runtime('executionContextCreated', context={
                    'id': 44, 'origin': origin, 'auxData': {'isDefault': False},
                })
                runtime('consoleAPICalled', executionContextId=44, type='error', args=[{'value': 'isolated'}])
                result = {'frameId': 'main-frame', 'loaderId': 'startup-loader'}
                event = {'method': 'Page.lifecycleEvent', 'sessionId': session, 'params': {
                    'frameId': 'main-frame', 'loaderId': 'startup-loader', 'name': 'DOMContentLoaded',
                }}
                send_cdp({**event, 'params': {**event['params'], 'loaderId': 'old-loader'}})
                marker = Path.cwd().parent / 'startup-navigation'
                if not marker.exists():
                    marker.touch()
                    send_cdp(event)
                    event = None
            else:
                previous = urlsplit(current_url)
                current_url = params['url']
                assert urlsplit(current_url)._replace(fragment='') == previous._replace(fragment='')
                if current_url == location + 'fixture?startup=1#agent':
                    Path.cwd().parent.joinpath('agent-navigation').touch(exist_ok=False)
                else:
                    assert current_url in (location + 'fixture?startup=1#open', location + 'fixture?startup=1#anchor')
                controlled = True
                history_index = 6
                result = {'frameId': 'main-frame'}
        elif method == 'Page.getFrameTree':
            assert attached and lifecycle and session == 'preview-session'
            document_url, _, fragment = current_url.partition('#')
            frame = {'id': 'main-frame', 'loaderId': loader, 'url': document_url}
            if fragment:
                frame['urlFragment'] = '#' + fragment
            result = {'frameTree': {'frame': frame}}
        elif method == 'Page.createIsolatedWorld':
            assert attached and session == 'preview-session'
            assert request['params'] == {'frameId': 'main-frame', 'worldName': 'jait-preview-inspection'}
            result = {'executionContextId': 73}
        elif method == 'Runtime.callFunctionOn' and request['params']['functionDeclaration'].startswith('function editableFocus('):
            assert attached and session == 'preview-session'
            params = request['params']
            assert params['executionContextId'] == 73 and params['returnByValue'] and params['silent']
            assert params['arguments'] == [{'value': current_url}]
            result = {'result': {'type': 'boolean', 'value': True}}
        elif method == 'Runtime.callFunctionOn':
            assert attached and session == 'preview-session'
            params = request['params']
            assert params['executionContextId'] == 73 and params['returnByValue']
            assert params['functionDeclaration'].startswith('// A fixed CDP function')
            expected_url, selector, operation = (argument['value'] for argument in params['arguments'])
            assert expected_url == current_url
            assert selector is None or selector not in params['functionDeclaration']
            fixture_root = Path.cwd().parent
            if (fixture_root / 'delayed-private-log').exists():
                send_cdp({'method': 'Runtime.consoleAPICalled', 'sessionId': session, 'params': {
                    'executionContextId': 42, 'timestamp': 1, 'type': 'log',
                    'args': [{'type': 'string', 'value': 'private event'}],
                }})
            block = fixture_root / 'hold-inspection'
            if block.exists():
                (fixture_root / 'inspection-requested').touch()
                deadline = time.monotonic() + 2
                while block.exists() and time.monotonic() < deadline:
                    time.sleep(0.01)
                assert not block.exists(), 'inspection release missing'
            button = {'tagName': 'button', 'role': 'button', 'name': 'Save draft', 'selector': '#save-draft'}
            page = {'url': expected_url, 'title': 'Fixture page', 'text': 'Manage drafts',
                    'activeElement': button, 'dialogs': [], 'elements': [button, {'name': 'Cancel'}],
                    'scrollPosition': {'x': 0, 'y': 10, 'height': 720}, 'documentTimeOrigin': 12345,
                    'visualContent': {'canvas': False, 'iframe': True},
                    'obstruction': {'hasModal': False, 'dialogCount': 0, 'notes': [], 'topLayer': []}}
            if operation is not None and operation['kind'] in ('reviewClick', 'click'):
                assert report['config']['Cmd'][-2:] == ['public-socks', '1080']
                assert selector == button['selector']
                review = {**button, 'documentUrl': current_url, 'destination': current_url,
                          'label': button['name'], 'kind': 'control', 'method': None, 'fields': None}
                if operation['kind'] == 'reviewClick':
                    assert operation['ticket'] and operation['selector'] == selector
                    pending_click = (operation['ticket'], review)
                    page = {'url': expected_url, 'interactionApplied': True, 'clickReview': review}
                else:
                    assert pending_click == (operation['ticket'], operation['review'])
                    pending_click = None
                    (fixture_root / 'public-clicked').touch(exist_ok=False)
                    send_cdp({'id': request['id'], 'sessionId': session,
                              'result': {'result': {'type': 'object', 'value': {'clickApplied': True}}}})
                    continue
            elif operation is not None and operation['kind'] == 'fill':
                assert selector == '#fixture-password'
                assert operation == {'kind': 'fill', 'expected': None, 'password': True, 'value': ' fixture value '}
                page = {'url': expected_url, 'documentTimeOrigin': 12345, 'interactionApplied': True}
                selector = None
            elif operation is not None:
                assert operation['kind'] == 'scroll' and selector is None
                assert operation == {'kind':'scroll', 'x':0, 'y':125}
                page['scrollPosition']['y'] = 125
                page['interactionApplied'] = True
            target = None if selector is None else (
                {**button, 'found': True, 'visible': selector == '#save-draft', 'obscured': False}
                if selector in ('#save-draft', '#hidden')
                else {'selector': selector, 'found': False})
            result = {'result': {'type': 'object', 'value': {'page': page, 'target': target}}}
        elif method == 'Page.getLayoutMetrics':
            assert attached and session == 'preview-session'
            result = {'cssContentSize': {'width': 320, 'height': 240}, 'contentSize': {'width': 320, 'height': 240}}
        elif method == 'Page.captureScreenshot':
            assert attached and session == 'preview-session'
            assert request['params']['format'] == 'png' and request['params']['fromSurface'] is True
            assert set(request['params']) <= {'format', 'fromSurface', 'captureBeyondViewport', 'clip'}
            fixture_root = Path.cwd().parent
            block = fixture_root / 'hold-screenshot'
            if block.exists():
                (fixture_root / 'screenshot-requested').touch()
                deadline = time.monotonic() + 2
                while block.exists() and time.monotonic() < deadline:
                    time.sleep(0.01)
                assert not block.exists(), 'screenshot release missing'
            result = {'data': screenshot_png()}
        elif method == 'Page.reload':
            assert attached and lifecycle and session == 'preview-session'
            assert controlled and current_url.endswith('#anchor')
            event = {'method': 'Page.lifecycleEvent', 'sessionId': session, 'params': {
                'frameId': 'main-frame', 'loaderId': loader, 'name': 'DOMContentLoaded',
            }}
            send_cdp(event)
            loader = 'reload-loader'
            event = {**event, 'params': {**event['params'], 'loaderId': loader}}
            send_cdp({**event, 'params': {**event['params'], 'frameId': 'child-frame'}})
            reloaded = True
            result = {}
        elif method == 'Page.getNavigationHistory':
            assert attached and lifecycle and session == 'preview-session'
            assert current_url == history[history_index]
            result = {'currentIndex': history_index, 'entries': [
                {'id': index, 'url': url} for index, url in enumerate(history)
            ]}
        elif method == 'Runtime.evaluate' and report['config']['Cmd'][-2:] == ['public-socks', '1080']:
            assert attached and session == 'preview-session'
            assert params['uniqueContextId'] == 'context-' + loader
            assert params['expression'] == 'document.title' and params['timeout'] == 30000
            assert params['returnByValue'] and params['awaitPromise']
            assert not params['allowUnsafeEvalBlockedByCSP']
            (Path.cwd().parent / 'public-evaluated').touch(exist_ok=False)
            result = {'result': {'type': 'string', 'value': 'Fixture page'}}
        elif method == 'Runtime.evaluate':
            assert attached and lifecycle and session == 'preview-session'
            assert params['returnByValue'] and params['expression'].startswith('[performance.timeOrigin,')
            result = {'result': {'value': [1, 'Reloaded page', 0, 0 if history_index == 1 else 100, 30]}}
        elif method == 'Page.navigateToHistoryEntry':
            assert attached and lifecycle and session == 'preview-session'
            target = params['entryId']
            history_moves.append((history_index, target))
            expected = [(6, 5), (5, 3), (3, 2), (3, 1), (1, 2), (1, 3), (3, 4), (3, 2), (3, 1)]
            assert history_moves == expected[:len(history_moves)]
            if target == 4:
                # Acknowledge the command and stop just before a complete commit event.
                send_cdp({'id': request['id'], 'sessionId': session, 'result': {}})
                partial_history_event = json.dumps({
                    'method': 'Page.navigatedWithinDocument', 'sessionId': session, 'params': {
                        'frameId': 'child-frame', 'url': history[target],
                    },
                }).encode() + b'\0'
                sys.stdout.buffer.write(partial_history_event[:30])
                sys.stdout.buffer.flush()
                Path.cwd().parent.joinpath('history-command-pending').touch()
                continue
            previous = history_index
            history_index = target
            current_url = history[target]
            result = {}
            if target == 2:
                loader = f'redirect-loader-{len(history_moves)}'
                send_cdp({'method': 'Page.frameNavigated', 'sessionId': session, 'params': {'frame': {
                    'id': 'main-frame', 'url': current_url, 'loaderId': loader,
                }}})
                event = {'method': 'Page.lifecycleEvent', 'sessionId': session, 'params': {
                    'frameId': 'main-frame', 'loaderId': loader, 'name': 'DOMContentLoaded',
                }}
                bounce = previous
            else:
                event = {'method': 'Page.navigatedWithinDocument', 'sessionId': session, 'params': {
                    'frameId': 'main-frame', 'url': current_url,
                }}
                send_cdp({**event, 'params': {**event['params'], 'frameId': 'child-frame'}})
        elif method == 'Target.detachFromTarget':
            assert attached and params == {'sessionId': 'preview-session'}
            if partial_history_event:
                sys.stdout.buffer.write(partial_history_event[30:])
                sys.stdout.buffer.flush()
                partial_history_event = b''
            attached = False
            result = {}
        else:
            assert method == 'Target.getTargets'
            detach = Path.cwd().parent / 'detach-preview-target'
            if attached and detach.exists():
                detach.unlink()
                attached = False
                lifecycle = False
                send_cdp({'method': 'Target.detachedFromTarget', 'params': {'sessionId': 'preview-session'}})
            if current_url == 'about:blank':
                url, title = current_url, ''
            elif controlled:
                url, title = current_url, 'Reloaded page' if reloaded else 'Startup page'
            elif sample == 0:
                url, title = current_url, 'Startup page'
                sample += 1
                send_idle_events = True
            else:
                with Path.cwd().parent.joinpath('metrics-requests').open('a') as log:
                    log.write(f'{sample}\n')
                url, title = {
                    1: (current_url, 'Same URL, new title'),
                    2: ('file:///private/fixture.html', 'Internal'),
                    3: (location + 'popup', 'Ambiguous'),
                }.get(sample, (location + 'next#history', 'Next page'))
                sample += 1
            pages = [{'type': 'page', 'targetId': 'preview-page', 'url': url, 'title': title}, {'type': 'worker'}]
            if sample == 4:
                pages.append({'type': 'page', 'url': current_url, 'title': 'Original'})
            result = {'targetInfos': pages}
        response = {'id': request['id'], 'result': result}
        if session is not None:
            response['sessionId'] = session
        send_cdp(response)
        if send_idle_events:
            # Send more than a pipe can hold before any new command arrives.
            idle_event = {'method': 'Target.targetInfoChanged', 'params': {'fixture': 'x' * 16384}}
            for _ in range(128):
                send_cdp(idle_event)
            # Start an oversized event and leave its delimiter for the next
            # command's reader. The following reply must still be recognized.
            oversized = {'method': idle_event['method'], 'params': {'fixture': 'x' * 1048576}}
            wire = json.dumps(oversized).encode() + b'\x00'
            sys.stdout.buffer.write(wire[:-30])
            sys.stdout.buffer.flush()
            idle_tail = wire[-30:]
            Path.cwd().parent.joinpath('idle-browser-events-drained').touch()
        if event is not None:
            if method == 'Page.reload':
                assert not select.select([sys.stdin], [], [], 0.15)[0], 'reload detached before the main document was ready'
            send_cdp(event)
        if bounce is not None:
            time.sleep(0.05)
            history_index = bounce
            current_url = history[bounce]
            # Cached document restores have no new DOMContentLoaded event.
            url, _, fragment = current_url.partition('#')
            send_cdp({'method': 'Page.frameNavigated', 'sessionId': session, 'params': {
                'type': 'BackForwardCacheRestore', 'frame': {
                    'id': 'main-frame', 'loaderId': 'reload-loader', 'url': url,
                    'urlFragment': f'#{fragment}' if fragment else '',
                },
            }})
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
