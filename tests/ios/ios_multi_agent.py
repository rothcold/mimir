"""Real normal server and native simulator. Only the two runtime peers are synthetic."""
import contextlib
import http.client
import json
import os
import shutil
import subprocess
import tempfile
import threading
import time
from pathlib import Path

from ios_ingress import UI_SUITE, fixture_client, server

ROOT = Path(__file__).resolve().parents[2]
TARGET = ROOT / 'mobile/core/target'
NORMAL = ROOT / 'server/target/debug/rothcold-agent'
DRIVER = NORMAL.parent / 'examples/noise-fixture'
NATIVE_TESTS = TARGET / 'ios-native-tests'

LIGHT_SCREENSHOTS = {
    '01-ma-directory.png',
    '02-ma-mentions.png',
    '03-ma-handoff.png',
    '03a-ma-category.png',
    '03b-ma-summary.png',
    '04-ma-review.png',
    '05-ma-reply.png',
    '06-ma-inbox.png',
}

DARK_SCREENSHOTS = {
    '10-ma-agents-dark.png',
    '11-ma-agent-detail-dark.png',
    '12-ma-settings-dark.png',
    '13-ma-mention-only-dark.png',
    '14-ma-workbar-approval-dark.png',
    '15-ma-reply-dark.png',
    '16-ma-commands-dark.png',
    '17-ma-members-dark.png',
    '18-ma-readonly-thread-dark.png',
}


def post(path, data, token=None, connection=None, timeout=6):
    headers = {'Origin': 'http://127.0.0.1:8766', 'Content-Type': 'application/json'}
    if token:
        headers['Authorization'] = f'Bearer {token}'
    if connection:
        headers['X-Rothcold-Connection'] = connection
    with contextlib.closing(http.client.HTTPConnection('127.0.0.1', 8766, timeout=timeout)) as http_client:
        http_client.request('POST', path, json.dumps(data), headers)
        response = http_client.getresponse()
        assert response.status == 200, (path, response.status)
        return json.loads(response.read())


def device(client, op, **fields):
    return client.call('multi_agent', command={'op': op, **fields})['result']


class Peer:
    def __init__(self, client, name, features=None, commands=None):
        features = list(features or ['chat', 'history'])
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
        if commands:
            assert self.call('catalog', commands=commands)['op'] == 'ok'
        initial = self.call('claim')
        if initial['op'] == 'bio':
            assert self.call('bio', job=initial['job'], about=f'{name.capitalize()} assistant')['op'] == 'ok'
            initial = self.call('claim')
        assert initial['op'] == 'idle', initial

    def call(self, op, timeout=6, **fields):
        return post('/integration/v2/agent', {'op': op, **fields}, self.token, self.connection, timeout=timeout)


def xcode(root, simulator):
    return ['xcodebuild', '-project', str(root / 'ios/Rothcold.xcodeproj'), '-scheme', 'Rothcold', '-configuration', 'Debug',
            '-destination', f'platform=iOS Simulator,id={simulator}', '-derivedDataPath', str(root / 'derived'),
            '-parallel-testing-enabled', 'NO', 'CODE_SIGNING_ALLOWED=YES', 'CODE_SIGN_IDENTITY=-', 'CODE_SIGN_STYLE=Manual',
            'DEVELOPMENT_TEAM=', 'PROVISIONING_PROFILE_SPECIFIER=']


def copy_screenshots(simulator, dest):
    container = subprocess.run(['xcrun', 'simctl', 'get_app_container', simulator,
                                'org.rothcold.agent.ios.uitests.xctrunner', 'data'],
                               capture_output=True, text=True, check=False, timeout=30)
    if container.returncode == 0:
        path = Path(container.stdout.strip())
        assert simulator in path.parts
        dest.mkdir(exist_ok=True)
        for image in (path / 'Documents').glob('*-ma-*.png'):
            shutil.copyfile(image, dest / image.name)


def run_live_integration():
    if not NATIVE_TESTS.exists():
        return
    with server(NORMAL, multi_agent=True) as (env, _, _), contextlib.closing(fixture_client(DRIVER, env, 'MA live observer')) as client:
        assert 'multi_agent_v1' in client.call('status')['capabilities']
        _atlas, _brook = Peer(client, 'atlas'), Peer(client, 'brook')
        subprocess.run([str(NATIVE_TESTS), '--multi-agent-live'],
                       env={**os.environ, **env}, check=True, timeout=60)
        print('Live Swift/UniFFI multi_agent_v1 integration verified.', flush=True)


def run_handoff_light(root, simulator, output):
    subprocess.run(['xcrun', 'simctl', 'ui', simulator, 'appearance', 'light'], check=True, timeout=30)
    with tempfile.TemporaryDirectory(dir=output) as scratch:
        scratch = Path(scratch)
        env = {}
        bundle = scratch / 'result-light.xcresult'
        log = scratch / 'test-light.log'
        try:
            with server(NORMAL, multi_agent=True) as (env, _, _), contextlib.closing(fixture_client(DRIVER, env, 'MA observer')) as client:
                assert 'multi_agent_v1' in client.call('status')['capabilities']
                atlas, brook = Peer(client, 'atlas'), Peer(client, 'brook')
                dm = device(client, 'dm', agent=atlas.agent)['chat']
                device(client, 'dm_preferences', chat=dm, pinned=True, hidden=False)
                print('Two synthetic bindings active; Light handoff XCTest starting.', flush=True)
                runner = {f'TEST_RUNNER_{key}': value for key, value in env.items()}
                runner['TEST_RUNNER_IOS_MULTI_AGENT_TEST'] = '1'
                cmd = [*xcode(root, simulator), f'-only-testing:{UI_SUITE}/testMultiAgentHandoff', '-resultBundlePath', str(bundle), 'test-without-building']
                with log.open('w') as out, subprocess.Popen(cmd, env={**os.environ, **runner}, stdout=out, stderr=subprocess.STDOUT) as test:
                    deadline = time.monotonic() + 190
                    task = None
                    try:
                        while test.poll() is None:
                            assert time.monotonic() < deadline, 'XCTest timeout (light handoff)'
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
                assert test.returncode == 0, 'XCTest failure (light handoff)'
                assert task is not None
                with contextlib.closing(fixture_client(DRIVER, env, 'MA post-check')) as observer:
                    entries = device(observer, 'history', chat=task['chat'])['items']
                    assert [entry['origin'] for entry in entries] == ['handoff_summary', 'reply']
                    assert entries[0]['author'] is None and entries[1]['author'] == brook.agent
                    assert 'Private figures' not in json.dumps(entries)
                    assert len(device(observer, 'inbox')['items']) == 1
                print('Verified new history and Inbox via independent pinned Noise device.', flush=True)
        finally:
            if env:
                print('Normal server stopped (light); port 8766 released.', flush=True)
            if log.exists() and env:
                lines = [line[:450] for line in log.read_text(errors='replace').splitlines()
                         if ('error:' in line or 'Test Case' in line or 'TEST ' in line) and 'typeText' not in line]
                (output / 'summary-light.log').write_text('\n'.join(lines).replace(env['IOS_NOISE_TEST_OWNER'], '[redacted]'))
            copy_screenshots(simulator, output / 'screenshots')


def run_flows_dark(root, simulator, output):
    subprocess.run(['xcrun', 'simctl', 'uninstall', simulator, 'org.rothcold.agent.ios'], check=False, timeout=30)
    subprocess.run(['xcrun', 'simctl', 'ui', simulator, 'appearance', 'dark'], check=True, timeout=30)
    with tempfile.TemporaryDirectory(dir=output) as scratch:
        scratch = Path(scratch)
        env = {}
        bundle = scratch / 'result-dark.xcresult'
        log = scratch / 'test-dark.log'
        try:
            with server(NORMAL, multi_agent=True) as (env, _, _), contextlib.closing(fixture_client(DRIVER, env, 'MA dark observer')) as client:
                assert 'multi_agent_v1' in client.call('status')['capabilities']
                atlas = Peer(client, 'atlas', features=['chat', 'history', 'commands', 'bio', 'approval'], commands=['model', 'status'])
                brook = Peer(client, 'brook', features=['chat', 'history', 'commands'], commands=['model'])
                print('Two synthetic bindings active; Dark workspace flows XCTest starting.', flush=True)
                runner = {f'TEST_RUNNER_{key}': value for key, value in env.items()}
                runner['TEST_RUNNER_IOS_MULTI_AGENT_TEST'] = '1'
                cmd = [*xcode(root, simulator), f'-only-testing:{UI_SUITE}/testMultiAgentWorkspaceFlows', '-resultBundlePath', str(bundle), 'test-without-building']
                with log.open('w') as out, subprocess.Popen(cmd, env={**os.environ, **runner}, stdout=out, stderr=subprocess.STDOUT) as test:
                    deadline = time.monotonic() + 240
                    approved_task = None
                    approval_result = {}
                    approval_thread = None
                    try:
                        while test.poll() is None:
                            assert time.monotonic() < deadline, 'XCTest timeout (dark flows)'
                            assert brook.call('claim')['op'] == 'idle', 'Unmentioned Brook was incorrectly triggered'
                            if approved_task is None:
                                claim = atlas.call('claim')
                                if claim['op'] == 'bio':
                                    assert atlas.call('bio', job=claim['job'], about='Architecture advisor')['op'] == 'ok'
                                elif claim['op'] == 'task':
                                    approved_task = claim['task']
                                    assert approved_task['mode'] == 'direct'
                                    receipt = {'delivery': approved_task['delivery'], 'claim': approved_task['claim']}
                                    assert atlas.call('admit', **receipt)['op'] == 'ok'
                                    assert atlas.call('update', **receipt, id='step-1', text='Checking architecture plan')['op'] == 'ok'
                                    print('Atlas admitted task and requested live approval.', flush=True)

                                    def request_approval(r=receipt):
                                        try:
                                            decision = atlas.call(
                                                'approve', timeout=95, **r,
                                                request={'id': 'arch-step-1', 'text': 'Approve running architecture check?', 'choices': ['once', 'deny']}
                                            )
                                            if decision.get('choice') == 'once':
                                                assert atlas.call('finish', **r, result={'kind': 'reply', 'text': 'Approved and completed.'})['fresh']
                                                approval_result['answered'] = True
                                                print('Atlas received live approval and finished.', flush=True)
                                        except Exception as err:
                                            approval_result['error'] = repr(err)

                                    approval_thread = threading.Thread(target=request_approval, daemon=True)
                                    approval_thread.start()
                                else:
                                    assert claim['op'] == 'idle', claim
                            time.sleep(1)
                    finally:
                        if test.poll() is None:
                            test.kill()
                        if approval_thread is not None:
                            approval_thread.join(timeout=5)
                assert test.returncode == 0, 'XCTest failure (dark flows)'
                assert 'error' not in approval_result, approval_result.get('error')
                assert approval_result.get('answered'), 'Expected Atlas live approval and answer'
        finally:
            subprocess.run(['xcrun', 'simctl', 'ui', simulator, 'appearance', 'light'], check=False, timeout=30)
            if env:
                print('Normal server stopped (dark); port 8766 released.', flush=True)
            if log.exists() and env:
                lines = [line[:450] for line in log.read_text(errors='replace').splitlines()
                         if ('error:' in line or 'Test Case' in line or 'TEST ' in line) and 'typeText' not in line]
                (output / 'summary-dark.log').write_text('\n'.join(lines).replace(env['IOS_NOISE_TEST_OWNER'], '[redacted]'))
            copy_screenshots(simulator, output / 'screenshots')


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
                                         'com.apple.CoreSimulator.SimDeviceType.iPhone-17e',
                                         'com.apple.CoreSimulator.SimRuntime.iOS-27-2'], text=True).strip()
    output = Path(tempfile.mkdtemp(dir=root, prefix='run-'))
    print(f'Evidence: {output}', flush=True)
    try:
        subprocess.run([*ctl, 'bootstatus', simulator, '-b'], check=True, timeout=180)
        with (root / 'build.log').open('w') as log:
            subprocess.run([*xcode(root, simulator), 'build-for-testing'], stdout=log, stderr=subprocess.STDOUT, check=True, timeout=480)
        run_live_integration()
        run_handoff_light(root, simulator, output)
        run_flows_dark(root, simulator, output)
        captured = {p.name for p in (output / 'screenshots').glob('*.png')}
        missing = (LIGHT_SCREENSHOTS | DARK_SCREENSHOTS) - captured
        assert not missing, f'Missing expected screenshots: {sorted(missing)}'
        print(f'Verified {len(captured)} Light and Dark multi-agent simulator screenshots.', flush=True)
    finally:
        subprocess.run([*ctl, 'shutdown', simulator], check=False, timeout=60)
        subprocess.run([*ctl, 'delete', simulator], check=True, timeout=60)


if __name__ == '__main__':
    main()
