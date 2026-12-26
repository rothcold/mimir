"""Real normal server and native simulator. Only the two runtime peers are synthetic."""
import contextlib
import http.client
import json
import os
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

from ios_ingress import UI_SUITE, fixture_client, server

ROOT = Path(__file__).resolve().parents[2]
TARGET = ROOT / 'mobile/core/target'
NORMAL = ROOT / 'server/target/debug/rothcold-agent'
DRIVER = NORMAL.parent / 'examples/noise-fixture'


def post(path, data, token=None, connection=None):
    headers = {'Origin': 'http://127.0.0.1:8766', 'Content-Type': 'application/json'}
    if token:
        headers['Authorization'] = f'Bearer {token}'
    if connection:
        headers['X-Rothcold-Connection'] = connection
    with contextlib.closing(http.client.HTTPConnection('127.0.0.1', 8766, timeout=6)) as http_client:
        http_client.request('POST', path, json.dumps(data), headers)
        response = http_client.getresponse()
        assert response.status == 200, (path, response.status)
        return json.loads(response.read())


def device(client, op, **fields):
    return client.call('multi_agent', command={'op': op, **fields})['result']


class Peer:
    def __init__(self, client, name):
        features = ['chat', 'history']
        started = post('/pair/v2/start', {'backend': 'hermes', 'host': f'{name}.fixture.invalid', 'features': features})
        code = started['user_code']
        preview = device(client, 'pair_preview', code=code)['preview']
        result = device(client, 'pair_decide', code=code, revision=preview['revision'], allow=True,
                        profile={'display_name': name.capitalize(), 'username': name, 'about': ''})
        assert result['op'] == 'ok'
        time.sleep(started['interval'])
        self.token = post('/pair/v2/poll', {}, started['device_code'])['integration_token']
        self.connection = None
        binding = self.call('connect', features=features)
        self.agent, self.connection = binding['agent'], binding['connection']
        assert self.call('claim')['op'] == 'idle'

    def call(self, op, **fields):
        return post('/integration/v2/agent', {'op': op, **fields}, self.token, self.connection)


def xcode(root, simulator):
    return ['xcodebuild', '-project', str(root / 'ios/Rothcold.xcodeproj'), '-scheme', 'Rothcold', '-configuration', 'Debug',
            '-destination', f'platform=iOS Simulator,id={simulator}', '-derivedDataPath', str(root / 'derived'),
            '-parallel-testing-enabled', 'NO', 'CODE_SIGNING_ALLOWED=YES', 'CODE_SIGN_IDENTITY=-', 'CODE_SIGN_STYLE=Manual',
            'DEVELOPMENT_TEAM=', 'PROVISIONING_PROFILE_SPECIFIER=']


def run(root, simulator):
    output = Path(tempfile.mkdtemp(dir=root, prefix='run-'))
    print(f'Evidence: {output}', flush=True)
    with tempfile.TemporaryDirectory(dir=output) as scratch:
        scratch = Path(scratch)
        env = {}
        bundle = scratch / 'result.xcresult'
        log = scratch / 'test.log'
        try:
            with server(NORMAL, multi_agent=True) as (env, _, _), contextlib.closing(fixture_client(DRIVER, env, 'MA observer')) as client:
                assert 'multi_agent_v1' in client.call('status')['capabilities']
                atlas, brook = Peer(client, 'atlas'), Peer(client, 'brook')
                dm = device(client, 'dm', agent=atlas.agent)['chat']
                device(client, 'dm_preferences', chat=dm, pinned=True, hidden=False)
                print('Two synthetic bindings active; native XCTest starting.', flush=True)
                runner = {f'TEST_RUNNER_{key}': value for key, value in env.items()}
                runner['TEST_RUNNER_IOS_MULTI_AGENT_TEST'] = '1'
                cmd = [*xcode(root, simulator), f'-only-testing:{UI_SUITE}/testMultiAgentHandoff', '-resultBundlePath', str(bundle), 'test-without-building']
                with log.open('w') as out, subprocess.Popen(cmd, env={**os.environ, **runner}, stdout=out, stderr=subprocess.STDOUT) as test:
                    deadline = time.monotonic() + 190
                    task = None
                    try:
                        while test.poll() is None:
                            assert time.monotonic() < deadline, 'XCTest timeout'
                            assert atlas.call('claim')['op'] == 'idle', 'DM owner was incorrectly triggered'
                            claim = brook.call('claim')
                            if claim['op'] == 'task':
                                assert task is None
                                task = claim['task']
                                assert task['handoff_summary'] and task['mode'] == 'direct'
                                assert task['text'] == 'Check the public milestones' and task['chat'] != dm
                                receipt = {'delivery': task['delivery'], 'claim': task['claim']}
                                assert brook.call('admit', **receipt)['op'] == 'ok'
                                assert brook.call('finish', **receipt, result={'kind': 'reply', 'text': 'The public milestones are ready.'})['fresh']
                                print('Only Brook received the confirmed summary, admitted and answered.', flush=True)
                            else:
                                assert claim['op'] == 'idle'
                            time.sleep(1)
                    finally:
                        if test.poll() is None:
                            test.kill()
                assert test.returncode == 0, 'XCTest failure'
                assert task is not None
                entries = device(client, 'history', chat=task['chat'])['items']
                assert [entry['origin'] for entry in entries] == ['handoff_summary', 'reply']
                assert entries[0]['author'] is None and entries[1]['author'] == brook.agent
                assert 'Private figures' not in json.dumps(entries)
                assert len(device(client, 'inbox')['items']) == 1
                print('Verified new history and Inbox via independent pinned Noise device.', flush=True)
        finally:
            if env:
                print('Normal server stopped; port 8766 released.', flush=True)
            if log.exists() and env:
                # Export only source locations and known test assertions, never typed credentials.
                lines = [line[:450] for line in log.read_text(errors='replace').splitlines()
                         if ('error:' in line or 'Test Case' in line or 'TEST ' in line) and 'typeText' not in line]
                (output / 'summary.log').write_text('\n'.join(lines).replace(env['IOS_NOISE_TEST_OWNER'], '[redacted]'))
            # XCTest may not finalize the result bundle when an accessibility query hangs.
            # Read only named captures in the disposable runner, never app data or system logs.
            container = subprocess.run(['xcrun', 'simctl', 'get_app_container', simulator,
                                        'org.rothcold.agent.ios.uitests.xctrunner', 'data'],
                                       capture_output=True, text=True, check=False, timeout=30)
            if container.returncode == 0:
                path = Path(container.stdout.strip())
                assert simulator in path.parts
                screenshots = output / 'screenshots'
                screenshots.mkdir()
                for image in (path / 'Documents').glob('*-ma-*.png'):
                    shutil.copyfile(image, screenshots / image.name)


def main():
    # Stage shared project metadata only: never open the owner's workspace or local xcconfigs.
    root = Path(tempfile.mkdtemp(dir=TARGET, prefix='ma-joined-'))
    ios = root / 'ios'
    project = ios / 'Rothcold.xcodeproj'
    project.mkdir(parents=True)
    source = ROOT / 'mobile/ios'
    shutil.copyfile(source / project.name / 'project.pbxproj', project / 'project.pbxproj')
    shutil.copytree(source / project.name / 'xcshareddata', project / 'xcshareddata')
    for name in ('App', 'Core', 'Features', 'UI', 'Tests', 'Resources', 'Generated', 'App.xcconfig',
                 'Debug.xcconfig', 'Release.xcconfig', 'Info.plist', 'GitHub.entitlements'):
        (ios / name).symlink_to(source / name)
    archives = root / 'core/target'
    archives.mkdir(parents=True)
    (archives / 'aarch64-apple-ios-sim').symlink_to(TARGET / 'aarch64-apple-ios-sim')
    ctl = ['xcrun', 'simctl']
    simulator = subprocess.check_output([*ctl, 'create', 'Mimir MA Disposable 27.2',
                                         'com.apple.CoreSimulator.SimDeviceType.iPhone-17',
                                         'com.apple.CoreSimulator.SimRuntime.iOS-27-2'], text=True).strip()
    try:
        subprocess.run([*ctl, 'bootstatus', simulator, '-b'], check=True, timeout=180)
        with (root / 'build.log').open('w') as log:
            subprocess.run([*xcode(root, simulator), 'build-for-testing'], stdout=log, stderr=subprocess.STDOUT, check=True, timeout=480)
        run(root, simulator)
    finally:
        subprocess.run([*ctl, 'shutdown', simulator], check=False, timeout=60)
        subprocess.run([*ctl, 'delete', simulator], check=True, timeout=60)


if __name__ == '__main__':
    main()
