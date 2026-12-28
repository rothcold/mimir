"""Real Hermes Gateway against a synthetic integration authority, not a Host server."""
import base64
import json
import os
import secrets
import socket
import ssl
import subprocess
import sys
import threading
import time
import uuid
from contextlib import contextmanager
from http.client import HTTPSConnection
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


sys.path[:0] = [str(Path(__file__).resolve().parents[1] / g) for g in ('hermes',)]

import fixture_model  # noqa: E402

profile = Path(os.environ.get('HERMES_HOME', '/')).resolve()
scratch = profile.parent
if (profile.name != 'profile' or scratch.parent != Path('/tmp')  # noqa: S108 - fixed fixture namespace mount
        or not scratch.name.startswith('rothcold-host-hermes.')
        or Path(os.environ.get('HOME', '/')).resolve() != scratch / 'home'
        or {name for _, name in socket.if_nameindex()} != {'lo'}):
    raise RuntimeError('Use script/test-host-hermes in its disposable network and home.')


def uuid_string():
    return str(uuid.uuid4())


def wait_for(predicate, timeout=35):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if result := predicate():
            return result
        time.sleep(.05)
    raise AssertionError(f'Timed out waiting for {predicate.__code__.co_firstlineno}')


class IntegrationFixture:
    def __init__(self, authority):
        self.authority = authority
        self.lock = threading.Lock()
        self.token = secrets.token_urlsafe(40)
        self.consumer = None
        self.push_only = set()
        self.bad_requests = []
        self.requests = []
        self.turns = []
        self.break_poll = self.drop_final_receipt = self.revoked = self.redirect = self.oversized_json = False
        self.title = {'claim': uuid_string(), 'text': fixture_model.TITLE_CASES['opener'][0]}
        self.avatar = uuid_string()
        self.profile_sync: str | None = None

    def add(self, chat, text, *, attachments=(), workspace=False):
        turn = {'chat': chat, 'id': uuid_string(), 'title': 'Fixture thread', 'text': text,
                'attachments': list(attachments)}
        if workspace:
            turn['workspace_capability'] = secrets.token_urlsafe(32)
        saved = {'turn': turn, 'state': 'queued', 'connection': None}
        with self.lock:
            self.turns.append(saved)
        return saved

    def matching(self, route, predicate=lambda row: True):
        with self.lock:
            return [row for row in self.requests if row['route'] == route and predicate(row)]

    def find(self, turn_id):
        return next((t for t in self.turns if t['turn']['id'] == turn_id), None)

    def handle(self, route, is_get, body, headers):
        with self.lock:
            connection = headers.get('X-Rothcold-Connection')
            turn_header = headers.get('X-Rothcold-Turn')
            row = {'route': route, 'body': body, 'connection': connection, 'turn': turn_header}
            self.requests.append(row)
            status, payload = self.dispatch(route, is_get, body, headers, connection, turn_header)
            row['status'] = status
            return status, payload

    def dispatch(self, route, is_get, body, headers, connection, turn_header):
        if 'Origin' in headers or 'Cookie' in headers or headers.get('Host') != self.authority:
            self.bad_requests.append(route)
            return 400, None
        if self.revoked or headers.get('Authorization') != 'Bearer ' + self.token:
            return 401, None
        if route == 'connect' and not is_get and not connection:
            if body == {'push_only': True}:
                handle = uuid_string()
                self.push_only.add(handle)
                return 200, {'connection': handle}
            if body == {}:
                if self.redirect:
                    return 307, None
                self.consumer = uuid_string()
                for t in self.turns:
                    if t['state'] in ('reserved', 'accepted'):
                        t['state'] = 'unknown'
                return 200, {'connection': self.consumer}
            return 400, None
        if connection in self.push_only and route != 'push':
            return 401, None
        if connection is None or (connection != self.consumer and connection not in self.push_only and route != 'final'):
            return 401, None
        if is_get:
            saved = self.find(turn_header)
            if not (route.startswith('attachments/') and saved and saved['state'] == 'reserved'
                    and saved['connection'] == connection
                    and any(route == 'attachments/' + item['id'] for item in saved['turn']['attachments'])):
                return 401, None
            return 200, file_payload
        if route == 'claim':
            if self.break_poll:
                self.break_poll = False
                return 0, None  # Simulate a transport break; the old claim stays on its old connection.
            assert body['backend'] == 'hermes'
            if self.profile_sync is not None:
                sync_id, self.profile_sync = self.profile_sync, None
                return 200, {'sync_profile': True, 'sync_id': sync_id}
            blocked = {t['turn']['chat'] for t in self.turns if t['state'] in ('reserved', 'accepted', 'unknown')}
            for t in self.turns:
                if t['state'] == 'queued' and t['turn']['chat'] not in blocked:
                    t.update(state='reserved', connection=connection)
                    return 200, t['turn']
            return 200, None
        if route == 'title-claim':
            title, self.title = self.title, None
            return 200, title
        if route == 'avatar':
            assert headers['X-Rothcold-Filename'] == 'avatar.png' and headers['Content-Type'] == 'image/png'
            assert body == png
            return 200, {'id': self.avatar}
        if route in ('title-result', 'profile', 'slash-catalog', 'push'):
            if route == 'push':
                text = body.get('text')
                if not isinstance(text, str) or not text.strip() or '\0' in text or len(text) > 65536:
                    return 400, None
            return 200, {}
        saved = self.find(body.get('turn') if route in ('update', 'workspace') else body.get('id'))
        if not saved or saved['connection'] != connection or body.get('chat', saved['turn']['chat']) != saved['turn']['chat']:
            return 401, None
        if route == 'admission' and saved['state'] == 'reserved':
            saved['state'] = 'accepted' if body['accepted'] else 'rejected'
            return 200, {}
        if route == 'update' and saved['state'] in ('reserved', 'accepted'):
            return 200, {}
        if route == 'workspace' and saved['state'] == 'accepted':
            expected = saved['turn'].get('workspace_capability')
            if not expected or body.get('capability') != expected:
                return 401, None
            assert body['action'] == {'operation': 'create_category', 'name': 'Hosted fixture'}
            return 200, {'id': 'fixture-category'}
        if route == 'final' and saved['state'] in ('reserved', 'accepted', 'unknown'):
            saved.update(state='answered', answer=body['text'])
            if self.drop_final_receipt:
                self.drop_final_receipt = False
                return 0, None
            return 200, {}
        return 409, None


class HostHandler(BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        pass  # Never log authorization headers or private data.

    def handle_route(self, is_get):
        prefix = '/integration/v1/'
        if not self.path.startswith(prefix):
            with host.lock:
                host.bad_requests.append(self.path)
            return self.send_error(404)
        route = self.path.removeprefix(prefix)
        body = None
        if not is_get:
            size = int(self.headers.get('Content-Length', 0))
            limit = 1_048_576 if route == 'avatar' else 512 * 1024
            if not 0 < size <= limit:
                return self.send_error(413)
            payload = self.rfile.read(size)
            body = payload if route == 'avatar' else json.loads(payload)
        status, payload = host.handle(route, is_get, body, self.headers)
        if status == 200 and route == 'connect' and host.oversized_json:
            self.send_response(200)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Transfer-Encoding', 'chunked')
            self.end_headers()
            try:
                for _ in range(17):
                    self.wfile.write(b'10000\r\n' + b' ' * 65536 + b'\r\n')
                self.wfile.write(b'0\r\n\r\n')
            except (BrokenPipeError, ConnectionResetError):
                pass  # The client can close immediately after detecting the overflow.
            return None
        if status == 0:
            self.close_connection = True
            self.connection.shutdown(socket.SHUT_RDWR)
            return None
        raw = isinstance(payload, bytes)
        data = payload if raw else json.dumps(payload).encode()
        self.send_response(status)
        self.send_header('Content-Type', 'application/octet-stream' if raw else 'application/json')
        self.send_header('Content-Length', str(len(data)))
        if status == 307:
            self.send_header('Location', f'https://{host.authority}/never-follow-redirect')
        self.send_header('Set-Cookie', 'fixture=do-not-return')
        self.end_headers()
        self.wfile.write(data)
        return None

    def do_GET(self):
        self.handle_route(True)

    def do_POST(self):
        self.handle_route(False)


class HostedModel(fixture_model.Handler):
    def workspace(self, request, history, text):
        assert 'mimir_workspace' in [t['function']['name'] for t in request['tools']]
        results = [json.loads(m['content']) for m in history if m['role'] == 'tool']
        if not results:
            return self.completion(None, stream=request.get('stream'), tool=(0, {
                'operation': 'create_category', 'name': 'Hosted fixture',
            }))
        assert results == [{'id': 'fixture-category'}], results
        return self.completion('Hosted workspace confirmed.', stream=request.get('stream'))


def tls_fixture():
    def openssl(*args):
        subprocess.run(['/usr/bin/openssl', *args], cwd=scratch, check=True,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    # All private keys and the CA are generated in the disposable namespace and removed on exit.
    openssl('req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '1', '-subj', '/CN=Hermes Fixture CA',
            '-addext', 'keyUsage=critical,keyCertSign,cRLSign', '-keyout', 'ca.key', '-out', 'ca.pem')
    openssl('req', '-newkey', 'rsa:2048', '-nodes', '-subj', '/CN=localhost', '-keyout', 'server.key', '-out', 'server.csr')
    (scratch / 'leaf.ext').write_text('subjectAltName=DNS:localhost\nextendedKeyUsage=serverAuth\n'
                                     'basicConstraints=critical,CA:FALSE\n'
                                     'keyUsage=critical,digitalSignature,keyEncipherment\n'
                                     'authorityKeyIdentifier=keyid,issuer\n')
    openssl('x509', '-req', '-in', 'server.csr', '-CA', 'ca.pem', '-CAkey', 'ca.key', '-CAcreateserial',
            '-days', '1', '-extfile', 'leaf.ext', '-out', 'server.pem')
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(scratch / 'server.pem', scratch / 'server.key')
    return tls


@contextmanager
def running(server):
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        yield
    finally:
        server.shutdown()
        server.server_close()
        thread.join()


def check_attachment(port, *, connection, turn, file_id):
    client = HTTPSConnection('localhost', port, context=ssl.create_default_context(cafile=str(scratch / 'ca.pem')), timeout=5)
    try:
        client.request('GET', f'/integration/v1/attachments/{file_id}', headers={
            'Authorization': 'Bearer ' + host.token,
            'X-Rothcold-Connection': connection,
            'X-Rothcold-Turn': turn,
        })
        return client.getresponse().status
    finally:
        client.close()


def probe(env, *, expect_success):
    cmd = ('import asyncio, sys; from mimir.adapter import standalone_send; '
           'result = asyncio.run(standalone_send(None, sys.argv[1], "Hosted standalone push")); '
           'assert (result.get("success") is True) == (sys.argv[2] == "True"), result')
    return subprocess.run([sys.executable, '-B', '-c', cmd, standalone_chat, str(expect_success)],
                          env=env | {'PYTHONPATH': env['PYTHONPATH'] + ':' + str(profile / 'plugins')},
                          check=True, timeout=15)


def run_gateway(env, log):
    process = subprocess.Popen([os.environ['CORE'] + '/venv/bin/hermes', 'gateway', 'run'], env=env, stdout=log, stderr=log)
    try:
        run_cases(env)
        assert process.poll() is None, 'The real Gateway exited unexpectedly'
    finally:
        process.terminate()
        try:
            process.wait(10)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(5)


def run_cases(env):
    wait_for(lambda: second['state'] == 'answered')
    finals = host.matching('final')
    assert [r['body']['id'] for r in finals] == [first['turn']['id'], second['turn']['id']], finals
    assert first['answer'] == second['answer'] == fixture_model.ANSWER
    assert host.matching('attachments/' + attachment['id'])[0]['turn'] == first['turn']['id']
    assert host.matching('admission', lambda r: r['body']['accepted'] and r['status'] == 200)
    title = wait_for(lambda: host.matching('title-result'))
    assert title[0]['body']['title'] == fixture_model.TITLE_CASES['opener'][1]
    # Exercise the explicit correlated sync once the Gateway has warmed up. Its
    # optional, bounded passive startup report can time out on a loaded host.
    sync_id = uuid_string()
    with host.lock:
        host.profile_sync = sync_id
    profiles = wait_for(lambda: host.matching('profile', lambda row: row['body'].get('sync_id') == sync_id))
    assert profiles[0]['body']['avatar'] == host.avatar and profiles[0]['body']['backend'] == 'hermes'
    assert wait_for(lambda: host.matching('slash-catalog'))[0]['body']['catalog'] is not None
    assert check_attachment(port, connection=host.consumer, turn=second['turn']['id'], file_id=attachment['id']) == 401

    work = host.add(uuid_string(), 'WORKSPACE_FIXTURE: Create a named category.', workspace=True)
    wait_for(lambda: work['state'] == 'answered')
    assert work['answer'] == 'Hosted workspace confirmed.'
    assert len(host.matching('workspace', lambda r: r['body']['turn'] == work['turn']['id'])) == 1
    assert host.matching('update', lambda r: r['body'].get('turn') == work['turn']['id'] and r['status'] == 200)

    before = host.consumer
    probe(env | {'HTTPS_PROXY': 'http://127.0.0.1:1'}, expect_success=True)
    assert host.consumer == before, 'Standalone send replaced the consumer'
    pushed = host.matching('push')[-1]
    assert pushed['connection'] in host.push_only and pushed['status'] == 200
    assert check_attachment(port, connection=pushed['connection'], turn=first['turn']['id'], file_id=attachment['id']) == 401

    long_probe = ('import asyncio, sys; from mimir.adapter import standalone_send; '
                  'single = "🌲" * 65526 + "END-65536!"; '
                  'r1 = asyncio.run(standalone_send(None, sys.argv[1], single)); '
                  'assert r1.get("success") is True and "delivered_message_ids" not in r1, r1; '
                  'split = "🌲" * 65526 + "END-65537!!"; '
                  'r2 = asyncio.run(standalone_send(None, sys.argv[1], split)); '
                  'assert r2.get("success") is True and len(r2.get("delivered_message_ids", ())) == 2, r2')
    before_pushes = len(host.matching('push'))
    subprocess.run([sys.executable, '-B', '-c', long_probe, standalone_chat],
                   env=env | {'PYTHONPATH': env['PYTHONPATH'] + ':' + str(profile / 'plugins')},
                   check=True, timeout=20)
    added_pushes = host.matching('push')[before_pushes:]
    assert len(added_pushes) == 3 and all(p['status'] == 200 for p in added_pushes), added_pushes
    assert added_pushes[0]['body']['text'] == '🌲' * 65526 + 'END-65536!'
    assert added_pushes[1]['connection'] == added_pushes[2]['connection']
    assert added_pushes[1]['body']['text'] + added_pushes[2]['body']['text'] == '🌲' * 65526 + 'END-65537!!'

    release.unlink()
    late = host.add(uuid_string(), 'Hold this synthetic completion until reconnect.')
    wait_for(lambda: late['state'] == 'accepted')
    with host.lock:
        prior = host.consumer
        host.break_poll = True
        host.drop_final_receipt = True
    wait_for(lambda: host.consumer != prior)
    assert late['state'] == 'unknown'
    release.touch()
    wait_for(lambda: late['state'] == 'answered')
    attempted = host.matching('final', lambda r: r['body']['id'] == late['turn']['id'])
    assert len(attempted) == 1 and attempted[0]['connection'] == prior and attempted[0]['status'] == 0
    assert len(host.matching('admission', lambda r: r['body']['id'] == late['turn']['id'])) == 1

    release.unlink()
    unsettled = host.add(late['turn']['chat'], 'Hold this synthetic completion until revoke.')
    queued = host.add(late['turn']['chat'], 'Do not send this while the first claim is unsettled.')
    wait_for(lambda: unsettled['state'] == 'accepted')
    with host.lock:
        host.revoked = True
        unsettled['state'] = 'unknown'
    release.touch()
    def revoked_final():
        return host.matching('final', lambda r: r['body']['id'] == unsettled['turn']['id'])
    assert wait_for(revoked_final)[0]['status'] == 401
    probe(env, expect_success=False)
    assert len(revoked_final()) == 1 and unsettled['state'] == 'unknown' and queued['state'] == 'queued'
    assert not host.bad_requests, host.bad_requests


https = ThreadingHTTPServer(('127.0.0.1', 0), HostHandler)
port = https.server_port
host = IntegrationFixture(f'localhost:{port}')
standalone_chat = uuid_string()
chat = uuid_string()
file_payload = b'Hosted Hermes integration attachment bytes.\n'
attachment = {'id': uuid_string(), 'filename': 'rothcold-attachment-fixture.txt', 'mime': 'text/plain',
              'kind': 'file', 'size': len(file_payload)}
first = host.add(chat, '', attachments=[attachment])
second = host.add(chat, 'Second fixture message in the same thread.')
# Small fixture PNG; this process and the Gateway share only the disposable test profile.
png = base64.b64decode('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/Yt8AAAAASUVORK5CYII=')
(profile / 'assets').mkdir()
(profile / 'assets' / 'avatar.png').write_bytes(png)
release = fixture_model.release = profile / 'release-fixture'
release.touch()
(profile / 'release-title-opener').touch()
https.socket = tls_fixture().wrap_socket(https.socket, server_side=True)
model = ThreadingHTTPServer(('127.0.0.1', 8767), HostedModel)
settings = dict(os.environ, ROTHCOLD_AGENT_MODE='hosted', ROTHCOLD_AGENT_ALLOWED_USERS='owner',
                ROTHCOLD_AGENT_INTEGRATION_ENDPOINT=f'https://{host.authority}',
                ROTHCOLD_AGENT_INTEGRATION_TOKEN=host.token, SSL_CERT_FILE=str(scratch / 'ca.pem'),
                CUSTOM_API_KEY=secrets.token_urlsafe(20))
with running(model), running(https):
    bad_trust = dict(settings)
    del bad_trust['SSL_CERT_FILE']
    probe(bad_trust, expect_success=False)
    probe(settings | {'ROTHCOLD_AGENT_INTEGRATION_ENDPOINT': f'https://127.0.0.1:{port}'}, expect_success=False)
    probe(settings | {'ROTHCOLD_AGENT_MODE': 'selfhost', 'ROTHCOLD_AGENT_ADAPTER_TOKEN': secrets.token_urlsafe(40)},
          expect_success=False)
    assert not host.requests, 'Invalid TLS or mode reached the Host'
    host.redirect = True
    # The push-only handshake is not redirected in the fixture; probe normal connect explicitly.
    connect_probe = ('import asyncio, sys; from mimir.integration import HostedTransport, hosted_config; '
                     'from aiohttp import ClientError\n'
                      'async def test():\n'
                      ' t = HostedTransport(hosted_config())\n'
                      ' async with t.client:\n'
                      '  try: await t.connect()\n'
                      '  except ClientError as exc:\n'
                      '   assert str(exc) == sys.argv[1], type(exc).__name__\n'
                      '   return\n'
                      '  raise AssertionError("Invalid response accepted")\n'
                      'asyncio.run(test())')
    probe_environment = settings | {'PYTHONPATH': settings['PYTHONPATH'] + ':' + str(profile / 'plugins')}
    subprocess.run([sys.executable, '-B', '-c', connect_probe, 'Unexpected Mimir integration response status'],
                   env=probe_environment, check=True, timeout=15)
    assert [r['status'] for r in host.requests] == [307], [(r['route'], r['status']) for r in host.requests]
    assert not host.bad_requests, host.bad_requests
    host.redirect = False
    host.oversized_json = True
    subprocess.run([sys.executable, '-B', '-c', connect_probe, 'Mimir integration response exceeds size limit'],
                   env=probe_environment, check=True, timeout=15)
    host.oversized_json = False
    assert first['state'] == second['state'] == 'queued'
    with (scratch / 'gateway.log').open('w') as log:
        try:
            run_gateway(settings, log)
        except Exception:
            log.flush()
            print('\n'.join((scratch / 'gateway.log').read_text().splitlines()[-24:]), file=sys.stderr)
            print('HTTPS trace:', [(r['route'], r['status']) for r in host.requests
                                   if r['route'] not in ('claim', 'title-claim')][-30:], file=sys.stderr)
            raise
print('Hosted HTTPS synthetic authority: TLS, no redirects, FIFO, media, titles, profile, catalog, real workspace tool + progress, standalone push, same-grant late final, lost receipt, revoke passed.')
