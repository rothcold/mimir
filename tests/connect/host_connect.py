"""Joined opt-in Agent Connect gate. Run only via script/test-host-connect."""
import json
import os
import re
import secrets
import sys
from pathlib import Path
import time
from contextlib import closing


sys.path[:0] = [str(Path(__file__).resolve().parents[1] / g) for g in ('hermes', 'host')]

from host_e2e import (  # noqa: E402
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
        self.typed_code_only_mode = os.environ.get('HOST_PAIR_TYPED_CODE_ONLY') == '1'
        self.prompt = 'First joined Agent Connect task ' + secrets.token_hex(8)
        from fixture_model import ANSWER
        self.answer = ANSWER
        self.candidate = SCRATCH / 'trusted-release'
        self.browser_dir = SCRATCH / 'browser'
        self.gateway_dir = SCRATCH / 'run'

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
        env = browser_env | {'HOST_PAIR_FIXTURE_SHOTS': os.environ.get('HOST_PAIR_FIXTURE_SHOTS', '')}
        return process([NODE, ROOT / 'tests' / 'browser' / 'browser-host-connect.cjs'], 'chromium', env=env,
                       stdin=json.dumps(private).encode())

    def default_off(self, pin, env, browser_env):
        with process([SERVER], 'host-default-off', env=env), self.device(pin) as device:
            status = device.call('status')
            fail_unless(PAIRING_CAPABILITY not in status['capabilities'], 'Default Host advertised Agent Connect')
            fail_unless(self.start_request('hermes', 'Disabled check')[0] == 404, 'Default Host exposed pair/start')
            with self.open_browser(browser_env, pairing=False) as browser:
                code = browser.wait(75)
                fail_unless(code == 0, 'Default-off Settings fixture failed')
        print('Agent Connect default off: no connector route, Noise capability, or Settings entry.', flush=True)

    def guide_is_public(self, guide):
        with closing(FixtureHTTPS(self.web_tls_port, WEB_HOSTNAME)) as web:
            web.request('GET', '/connect.md')
            response = web.getresponse()
            body = response.read(32_000)
            fail_unless(response.status == 200 and body == guide.encode()
                        and (response.getheader('content-type') or '').startswith('text/markdown'),
                        'Official HTTPS did not serve the staged first-party Markdown guide')
            fail_unless(re.search(r'OpenClaw.{0,100}(?:unsupported|not\s+(?:yet\s+)?(?:supported|available))', guide, re.IGNORECASE),
                        'Guide does not clearly say OpenClaw is unsupported')

    def connector_post(self, path, body, *, token=None, connection=None):
        headers = JSON.copy()
        if token:
            headers['Authorization'] = 'Bearer ' + token
        if connection:
            headers['X-Rothcold-Connection'] = connection
        with closing(FixtureHTTPS(self.tls_port)) as client:
            client.request('POST', path, json.dumps(body), headers)
            response = client.getresponse()
            payload = response.read(4096)
            return response.status, json.loads(payload) if payload else None

    def run_typed_code_only(self, device, browser):
        before = device.call('agent_connection')
        status, attempt = self.start_request('hermes', 'Hermes · synthetic connector')
        if status != 200 or attempt is None:
            raise AssertionError('Synthetic connector could not start pairing')
        pair = {'link': attempt['verification_uri_complete'], 'code': attempt['user_code'],
                'instance': 'Hermes · synthetic connector', 'workspace': self.username}
        self.publish('pair.json', pair)
        self.receive(browser, 'preview.json', 'Chromium previews the synthetic connector code and workspace')
        fail_unless(device.call('agent_connection') == before, 'Typing or previewing the code authorized the connector')
        self.publish('approve-once.json', True)
        self.receive(browser, 'approved.json', 'one explicit first-party Noise Allow receipt')
        time.sleep(attempt['interval'])
        status, receipt = self.connector_post('/pair/v1/poll', {}, token=attempt['device_code'])
        if status != 200 or not isinstance(receipt, dict) or receipt.get('status') != 'approved':
            raise AssertionError('Synthetic connector did not receive the explicit approval')
        token = receipt.get('integration_token')
        if not isinstance(token, str) or not token:
            raise AssertionError('Approved synthetic connector did not receive its scoped credential')
        status, connected = self.connector_post('/integration/v1/connect', {}, token=token)
        if status != 200 or not isinstance(connected, dict) or not isinstance(connected.get('connection'), str):
            raise AssertionError('Synthetic connector could not activate the approved grant')
        status, _ = self.connector_post('/integration/v1/claim', {'backend': 'hermes'}, token=token,
                                        connection=connected['connection'])
        if status != 200:
            raise AssertionError('Synthetic connector could not claim after typed-code approval')
        current = device.call('agent_connection')
        fail_unless(current.get('bound') and current.get('instance_name') == pair['instance'],
                    'Typed-code Noise approval did not bind the synthetic connector')
        fail_unless(browser.wait(10) == 0, 'Chromium did not finish typed-code approval assertions')
        print('Agent Connect typed-code gate: synthetic /pair/v1/start code entered in Chromium and explicitly approved over Noise.', flush=True)

    def run_with_installed_plugin(self, device, browser_env):
        # Post-install fixture, not a simulation of the operator's native PM consent.
        wheel, = self.candidate.glob('*.whl')
        run(sys.executable, '-I', '-S', ROOT / 'script/stage_wheel.py', wheel, PROFILE / 'plugins')
        config = PROFILE / 'config.yaml'
        prior = config.read_text()
        fail_unless(prior.count('  isolation: in_process') == 1, 'Unexpected fixture plugin selection')
        config.write_text(prior.replace('  isolation: in_process', '  isolation: in_process\n  enabled: [rothcold_agent]')
                          + '\ntelemetry:\n  shared_metrics: {enabled: false, send: false, offer_version: 2}\n')
        release = json.loads((self.candidate / 'manifest.json').read_bytes())
        setup = PROFILE / 'rothcold-connect'
        setup.mkdir(mode=0o700)
        (setup / 'release.json').write_text(json.dumps({k: release[k] for k in ('site_origin', 'integration_origin')}))
        before = device.call('agent_connection')
        fail_unless(not before['bound'] and not (setup / 'state.json').exists(), 'Fixture must start unpaired')
        supervisor = [sys.executable, '-B', ROOT / 'tests/connect/host_connect_supervisor.py', CORE / 'venv/bin/hermes']
        model = [sys.executable, '-B', ROOT / 'tests/connect/host_connect_model.py']
        with (self.gateway_process(model, 'model', extra_env={'HOST_PAIR_FIXTURE_ANSWER': self.answer}), self.gateway_process(supervisor, 'gateway-pair',
              extra_env={'CUSTOM_API_KEY': 'synthetic-loopback-only'}) as gateway,
              self.open_browser(browser_env, pairing=True) as browser):
            command = self.receive(browser, 'command.json', 'Chromium copies the exact slash command')
            fail_unless(command == '/rothcold-connect', 'Unexpected command copied')
            (self.gateway_dir / 'command').write_text(command)
            result = self.gateway_dir / 'command-result'

            def received():
                failure = self.gateway_dir / 'command-failure'
                if failure.exists():
                    raise AssertionError(failure.read_text())
                fail_unless(gateway.poll() is None, 'Disposable Gateway/interactive CLI exited unexpectedly')
                return result.exists()

            wait_for(received, 'real interactive Hermes command result', 110)
            code = result.read_text()
            fail_unless(re.fullmatch(r'[A-HJ-NP-Z2-9]{4}-[A-HJ-NP-Z2-9]{4}', code) and self.model_count() == 0,
                        'Expected a display code after the verification instruction and zero model calls')
            self.publish('pair.json', {'code': code, 'instance': 'pair-fixture', 'workspace': self.username})
            self.receive(browser, 'preview.json', 'Chromium previews the real code')
            fail_unless(device.call('agent_connection') == before, 'Issuing or entering a code granted access')
            self.release.touch()
            self.publish('approve-once.json', True)
            turn = self.receive(browser, 'first-turn.json', 'real Gateway delivers first reply and Inbox item', 90)
            expected = [(turn['id'], self.answer)]
            fail_unless(self.answers(device, turn['chat'], expected) and self.model_count() == 1, 'Unexpected Gateway final')
            self.verify_inbox(device, turn['chat'], expected)
            status, attempt = self.start_request('hermes', 'Unapproved replacement fixture')
            if status != 200 or attempt is None:
                raise AssertionError('Replacement fixture did not start')
            self.publish('replacement.json', {'link': attempt['verification_uri_complete'], 'code': attempt['user_code'],
                         'instance': 'Unapproved replacement fixture', 'workspace': self.username})
            self.receive(browser, 'replacement-preview.json', 'replacement was previewed, not approved')
            fail_unless(device.call('agent_connection')['bound'], 'Preview changed the current binding')
            self.publish('disconnect-test.json', True)
            self.receive(browser, 'disconnected.json', 'confirmed disconnection in Settings')
            current = device.call('agent_connection')
            fail_unless(browser.wait(10) == 0 and not current['bound'] and current['presence'] == 'disconnected'
                        and not current.get('source_ip'), 'Disconnect did not clear the grant and metadata')
        print('Verified post-install stock CLI chat command, pending-code replacement without model calls, Web approval, first real Gateway final and Inbox.', flush=True)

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
                env['ROTHCOLD_HOST_TRUST_CONNECTOR_IP'] = '1'
                with process([SERVER], 'host', env=env), self.device(pin) as device:
                    fail_unless(PAIRING_CAPABILITY in device.call('status')['capabilities'], 'Host did not opt in to pairing')
                    self.guide_is_public(guide)
                    fail_unless(self.start_request('openclaw', 'Incompatible fixture')[0] == 400,
                                'Unsupported OpenClaw unexpectedly entered Hermes pairing')
                    if self.typed_code_only_mode:
                        with self.open_browser(browser_env, pairing='typed-code-only') as browser:
                            self.run_typed_code_only(device, browser)
                        return
                    self.run_with_installed_plugin(device, browser_env)


if __name__ == '__main__':
    require_isolation()
    PairingSuite().exercise()
