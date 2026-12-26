"""Two real, independently paired Hermes Gateways, one normal server and a local model fixture."""
import os
import secrets
import shutil
import socket
import subprocess
import sys
import time
import uuid
from contextlib import ExitStack, closing, contextmanager
from pathlib import Path

from fixture_model import ANSWER, TITLE_CASES

home = Path(os.environ['HERMES_HOME']).resolve()
root = home.parent
if (root.parent != Path('/tmp') or not root.name.startswith('hermes-rothcold-agent-gateway.')  # noqa: S108 - isolated mount
        or home != root / 'profile' or Path(os.environ['HOME']).resolve() != root / 'home'
        or {name for _, name in socket.if_nameindex()} != {'lo'}):
    raise RuntimeError('Use script/test-gateway --multi-agent inside its disposable namespace.')

sys.path[:0] = [str(Path(__file__).resolve().parents[1] / g) for g in ('noise', 'connect')]
from gateway.control_socket import identify_gateway  # noqa: E402
from host_connect_supervisor import displayed_code  # noqa: E402
from noise_fixture import NoiseFixture  # noqa: E402


def wait_for(check):
    deadline = time.monotonic() + 60
    while time.monotonic() < deadline:
        result = check()
        if result:
            return result
        time.sleep(.2)
    raise TimeoutError(f'Gateway check at line {check.__code__.co_firstlineno} did not complete')


@contextmanager
def running(args, env, log):
    with log.open('ab') as output:
        process = subprocess.Popen(args, env=env, stdout=output, stderr=output)
        try:
            yield process
        finally:
            process.terminate()
            try:
                process.wait(15)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
                raise


def main():
    owner = secrets.token_urlsafe(40)
    platform = {
        'PATH': '/usr/bin:/bin', 'HOME': os.environ['HOME'], 'ROTHCOLD_DATA_DIR': str(root / 'data'),
        'ROTHCOLD_AGENT_OWNER_TOKEN': owner, 'ROTHCOLD_AGENT_ADAPTER_TOKEN': secrets.token_urlsafe(40),
        'ROTHCOLD_MULTI_AGENT': '1', 'ROTHCOLD_MULTI_AGENT_BACKENDS': 'hermes',
    }
    server = root / 'rothcold-agent'
    pin = subprocess.check_output([server, 'noise-pin'], env=platform, text=True).strip()
    hermes = Path(os.environ['CORE']) / 'venv/bin/hermes'
    other = root / 'second'
    shutil.copytree(home, other)
    (home / 'release-fixture').touch()
    (home / 'release-title-opener').touch()
    with ExitStack() as stack:
        stack.enter_context(running([server], platform, root / 'service.log'))
        stack.enter_context(running([sys.executable, Path(__file__).with_name('fixture_model.py')],
                                    os.environ, root / 'model.log'))

        def listening():
            with socket.socket() as probe:
                return probe.connect_ex(('127.0.0.1', 8768)) == 0

        wait_for(listening)
        device = stack.enter_context(closing(NoiseFixture(root / 'noise-fixture', '127.0.0.1:8768', pin)))
        device.call('login_native', owner_token=owner, name='Multi-Agent Gateway fixture')

        def call(op, **fields):
            return device.call('multi_agent', command=dict(op=op, **fields))['result']

        def roster():
            return {item['username']: item for item in call('roster')['items']}

        for profile, username in [(home, 'atlas'), (other, 'brook')]:
            run = root / f'run-{username}'
            run.mkdir(mode=0o700)
            env = dict(os.environ, HERMES_HOME=str(profile), XDG_RUNTIME_DIR=str(run), HERMES_GATEWAY_LOCK_DIR=str(run),
                       ROTHCOLD_AGENT_MODE='multi', ROTHCOLD_AGENT_INTEGRATION_ENDPOINT='http://127.0.0.1:8766',
                       CUSTOM_API_KEY=secrets.token_urlsafe(24))
            gateway = stack.enter_context(running([hermes, 'gateway', 'run', '--external-supervisor'],
                                                  env, profile / 'gateway.log'))
            wait_for(lambda profile=profile: (identify_gateway(profile, timeout=1) or {}).get('state') == 'ready')
            code = displayed_code(hermes, '/mimir-connect', env=env)
            preview = call('pair_preview', code=code)['preview']
            assert preview['backend'] == 'hermes' and 'chat' in preview['features']
            call('pair_decide', code=code, revision=preview['revision'], allow=True,
                 profile={'username': username, 'display_name': 'Same name', 'about': ''})
            wait_for(lambda username=username: roster().get(username, {}).get('online'))
            assert gateway.poll() is None

        members = roster()
        atlas, brook = (members[name]['id'] for name in ('atlas', 'brook'))
        assert atlas != brook and len(members) == 2
        opening, title = TITLE_CASES['opener']
        first = call('start', channel='general', members=[atlas, brook], intent={'kind': 'all'},
                     message={'id': str(uuid.uuid4()), 'text': opening})
        chat = first['chat']

        def replies():
            return [entry for entry in call('history', chat=chat)['items'] if entry['origin'] == 'reply']

        wait_for(lambda: len(replies()) == 2)
        assert {item['author'] for item in replies()} == {atlas, brook}
        assert all(item['text'] == ANSWER for item in replies())
        wait_for(lambda: call('conversations')['items'][0]['title'] == title)
        wait_for(lambda: all('sethome' in agent['commands'] for agent in roster().values()))
        a = roster()['atlas']
        call('manage', action='revoke', agent=atlas, generation=a['generation'], revision=a['revision'])
        revision = call('conversations')['items'][0]['revision']
        call('send', chat=chat, revision=revision, intent={'kind': 'mention', 'agents': [brook]},
             message={'id': str(uuid.uuid4()), 'text': 'Can you still answer?'})
        wait_for(lambda: len(replies()) == 3)
        assert replies()[-1]['author'] == brook and replies()[-1]['text'] == ANSWER
        assert not roster()['atlas']['online'] and roster()['brook']['online']
        assert len(call('inbox')['items']) == 3
        assert (root / 'model.log').read_text().count('completion requested') == 3
        print('Two Hermes profiles: native pairing, concurrent replies, title, commands and independent revocation passed.')


if __name__ == '__main__':
    main()
