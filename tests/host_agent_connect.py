"""Joined opt-in Agent Connect gate. Run only via script/test-host-agent-connect."""
import hashlib
import json
import re
import secrets
import shlex
import sys
import sysconfig
from contextlib import closing
from pathlib import Path
from subprocess import PIPE

from host_e2e import (
    CORE,
    HOST_IP,
    NODE,
    PROFILE,
    ROOT,
    SCRATCH,
    SERVER,
    WEB_HOSTNAME,
    FixtureHTTPS,
    Suite,
    fail_unless,
    process,
    require_isolation,
    run,
    tls_certificate,
    wait_for,
)

PAIRING_CAPABILITY = 'agent_pairing_v1'
PAIRING_PATH = '/pair/v1/start'
JSON = {'Content-Type': 'application/json'}


class PairingSuite(Suite):
    def __init__(self):
        super().__init__(pairing=True)
        self.prompt = 'First joined Agent Connect task ' + secrets.token_hex(8)
        self.answer = 'Original joined Gateway result ' + secrets.token_hex(8)
        self.hermes = str(CORE / 'venv' / 'bin' / 'hermes')
        self.gateway = [self.hermes, 'gateway', 'run', '--no-supervise']
        self.candidate = SCRATCH / 'trusted-release'
        self.setup_python = SCRATCH / 'setup-python'
        self.browser_dir = SCRATCH / 'browser'

    def isolated_installer_python(self):
        # The supplied tar-based fixture uses PYTHONPATH for Hermes; preserve -I without changing its venv.
        run(sys.executable, '-B', '-m', 'venv', '--without-pip', '--symlinks', self.setup_python)
        python = self.setup_python / 'bin' / 'python'
        purelib = Path(run(python, '-I', '-B', '-c', 'import sysconfig; print(sysconfig.get_path("purelib"))',
                          text=True, stdout=PIPE).stdout.strip())
        dependencies = sysconfig.get_path('purelib')
        (purelib / 'pinned-fixture.pth').write_text(f'{CORE}\nimport site; site.addsitedir({dependencies!r})\n')
        return python

    def build_release(self):
        wheels = list(SCRATCH.glob('hermes_rothcold_agent-*.whl'))
        fail_unless(len(wheels) == 1, 'Expected a single adapter-only wheel')
        wheel = wheels[0]
        run(sys.executable, '-B', ROOT / 'script' / 'build-hermes-connect', '--wheel', wheel,
            '--hermes-source', CORE, '--site-origin', self.web_origin,
            '--integration-origin', f'https://{self.authority}', '--out', self.candidate)
        # The fixture simulates an independently promoted immutable local release, not public availability.
        # A privileged test harness reads the trusted outputs; only those files are mounted into Hermes.
        archive = self.candidate / 'rothcold-hermes-connect.pyz'
        staged_wheel = self.candidate / wheel.name
        manifest = self.candidate / 'manifest.json'
        for path in (archive, staged_wheel, manifest):
            path.chmod(0o400)
        checks = '\\n'.join(f'{hashlib.sha256(p.read_bytes()).hexdigest()}  {p}' for p in (archive, staged_wheel))
        python = self.isolated_installer_python()
        self.begin = (f'printf \'%b\\n\' {shlex.quote(checks)} | sha256sum -c --status && '
                      f'{shlex.join([str(python), "-I", "-B", str(archive), str(staged_wheel)])}')
        guide = (ROOT / 'hermes-adapter' / 'connect.md').read_text()
        (SCRATCH / 'web' / 'connect.md').write_text(guide)
        return guide

    def start_request(self, platform, instance):
        with closing(FixtureHTTPS(self.tls_port)) as client:
            client.request('POST', PAIRING_PATH, json.dumps({'platform': platform, 'instance_name': instance}), JSON)
            response = client.getresponse()
            body = response.read(4096)
            return response.status, json.loads(body) if response.status == 200 else None

    def publish(self, name, data):
        dest = self.browser_dir / name
        temp = dest.with_suffix('.tmp')
        temp.write_text(json.dumps(data))
        temp.rename(dest)

    def receive(self, browser, name, description, seconds=60):
        path = self.browser_dir / name
        wait_for(lambda: self.browser_ready(browser, path), description, seconds)
        return json.loads(path.read_text())

    def open_browser(self, browser_env, *, pairing):
        private = {'origin': self.web_origin, 'hostAddress': HOST_IP, 'username': self.username,
                   'password': self.password, 'prompt': self.prompt, 'answer': self.answer,
                   'directory': str(self.browser_dir), 'pairing': pairing}
        return process([NODE, ROOT / 'tests' / 'browser-host-agent-connect.cjs'], 'chromium', env=browser_env,
                       stdin=json.dumps(private).encode())

    def default_off(self, pin, env, browser_env):
        with process([SERVER], 'host-default-off', env=env), self.device(pin) as device:
            status = device.call('status')
            fail_unless(PAIRING_CAPABILITY not in status['capabilities'], 'Default Host advertised Agent Connect')
            fail_unless(self.start_request('hermes', 'Disabled check')[0] == 404, 'Default Host exposed pair/start')
            with self.open_browser(browser_env, pairing=False) as browser:
                code = browser.wait(75)
                self.browser_ready(browser, self.browser_dir / 'prompt.json')
                fail_unless(code == 0, 'Default-off Settings fixture failed')
        print('Agent Connect default off: no connector route, Noise capability, or Settings prompt.', flush=True)

    def guide_is_public(self, guide):
        with closing(FixtureHTTPS(self.web_tls_port, WEB_HOSTNAME)) as web:
            web.request('GET', '/connect.md')
            response = web.getresponse()
            body = response.read(32_000)
            fail_unless(response.status == 200 and body == guide.encode()
                        and (response.getheader('content-type') or '').startswith('text/markdown'),
                        'Official HTTPS did not serve the staged first-party Markdown guide')
            fail_unless(re.search(r'OpenClaw.{0,100}(?:unsupported|not\s+(?:yet\s+)?(?:supported|available))', guide, re.I),
                        'Guide does not clearly say OpenClaw is unsupported')

    def setup_conversation(self, sentence):
        fail_unless('rothcold' not in (PROFILE / 'config.yaml').read_text().lower()
                    and not (PROFILE / 'plugins' / 'rothcold_agent').exists() and not (PROFILE / '.env').exists(),
                    'The clean profile already contained Rothcold configuration')
        command = [self.hermes, 'chat', '-t', 'terminal', '-q', sentence]
        with self.gateway_process(command, 'hermes-setup-dialogue', extra_env=self.model_credentials(),
                                  read_only=(self.candidate, self.setup_python)) as chat:
            fail_unless(chat.wait(90) == 0, 'Fresh Hermes setup conversation exited unsuccessfully')
        log = (SCRATCH / 'hermes-setup-dialogue.log').read_text()
        links = set(re.findall(re.escape(self.web_origin) + r'/connect#pair=([A-Z0-9]{4}-[A-Z0-9]{4})', log))
        fail_unless(len(links) == 1, 'Fresh Hermes conversation did not return exactly one public pair link')
        code = links.pop()
        fail_unless(f'Your pairing code is {code}.' in log,
                    'The Hermes assistant did not return the pairing code in its final reply')
        model_log = (SCRATCH / 'model.log').read_text()
        for marker in ('one setup prompt reached the model fixture', 'trusted first-party guide reached the model fixture',
                       'public link reached the model fixture after trusted install'):
            fail_unless(model_log.count(marker) == 1, marker + ': missing or repeated')
        return {'link': f'{self.web_origin}/connect#pair={code}', 'code': code,
                'instance': 'Hermes · pair-fixture', 'workspace': self.username}

    @staticmethod
    def model_credentials():
        return {'CUSTOM_API_KEY': 'synthetic-loopback-only'}

    def pair_once(self, device, browser):
        fail_unless(not device.threads() and not device.pages('inbox'), 'Initial workspace was not empty')
        before = device.call('agent_connection')
        fail_unless(before.get('bound') is False, 'Unexpected existing integration authorization')
        sentence = self.receive(browser, 'prompt.json', 'exact Settings sentence')
        pair = self.setup_conversation(sentence)
        self.publish('pair.json', pair)
        self.receive(browser, 'preview.json', 'browser previews the intended profile, code and workspace')
        fail_unless(device.call('agent_connection') == before, 'Opening the link authorized an agent')
        self.release.touch()
        with self.gateway_process(self.gateway, 'gateway-pair', extra_env=self.model_credentials()):
            self.publish('approve-once.json', True)
            first = self.receive(browser, 'first-turn.json', 'one approval, first original final, and one Inbox item', 75)
            chat, turn = first['chat'], first['id']
            expected = [(turn, self.answer)]
            fail_unless(self.answers(device, chat, expected) and self.model_count() == 1,
                        'First Gateway result was not uniquely committed in the original thread')
            self.verify_inbox(device, chat, expected)
            active = device.call('agent_connection')
            fail_unless(active.get('bound') and active.get('instance_name') == pair['instance'] and active.get('last_seen'),
                        'First-party approval did not result in the expected real Gateway connection')
            # A second, untrusted applicant uses the REAL connector route; never approve its preview.
            status, attempt = self.start_request('hermes', 'Unapproved replacement fixture')
            if status != 200 or attempt is None:
                raise AssertionError('Replacement pairing start failed')
            self.publish('replacement.json', {'link': attempt['verification_uri_complete'], 'code': attempt['user_code'],
                                             'instance': 'Unapproved replacement fixture', 'workspace': self.username})
            self.receive(browser, 'replacement-preview.json', 'explicit replacement preview without approval')
            after = device.call('agent_connection')
            fail_unless(after.get('generation') == active.get('generation') and after.get('instance_name') == pair['instance'],
                        'Unapproved replacement altered the existing grant')
        return active, chat, expected

    def restart_gateway(self, device, active, chat, expected):
        follow = self.turn('Task after disposable Gateway restart ' + secrets.token_hex(8))
        fail_unless(device.send(chat, follow), 'Could not queue a task after Gateway stopped')
        expected.append((follow['id'], self.answer))
        with self.gateway_process(self.gateway, 'gateway-pair-restart', extra_env=self.model_credentials()) as restarted:
            wait_for(lambda: self.answers(device, chat, expected), 'same workspace receives post-restart final', 50)
            current = device.call('agent_connection')
            fail_unless(current.get('bound') and current.get('generation') == active.get('generation')
                        and current.get('instance_name') == active.get('instance_name') and restarted.poll() is None
                        and self.model_count() == 2, 'Gateway restart changed grants or replayed work')
            self.verify_inbox(device, chat, expected)

    def exercise(self):
        tls_certificate()
        guide = self.build_release()
        with process(['unshare', '-n', 'sleep', '510'], 'hermes-netns') as keeper:
            self.network(keeper)
            env = self.host_environment()
            pin = self.account(env)
            stage, _, web_env, browser_env = self.prepare_web(pin)
            with process([NODE, stage / 'server.mjs'], 'web', env=web_env), self.tls(web=True), self.tls():
                wait_for(self.web_ready, 'standalone Web listener', 8)
                self.default_off(pin, env, browser_env)
                env['ROTHCOLD_HOST_AGENT_PAIRING'] = '1'
                model_env = {'HOST_PAIR_FIXTURE_ORIGIN': self.web_origin, 'HOST_PAIR_FIXTURE_ANSWER': self.answer,
                             'HOST_PAIR_FIXTURE_BEGIN_COMMAND': self.begin}
                command = [sys.executable, '-B', ROOT / 'tests' / 'host_agent_connect_model.py']
                with (process([SERVER], 'host', env=env), self.device(pin) as device,
                      self.gateway_process(command, 'model', extra_env=model_env),
                      self.open_browser(browser_env, pairing=True) as browser):
                    fail_unless(PAIRING_CAPABILITY in device.call('status')['capabilities'], 'Host did not opt in to pairing')
                    self.guide_is_public(guide)
                    fail_unless(self.start_request('openclaw', 'Incompatible fixture')[0] == 400,
                                'Unsupported OpenClaw unexpectedly entered Hermes pairing')
                    active, chat, expected = self.pair_once(device, browser)
                    fail_unless(browser.wait(10) == 0, 'Chromium did not finish joined assertions')
                    self.restart_gateway(device, active, chat, expected)
        print('Agent Connect isolated join: one Hermes prompt, one Web approval, original final/Inbox, '
              'same grant after restart; unapproved replacement and unsupported OpenClaw checked.', flush=True)


if __name__ == '__main__':
    require_isolation()
    PairingSuite().exercise()
