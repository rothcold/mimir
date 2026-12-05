"""Promote fixture bytes independently; install/recover through the pinned real Hermes Gateway."""

import asyncio
import errno
import hashlib
import json
import os
import pty
import secrets
import select
import shlex
import shutil
import socket
import ssl
import stat
import subprocess
import sys
import threading
import time
from contextlib import contextmanager
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import ClassVar
from unittest.mock import AsyncMock, patch
from uuid import uuid4
from zipfile import ZipFile


sys.path[:0] = [str(Path(__file__).resolve().parents[1] / g) for g in ('hermes',)]

import fixture_model  # noqa: E402
from host_connect_supervisor import displayed_code

SOURCE = Path(os.environ['CONNECT_SOURCE'])
CORE = Path(os.environ['CORE'])
PROFILE = Path(os.environ['HERMES_HOME'])
TMP = PROFILE.parent
if (TMP.parent != Path('/tmp') or not TMP.name.startswith('rothcold-hermes-connect.')  # noqa: S108 - isolated namespace mount
        or PROFILE != TMP / 'profile' or Path(os.environ['HOME']) != TMP / 'home'
        or {name for _, name in socket.if_nameindex()} != {'lo'}):
    raise RuntimeError('Use script/test-hermes-connect with an isolated disposable home and network.')
SITE = 'https://site.fixture.test'
SECRET = secrets.token_urlsafe(40)
TOKEN = secrets.token_urlsafe(40)
CODE = 'ABCD-EFGH'
LINK = f'{SITE}/connect#pair={CODE}'
CHAT, TURN = str(uuid4()), str(uuid4())
LOG = TMP / 'gateway.log'
STATE = PROFILE / 'rothcold-connect/state.json'
API_TOKEN = secrets.token_urlsafe(40)


def openssl(*args):
    subprocess.run(['/usr/bin/openssl', *args], cwd=TMP, check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def tls_context(san='DNS:localhost'):
    openssl('req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '1', '-subj', '/CN=Pair Fixture CA',
            '-addext', 'keyUsage=critical,keyCertSign,cRLSign', '-keyout', 'ca.key', '-out', 'ca.pem')
    openssl('req', '-newkey', 'rsa:2048', '-nodes', '-subj', '/CN=localhost', '-keyout', 'server.key', '-out', 'server.csr')
    (TMP / 'leaf.ext').write_text(f'subjectAltName={san}\nextendedKeyUsage=serverAuth\n'
                                  'basicConstraints=critical,CA:FALSE\n'
                                  'keyUsage=critical,digitalSignature,keyEncipherment\n'
                                  'authorityKeyIdentifier=keyid,issuer\n')
    openssl('x509', '-req', '-in', 'server.csr', '-CA', 'ca.pem', '-CAkey', 'ca.key', '-CAcreateserial',
            '-days', '1', '-extfile', 'leaf.ext', '-out', 'server.pem')
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(TMP / 'server.pem', TMP / 'server.key')
    return context


class Authority(BaseHTTPRequestHandler):
    start = 0
    polls = 0
    receipts = 0
    activated = 0
    connects = 0
    claims = 0
    finals: ClassVar[list[dict]] = []
    errors: ClassVar[list[str]] = []
    allow_claims = False
    approved = False
    mode = 'redirect'
    connection_id = None
    delivered = False
    lost_approval = False
    stale_claim = False
    forbid_next_connect = False
    ingress_denials = 0
    revoked = False
    endpoint = ''
    site = SITE
    public_codes = (CODE, 'JKLM-NPQR', 'STUV-WXYZ')
    device_codes = (SECRET, secrets.token_urlsafe(32), secrets.token_urlsafe(32))

    def log_message(self, format, *args):
        pass

    def dispatch(self, body):
        cls = type(self)
        auth = self.headers.get('Authorization')
        connection = self.headers.get('X-Rothcold-Connection')
        if self.path == '/pair/v1/start':
            assert set(body) == {'platform', 'instance_name'} and body['platform'] == 'hermes'
            assert auth == ('Bearer ' + cls.device_codes[0] if cls.start == 1 else None)
            cls.start += 1
            code = cls.public_codes[cls.start - 1]
            if cls.mode == 'redirect':
                return 307, {}
            expected = cls.site + '/connect#pair=' + (code if cls.mode == 'normal' else 'ZZZZ-ZZZZ')
            return 200, {'device_code': cls.device_codes[cls.start - 1], 'user_code': code, 'verification_uri_complete': expected,
                         'expires_in': 600, 'interval': 1}
        if self.path == '/pair/v1/poll':
            assert auth == 'Bearer ' + cls.device_codes[cls.start - 1] and connection is None and body == {}
            cls.polls += 1
            if not cls.approved:
                return 200, {'status': 'pending'}
            if cls.receipts:
                return 200, {'status': 'consumed'}
            cls.receipts += 1
            if cls.lost_approval:
                return 0, {}
            return 200, {'status': 'approved', 'integration_token': TOKEN}
        assert auth == 'Bearer ' + TOKEN
        if self.path == '/integration/v1/connect':
            assert body == {} and connection is None
            if cls.forbid_next_connect:
                cls.forbid_next_connect = False
                cls.ingress_denials += 1
                return 403, {}  # The ingress has not checked the grant.
            if cls.revoked:
                return 401, {}
            assert json.loads(STATE.read_text())['token'] == TOKEN
            cls.connects += 1
            cls.connection_id = str(uuid4())
            if not cls.activated:
                cls.activated += 1
                return 0, {}  # Grant activates, but the connector never receives that first connect reply.
            return 200, {'connection': cls.connection_id}
        assert connection == cls.connection_id
        if self.path == '/integration/v1/claim':
            cls.claims += 1
            if cls.stale_claim:
                cls.stale_claim = False
                return 401, {}
            if not cls.allow_claims:
                return 0, {}
            if cls.delivered:
                return 200, None
            cls.delivered = True
            return 200, {'chat': CHAT, 'id': TURN, 'title': 'Fixture', 'text': 'A paired Hermes task', 'attachments': []}
        if self.path == '/integration/v1/title-claim':
            return 200, None
        if self.path == '/integration/v1/final':
            cls.finals.append({key: body[key] for key in ('id', 'chat', 'text')})
        return 200, {}

    def do_POST(self):
        try:
            assert 'Cookie' not in self.headers and 'Origin' not in self.headers
            assert self.headers['Host'] == type(self).endpoint.removeprefix('https://')
            body = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
            status, result = self.dispatch(body)
        except AssertionError:
            type(self).errors.append('Unexpected HTTPS request (redacted)')
            status, result = 400, {}
        if status == 0:
            self.connection.shutdown(socket.SHUT_RDWR)
            return
        data = json.dumps(result).encode()
        self.send_response(status)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(data)))
        if status == 307:
            self.send_header('Location', type(self).endpoint + '/never-follow')
        self.send_header('Set-Cookie', 'fixture=not-a-client-cookie')
        self.end_headers()
        self.wfile.write(data)


class Model(fixture_model.Handler):
    calls = 0
    holding = threading.Event()
    release = threading.Event()
    local_install = ''
    denied_gateway_install = False

    def do_POST(self):
        type(self).calls += 1
        request = self.rfile.read(int(self.headers['Content-Length']))
        assert all(value.encode() not in request for value in (SECRET, TOKEN))
        body = json.loads(request)
        stream = body.get('stream')
        if b'fixture install from Gateway-backed local chat' in request:
            outputs = [message['content'] for message in body['messages'] if message['role'] == 'tool']
            if not outputs:
                return self.completion(None, stream=stream, tool=(0, {'command': self.local_install}),
                                       tool_name='terminal')
            output = json.loads(outputs[-1])
            type(self).denied_gateway_install = (
                output['exit_code'] == 1 and 'fixture-runtime-marker=1' in output['output']
                and 'authorized local Hermes installer outside the Gateway' in output['output']
                and LINK not in output['output'] and CODE not in output['output']
            )
            return self.completion('Gateway-backed installer refused.', stream=stream)
        if b'hold for safe handoff' in request:
            self.holding.set()
            assert self.release.wait(timeout=30)
        return self.completion(fixture_model.ANSWER, stream=stream)


def deny_install_from_gateway_backed_local_chat(env, bootstrap, wheel):
    # Only the fixture records that Hermes itself exports the marker. Never set or unset it in launch.
    Model.local_install = ('printf "fixture-runtime-marker=%s\\n" "$_HERMES_GATEWAY"; '
                           + shlex.join([sys.executable, '-I', str(bootstrap), str(wheel)]))
    assert '_HERMES_GATEWAY' not in env
    run = subprocess.run([str(CORE / 'venv/bin/hermes'), 'chat', '-t', 'terminal', '-q',
                          'fixture install from Gateway-backed local chat'], env=env, cwd=TMP, stdin=subprocess.DEVNULL,
                         capture_output=True, text=True, timeout=45, check=False)
    assert not any(value in run.stdout + run.stderr for value in (SECRET, TOKEN))
    assert run.returncode == 0 and Model.denied_gateway_install, (run.returncode, run.stdout, run.stderr)


def original_chat_turn(results):
    http = HTTPConnection('127.0.0.1', 8642, timeout=40)
    try:
        http.request('POST', '/v1/chat/completions', json.dumps({
            'model': 'local-fixture', 'messages': [{'role': 'user', 'content': 'hold for safe handoff'}],
        }), headers={'Authorization': 'Bearer ' + API_TOKEN, 'Content-Type': 'application/json'})
        response = http.getresponse()
        results.append((response.status, response.read()))
    finally:
        http.close()


def wait_for(predicate, timeout=40):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            return
        time.sleep(.05)
    raise AssertionError(f'Timed out at {predicate.__code__.co_firstlineno}; check synthetic fixture logs')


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


def api_ready():
    http = HTTPConnection('127.0.0.1', 8642, timeout=1)
    try:
        http.request('GET', '/v1/models', headers={'Authorization': 'Bearer ' + API_TOKEN})
        return http.getresponse().status == 200
    except OSError:
        return False
    finally:
        http.close()


@contextmanager
def gateway(env, *, supervised=False):
    command = [str(CORE / 'venv/bin/hermes'), 'gateway', 'run', '--no-supervise']
    if supervised:
        command.append('--external-supervisor')
    with LOG.open('ab') as log:
        process = subprocess.Popen(command, env=env, stdout=log, stderr=log)
        try:
            wait_for(lambda: process.poll() is not None or api_ready())
            assert process.poll() is None, LOG.read_text(errors='replace')[-4000:]
            yield process
        finally:
            process.terminate()
            try:
                process.wait(timeout=15)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=5)
                raise


def promote_candidate(origin):
    wheel, = TMP.glob('*.whl')
    source = TMP / 'candidate'
    command = [str(SOURCE / 'script/build-hermes-connect'), '--wheel', str(wheel),
               '--site-origin', SITE, '--integration-origin', origin]
    unsupported = TMP / 'unqualified'
    try_unqualified = subprocess.run([*command, '--hermes-source', str(TMP), '--out', str(unsupported)],
                                     capture_output=True, timeout=10, check=False)
    assert try_unqualified.returncode and b'unsupported Hermes source' in try_unqualified.stderr
    assert not unsupported.exists()
    bad_record = TMP / 'bad-record'
    bad_record.mkdir()
    with ZipFile(wheel) as archive, ZipFile(bad_record / wheel.name, 'w') as invalid:
        for name in archive.namelist():
            body = archive.read(name)
            invalid.writestr(name, body + b'\n# changed' if name == 'rothcold_agent/adapter.py' else body)
    verify_result = subprocess.run([sys.executable, '-I', '-S', str(SOURCE / 'script/stage_wheel.py'),
                                    str(bad_record / wheel.name), str(bad_record / 'plugins')],
                                   capture_output=True, timeout=10, check=False)
    assert verify_result.returncode and b'Invalid wheel RECORD' in verify_result.stderr
    assert not (bad_record / 'plugins').exists()
    subprocess.run([*command, '--hermes-source', str(CORE), '--out', str(source)], check=True, timeout=10)
    manifest = json.loads((source / 'manifest.json').read_bytes())
    assert manifest['site_origin'] == SITE and manifest['integration_origin'] == origin
    assert manifest['wheel_sha256'] == hashlib.sha256(wheel.read_bytes()).hexdigest()
    with ZipFile(source / 'rothcold-hermes-connect.pyz') as bootstrap:
        assert json.loads(bootstrap.read('manifest.json')) == manifest
        assert set(bootstrap.namelist()) == {
            '__main__.py', 'hermes_connect_contract.py', 'stage_wheel.py', 'manifest.json',
        }
    release = TMP / 'promoted'
    release.mkdir()
    # A separate fixture authority promotes exact files; not a web guide/signature or trust-on-first-use.
    files = [source / 'rothcold-hermes-connect.pyz', source / wheel.name]
    pins = {file.name: hashlib.sha256(file.read_bytes()).hexdigest() for file in files}
    for file in files:
        shutil.copyfile(file, release / file.name)
    assert all(hashlib.sha256((release / file).read_bytes()).hexdigest() == value for file, value in pins.items())
    return release / files[0].name, release / files[1].name


def manifest_failures(bootstrap, wheel, install):
    for label, manifest in (('missing', None), ('invalid', b'"' + SECRET.encode()), ('wrong-shape', b'[]')):
        corrupt = TMP / (label + '.pyz')
        with ZipFile(bootstrap) as source, ZipFile(corrupt, 'w') as target:
            for name in source.namelist():
                if name != 'manifest.json':
                    target.writestr(name, source.read(name))
            if manifest is not None:
                target.writestr('manifest.json', manifest)
        install(bootstrap=corrupt, artifact=wheel)


async def storage_failures():
    sys.path.insert(0, str(PROFILE / 'plugins'))
    from rothcold_agent import pairing

    isolated = TMP / 'io-fixture'
    isolated.mkdir()
    store = pairing.PairStore(isolated)
    store.provision(pairing._https_origin(SITE), pairing._https_origin(Authority.endpoint))
    now = 2300
    pending = {'phase': 'pending', 'code': CODE, 'device_code': SECRET,
               'expires': now + 600, 'interval': 5, 'next_poll': now}
    store._write(store.state, pending)
    with patch.object(pairing.time, 'time', return_value=now), patch.object(
        pairing, 'pair_request', AsyncMock(return_value=(None, pairing.retry_after('60'))),
    ):
        throttled = await store._poll(pairing._https_origin(Authority.endpoint), dict(pending))
    assert throttled['phase'] == 'pending' and throttled['next_poll'] >= now + 60
    # Replacement is explicit, never falls back to an anonymous start on rate limiting.
    store._write(store.state, pending)
    with patch.object(pairing, 'timestamp_seconds', return_value=now), patch.object(
        pairing, 'pair_request', AsyncMock(return_value=(None, 60)),
    ) as limited:
        try:
            await store.begin('fixture')
        except pairing.PairStartLimited as exc:
            assert exc.args == (60,)
        else:
            raise AssertionError('Rate-limited start returned a code')
        limited.assert_awaited_once_with(pairing._https_origin(Authority.endpoint), 'start',
                                        {'platform': 'hermes', 'instance_name': 'fixture'}, SECRET)
        assert store.snapshot() == pending
    candidate = {**pending, 'phase': 'candidate', 'token': TOKEN}
    legacy = dict(candidate)
    del legacy['device_code']
    store._write(store.state, legacy)
    with patch.object(pairing, 'pair_request', AsyncMock(side_effect=AssertionError('Uncertain activation was overwritten'))):
        assert await store.begin('fixture') == (SITE + '/connect', None)
        assert store.snapshot() == legacy
    with patch.object(pairing, 'sync_directory', side_effect=OSError('synthetic directory sync failure')):
        try:
            store._write(store.state, candidate)
        except OSError:
            pass
        else:
            raise AssertionError('Rename durability failure was not reported')
        assert store.snapshot()['phase'] == 'candidate'  # rename visible despite fsync failure
        try:
            await store.next_connection(handoff=True)
        except OSError:
            pass
        else:
            raise AssertionError('Unsynced candidate was offered for activation')
    persisted = await store.next_connection(handoff=True)
    assert persisted is not None and persisted.token == TOKEN
    store.confirm(persisted)
    with patch.object(pairing, 'pair_request', AsyncMock(side_effect=AssertionError('Active binding was overwritten'))):
        assert await store.begin('Local fixture') == (SITE + '/connect', None)


def run_installer(command, env, answer):
    if answer is None:
        run = subprocess.run(command, env=env, capture_output=True, text=True, timeout=20, check=False)
        return run.returncode, run.stdout, run.stderr
    master, terminal = pty.openpty()
    prompt = b"Enable 'rothcold_agent' now? [y/N]: "
    output = bytearray()
    try:
        with subprocess.Popen(command, env=env | {'TERM': 'dumb', 'NO_COLOR': '1'},
                              stdin=terminal, stdout=terminal, stderr=terminal) as proc:
            os.close(terminal)
            terminal = None
            deadline = time.monotonic() + 60
            try:
                while time.monotonic() < deadline:
                    if not select.select([master], [], [], max(0, deadline - time.monotonic()))[0]:
                        break
                    try:
                        chunk = os.read(master, 65536)
                    except OSError as error:
                        if error.errno != errno.EIO:
                            raise
                        chunk = b''
                    if not chunk:
                        return proc.wait(timeout=2), output.decode().replace('\r\n', '\n'), ''
                    output.extend(chunk)
                    if prompt in output and answer:
                        os.write(master, answer)
                        answer = b''
                raise AssertionError('Interactive Hermes installer did not finish')
            finally:
                if proc.poll() is None:
                    proc.kill()
    finally:
        if terminal is not None:
            os.close(terminal)
        os.close(master)


def seed_pinned_pm_cache():
    from pm.packages import uv_cache_path
    from pm.paths import store_root
    from pm.store import current_target, fetch_entry_name

    seed = TMP / 'pm-seed'
    locks = json.loads((CORE / 'pm' / 'lock.json').read_text())['packages']
    store = store_root()
    assert store.is_relative_to(TMP) and uv_cache_path().is_relative_to(TMP)
    for package in ('python', 'uv'):
        artifact = locks[package]['artifacts'][current_target()]
        archive = seed / f'{package}.tar.gz'
        with archive.open('rb') as handle:
            assert hashlib.file_digest(handle, 'sha256').hexdigest() == artifact['sha256']
        entry = store / fetch_entry_name(artifact['sha256'])
        entry.mkdir(parents=True)
        shutil.copyfile(archive, entry / artifact['url'].rsplit('/', 1)[-1])
    shutil.copytree(seed / 'uv-cache', uv_cache_path())


def main():
    seed_pinned_pm_cache()
    https = ThreadingHTTPServer(('127.0.0.1', 0), Authority)
    https.socket = tls_context().wrap_socket(https.socket, server_side=True)
    model = ThreadingHTTPServer(('127.0.0.1', 8767), Model)
    Authority.endpoint = f'https://localhost:{https.server_port}'
    bootstrap, wheel = promote_candidate(Authority.endpoint)
    options = dict(os.environ, SSL_CERT_FILE=str(TMP / 'ca.pem'), API_SERVER_KEY=API_TOKEN,
                   CUSTOM_API_KEY=secrets.token_urlsafe(24))
    (PROFILE / 'config.yaml').write_text('''\
telemetry:
  shared_metrics: {enabled: false, send: false, offer_version: 2}
gateway:
  multiplex_profiles: false
platforms:
  api_server: {enabled: true}
model:
  provider: custom
  default: local-fixture
  api_mode: chat_completions
  base_url: http://127.0.0.1:8767/v1
  context_length: 65536
auxiliary:
  title_generation: {enabled: false}
tools:
  tool_search: {enabled: 'off'}
''')
    original = (PROFILE / 'config.yaml').read_text()

    def install(env=options | {'HTTPS_PROXY': 'http://127.0.0.1:2'}, artifact=wheel, *,
                bootstrap=bootstrap, expected=None, answer: bytes | None = b'', native=False):
        code, output, error = run_installer([sys.executable, '-I', str(bootstrap), str(artifact)], env, answer)
        assert not any(value in output + error for value in (SECRET, TOKEN))
        if expected is None:
            assert code != 0 and LINK not in output, (code, output, error)
        else:
            assert code == 0 and expected in output and not error, (code, output, error)
        assert ("Enable 'rothcold_agent' now?" in output) == native, (code, output, error)
        return output + error

    with running(https), running(model):
        with gateway(options, supervised=True) as initial:
            install(options | {'HERMES_DELEGATED_CHILD_CONTEXT': '1'})
            install(options | {'HERMES_KANBAN_TASK': 'fixture'})
            install(options | {'HERMES_SESSION_PLATFORM': 'cli', '_HERMES_GATEWAY': '1'})
            install(options | {'HERMES_SESSION_PLATFORM': 'telegram', 'HERMES_SESSION_CHAT_TYPE': 'dm',
                               'HERMES_SESSION_ACTOR_ID': 'other', 'HERMES_SESSION_USER_ID': 'owner'})
            assert 'profile do not match' in install(options | {'HERMES_SESSION_PROFILE': 'other'})
            assert 'already uses manual Rothcold configuration' in install(options | {'ROTHCOLD_AGENT_MODE': 'hosted'})
            corrupt = TMP / 'tampered'
            corrupt.mkdir()
            (corrupt / wheel.name).write_bytes(wheel.read_bytes() + b'bad')
            install(artifact=corrupt / wheel.name)
            manifest_failures(bootstrap, wheel, install)
            deny_install_from_gateway_backed_local_chat(options, bootstrap, wheel)
            pairing = STATE.parent
            plugin = PROFILE / 'plugins' / 'rothcold_agent'
            metadata = plugin.parent / '.install-metadata.json'
            assert (PROFILE / 'config.yaml').read_text() == original and not pairing.exists()
            assert not plugin.exists() and Authority.start == 0
            install(answer=None)
            secrets_file = PROFILE / '.env'
            raw_secrets = secrets_file.read_bytes() if secrets_file.exists() else None
            assert 'Hermes did not enable the verified adapter' in install(answer=b'n\n', native=True)
            assert (PROFILE / 'config.yaml').read_text() == original and not pairing.exists()
            assert (secrets_file.read_bytes() if secrets_file.exists() else None) == raw_secrets
            assert not plugin.exists() and 'rothcold_agent' not in json.loads(metadata.read_text())
            assert Authority.start == 0
            outcome = install({key: value for key, value in options.items() if key != 'SSL_CERT_FILE'},
                              answer=b'y\n', native=True,
                              expected='Verified Hermes plugin installed and the current profile provisioned.')
            assert plugin.is_dir() and Authority.start == 0, outcome
            installed = json.loads(metadata.read_text())['rothcold_agent']
            assert installed['pinned'] and installed['source'].startswith('file://')
            assert installed['revision'] == subprocess.check_output(['git', '-C', str(plugin), 'rev-parse', 'HEAD'],
                                                                     text=True).strip()
            manifest = plugin / 'plugin.yaml'
            original_manifest = manifest.read_bytes()
            manifest.write_bytes(original_manifest + b'# changed\n')
            assert 'different Rothcold adapter' in install()
            assert manifest.read_bytes() == original_manifest + b'# changed\n' and Authority.start == 0
            manifest.write_bytes(original_manifest)
            install(expected='Verified Hermes plugin installed and the current profile provisioned.')
            assert Authority.start == Authority.connects == Authority.polls == 0
            assert not STATE.exists() and stat.S_IMODE(STATE.parent.stat().st_mode) == 0o700
            assert json.loads((STATE.parent / 'release.json').read_text()) == {
                'site_origin': SITE, 'integration_origin': Authority.endpoint,
            }
            assert initial.poll() is None

        # The ordinary interactive CLI receives the slash command as terminal input. The model
        # fixture is intentionally not involved; unknown/model-routed slash text is a test failure.
        Model.calls = 0
        Authority.mode = 'normal'
        def command():
            return displayed_code(CORE / 'venv/bin/hermes', '/rothcold-connect', env=options)
        with gateway(options, supervised=True):
            assert command() == CODE and command() == Authority.public_codes[1]
            assert Authority.start == 2 and Authority.connects == 0 and Model.calls == 0
            assert json.loads(STATE.read_text())['phase'] == 'pending'
            assert stat.S_IMODE(STATE.stat().st_mode) == 0o600
            Authority.lost_approval = Authority.approved = True
            wait_for(lambda: json.loads(STATE.read_text()) == {})
            assert Authority.receipts == 1 and Authority.connects == 0
            Authority.receipts = 0
            Authority.lost_approval = Authority.approved = False
            assert command() == Authority.public_codes[2] and Authority.start == 3
            Authority.approved = True
            wait_for(lambda: Authority.claims > 0)
            assert Authority.activated == Authority.receipts == 1 and Authority.connects >= 2
        Authority.allow_claims = True
        polls = Authority.polls
        with gateway(options, supervised=True) as paired:
            wait_for(lambda: len(Authority.finals) == 1)
            assert Authority.finals == [{'id': TURN, 'chat': CHAT, 'text': fixture_model.ANSWER}]
            assert json.loads(STATE.read_text()) == {'phase': 'active', 'token': TOKEN}
            before, claims = Authority.connects, Authority.claims
            Authority.forbid_next_connect = Authority.stale_claim = True
            wait_for(lambda: Authority.connects > before and Authority.claims >= claims + 2)
            assert Authority.ingress_denials == 1 and Authority.polls == polls and len(Authority.finals) == 1
            Authority.stale_claim = Authority.revoked = True
            wait_for(lambda: json.loads(STATE.read_text()) == {})
            assert not any(v.encode() in Path(f'/proc/{paired.pid}/cmdline').read_bytes() for v in (SECRET, TOKEN))
            assert not Authority.errors
    asyncio.run(storage_failures())
    assert not Authority.errors, Authority.errors
    inspected = (path for path in PROFILE.rglob('*') if path.is_file() and path != STATE)
    for path in [LOG, *inspected]:
        body = path.read_bytes()
        assert not any(value.encode() in body for value in (SECRET, TOKEN)), f'Private data appeared in {path.name}'
    print('Verified fixture install, same-profile restart, one-use receipts, authenticated polling and real Gateway final.')


if __name__ == '__main__':
    try:
        main()
    except Exception:
        if LOG.exists():
            diagnostic = LOG.read_text(errors='replace')[-4000:]
            for private in (TOKEN, SECRET, API_TOKEN):
                diagnostic = diagnostic.replace(private, '[redacted]')
            print(diagnostic, file=sys.stderr)
        raise
