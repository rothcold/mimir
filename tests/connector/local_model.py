"""Opt-in Linux check with real local inference, a packaged Connector and a pinned Noise device."""

import json
import os
import secrets
import socket
import subprocess
import sys
import time
import uuid
from contextlib import closing
from pathlib import Path

from noise_fixture import NoiseFixture

ROOT = Path('/fixture')
API = 'http://127.0.0.1:11434/v1'
CLI = [sys.executable, '-I', '-B', '-S', str(ROOT / 'connector.pyz')]


def acp_host(core):
    # The Gateway outlives an ACP stdio viewer. Its profile must not live in
    # the temporary HOME that the Connector removes when the viewer exits.
    profile = ROOT / 'gateway'
    profile.mkdir(mode=0o700, exist_ok=True)
    (profile / 'config.yaml').write_text(f'''telemetry:
  shared_metrics: {{enabled: false, send: false, offer_version: 2}}
platform_toolsets:
  acp: []
  local: []
model:
  provider: custom
  default: qwen3-coder:latest
  context_length: 65536
  api_mode: chat_completions
  base_url: {API}
''')
    hermes = str(Path(core) / 'venv/bin/hermes')
    os.execve(hermes, [hermes, 'acp'], dict(  # noqa: S606 - fixed argv in the read-only qualified checkout
        os.environ, PYTHONPATH=core, HERMES_HOME=str(profile), XDG_RUNTIME_DIR=str(profile),
        HERMES_GATEWAY_LOCK_DIR=str(profile), TMPDIR=str(profile), HERMES_DISABLE_LAZY_INSTALLS='1',
        PYTHONDONTWRITEBYTECODE='1', UV_OFFLINE='1', CUSTOM_API_KEY=secrets.token_urlsafe(32),
    ))


def wait_for(check, timeout=190):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if check():
            return
        time.sleep(.4)
    raise TimeoutError(f'Local model check at line {check.__code__.co_firstlineno} timed out')


def listening(port):
    with socket.socket() as sock:
        return sock.connect_ex(('127.0.0.1', port)) == 0


def cli(action, *args, config=None):
    return subprocess.check_output([*CLI, action, 'fixture', *args], timeout=380,
                                   input=json.dumps(config).encode() if config else None)


def exercise(device, backend):
    def command(op, **fields):
        return device.call('multi_agent', command=dict(op=op, **fields))['result']

    def peer():
        agent, = command('roster')['items']
        return agent

    with subprocess.Popen([*CLI, 'pair', 'fixture'], stdout=subprocess.PIPE, text=True) as pair:
        try:
            assert pair.stdout is not None
            code = pair.stdout.readline().split()[-1]
            preview = command('pair_preview', code=code)['preview']
            assert preview['backend'] == backend
            command('pair_decide', code=code, revision=preview['revision'], allow=True,
                    profile={'username': 'reader', 'display_name': 'Reader', 'about': ''})
            pair.wait(20)
            assert pair.returncode == 0
        finally:
            if pair.poll() is None:
                pair.kill()
    cli('start')
    assert json.loads(cli('diagnose'))['state'] == 'polling'
    wait_for(lambda: peer()['online'], 10)
    agent = peer()['id']
    thread = command('start', channel='general', members=[agent], intent={'kind': 'auto'},
                     message={'id': str(uuid.uuid4()), 'text': 'The mountain is named Riveroak. Reply with exactly NOTED.'})['chat']

    def replies():
        items = command('history', chat=thread)['items']
        return [e['text'] for e in items if e['origin'] == 'reply' and e['author'] == agent]

    wait_for(lambda: len(replies()) == 1)
    assert replies()[0].strip() == 'NOTED'
    cli('stop')
    cli('start')
    conversation, = command('conversations')['items']
    command('send', chat=thread, revision=conversation['revision'], intent={'kind': 'mention', 'agents': [agent]},
            message={'id': str(uuid.uuid4()), 'text': 'Return only the name of the mountain mentioned earlier.'})
    wait_for(lambda: len(replies()) == 2)
    assert 'riveroak' in replies()[1].lower() and len(command('inbox')['items']) == 2
    current = peer()
    command('manage', agent=agent, action='revoke', generation=current['generation'], revision=current['revision'])
    assert not peer()['online']
    wait_for(lambda: json.loads(cli('status'))['state'] == 'stopped', 15)
    cli('unbind')
    print(f'{backend}: probe, pairing, delivery, restart, history and revocation passed.')


def main(backend):
    config: dict[str, object] = {'backend': backend}
    if backend == 'acp':
        config['argv'] = [sys.executable, '-B', '-S', str(ROOT / 'local_model.py'), 'viewer', os.environ['CORE']]
    else:
        config.update(model='qwen3:8b', url=f'{API}/chat/completions')
    owner = secrets.token_urlsafe(40)
    env = dict(os.environ, ROTHCOLD_DATA_DIR=str(ROOT / 'data'), ROTHCOLD_AGENT_OWNER_TOKEN=owner,
               ROTHCOLD_AGENT_ADAPTER_TOKEN=secrets.token_urlsafe(40), ROTHCOLD_MULTI_AGENT='1',
               ROTHCOLD_MULTI_AGENT_BACKENDS=backend)
    server = ROOT / 'rothcold-agent'
    pin = subprocess.check_output([server, 'noise-pin'], env=env, text=True).strip()
    # bwrap's private PID namespace contains all detached pollers and the ACP Gateway.
    with subprocess.Popen(['ollama', 'serve'], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as model:
        try:
            wait_for(lambda: listening(11434), 15)
            cli('init', '--server', 'http://127.0.0.1:8766', '--host', 'fixture')
            cli('config', config=config)
            cli('probe', '--allow-model')
            with subprocess.Popen([server], env=env, stdout=subprocess.DEVNULL) as platform:
                try:
                    wait_for(lambda: listening(8768), 15)
                    with closing(NoiseFixture(ROOT / 'noise-fixture', '127.0.0.1:8768', pin)) as device:
                        device.call('login_native', owner_token=owner, name='Connector check')
                        exercise(device, backend)
                finally:
                    platform.terminate()
        finally:
            model.terminate()


if __name__ == '__main__':
    if Path(__file__).resolve().parent != ROOT or {name for _, name in socket.if_nameindex()} != {'lo'}:
        raise RuntimeError('Use script/test-connector --local-model in its disposable namespace.')
    if sys.argv[1] == 'viewer':
        acp_host(sys.argv[2])
    else:
        main(sys.argv[1])
