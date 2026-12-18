"""Drive a disposable, genuinely PostgreSQL-backed Host through native Noise and HTTPS."""

import hashlib
import json
import os
import secrets
import socket
import ssl
import subprocess
import sys
import time
import uuid
from contextlib import ExitStack, closing, contextmanager
from http.client import HTTPSConnection
from pathlib import Path


sys.path[:0] = [str(Path(__file__).resolve().parents[1] / g) for g in ('noise', 'hermes')]

from fixture_model import ANSWER  # noqa: E402
from noise_fixture import NoiseFixture  # noqa: E402

SCRATCH = Path(os.environ['SCRATCH']).resolve()
CORE = Path(os.environ['CORE']).resolve()
ROOT = Path(os.environ['ROOT']).resolve()
PROFILE = SCRATCH / 'profile'
SERVER = SCRATCH / 'bin' / 'rothcold-agent'
OBSERVER = SCRATCH / 'bin' / 'noise-fixture'
NODE = os.environ.get('HOST_E2E_NODE')
HOST_IP = '192.0.2.1'
HERMES_IP = '192.0.2.2'
HOSTNAME = 'integration.rothcold.test'
WEB_HOSTNAME = 'workspace.rothcold.test'


def fail_unless(predicate, description):
    if not predicate:
        raise AssertionError(description)


def wait_for(test, description, seconds=35):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        try:
            if result := test():
                return result
        except (ConnectionError, OSError):
            pass
        time.sleep(.12)
    raise AssertionError('Timed out: ' + description)


def run(*args, **options):
    return subprocess.run(args, check=True, timeout=15, **options)


def free_ports(count):
    with ExitStack() as ports:
        reserved = [ports.enter_context(socket.socket()) for _ in range(count)]
        for sock in reserved:
            sock.bind(('127.0.0.1', 0))
        return [sock.getsockname()[1] for sock in reserved]


def stop(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(5)


@contextmanager
def process(args, name, *, env=None, stdin=None, capture_stdout=False):
    with (SCRATCH / (name + '.log')).open('w') as log:
        child = subprocess.Popen(args, cwd=SCRATCH, env=env, stdin=subprocess.DEVNULL if stdin is None else subprocess.PIPE,
                                 stdout=subprocess.PIPE if capture_stdout else log, stderr=log)
        try:
            if stdin is not None:
                assert child.stdin is not None
                with child.stdin:
                    child.stdin.write(stdin)
            yield child
        finally:
            stop(child)


def tls_certificate():
    def openssl(*args):
        run('openssl', *args, cwd=SCRATCH, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    openssl('req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '1', '-subj', '/CN=Host E2E Test CA',
            '-addext', 'keyUsage=critical,keyCertSign,cRLSign', '-keyout', 'ca.key', '-out', 'ca.pem')
    openssl('req', '-newkey', 'rsa:2048', '-nodes', '-subj', f'/CN={HOSTNAME}', '-keyout', 'tls.key', '-out', 'tls.csr')
    (SCRATCH / 'tls.ext').write_text(f'subjectAltName=DNS:{HOSTNAME},DNS:{WEB_HOSTNAME},IP:127.0.0.1\nextendedKeyUsage=serverAuth\n'
                                    'basicConstraints=critical,CA:FALSE\n'
                                    'keyUsage=critical,digitalSignature,keyEncipherment\n'
                                    'authorityKeyIdentifier=keyid,issuer\n')
    openssl('x509', '-req', '-in', 'tls.csr', '-CA', 'ca.pem', '-CAkey', 'ca.key', '-CAcreateserial',
            '-days', '1', '-extfile', 'tls.ext', '-out', 'tls.pem')
    (SCRATCH / 'ca.key').unlink()
    (SCRATCH / 'tls.csr').unlink()
    (SCRATCH / 'hosts').write_text(f'127.0.0.1 localhost\n::1 localhost\n{HOST_IP} {HOSTNAME} {WEB_HOSTNAME}\n')
    (SCRATCH / 'nsswitch.conf').write_text('hosts: files\npasswd: files\ngroup: files\n')


class FixtureHTTPS(HTTPSConnection):
    def __init__(self, port, hostname=HOSTNAME):
        self.fixture_context = ssl.create_default_context(cafile=str(SCRATCH / 'ca.pem'))
        super().__init__(hostname, port, context=self.fixture_context, timeout=5)

    def connect(self):
        # Resolve only the test hostname to its isolated address; retain TLS hostname verification.
        raw = socket.create_connection((HOST_IP, self.port), self.timeout)
        try:
            self.sock = self.fixture_context.wrap_socket(raw, server_hostname=self.host)
        except BaseException:
            raw.close()
            raise


class Suite:
    def __init__(self, *, pairing=False):
        (self.backend_port, self.noise_port, self.tls_port,
         self.web_tls_port, self.web_port, self.ws_port) = free_ports(6)
        self.pairing = pairing
        self.web_address = HOST_IP if pairing else '127.0.0.1'
        self.web_origin = f'https://{WEB_HOSTNAME if pairing else self.web_address}:{self.web_tls_port}'
        self.authority = f'{HOSTNAME}:{self.tls_port}'
        self.noise_addr = f'127.0.0.1:{self.noise_port}'
        self.release = PROFILE / 'release-fixture'

    def network(self, keeper):
        target = f'/proc/{keeper.pid}/ns/net'
        initial = os.readlink('/proc/self/ns/net')
        wait_for(lambda: os.readlink(target) != initial, 'second network namespace', 5)
        self.ns = ('nsenter', '--target', str(keeper.pid), '--net', '--')
        run('ip', 'link', 'set', 'lo', 'up')
        run('ip', 'link', 'add', 'e2e-host', 'type', 'veth', 'peer', 'name', 'e2e-hermes')
        run('ip', 'link', 'set', 'e2e-hermes', 'netns', str(keeper.pid))
        run('ip', 'addr', 'add', f'{HOST_IP}/30', 'dev', 'e2e-host')
        run('ip', 'link', 'set', 'e2e-host', 'up')
        run(*self.ns, 'ip', 'link', 'set', 'lo', 'up')
        run(*self.ns, 'ip', 'addr', 'add', f'{HERMES_IP}/30', 'dev', 'e2e-hermes')
        run(*self.ns, 'ip', 'link', 'set', 'e2e-hermes', 'up')
        # No default route. Allow only outbound fixture TLS ports and their replies, never inbound SYNs.
        tls_ports = f'{{ {self.tls_port}, {self.web_tls_port} }}' if self.pairing else str(self.tls_port)
        run(*self.ns, 'nft', '-f', '-', input=f'''
add table inet host_e2e
add chain inet host_e2e ingress {{ type filter hook input priority 0; policy drop; }}
add chain inet host_e2e egress {{ type filter hook output priority 0; policy drop; }}
add rule inet host_e2e ingress iifname "lo" accept
add rule inet host_e2e ingress ip saddr {HOST_IP} tcp sport {tls_ports} tcp flags & (syn | ack) != syn accept
add rule inet host_e2e egress oifname "lo" accept
add rule inet host_e2e egress ip daddr {HOST_IP} tcp dport {tls_ports} accept
''', text=True)

    def host_environment(self):
        env = {
            'PATH': os.environ['PATH'], 'HOME': str(SCRATCH / 'home'),
            'ROTHCOLD_AGENT_MODE': 'hosted', 'ROTHCOLD_HOST_DATA_DIR': str(SCRATCH / 'host-data'),
            'ROTHCOLD_HOST_DATABASE_URL': f'host={SCRATCH}/pg port=5432 user=host_e2e dbname=host_e2e',
            'ROTHCOLD_HOST_INTEGRATION_BIND': f'127.0.0.1:{self.backend_port}',
            'ROTHCOLD_HOST_INTEGRATION_HOST': self.authority,
            'ROTHCOLD_NOISE_NATIVE_BIND': self.noise_addr,
        }
        if NODE:
            env |= {
                'ROTHCOLD_NOISE_WS_BIND': f'127.0.0.1:{self.ws_port}',
                'ROTHCOLD_NOISE_WS_HOST': f'127.0.0.1:{self.ws_port}',
                'ROTHCOLD_NOISE_WS_ORIGIN': self.web_origin,
            }
        return env

    def account(self, env):
        self.username = 'host_e2e_owner'
        self.password = secrets.token_urlsafe(40)
        args = (str(SERVER), 'create-account', self.username)
        run(*args, env=env, input=self.password + '\n', text=True, stdout=subprocess.DEVNULL)
        pin = run(SERVER, 'noise-pin', env=env, text=True, stdout=subprocess.PIPE).stdout.strip()
        self.pin_bytes = list(bytes.fromhex(pin))
        fail_unless(len(self.pin_bytes) == 32, 'Hosted service did not print a valid public pin')
        return pin

    def gateway_process(self, command, name, token=None, *, extra_env=None, read_only=(), capture_stdout=False):
        env = {
            'PATH': os.environ['PATH'], 'HOME': str(SCRATCH / 'home'), 'HERMES_HOME': str(PROFILE),
            'TMPDIR': str(SCRATCH / 'tmp'), 'XDG_RUNTIME_DIR': str(SCRATCH / 'run'),
            'HERMES_GATEWAY_LOCK_DIR': str(SCRATCH / 'run'), 'PYTHONPATH': str(CORE),
            'PYTHONDONTWRITEBYTECODE': '1', 'HF_HUB_OFFLINE': '1', 'UV_OFFLINE': '1',
            'HERMES_DISABLE_LAZY_INSTALLS': '1', 'SSL_CERT_FILE': str(SCRATCH / 'ca.pem'),
        }
        if self.pairing:
            env |= {'CURL_CA_BUNDLE': str(SCRATCH / 'ca.pem'), 'TERMINAL_ENV': 'local'}
        if token is not None:
            env |= {
                'ROTHCOLD_AGENT_MODE': 'hosted', 'ROTHCOLD_AGENT_ALLOWED_USERS': 'owner',
                'ROTHCOLD_AGENT_INTEGRATION_ENDPOINT': f'https://{self.authority}',
                'ROTHCOLD_AGENT_INTEGRATION_TOKEN': token,
                'CUSTOM_API_KEY': secrets.token_urlsafe(24),
            }
        app = [*self.ns, 'bwrap', '--unshare-pid', '--die-with-parent', '--ro-bind', '/', '/',
               '--tmpfs', os.environ['OWNER_HOME'], '--ro-bind', str(CORE), str(CORE),
               '--ro-bind', str(ROOT / 'tests'), str(ROOT / 'tests'),
               '--tmpfs', '/run', '--tmpfs', str(SCRATCH.parent), '--dir', str(SCRATCH),
               '--dev', '/dev', '--proc', '/proc', '--ro-bind', str(SCRATCH / 'hosts'), '/etc/hosts',
               '--ro-bind', str(SCRATCH / 'nsswitch.conf'), '/etc/nsswitch.conf',
               '--ro-bind', str(SCRATCH / 'ca.pem'), str(SCRATCH / 'ca.pem'), '--chdir', str(SCRATCH)]
        if self.pairing:
            app += ['--unshare-uts', '--hostname', 'pair-fixture']
        # Do not mount the Host's TLS private key, data, processes or PostgreSQL socket into Hermes.
        for directory in ('home', 'profile', 'run', 'tmp'):
            path = str(SCRATCH / directory)
            app += ['--bind', path, path]
        if (CORE / '.env').exists():
            app += ['--ro-bind', '/dev/null', str(CORE / '.env')]
        for path in read_only:
            app += ['--ro-bind', str(path), str(path)]
        return process(app + command, name, env=env | (extra_env or {}), capture_stdout=capture_stdout)

    @contextmanager
    def tls(self, *, web=False, label=None, entrypoint=None):
        label = label or ('web-ingress' if web else 'ingress')
        marker = SCRATCH / (label + '-ready')
        marker.unlink(missing_ok=True)
        address, port, backend = (self.web_address, self.web_tls_port, self.web_port) if web else (
            HOST_IP, self.tls_port, self.backend_port)
        script = entrypoint or [ROOT / 'tests' / 'host' / 'host_tls_ingress.py']
        args = [sys.executable, '-B', *script, address, str(port), str(backend), SCRATCH / 'tls.pem',
                SCRATCH / 'tls.key', marker]
        if self.pairing and not web:
            args.append('--connector-peer')
        with process(args, label) as ingress:
            wait_for(marker.exists, 'TLS ingress ready', 5)
            yield ingress

    def noise_client(self, pin):
        return NoiseFixture(OBSERVER, self.noise_addr, pin)

    @contextmanager
    def device(self, pin):
        def connect():
            client = self.noise_client(pin)
            try:
                status = client.call('status')
                fail_unless(status['version'] == 1, 'Unexpected Noise version')
                return client
            except (ConnectionError, OSError):
                client.close()
                return None
        client = wait_for(connect, 'independently pinned native Noise v1')
        try:
            auth = client.exchange('login_native_password', pin=self.pin_bytes, username=self.username,
                                   password=self.password, name='Disposable native M1 observer')
            fail_unless(auth['type'] == 'native_login' and auth.get('pin') == self.pin_bytes,
                        'Hosted password login did not return a pinned device')
            if not NODE:
                self.password = None
            yield client
        finally:
            client.close()

    def verify_ingress(self):
        # Verify the isolated client can reach the actual router over hostname-checked HTTPS.
        request = (f'POST /integration/v1/connect HTTP/1.1\r\nHost: {self.authority}\r\n'
                   'Content-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}')
        response = run(*self.ns, 'openssl', 's_client', '-connect', f'{HOST_IP}:{self.tls_port}',
                       '-servername', HOSTNAME, '-verify_hostname', HOSTNAME, '-verify_return_error',
                       '-CAfile', str(SCRATCH / 'ca.pem'), '-quiet', text=True, input=request,
                       stdout=subprocess.PIPE, stderr=subprocess.PIPE).stdout
        fail_unless(response.startswith('HTTP/1.1 401 '), 'Trusted ingress did not reach the real auth guard')
        code = ('import asyncio, socket, sys; from aiohttp import ClientSession\n'
                'async def tls_probe():\n'
                ' assert socket.gethostbyname(sys.argv[1]) == sys.argv[2]\n'
                ' async with ClientSession(trust_env=False) as client:\n'
                '  async with client.post(sys.argv[3], json={}, allow_redirects=False) as reply:\n'
                '   assert reply.status == 401, reply.status\n'
                'asyncio.run(tls_probe())')
        command = [sys.executable, '-B', '-c', code, HOSTNAME, HOST_IP,
                   f'https://{self.authority}/integration/v1/connect']
        with self.gateway_process(command, 'tls-probe') as child:
            if child.wait(8) != 0:
                raise AssertionError('Sandboxed Gateway TLS preflight failed:\n' + (SCRATCH / 'tls-probe.log').read_text())

    @staticmethod
    def post(client, token, route, body, connection=None):
        headers = {'Authorization': 'Bearer ' + token, 'Content-Type': 'application/json'}
        if connection is not None:
            headers['X-Rothcold-Connection'] = connection
        client.request('POST', '/integration/v1/' + route, json.dumps(body), headers)
        response = client.getresponse()
        raw = response.read(65_536)
        return response.status, json.loads(raw) if 200 <= response.status < 300 else None

    @staticmethod
    def turn(text):
        return {'id': str(uuid.uuid4()), 'text': text}

    @staticmethod
    def answers(device, chat, wanted):
        return [(r['id'], r['answer']) for r in device.history(chat) if r['state'] == 'answered'] == wanted

    @staticmethod
    def state(device, chat, turn):
        return next(r['state'] for r in device.history(chat) if r['id'] == turn['id'])

    @staticmethod
    def issue(device):
        result = device.call('issue_integration')
        fail_unless(result['type'] == 'integration_issued' and len(result.get('token', '')) >= 32,
                    'Issue did not return a fresh integration grant')
        state = device.call('integration_status')
        fail_unless(state.get('bound') is True and state.get('last_seen') is None and 'token' not in state,
                    'Integration status must not expose the one-time grant')
        return result['token']

    def model_count(self):
        return (SCRATCH / 'model.log').read_text().count('completion requested')

    def wait_for_call(self, previous):
        wait_for(lambda: self.model_count() > previous, 'real Gateway submitted a model request')

    def prepare_web(self, pin):
        if not NODE:
            raise RuntimeError('Web fixture requires the staged Node process')
        stage = SCRATCH / 'web'
        browser_dir = SCRATCH / 'browser'
        trust = browser_dir / '.pki' / 'nssdb'
        trust.mkdir(mode=0o700, parents=True)
        run('certutil', '-N', '-d', f'sql:{trust}', '--empty-password')
        run('certutil', '-A', '-d', f'sql:{trust}', '-t', 'C,,', '-n', 'Disposable Host E2E CA',
            '-i', SCRATCH / 'ca.pem')
        public_config = stage / 'fixture.json'
        official = {'version': 1, 'backend': 'official', 'pin': pin}
        if self.pairing:
            official['pairing'] = {'version': 1, 'origin': self.web_origin,
                                   'guideSha256': hashlib.sha256((stage / 'connect.md').read_bytes()).hexdigest()}
        public_config.write_text(json.dumps({
            'defaultBackend': 'official',
            'backends': {'official': {'label': 'Disposable Host', 'port': self.ws_port}},
            'official': official,
        }))
        web_env = {'ROTHCOLD_WEB_CONFIG': str(public_config), 'ROTHCOLD_WEB_ORIGIN': self.web_origin,
                   'ROTHCOLD_WEB_PORT': str(self.web_port)}
        browser_env = {'PATH': os.environ['PATH'], 'HOME': str(browser_dir),
                       'TMPDIR': str(SCRATCH / 'tmp'), 'PLAYWRIGHT_DIR': os.environ['PLAYWRIGHT_DIR'],
                       'CHROMIUM': os.environ['CHROMIUM']}
        return stage, browser_dir, web_env, browser_env

    def web_ready(self):
        with socket.create_connection(('127.0.0.1', self.web_port), timeout=1):
            return True

    def web_first(self, device, gateway, pin):
        fail_unless(not device.threads(), 'The Web prompt must be the first turn in an empty workspace')
        stage, browser_dir, web_env, browser_env = self.prepare_web(pin)
        prompt = 'First M1 prompt, sent from the hosted browser.'
        private_input = json.dumps({'origin': self.web_origin, 'username': self.username, 'password': self.password,
                                    'prompt': prompt, 'answer': ANSWER, 'directory': str(browser_dir)}).encode()
        self.password = None
        self.release.touch()

        with process([NODE, stage / 'server.mjs'], 'web', env=web_env), self.tls(web=True):
            wait_for(self.web_ready, 'staged Web listener', 8)
            with process([NODE, ROOT / 'tests' / 'browser' / 'browser-host-e2e.cjs'], 'chromium', env=browser_env,
                         stdin=private_input) as browser:
                signed_in = browser_dir / 'signed-in.json'
                wait_for(lambda: self.browser_ready(browser, signed_in), 'browser signs in over Noise', 50)
                # This legacy gate still covers the manual protocol independently of browser Settings.
                original = self.issue(device)
                with self.gateway_process(gateway, 'gateway-first', original) as active:
                    wait_for(lambda: self.gateway_seen(device, active), 'native observer sees first real Gateway contact')
                    (browser_dir / 'gateway-ready').touch()
                    done = browser_dir / 'first-turn.json'
                    wait_for(lambda: self.browser_ready(browser, done), 'browser renders the first Gateway final', 65)
                    fail_unless(browser.wait(10) == 0, 'Chromium did not finish its M1 assertions')
                    first = json.loads(done.read_text())
                    chat, expected = first['chat'], [(first['id'], ANSWER)]
                    fail_unless(self.answers(device, chat, expected) and self.model_count() == 1,
                                'Browser and Noise observer did not see the same first committed final')
        print('Hosted Chromium: password sign-in, independent native legacy grant, and first real Gateway final in the original thread.',
              flush=True)
        return original, chat, expected

    @staticmethod
    def browser_ready(browser, marker):
        if browser.poll() not in (None, 0):
            diagnostic = (SCRATCH / 'chromium.log').read_text().splitlines()
            safe = next((line for line in diagnostic if line.startswith(('Hosted Web E2E failed: ',
                                                                         'Hosted Agent Connect browser failed: '))), None)
            raise AssertionError(safe or 'Hosted Chromium fixture exited unsuccessfully')
        return marker.exists()

    @staticmethod
    def gateway_seen(device, running):
        if running.poll() is not None:
            raise AssertionError(f'Gateway exited before contacting Host (status {running.returncode})')
        return device.call('integration_status').get('last_seen') is not None

    def native_first(self, device, gateway, token):
        first = self.turn('First M1 prompt. Reply with the fixture answer.')
        fresh, thread = device.start(first)
        chat = thread['id']
        fail_unless(fresh and self.state(device, chat, first) == 'queued', 'Initial turn not in durable queue')
        self.release.touch()
        expected = [(first['id'], ANSWER)]
        with self.gateway_process(gateway, 'gateway-first', token) as running:
            wait_for(lambda: self.gateway_seen(device, running), 'first real Gateway contact')
            self.wait_for_call(0)
            wait_for(lambda: self.answers(device, chat, expected), 'first final in original thread')
        return chat, expected

    def offline_fifo(self, device, gateway, token, chat, expected):
        second = self.turn('Second M1 prompt, while Hermes is offline.')
        third = self.turn('Third M1 prompt, after the second.')
        fail_unless(device.send(chat, second) and device.send(chat, third), 'Offline queue rejected a turn')
        fail_unless([self.state(device, chat, item) for item in (second, third)] == ['queued', 'queued'],
                    'Offline FIFO was not visible through Noise')
        self.release.unlink()
        before = self.model_count()
        with self.gateway_process(gateway, 'gateway-fifo', token) as active:
            self.wait_for_call(before)
            fail_unless(self.state(device, chat, third) == 'queued', 'Earlier unresolved turn did not block FIFO')
            self.release.touch()
            expected += [(second['id'], ANSWER), (third['id'], ANSWER)]
            wait_for(lambda: self.answers(device, chat, expected), 'offline turns delivered in FIFO order')
            fail_unless(self.model_count() == before + 2, 'An offline turn was replayed')
            print('First owner prompt: accepted; final in original thread. Two offline turns delivered in FIFO order.', flush=True)
            self.reconnect_and_revoke(device, chat, expected, active, token)

    def reconnect_and_revoke(self, device, chat, expected, active, token):
        self.release.unlink()
        late = self.turn('Hold the fixture completion over a brief integration outage.')
        previous = self.model_count()
        fail_unless(device.send(chat, late), 'Could not enqueue late-final fixture turn')
        self.wait_for_call(previous)
        stop(self.ingress)
        # A full failed claim-poll cycle clears the current adapter handle without stopping Hermes/model.
        time.sleep(2.5)
        with self.tls() as ingress:
            self.ingress = ingress
            wait_for(lambda: self.state(device, chat, late) == 'unknown', 'same-grant reconnect marks old claim unknown')
            self.release.touch()
            expected.append((late['id'], ANSWER))
            wait_for(lambda: self.answers(device, chat, expected), 'same-grant original connection settled late final')
            fail_unless(self.model_count() == previous + 1 and active.poll() is None,
                        'Reconnect replayed the original claim or stopped Gateway')
            print('Same-grant reconnect: unknown turn settled by original-connection late final, no replay.', flush=True)
            self.revoke_in_flight(device, chat, expected, token)

    def revoke_in_flight(self, device, chat, expected, token):
        self.release.unlink()
        old = self.turn('Finish this model request only after the owner revokes the grant.')
        blocked = self.turn('This should remain queued until the exact unknown turn is released.')
        previous = self.model_count()
        fail_unless(device.send(chat, old) and device.send(chat, blocked), 'Could not enqueue revoke fixtures')
        self.wait_for_call(previous)
        with closing(FixtureHTTPS(self.tls_port)) as probe:
            status, response = self.post(probe, token, 'connect', {'push_only': True})
            if status != 200 or response is None or probe.sock is None:
                raise AssertionError('Live TLS push-only handle was not established before revoke')
            handle, socket_before_revoke = response['connection'], probe.sock
            fail_unless(device.call('revoke_integration')['type'] == 'ok', 'Owner could not revoke integration')
            status, _ = self.post(probe, token, 'push', self.turn('Forbidden stale-grant push.') | {'chat': chat}, handle)
            fail_unless(status == 401 and probe.sock is socket_before_revoke,
                        'Pre-established TLS connection bypassed revoke or did not stay connected')
        state = device.call('integration_status')
        fail_unless(state.get('bound') is False and 'token' not in state, 'Revoke did not clear integration status')
        self.release.touch()
        wait_for(lambda: self.state(device, chat, old) == 'unknown', 'revoked in-flight turn stays unknown')
        time.sleep(2.5)
        fail_unless(self.answers(device, chat, expected) and self.state(device, chat, blocked) == 'queued'
                    and self.model_count() == previous + 1, 'Revoked final or FIFO bypass committed')
        self.old, self.blocked = old, blocked

    def verify_inbox(self, device, chat, expected):
        ids = [row['request'] for row in device.pages('inbox') if row['chat'] == chat]
        fail_unless(sorted(ids) == sorted(turn for turn, _ in expected),
                    'Restart/rebind created a duplicate or extra Inbox notification')

    def standalone_push(self, device, chat, token, expected):
        text = 'Explicit standalone push from the staged Gateway plugin.'
        code = ('import asyncio, sys; from pathlib import Path\n'
                'sys.path.insert(0, str(Path("profile/plugins").resolve()))\n'
                'from mimir.adapter import standalone_send\n'
                'result = asyncio.run(standalone_send(None, sys.argv[1], sys.argv[2]))\n'
                'assert result.get("success") is True and result["message_id"].startswith("push:")\n'
                'print(result["message_id"].removeprefix("push:"), flush=True)')
        with self.gateway_process([sys.executable, '-B', '-c', code, chat, text], 'standalone', token) as push:
            fail_unless(push.wait(8) == 0, 'Explicit standalone push failed on rebound grant')
        pushed = str(uuid.UUID((SCRATCH / 'standalone.log').read_text().strip()))
        expected.append((pushed, text))
        wait_for(lambda: self.answers(device, chat, expected), 'explicit push creates one answered turn')
        with closing(FixtureHTTPS(self.tls_port)) as probe:
            status, response = self.post(probe, token, 'connect', {'push_only': True})
            if status != 200 or response is None:
                raise AssertionError('Push-only retry handle could not connect')
            status, _ = self.post(probe, token, 'push', {'chat': chat, 'id': pushed, 'text': text}, response['connection'])
            fail_unless(status == 200 and self.answers(device, chat, expected), 'Identical push receipt was not idempotent')
        self.verify_inbox(device, chat, expected)

    def rebind(self, device, gateway, chat, expected, previous_token):
        with self.tls():
            renewed = self.issue(device)
            fail_unless(renewed != previous_token, 'Rebind reused the previous token')
            with closing(FixtureHTTPS(self.tls_port)) as probe:
                status, _ = self.post(probe, previous_token, 'connect', {})
                fail_unless(status == 401, 'Old token could connect after rebind')
            previous = self.model_count()
            with self.gateway_process(gateway, 'gateway-rebound', renewed):
                wait_for(lambda: device.call('integration_status').get('last_seen') is not None, 'rebound Gateway connects')
                fail_unless(self.state(device, chat, self.old) == 'unknown'
                            and self.state(device, chat, self.blocked) == 'queued', 'Rebind implicitly resolved an unknown claim')
                device.call('release_turn', chat=chat, id=self.old['id'])
                fail_unless(self.state(device, chat, self.old) == 'released', 'Only the explicit unknown turn was released')
                self.wait_for_call(previous)
                expected.append((self.blocked['id'], ANSWER))
                wait_for(lambda: self.answers(device, chat, expected), 'explicit release resumes the blocked FIFO')
                fail_unless(self.model_count() == previous + 1, 'Old grant was replayed after rebind or release')
                fail_unless(device.call('integration_status').get('bound') is True, 'Owner device lost authorization')
                self.verify_inbox(device, chat, expected)
                self.standalone_push(device, chat, renewed, expected)
        print('Revocation and rebind: stale HTTPS rejected; no replay or duplicate history/Inbox; explicit release and push passed.',
              flush=True)

    def exercise(self):
        tls_certificate()
        gateway = [str(CORE / 'venv' / 'bin' / 'hermes'), 'gateway', 'run']
        model = [sys.executable, '-B', str(ROOT / 'tests' / 'hermes' / 'fixture_model.py')]
        with process(['unshare', '-n', 'sleep', '360'], 'hermes-netns') as keeper:
            self.network(keeper)
            env = self.host_environment()
            pin = self.account(env)
            with process([SERVER], 'host', env=env), self.gateway_process(model, 'model'), self.device(pin) as device:
                with self.tls() as ingress:
                    self.ingress = ingress
                    self.verify_ingress()
                    if NODE:
                        original, chat, expected = self.web_first(device, gateway, pin)
                    else:
                        original = self.issue(device)
                        chat, expected = self.native_first(device, gateway, original)
                    self.offline_fifo(device, gateway, original, chat, expected)
                self.rebind(device, gateway, chat, expected, original)


def require_isolation(*, interfaces=frozenset({'lo'})):
    if (SCRATCH.parent != Path('/tmp') or not SCRATCH.name.startswith('rothcold-host-e2e.')  # noqa: S108
            or Path(os.environ['HOME']).resolve() != SCRATCH / 'home'
            or Path(os.environ['HERMES_HOME']).resolve() != PROFILE
            or {name for _, name in socket.if_nameindex()} != interfaces):
        raise RuntimeError('Use script/test-host-e2e with its private scratch and isolated network namespace.')

if __name__ == '__main__':
    require_isolation()
    Suite().exercise()
    print('Host E2E passed: normal binary, PostgreSQL 17, pinned native login, two networks, HTTPS, real Hermes Gateway.')
