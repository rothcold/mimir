"""Knowledge base with a real paired Hermes Gateway. Run only via script/test-host-e2e --knowledge.

The basic Git cases invoke git-auth and its forced command. Foreground, cron and Kanban tasks
use OpenSSH with the original git-auth result, including after revocation.
"""
import asyncio
import base64
import json
import os
import secrets
import shutil
import sqlite3
import subprocess
import sys
import time
import uuid
from contextlib import closing, contextmanager
from pathlib import Path

sys.path[:0] = [str(Path(__file__).resolve().parents[1] / g) for g in ('hermes', 'host')]

from fixture_model import (  # noqa: E402
    ANSWER,
    KNOWLEDGE_AGENT,
    KNOWLEDGE_ATTACHMENT,
    KNOWLEDGE_BODY,
    KNOWLEDGE_GLOBAL,
    KNOWLEDGE_HINT,
    MODEL_AUDIT_CHECKED,
    MODEL_AUDIT_FAILED,
    PRIVATE_KEY_MARKERS,
)
from host_e2e import (  # noqa: E402
    CORE,
    HOST_IP,
    OBSERVER,
    PROFILE,
    ROOT,
    SCRATCH,
    SERVER,
    FixtureHTTPS,
    NoiseFixture,
    Suite,
    fail_unless,
    process,
    require_isolation,
    run,
    tls_certificate,
    wait_for,
)

GIT_AUTHORITY = 'git.rothcold.test:2222'
CAPABILITY = 'knowledge_base_v1'
ATTACHMENT = KNOWLEDGE_ATTACHMENT
# Hermes caches a tool's check_fn verdict for 30 seconds (tools/registry.py).
CHECK_FN_TTL = 31
INGRESS_AUDIT_FAILED = 'knowledge ingress audit failed'
INGRESS_KEY_CHECKED = 'knowledge ingress public-key report checked'
INGRESS_RETRY_CHECKED = 'knowledge ingress repeated key report matched'
INGRESS_READ_CHECKED = 'knowledge ingress read checked'


def contains_marker(value, markers):
    if isinstance(value, str):
        data = value.encode()
        return any(marker in data for marker in markers)
    if isinstance(value, dict):
        return any(contains_marker(key, markers) or contains_marker(item, markers) for key, item in value.items())
    if isinstance(value, list):
        if value and all(type(item) is int and 0 <= item <= 255 for item in value):
            data = bytes(value)
            return any(marker in data for marker in markers)
        return any(contains_marker(item, markers) for item in value)
    return False


def is_public_key_report(report):
    fields = report.get('public_key', '').split()
    if set(report) != {'op', 'request_id', 'public_key'} or len(fields) != 3:
        return False
    algorithm, encoded, comment = fields
    if (algorithm, comment) != ('ssh-ed25519', 'mimir-agent'):
        return False
    blob = base64.b64decode(encoded, validate=True)
    prefix = b'\x00\x00\x00\x0bssh-ed25519\x00\x00\x00\x20'
    return blob.startswith(prefix) and len(blob) == len(prefix) + 32


def audit_connector_packet(packet):
    head, _, body = packet.partition(b'\r\n\r\n')
    request, *headers = head.split(b'\r\n')
    if request.split()[1] not in (b'/integration/v1/knowledge', b'/integration/v1/knowledge/attachment'):
        return
    fields = [(name.lower(), value.strip()) for name, _, value in (line.partition(b':') for line in headers)]
    auth = [value.removeprefix(b'Bearer ') for name, value in fields
            if name == b'authorization' and value.startswith(b'Bearer ')]
    leases = [value for name, value in fields if name == b'x-rothcold-connection']
    decoded = json.loads(body)
    op = decoded.get('op')
    if (len(auth) != 1 or any(len(value) < 32 for value in auth + leases)
            or len(leases) != int(op == 'hello')
            or contains_marker(decoded, (*PRIVATE_KEY_MARKERS, *auth, *leases))
            or any(marker in value for name, value in fields for marker in (*PRIVATE_KEY_MARKERS, *auth, *leases)
                   if name not in (b'authorization', b'x-rothcold-connection'))):
        print(INGRESS_AUDIT_FAILED, flush=True)
        return
    if op == 'register_key':
        if not is_public_key_report(decoded):
            print(INGRESS_AUDIT_FAILED, flush=True)
            return
        print(INGRESS_KEY_CHECKED, flush=True)
        return decoded
    elif op == 'read':
        print(INGRESS_READ_CHECKED, flush=True)


def run_audited_ingress(args):
    import host_tls_ingress

    address, port, backend, cert, key, ready, option = args
    dropped = None
    retry = Path(ready).name == 'ingress-ready'

    def inspect(packet):
        nonlocal dropped, retry
        try:
            report = audit_connector_packet(packet)
        except (IndexError, AttributeError, TypeError, ValueError):
            print(INGRESS_AUDIT_FAILED, flush=True)
            return
        if report is not None and retry:
            if dropped is None:
                # Close before forwarding. The Host must reissue the unfulfilled key request.
                dropped = report
                raise ConnectionAbortedError
            print(INGRESS_RETRY_CHECKED if dropped == report else INGRESS_AUDIT_FAILED, flush=True)
            retry = False

    fail_unless(option == '--connector-peer', 'The ingress audit requires the connector fixture')
    asyncio.run(host_tls_ingress.run(address, int(port), int(backend), cert, key, ready,
                                     connector_peer=True, audit=inspect))


class KnowledgeNoiseFixture(NoiseFixture):
    def __init__(self, suite, pin):
        super().__init__(OBSERVER, suite.noise_addr, pin)
        self.suite = suite

    def exchange(self, operation, **fields):
        allowed = {'login_native_password': 'password', 'agent_pair_preview': 'user_code',
                   'knowledge_pair_libraries': 'user_code', 'agent_pair_decide': 'user_code'}
        self.suite.check_decoded({k: v for k, v in fields.items() if k != allowed.get(operation)},
                                 'Noise request')
        outcome = super().exchange(operation, **fields)
        credential = None
        if operation == 'login_native_password' and outcome['type'] == 'native_login':
            credential = 'credential'
            self.suite.remember_secret(bytes(outcome[credential]))
        if operation == 'issue_integration' and outcome['type'] == 'integration_issued':
            credential = 'token'
            self.suite.remember_secret(outcome[credential].encode())
        if operation == outcome['type'] and operation in ('agent_pair_preview', 'knowledge_pair_libraries'):
            credential = 'user_code'
            fail_unless(outcome[credential] == fields[credential], 'Pairing response echoed the wrong code')
        self.suite.check_decoded({k: v for k, v in outcome.items() if k != credential}, 'Noise response')
        return outcome

    def call(self, operation, **fields):
        outcome = self.exchange(operation, **fields)
        fail_unless(outcome['type'] != 'error', f'Noise rejected {operation}')
        return outcome


class KnowledgeSuite(Suite):
    def __init__(self):
        super().__init__(pairing=True)
        self.git_dir = SCRATCH / 'git'
        self.word = 'kb' + secrets.token_hex(6)
        self.hermes = [str(CORE / 'venv' / 'bin' / 'hermes'), 'gateway', 'run']
        self.store = PROFILE / 'mimir' / 'knowledge'
        self.private_markers: set[bytes] = set(PRIVATE_KEY_MARKERS)
        self.auth_markers = set()
        self.body_markers = {KNOWLEDGE_BODY.encode(), ATTACHMENT.strip()}
        self.chat_markers = {self.word.encode()}
        self.legacy_probe = 'KNOWLEDGE_CHECK_TOOLS legacy-' + secrets.token_hex(6)
        self.current_turns = 0

    def noise_client(self, pin):
        return KnowledgeNoiseFixture(self, pin)

    def remember_secret(self, value):
        fail_unless(len(value) >= 8, 'Missing synthetic credential for the audit')
        self.auth_markers.update((value, value.hex().encode(), base64.b64encode(value).rstrip(b'='),
                                  base64.urlsafe_b64encode(value).rstrip(b'=')))

    def check_decoded(self, value, source):
        # Content is expected on these endpoints. Credentials belong only in explicit auth fields.
        fail_unless(not contains_marker(value, self.private_markers), f'Private key material in {source}')
        fail_unless(not contains_marker(value, self.auth_markers), f'Credential outside its field in {source}')

    def remember_body(self, text):
        if text:
            self.body_markers.update((text.encode(), json.dumps(text)[1:-1].encode()))

    @staticmethod
    def pairing_state():
        path = PROFILE / 'mimir/state.json'
        fail_unless(path.resolve().is_relative_to(PROFILE), 'Pairing state escaped the sandboxed profile')
        return json.loads(path.read_text())

    def host_environment(self):
        # Pairing needs the browser Origin; no Web process runs in this suite.
        return super().host_environment() | {
            'ROTHCOLD_NOISE_WS_BIND': f'127.0.0.1:{self.ws_port}',
            'ROTHCOLD_NOISE_WS_HOST': f'127.0.0.1:{self.ws_port}',
            'ROTHCOLD_NOISE_WS_ORIGIN': self.web_origin,
            'ROTHCOLD_HOST_AGENT_PAIRING': '1', 'ROTHCOLD_HOST_TRUST_CONNECTOR_IP': '1',
            'ROTHCOLD_HOST_KNOWLEDGE': '1', 'ROTHCOLD_HOST_GIT_SOCKET': str(self.git_dir / 'git.sock'),
            'ROTHCOLD_HOST_GIT_URL': f'ssh://git@{GIT_AUTHORITY}',
            'ROTHCOLD_HOST_GIT_HOST_KEYS': str(self.git_dir / 'host_keys.pub'),
        }

    def prepare(self):
        self.git_dir.mkdir(mode=0o700)
        run('ssh-keygen', '-q', '-t', 'ed25519', '-N', '', '-C', '', '-f', self.git_dir / 'host_key')
        (self.git_dir / 'host_keys.pub').write_text((self.git_dir / 'host_key.pub').read_text())
        # The plugin is installed and enabled with the reviewed origins only; there is no grant.
        setup = PROFILE / 'mimir'
        setup.mkdir(mode=0o700)
        settings = json.dumps({'site_origin': self.web_origin, 'integration_origin': f'https://{self.authority}'})
        fd = os.open(setup / 'release.json', os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, 'w') as stream:
            stream.write(settings)
        self.release.touch()

    def helper(self, name, code, *args):
        """Return the decoded result through an anonymous pipe, never a file or log."""
        program = ('import json, sys\nfrom contextlib import redirect_stdout\nfrom pathlib import Path\n'
                   'sys.path.insert(0, str(Path("profile/plugins").resolve()))\n'
                   'with redirect_stdout(sys.stderr):\n    ' + '\n    '.join(code.splitlines()) +
                   '\njson.dump(result, sys.stdout)')
        with self.gateway_process([sys.executable, '-B', '-c', program, *args], name, capture_stdout=True) as child:
            try:
                output, _ = child.communicate(timeout=30)
            except subprocess.TimeoutExpired:
                raise AssertionError(f'{name} did not finish') from None
        fail_unless(child.returncode == 0, f'{name} failed with exit code {child.returncode}')
        try:
            result = json.loads(output)
        except (ValueError, UnicodeError):
            raise AssertionError(f'{name} did not return a decoded result') from None
        self.check_decoded(result, 'sandboxed helper result')
        return result

    def worker(self, name, *calls):
        """A background worker: the plugin's tool handler with no chat, claim or connection."""
        code = ('from mimir import knowledge\n'
                'result = [json.loads(knowledge.invoke(c)) for c in json.loads(sys.argv[1])]')
        return self.helper(name, code, json.dumps(list(calls)))

    def model_lines(self, prefix, *, name=None):
        return [line for log in SCRATCH.glob(f'{name}.log' if name else 'model*.log')
                if not log.is_symlink() and log.is_file()
                for line in log.read_text(errors='replace').splitlines() if line.startswith(prefix)]

    def chat_turn(self, device, chat, text, answer: str | None = ANSWER):
        self.chat_markers.update((text.encode(), json.dumps(text)[1:-1].encode()))
        if text != self.legacy_probe:
            self.current_turns += 1
        turn = self.turn(text)
        if chat is None:
            _, thread = device.start(turn)
            chat = thread['id']
        else:
            fail_unless(device.send(chat, turn), 'Turn was not accepted')

        def answered():
            row = next((r for r in device.history(chat) if r['id'] == turn['id']), None)
            return row if row is not None and row['state'] == 'answered' else None

        row = wait_for(answered, 'real Gateway answered the turn', 60)
        fail_unless(row['text'] == text, 'The owner text was not stored verbatim')
        fail_unless(answer is None or row['answer'] == answer, 'Unexpected Gateway answer')
        return chat, row

    def libraries(self, device):
        rows = device.call('knowledge_libraries')['libraries']
        glob = [row for row in rows if row['kind'] == 'global']
        agent = [row for row in rows if row['kind'] == 'agent' and row['bound']]
        fail_unless(len(glob) == 1 and len(agent) <= 1, 'Unexpected library list')
        return glob[0], agent[0] if agent else None

    def save(self, device, library, path, text, base=None):
        self.remember_body(text.strip())
        body = {'request': str(uuid.uuid4()), 'library': library,
                'changes': [{'op': 'write', 'path': path, 'content': {'type': 'inline', 'text': text}}]}
        if base:
            body['base'] = base
        saved = device.call('knowledge_save', **body)
        fail_unless(saved['type'] == 'knowledge_saved' and saved['library'] == library, 'Owner save failed')
        return saved['commit']

    def agent_state(self, device):
        state = device.call('knowledge_agent')
        fail_unless(state['type'] == 'knowledge_agent', 'No Agent knowledge state')
        return state

    def set_access(self, device, enabled):
        state = self.agent_state(device)
        result = device.call('knowledge_set_agent_access', generation=state['generation'], enabled=enabled)
        fail_unless(result['type'] == 'ok', f'Owner could not set knowledge access to {enabled}')

    def git_auth(self, public):
        self.check_decoded(public, 'Git public-key input')
        algorithm, blob = public.split()[:2]
        result = run(SERVER, 'git-auth', self.git_dir / 'git.sock', algorithm, blob, capture_output=True, text=True)
        self.check_log_content(result.stderr.encode())
        self.check_decoded(result.stdout, 'Git authorized-keys response')
        return result.stdout.strip()

    def git(self, *args, cwd=None, check=True):
        env = {'PATH': os.environ['PATH'], 'HOME': str(SCRATCH / 'home'), 'GIT_CONFIG_NOSYSTEM': '1',
               'GIT_CONFIG_GLOBAL': '/dev/null', 'GIT_SSH_COMMAND': str(self.git_dir / 'ssh'),
               'GIT_SSH_VARIANT': 'ssh', 'GIT_AUTHOR_NAME': 'Synthetic Agent',
               'GIT_AUTHOR_EMAIL': 'agent@example.invalid', 'GIT_COMMITTER_NAME': 'Synthetic Agent',
               'GIT_COMMITTER_EMAIL': 'agent@example.invalid'}
        result = subprocess.run(['git', *args], cwd=cwd or self.git_dir, env=env, capture_output=True, text=True,
                                timeout=30, check=False)
        self.check_log_content(result.stderr.encode())
        fail_unless(not check or result.returncode == 0, f'git {args[0]} failed with exit code {result.returncode}')
        return result

    def agent_transport(self, public):
        # What sshd does for this key: ask git-auth, then run its forced command.
        algorithm, blob = public.split()[:2]
        wrapper = self.git_dir / 'ssh'
        wrapper.write_text(f'''#!/bin/sh
for last; do :; done
line=$("{SERVER}" git-auth "{self.git_dir / 'git.sock'}" {algorithm} {blob})
[ -n "$line" ] || {{ echo 'Permission denied (publickey).' >&2; exit 255; }}
cmd=${{line#*command=\\"}}
cmd=${{cmd%%\\"*}}
SSH_ORIGINAL_COMMAND="$last" exec $cmd
''')
        wrapper.chmod(0o700)

    def first_pairing(self, device):
        fail_unless(CAPABILITY in device.call('status')['capabilities'], 'Host did not advertise the knowledge base')
        glob, agent = self.libraries(device)
        fail_unless(agent is None and glob['head'] is None, 'Expected only the empty global library before pairing')
        self.global_commit = self.save(device, glob['id'], KNOWLEDGE_GLOBAL,
                                       f'# Release\n\n{KNOWLEDGE_BODY} run the regression suite before {self.word}.\n')
        started = self.helper('pair-begin', 'import asyncio\nfrom mimir.pairing import PairStore\n'
                              '_, code = asyncio.run(PairStore(Path(sys.argv[1])).begin("Knowledge fixture"))\n'
                              'result = bool(code)', str(PROFILE))
        fail_unless(started is True, 'The sandboxed adapter did not start pairing')
        pending = self.pairing_state()
        code = pending['code']
        self.remember_secret(code.encode())
        self.remember_secret(pending['device_code'].encode())
        fail_unless(not device.call('agent_connection')['bound'], 'A code alone granted access')
        preview = device.call('agent_pair_preview', user_code=code)
        choices = device.call('knowledge_pair_libraries', user_code=code)
        fail_unless(choices['libraries'] == [], 'A first pairing offered an existing Agent library')
        fail_unless(not self.store.exists(), 'The Agent made a Git key before approval')
        decided = device.call('agent_pair_decide', user_code=code, generation=preview['generation'],
                              decision='allow', library={'type': 'new'})
        fail_unless(decided['type'] == 'ok', 'Approval with a new Agent library failed')
        wait_for(lambda: self.agent_state(device)['key'] == 'registered', 'the Agent reported its Git public key', 90)
        self.registered = time.monotonic()
        self.remember_secret(self.pairing_state()['token'].encode())
        self.remember_agent_key()
        state = self.agent_state(device)
        _, agent = self.libraries(device)
        assert agent is not None, 'Pairing activated without an Agent library'
        fail_unless(state['access'] and state['library'] == agent['id'],
                    'The approved pairing did not bind the new Agent library')
        public = (self.store / 'id_ed25519.pub').read_text().strip()
        fail_unless(public.startswith('ssh-ed25519 ') and self.git_auth(public), 'The registered key is not the profile key')
        stranger = (self.git_dir / 'host_key.pub').read_text().strip()  # A valid key that no one registered.
        fail_unless(self.git_auth(stranger) == '', 'An unregistered key was authorized')
        fail_unless(not (PROFILE / 'rothcold-connect').exists(), 'The plugin wrote the legacy state directory')
        self.agent_commit = self.save(device, agent['id'], KNOWLEDGE_AGENT, f'{KNOWLEDGE_BODY} agent notes {self.word}.\n')
        print('KB-14: the code alone granted nothing; approval bound a new Agent library and the Gateway '
              'registered its profile key; an unregistered key is refused.', flush=True)
        return public, agent

    def hint_only(self, device):
        hints, calls = len(self.model_lines('knowledge hints')), len(self.model_lines('completion requested'))
        chat, _ = self.chat_turn(device, None, 'Plain owner message ' + self.word)
        second = 'Second plain owner message, 中文原话 ' + self.word
        self.chat_turn(device, chat, second)
        fail_unless(self.model_lines('owner text reached model') == ['owner text reached model'],
                    'The model did not receive the original owner message')
        fail_unless(self.model_lines('knowledge hints')[hints:] == ['knowledge hints 1'] * 2,
                    f'Expected one usage hint per delivery: {self.model_lines("knowledge hints")}')
        fail_unless(len(self.model_lines('completion requested')) == calls + 2, 'A turn was replayed')
        fail_unless(not self.model_lines('knowledge body outside'), 'Library content reached the model without a tool call')
        # The hint is ephemeral system context, never a stored message. (Hermes keeps the session's
        # channel prompt as a prompt pin in state.db for prompt-cache continuity.)
        with closing(sqlite3.connect(f'file:{PROFILE / "state.db"}?mode=ro', uri=True)) as db:
            rows = db.execute('SELECT count(*), sum(instr(content, ?) > 0) FROM messages',
                              (KNOWLEDGE_HINT,)).fetchone()
            original = db.execute("SELECT count(*) FROM messages WHERE role='user' AND instr(content, ?) > 0",
                                  (second,)).fetchone()
        fail_unless(original == (1,), 'The original owner text was not in Hermes history exactly once')
        fail_unless(rows[0] >= 4 and not rows[1], f'The usage hint was stored as a message: {rows}')
        print('KB-04: each delivery carried exactly one usage hint and no library content; the hint was not stored '
              'as a session message; the owner text stayed verbatim; no turn was replayed.', flush=True)
        return chat

    def foreground_reads(self, device):
        # A fresh session after the check_fn cache expired, so the tool list includes mimir_knowledge.
        time.sleep(max(0, self.registered + CHECK_FN_TTL - time.monotonic()))
        text = 'KNOWLEDGE_FIXTURE read the release guide and the notes about ' + self.word
        _, row = self.chat_turn(device, None, text, answer=None)
        fail_unless(not row['answer'].startswith('knowledge tool missing'), 'Knowledge tool missing in Gateway turn')
        report = json.loads(row['answer'])
        glob, agent = report['global'], report['agent']
        fail_unless(glob['status'] == 'ok' and self.word in glob['text'] and glob['commit'] == self.global_commit
                    and glob['path'] == KNOWLEDGE_GLOBAL, 'Foreground read of the global library failed')
        fail_unless(agent['status'] == 'ok' and self.word in agent['text'] and agent['commit'] == self.agent_commit,
                    'Foreground read of the Agent library failed')
        fail_unless(any(hit['path'] == KNOWLEDGE_GLOBAL for hit in report['search']['results']),
                    'Search did not find the seeded file')
        kinds = sorted(lib['kind'] for lib in report['libraries']['libraries'])
        fail_unless(kinds == ['agent', 'global'], 'The Agent saw libraries other than its two')
        print('KB-05: a real Gateway turn listed, read and searched both libraries through mimir_knowledge.', flush=True)

    def background(self, device, chat, agent):
        glob, _ = self.libraries(device)
        upload = device.call('fixture_upload_request', bytes=list(ATTACHMENT), request={
            'type': 'knowledge_upload', 'library': glob['id'], 'purpose': 'attachment',
            'filename': 'evidence.txt', 'size': len(ATTACHMENT)})
        fail_unless(upload['type'] == 'upload_complete', 'Knowledge attachment upload failed')
        attachment = upload['attachment']['id']
        self.attachment = attachment
        linked = f'Evidence: [evidence](mimir://attachment/{attachment})\n'
        self.global_commit = self.save(device, glob['id'], 'guides/evidence.md', linked, base=self.global_commit)
        calls = [{'operation': 'read', 'library': glob['id'], 'path': KNOWLEDGE_GLOBAL},
                 {'operation': 'read', 'library': agent['id'], 'path': KNOWLEDGE_AGENT},
                 {'operation': 'attachment', 'library': glob['id'], 'path': 'guides/evidence.md', 'id': attachment}]

        def read_all():
            results = self.worker('worker-read', *calls)
            return results if results[2].get('status') == 'ok' else None

        first, second, saved = wait_for(read_all, 'background worker read a linked attachment', 30)
        fail_unless(self.word in first['text'] and self.word in second['text'], 'Background reads failed')
        cached = Path(saved['path'])
        fail_unless(cached.is_relative_to(PROFILE) and cached.read_bytes() == ATTACHMENT, 'Attachment bytes differ')
        self.set_access(device, False)
        refused = self.worker('worker-revoked', *calls)
        fail_unless(all(r.get('status') == 'disabled' for r in refused), 'Revoked reads were served')
        hints = len(self.model_lines('knowledge hints'))
        self.chat_turn(device, chat, 'Chat continues without knowledge ' + self.word)
        fail_unless(len(self.model_lines('knowledge hints')) == hints, 'A turn without knowledge access carried the hint')
        self.set_access(device, True)
        restored = self.worker('worker-restored', *calls)
        fail_unless(all(r.get('status') == 'ok' for r in restored), 'Restored access did not read')
        print('KB-05: a background worker with no chat read both libraries and a linked attachment; revoking '
              'knowledge access refused every read while chat continued without the hint; restoring it read again.',
              flush=True)

    def agent_git(self, device, public, agent):
        self.agent_transport(public)
        listing = self.worker('worker-libraries', {'operation': 'libraries'})[0]
        rows = {row['kind']: row for row in listing['libraries']}
        self.prefix = rows['global']['branch_prefix']
        fail_unless(rows['agent']['clone_url'] == f'ssh://git@{GIT_AUTHORITY}/{agent["id"]}.git'
                    and 'core.sshCommand=' in rows['agent']['clone_command'], 'Unexpected clone command')
        self.git('clone', '--quiet', rows['agent']['clone_url'], 'agent')
        work = self.git_dir / 'agent'
        (work / KNOWLEDGE_AGENT).write_text((work / KNOWLEDGE_AGENT).read_text() + f'Written by the Agent {self.word}.\n')
        self.git('commit', '--quiet', '-am', 'Agent note', cwd=work)
        self.git('push', '--quiet', 'origin', 'HEAD:main', cwd=work)
        head = self.git('rev-parse', 'HEAD', cwd=work).stdout.strip()
        _, owner_view = self.libraries(device)
        fail_unless(owner_view is not None and owner_view['head'] == head, 'The owner does not see the Agent push')
        read = self.worker('worker-after-push', {'operation': 'read', 'library': agent['id'], 'path': KNOWLEDGE_AGENT})[0]
        fail_unless(read['commit'] == head and 'Written by the Agent' in read['text'], 'The Agent cannot read its push')
        self.git('clone', '--quiet', rows['global']['clone_url'], 'global')
        work = self.git_dir / 'global'
        (work / KNOWLEDGE_GLOBAL).write_text((work / KNOWLEDGE_GLOBAL).read_text() + 'Agent suggestion.\n')
        self.git('commit', '--quiet', '-am', 'Agent suggestion', cwd=work)
        direct = self.git('push', 'origin', 'HEAD:main', cwd=work, check=False)
        glob, _ = self.libraries(device)
        fail_unless(direct.returncode != 0 and glob['head'] == self.global_commit, 'The Agent changed the global library')
        self.git('push', '--quiet', 'origin', f'HEAD:{rows["global"]["branch_prefix"]}e2e', cwd=work)
        pending = device.call('knowledge_pending', library=glob['id'])['page']['items']
        fail_unless([item['kind'] for item in pending] == ['proposal'], 'The proposal is not waiting')
        # The owner edits the same line first: the Agent's push cannot apply, so it stages the conflict.
        work, base = self.git_dir / 'agent', head
        self.agent_commit = self.save(device, agent['id'], KNOWLEDGE_AGENT, f'{KNOWLEDGE_BODY} owner edit {self.word}.\n',
                                      base=base)
        (work / KNOWLEDGE_AGENT).write_text(f'{KNOWLEDGE_BODY} agent edit {self.word}.\n')
        self.git('commit', '--quiet', '-am', 'Agent edit', cwd=work)
        late = self.git('push', 'origin', 'HEAD:main', cwd=work, check=False)
        _, owner_view = self.libraries(device)
        fail_unless(late.returncode != 0 and owner_view is not None and owner_view['head'] == self.agent_commit,
                    'A stale Agent push replaced the owner edit')
        ref = rows['agent']['branch_prefix'] + 'conflict'
        self.git('push', '--quiet', 'origin', f'HEAD:{ref}', cwd=work)
        staged = self.worker('worker-stage', {'operation': 'stage_conflict', 'library': agent['id'], 'ref': ref,
                                              'base': base})[0]
        fail_unless(staged.get('status') == 'ok', 'stage_conflict failed')
        # The server copied the Agent's commit to a private ref before it answered.
        repo, = (SCRATCH / 'host-data' / 'workspaces').glob(f'*/knowledge/{agent["id"]}.git')
        kept = self.git('--git-dir', str(repo), 'rev-parse', f'refs/mimir/pending/{staged["pending"]}').stdout.strip()
        fail_unless(kept == self.git('rev-parse', 'HEAD', cwd=work).stdout.strip(), 'The server did not keep the staged commit')
        self.staged = staged['pending']
        pending = device.call('knowledge_pending', library=agent['id'])['page']['items']
        fail_unless([(item['id'], item['kind']) for item in pending] == [(staged['pending'], 'conflict')],
                    'The staged conflict is not waiting for the owner')
        print('KB-06: with its registered key the Agent pushed to its own library and the owner saw the commit; '
              'a direct push to the global library was refused; a proposal branch reached the owner; a push that '
              'lost to an owner edit was refused; stage_conflict kept it in a private ref and put it in front of the owner.',
              flush=True)

    @contextmanager
    def task_sshd(self, public):
        # Keep the original forced command even after revocation, as on a reused SSH connection.
        entry = self.git_auth(public)
        fail_unless(entry.startswith('restrict,command='), 'Expected a restricted Agent Git identity')
        keys = self.git_dir / 'authorized_keys'
        keys.write_text(entry + '\n')
        config = (ROOT / 'host-podman/git/sshd_config').read_text()
        config = config.replace('Port 2222', f'Port 2222\nListenAddress {HOST_IP}')
        config = config.replace('/etc/mimir-git/ssh_host_ed25519_key', str(self.git_dir / 'host_key'))
        config = config.replace('AuthorizedKeysFile none', f'AuthorizedKeysFile {keys}')
        path = self.git_dir / 'sshd_config'
        path.write_text('\n'.join(line for line in config.splitlines() if not line.startswith('AuthorizedKeysCommand')) + '\n')
        passwd = self.git_dir / 'passwd'
        passwd.write_text(f'git:x:1000:1000:Git:{self.git_dir}:/bin/sh\n')
        sshd = shutil.which('sshd')
        assert sshd is not None
        command = ['bwrap', '--unshare-user', '--uid', '1000', '--gid', '1000', '--unshare-pid', '--die-with-parent',
                   '--ro-bind', '/', '/', '--tmpfs', os.environ['OWNER_HOME'], '--tmpfs', str(SCRATCH.parent), '--tmpfs', '/run',
                   '--dev', '/dev', '--proc', '/proc', '--ro-bind', str(passwd), '/etc/passwd',
                   '--ro-bind', str(self.git_dir), str(self.git_dir), '--ro-bind', str(SERVER), str(SERVER),
                   '--chdir', str(self.git_dir), sshd, '-D', '-e', '-f', str(path)]
        with process(command, 'git-entry') as child:
            wait_for(lambda: 'Server listening on' in (SCRATCH / 'git-entry.log').read_text() or child.poll() is not None,
                     'isolated SSH listener', 5)
            fail_unless(child.poll() is None, 'The isolated SSH listener did not start')
            control = self.store / 'control'
            master = ['ssh', '-F', '/dev/null', '-MN', '-S', str(control), '-i', str(self.store / 'id_ed25519'),
                      '-o', 'BatchMode=yes', '-o', 'IdentitiesOnly=yes', '-o', 'StrictHostKeyChecking=yes',
                      '-o', f'UserKnownHostsFile={self.store / "known_hosts"}', '-p', '2222', 'git@git.rothcold.test']
            with self.gateway_process(master, 'ssh-master') as connection:
                wait_for(control.is_socket, 'authenticated SSH control socket', 8)
                yield
                fail_unless(connection.poll() is None, 'Lost SSH connection during the task')
            control.unlink(missing_ok=True)

    def wait_for_task(self, device, marker):
        # A real Gateway scheduler tick can take a minute, longer than the Noise idle timeout.
        until = time.monotonic() + 100
        while not self.model_lines(marker):
            fail_unless(time.monotonic() < until, f'Timed out: {marker}')
            device.call('status')
            time.sleep(.5)

    def task(self, device, name):
        glob, agent = self.libraries(device)
        assert agent is not None
        task = {'name': name, 'agent': agent['id'], 'global': glob['id'], 'prefix': self.prefix,
                'agent_commit': agent['head'], 'global_commit': glob['head'], 'attachment': self.attachment}
        (PROFILE / 'knowledge-task.json').write_text(json.dumps(task))
        cached = PROFILE / 'cache' / 'mimir-knowledge' / self.attachment
        cached.unlink(missing_ok=True)
        prompt = 'KNOWLEDGE_TASK ' + name
        previous = {item['id'] for item in device.call('knowledge_pending', library=glob['id'])['page']['items']}
        job = None
        if name == 'foreground':
            self.chat_turn(device, None, prompt)
        elif name == 'kanban':
            job = self.helper('kanban-create', 'from hermes_cli import kanban_db as kb\n'
                              'from hermes_cli.kanban_db_connect import connect_closing\n'
                              'kb.init_db()\nwith connect_closing() as db:\n'
                              '    result = kb.create_task(db, title="Check references", body=sys.argv[1], assignee="default", '
                              'created_by="fixture-planner", workspace_kind="scratch")', prompt)
        else:
            job = self.helper(name + '-create', 'from cron.jobs import create_job, trigger_job\n'
                              'result = create_job(sys.argv[1], "in 60m", deliver="local", paused=True)["id"]\n'
                              'assert trigger_job(result)', prompt)
        marker = 'knowledge task ' + name
        self.wait_for_task(device, marker + ' published')
        fail_unless(cached.read_bytes() == ATTACHMENT, f'{name} did not download the attachment')
        cached.unlink()
        after, bound = self.libraries(device)
        head = self.git('rev-parse', 'HEAD', cwd=PROFILE / f'{name}-agent').stdout.strip()
        fail_unless(after['head'] == glob['head'] and bound is not None and bound['head'] == head != agent['head'],
                    f'{name} changed global main or did not publish to the Agent library')
        commit = device.call('knowledge_log', library=agent['id'])['page']['items'][0]
        pending = device.call('knowledge_pending', library=glob['id'])['page']['items']
        proposals = [item for item in pending if item['id'] not in previous]
        fail_unless(commit['id'] == head and commit['pusher']['kind'] == 'agent' and len(proposals) == 1
                    and proposals[0]['kind'] == 'proposal' and proposals[0]['origin']['kind'] == 'agent',
                    f'{name} was not recorded as an Agent push and proposal')
        grant = None
        if name != 'foreground':
            assert job is not None
            if name == 'rotation':
                grant = self.issue(device)
            else:
                self.set_access(device, False)
            (PROFILE / f'release-{name}').touch()
            self.wait_for_task(device, marker + ' denied')
            check = ('from hermes_cli.kanban_db_connect import connect_closing\nfrom hermes_cli.kanban_db import get_task\n'
                     'with connect_closing() as db:\n    result = get_task(db, sys.argv[1]).status == "done"'
                     if name == 'kanban' else 'from cron.jobs import get_job\nresult = get_job(sys.argv[1])["last_status"] == "ok"')
            wait_for(lambda: self.helper(name + '-check', check, job), f'{name} completion', 20)
            fail_unless(not cached.exists(), 'A revoked job downloaded the attachment')
            if name != 'rotation':
                self.set_access(device, True)
            print(f'{name}: further reads, attachment, fetch and pushes over the same SSH connection refused.', flush=True)
        print(f'KB-05/06: {name} task read both versions and the attachment, published only to its own library '
              'and proposed a global change.', flush=True)
        return grant

    def rotated_gateway(self, device, grant, public, previous):
        with self.gateway_process(self.hermes, 'gateway-replacement', token=grant):
            wait_for(lambda: self.agent_state(device)['key'] == 'registered', 'replacement key registration', 60)
            self.remember_agent_key()
            new = (self.store / 'id_ed25519.pub').read_text().strip()
            glob, agent = self.libraries(device)
            assert agent is not None
            fail_unless(agent['id'] != previous and self.agent_state(device)['access'] and new != public
                        and self.git_auth(new) and not self.git_auth(public), 'Wrong permissions after rotation')
            self.agent_transport(new)
            for library in (glob['id'], agent['id'], previous):
                result = self.git('ls-remote', f'ssh://git@{GIT_AUTHORITY}/{library}.git', check=False)
                fail_unless((result.returncode == 0) == (library != previous), 'Wrong repository access after rotation')
            print('KB-13: replacement Gateway registered its own key, read global and new Agent repos, '
                  'and was denied the previous Agent repo.', flush=True)

    def reconnect_and_deny(self, device, public):
        names = ('id_ed25519', 'id_ed25519.pub', 'request.json')
        before = {name: (self.store / name).read_bytes() for name in names}
        state = self.agent_state(device)
        # With the Gateway stopped, the owner still has the staged conflict.
        offline = device.call('knowledge_conflict_file', id=self.staged, path=KNOWLEDGE_AGENT)
        fail_unless(offline['type'] == 'knowledge_conflict_file' and offline['regions'],
                    'The staged conflict needs the Agent online')
        with self.gateway_process(self.hermes, 'gateway-again', extra_env={'CUSTOM_API_KEY': 'synthetic-loopback-only'}):
            chat, _ = self.chat_turn(device, None, 'After reconnect ' + self.word)
            fail_unless({name: (self.store / name).read_bytes() for name in names} == before
                        and self.agent_state(device) == state, 'Reconnect changed the Agent key')
            with closing(FixtureHTTPS(self.tls_port)) as client:
                client.request('POST', '/pair/v1/start', json.dumps({'platform': 'hermes', 'instance_name': 'Denied'}),
                               {'Content-Type': 'application/json'})
                response = client.getresponse()
                fail_unless(response.status == 200, 'The sandboxed HTTPS pairing start failed')
                attempt = json.loads(response.read(4096))
            code = attempt.pop('user_code')
            self.remember_secret(code.encode())
            self.remember_secret(attempt.pop('device_code').encode())
            fail_unless(attempt.pop('verification_uri_complete') == f'{self.web_origin}/connect#pair={code}',
                        'The pairing verification URI was not scoped to its own code')
            self.check_decoded(attempt, 'HTTPS pairing response')
            preview = device.call('agent_pair_preview', user_code=code)
            fail_unless(preview['replacing'], 'The second pairing did not say that it replaces the Agent')
            denied = device.call('agent_pair_decide', user_code=code,
                                 generation=preview['generation'], decision='deny')
            fail_unless(denied['type'] == 'ok' and self.agent_state(device) == state and self.git_auth(public),
                        'A denied pairing changed the binding or the key')
            self.chat_turn(device, chat, 'Still connected ' + self.word)
            print('KB-14: reconnect kept the key, the key request and the binding; a denied pairing changed nothing. '
                  'The owner opened the staged conflict while the Gateway was stopped.', flush=True)
            self.regenerate(device, public, state)

    def regenerate(self, device, public, state):
        fail_unless(device.call('knowledge_regenerate_agent_key', generation=state['generation'])['type'] == 'ok',
                    'Owner could not regenerate the Agent key')
        fail_unless(self.git_auth(public) == '', 'The old Agent key still authenticates')

        def renewed():
            current = (self.store / 'id_ed25519.pub').read_text().strip()
            return current if current != public and self.agent_state(device)['key'] == 'registered' else None

        new = wait_for(renewed, 'the connected Gateway reported a new key', 60)
        self.remember_agent_key()
        after = self.agent_state(device)
        fail_unless(self.git_auth(new) and after['library'] == state['library'] and after['access'],
                    'Regeneration changed the library or access, or the new key does not authenticate')
        print('Key regeneration: the old key stopped at once; the connected Gateway reported a new key for the same '
              'library without a restart.', flush=True)

    def chat_without_knowledge(self, device, name):
        hints = len(self.model_lines('knowledge hints'))
        offered = len(self.model_lines('knowledge offered'))
        with self.gateway_process(self.hermes, name, extra_env={'CUSTOM_API_KEY': 'synthetic-loopback-only'}):
            text = self.legacy_probe if name == 'gateway-legacy' else 'KNOWLEDGE_CHECK_TOOLS ' + self.word
            self.chat_turn(device, None, text)
        fail_unless(self.model_lines('knowledge offered')[offered:] == ['knowledge offered False'],
                    f'{name}: the model must receive exactly one request without the knowledge tool')
        fail_unless(len(self.model_lines('knowledge hints')) == hints, f'{name}: unexpected knowledge hint')

    def offline_recovery(self, device):
        state = self.agent_state(device)
        old = (self.store / 'id_ed25519.pub').read_text().strip()
        (self.store / 'id_ed25519').unlink()
        result = device.call('knowledge_regenerate_agent_key', generation=state['generation'])
        fail_unless(result['type'] == 'ok' and self.git_auth(old) == '' and self.agent_state(device)['key'] == 'waiting',
                    'Offline regeneration did not revoke the old key and wait for a new one')
        # An older consumer must continue to receive ordinary turns, not a key control row.
        current = PROFILE / 'plugins'
        legacy = SCRATCH / 'legacy' / 'plugins'
        parked = SCRATCH / 'current-plugins'
        current.rename(parked)
        legacy.rename(current)
        try:
            fail_unless(not (current / 'mimir' / 'knowledge.py').exists(), 'Expected the pre-knowledge wheel')
            # The unmodified historical wheel is the positive control for preview detection.
            log = PROFILE / 'logs' / 'agent.log'
            offset = log.stat().st_size
            self.chat_without_knowledge(device, 'gateway-legacy')
            with log.open('rb') as stream:
                stream.seek(offset)
                fail_unless(stream.read().count(self.legacy_probe.encode()) == 1,
                            'The old Gateway did not log exactly one control preview')
            fail_unless(self.agent_state(device)['key'] == 'waiting', 'A legacy consumer handled the key request')
        finally:
            current.rename(legacy)
            parked.rename(current)
        with self.gateway_process(self.hermes, 'gateway-recovery', extra_env={'CUSTOM_API_KEY': 'synthetic-loopback-only'}):
            wait_for(lambda: self.agent_state(device)['key'] == 'registered', 'offline key recovery', 60)
            self.remember_agent_key()
            new = (self.store / 'id_ed25519.pub').read_text().strip()
            after = self.agent_state(device)
            fail_unless(new != old and self.git_auth(new) and not self.git_auth(old) and after['access']
                        and after['library'] == state['library'], 'Lost-key recovery changed access or binding')
            # Deliver the same control request to the installed adapter twice, without logging key material.
            repeated = self.helper('key-repeated', 'from mimir.knowledge import key_store\n'
                                   's = key_store()\nr = json.loads(s.request.read_text())["request_id"]\n'
                                   'before = s.private.read_bytes()\npub = s.public.read_text().strip()\n'
                                   'same = all(s.public_key_for(r) == pub and s.private.read_bytes() == before for _ in range(2))\n'
                                   'result = same')
            fail_unless(repeated, 'A repeated key request changed the local key')
        print('KB-04/16: the pre-knowledge adapter chatted with a pending regeneration. The current Gateway '
              'replaced the lost key on the same binding and repeated requests reused the new key.', flush=True)

    def remember_agent_key(self):
        from cryptography.hazmat.primitives import serialization

        path = self.store / 'id_ed25519'
        fail_unless(not path.is_symlink() and path.resolve().is_relative_to(PROFILE),
                    'Agent key escaped the sandboxed profile')
        pem = path.read_bytes().strip()
        try:
            key = serialization.load_ssh_private_key(pem, None)
            packed = b''.join(pem.splitlines()[1:-1])
            seed = key.private_bytes(serialization.Encoding.Raw, serialization.PrivateFormat.Raw,
                                     serialization.NoEncryption())
            self.private_markers.update((pem, packed, base64.b64decode(packed, validate=True), seed,
                                         seed.hex().encode(), base64.b64encode(seed).rstrip(b'='),
                                         base64.urlsafe_b64encode(seed).rstrip(b'=')))
        except (AttributeError, ValueError, TypeError):
            raise AssertionError('Could not inspect the sandboxed Agent key') from None

    def audit_files(self):
        # The Git directory also contains the deliberately generated SSH *host* key.
        # It is not the Agent key; use exact Agent matches in the data trees.
        private = self.private_markers.difference(PRIVATE_KEY_MARKERS)
        for root in (SCRATCH / 'host-data', self.git_dir):
            fail_unless(not root.is_symlink(), 'Unexpected symbolic link to an audit directory')
            for path in root.rglob('*'):
                if not path.is_symlink() and path.is_file():
                    data = path.read_bytes()
                    fail_unless(not any(marker in data for marker in private), 'Agent key in Host or Git data')
        protected = legacy = exposed = background = 0
        for path in SCRATCH.rglob('*.log*'):
            if path.is_symlink() or not path.is_file():
                continue
            data = path.read_bytes()
            self.check_log_content(data)
            for line in data.splitlines():
                header, _, preview = line.partition(b' msg=')
                turn = path.is_relative_to(PROFILE) and b'agent.turn_context: conversation turn:' in header
                mimir = turn and b' platform=mimir history=' in header
                control = mimir and path == PROFILE / 'logs' / 'agent.log' and preview == repr(self.legacy_probe).encode()
                if any(marker in (header if control else line) for marker in self.chat_markers):
                    exposed += 1
                elif control:
                    legacy += 1
                elif mimir and preview == b"'[redacted]'":
                    protected += 1
                elif mimir:
                    exposed += 1
                elif turn and preview and preview != b"'[redacted]'":
                    background += 1
        print(f'Owner diagnostics: current masked {protected}/{self.current_turns}, legacy controls {legacy}, '
              f'other exposures {exposed}, non-Mimir previews {background}.', flush=True)
        fail_unless(not exposed, 'Current Mimir messages in fixture diagnostics')
        return protected, legacy, background

    def check_log_content(self, data):
        for kind, markers in [('key', self.private_markers), ('credential', self.auth_markers),
                              ('library content or attachment', self.body_markers)]:
            fail_unless(not any(marker in data for marker in markers),
                        f'Synthetic {kind} in fixture diagnostics')

    @contextmanager
    def audited_model(self, model, name):
        with self.gateway_process(model, name, extra_env={'HOST_E2E_KNOWLEDGE_AUDIT': '1'}) as child:
            yield child
        lines = self.model_lines('knowledge audit', name=name)
        fail_unless(MODEL_AUDIT_CHECKED in lines, 'No decoded model request was audited in this phase')

    def exercise(self):
        try:
            self.exercise_knowledge()
            ingress = SCRATCH / 'ingress.log'
            lines = ingress.read_text(errors='replace').splitlines()
            fail_unless(INGRESS_KEY_CHECKED in lines and INGRESS_READ_CHECKED in lines,
                        'No decoded Gateway key report or knowledge read was audited')
            fail_unless(lines.count(INGRESS_RETRY_CHECKED) == 1, 'No matching redelivered key report')
            print('KB-15: the Gateway reused the request ID and public key after the first report was dropped.', flush=True)
        finally:
            # Asynchronous request handlers cannot fail this process by raising in their threads.
            # Read fixed verdicts after shutdown, even when another fixture check has failed.
            fail_unless(not self.model_lines(MODEL_AUDIT_FAILED), 'A decoded model request failed the content audit')
            for log in SCRATCH.glob('ingress*.log'):
                if not log.is_symlink() and log.is_file():
                    fail_unless(INGRESS_AUDIT_FAILED not in log.read_text(errors='replace').splitlines(),
                                'A decoded HTTPS knowledge request failed the content audit')
            protected, legacy, background = self.audit_files()
        fail_unless(protected == self.current_turns > 0, 'Missing Mimir turn diagnostics')
        fail_unless(legacy == 1 and background > 0, 'Missing or duplicated legacy control or missing non-Mimir preview')
        print('Decoded Noise, HTTPS, helper and model checks passed; only the expected legacy control exposed its probe.',
              flush=True)

    def exercise_knowledge(self):
        tls_certificate()
        self.prepare()
        model = [sys.executable, '-B', str(ROOT / 'tests' / 'hermes' / 'fixture_model.py')]
        ingress = [Path(__file__).resolve(), '--audit-ingress']
        with process(['unshare', '-n', 'sleep', '560'], 'hermes-netns') as keeper:
            self.network(keeper)
            with (SCRATCH / 'hosts').open('a') as hosts:
                hosts.write(f'{HOST_IP} git.rothcold.test\n')
            run(*self.ns, 'nft', '-f', '-', input=f'''
add rule inet host_e2e ingress ip saddr {HOST_IP} tcp sport 2222 tcp flags & (syn | ack) != syn accept
add rule inet host_e2e egress ip daddr {HOST_IP} tcp dport 2222 accept
''', text=True)
            env = self.host_environment()
            pin = self.account(env)
            password = self.password
            self.remember_secret(password.encode())
            with (process([SERVER], 'host', env=env), self.tls(entrypoint=ingress), self.audited_model(model, 'model'),
                  self.device(pin) as device):
                with self.gateway_process(self.hermes, 'gateway', extra_env={'CUSTOM_API_KEY': 'synthetic-loopback-only'}):
                    public, agent = self.first_pairing(device)
                    chat = self.hint_only(device)
                    self.foreground_reads(device)
                    self.background(device, chat, agent)
                    self.agent_git(device, public, agent)
                    with self.task_sshd(public):
                        self.task(device, 'foreground')
                        self.task(device, 'kanban')
                        self.task(device, 'cron')
                self.reconnect_and_deny(device, public)
                self.offline_recovery(device)
            # Reuse the paired profile, including its previous capability cache, with the feature off.
            self.password = password
            env.pop('ROTHCOLD_HOST_KNOWLEDGE')
            with (process([SERVER], 'host-disabled', env=env), self.tls(label='ingress-disabled', entrypoint=ingress),
                  self.audited_model(model, 'model-disabled'),
                  self.device(pin) as device):
                fail_unless(CAPABILITY not in device.call('status')['capabilities'], 'Disabled Host advertised knowledge')
                self.chat_without_knowledge(device, 'gateway-disabled')
                print('KB-04: disabled Host, chat delivered without the tool or hint.', flush=True)
            self.password = password
            env['ROTHCOLD_HOST_KNOWLEDGE'] = '1'
            public = (self.store / 'id_ed25519.pub').read_text().strip()
            with (process([SERVER], 'host-rotation', env=env), self.tls(label='ingress-rotation', entrypoint=ingress),
                  self.audited_model(model, 'model-rotation'), self.device(pin) as device):
                previous = self.agent_state(device)['library']
                with (self.task_sshd(public), self.gateway_process(self.hermes, 'gateway-rotation',
                                                                   extra_env={'CUSTOM_API_KEY': 'synthetic-loopback-only'})):
                    self.chat_turn(device, None, 'Before rotation ' + self.word)
                    grant = self.task(device, 'rotation')
                    fail_unless(not self.git_auth(public), 'The old public key survived rotation')
                assert grant is not None
                self.rotated_gateway(device, grant, public, previous)


if __name__ == '__main__':
    if sys.argv[1:2] == ['--audit-ingress']:
        require_isolation(interfaces=frozenset({'lo', 'e2e-host'}))
        run_audited_ingress(sys.argv[2:])
    else:
        require_isolation()
        KnowledgeSuite().exercise()
        print('Host knowledge E2E passed: PostgreSQL 17, paired real Hermes Gateway, mimir_knowledge reads, '
              'background worker, revocation, Agent Git identity and reconnect.')
