"""Run the real handtest artifact in a disposable, loopback-only namespace."""

import json
import os
import secrets
import stat
import subprocess
import sys
from http.server import ThreadingHTTPServer
from unittest.mock import patch

from hermes_connect import (
    API_TOKEN,
    CORE,
    PROFILE,
    SOURCE,
    TMP,
    Authority,
    Model,
    gateway,
    run_installer,
    running,
    seed_pinned_pm_cache,
    tls_context,
)
from host_connect_supervisor import displayed_code

SITE = 'https://agent-dev.rothcold.me:8765'
CONNECTOR = 'https://agent-dev.rothcold.me:8769'
PIN = 'c7c10bb93088ca8fb9b6250122c9ecf072283ed0'


def check_existing_profiles():
    sys.path.insert(0, str(PROFILE / 'plugins'))
    import mimir as installed
    from mimir.integration import _https_origin
    from mimir.pairing import PairStore

    for case in ('other-endpoint', 'orphan-state', 'manual', 'unused-old-ip', 'active-old-ip'):
        home = TMP / case
        home.mkdir(mode=0o700)
        store = PairStore(home)
        if case == 'other-endpoint':
            store.provision(_https_origin(SITE), _https_origin('https://other.example.test'))
        if case == 'orphan-state':
            store.root.mkdir(mode=0o700)
            store._write(store.state, {'phase': 'active', 'token': secrets.token_urlsafe(40)})
        if case in ('unused-old-ip', 'active-old-ip'):
            store.provision(_https_origin(SITE), _https_origin('https://192.168.31.183:8769'))
            if case == 'active-old-ip':
                store._write(store.state, {'phase': 'active', 'token': secrets.token_urlsafe(40)})
        before = {p: p.read_bytes() for p in home.rglob('*') if p.is_file()}
        with (patch.object(installed, 'get_hermes_home', return_value=home),
              patch.object(installed, 'has_manual_config', return_value=case == 'manual'),
              patch.object(installed, 'register_adapter') as original):
            if case in ('manual', 'unused-old-ip'):
                installed.register(None)
                original.assert_called_once_with(None)
            else:
                try:
                    installed.register(None)
                except ValueError as exc:
                    assert 'Mimir' in str(exc)
                else:
                    raise AssertionError(f'{case} was not refused')
                original.assert_not_called()
        if case == 'unused-old-ip':
            assert tuple(map(str, store.origins())) == (SITE, CONNECTOR) and not store.state.exists()
        else:
            assert before == {p: p.read_bytes() for p in home.rglob('*') if p.is_file()}, case


def main():
    seed_pinned_pm_cache()
    wheel, = TMP.glob('*.whl')
    build = [SOURCE / 'script/build-hermes-plugin', '--handtest', wheel, TMP / 'mimir-handtest.bundle']
    for command in ([build[0], wheel, build[-1]], [*build[:-1], TMP / 'generic.bundle']):
        refused = subprocess.run(command, check=False, capture_output=True, timeout=10)
        assert refused.returncode and b'-handtest.bundle' in refused.stderr
    assert subprocess.check_output(build, text=True).strip() == PIN
    repo = TMP / f'mimir-{PIN}-handtest.git'
    https = ThreadingHTTPServer(('127.0.0.1', 8769), Authority)
    https.socket = tls_context(san='DNS:agent-dev.rothcold.me').wrap_socket(https.socket, server_side=True)
    model = ThreadingHTTPServer(('127.0.0.1', 8767), Model)
    Authority.site, Authority.endpoint, Authority.mode = SITE, CONNECTOR, 'normal'
    options = dict(os.environ, SSL_CERT_FILE=str(TMP / 'ca.pem'), API_SERVER_KEY=API_TOKEN,
                   CUSTOM_API_KEY=secrets.token_urlsafe(24))
    # Configure only the synthetic local model and the Gateway readiness observer. No Mimir settings.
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
''')
    root = PROFILE / 'mimir'
    assert not root.exists()
    with running(https), running(model):
        code, output, error = run_installer([str(CORE / 'venv/bin/hermes'), 'plugins', 'install', repo.as_uri(),
                                             '--ref', PIN], options, b'y\n')
        assert code == 0 and "Enable 'mimir' now?" in output, (output, error)
        from pm.workspace import enabled_plugin_dirs

        assert PROFILE / 'plugins/mimir' in enabled_plugin_dirs(), 'The native installer did not enable Mimir'
        with gateway(options, supervised=True):
            assert not (root / 'state.json').exists() and Authority.start == Authority.polls == Authority.connects == 0
            assert json.loads((root / 'release.json').read_bytes()) == {'site_origin': SITE, 'integration_origin': CONNECTOR}
            assert stat.S_IMODE(root.stat().st_mode) == 0o700
            assert stat.S_IMODE((root / 'release.json').stat().st_mode) == 0o600
            for expected in Authority.public_codes[:2]:
                assert displayed_code(CORE / 'venv/bin/hermes', '/mimir-connect', env=options) == expected
            assert Authority.start == 2 and Authority.connects == Authority.receipts == 0
            assert json.loads((root / 'state.json').read_bytes())['phase'] == 'pending' and not Authority.errors
    check_existing_profiles()
    print('Pinned handtest package: one native install, real Gateway slash rotated the pending code; '
          'no external network, separate provisioning, approval or grant. Existing profile conflicts preserved.')


if __name__ == '__main__':
    main()
