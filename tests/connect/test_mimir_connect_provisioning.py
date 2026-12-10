"""First-command provisioning against a real profile directory; only the pairing transport is faked.

Run with the Hermes venv interpreter, which provides aiohttp and yarl:
    PYTHONPATH=hermes-adapter <Hermes venv python> -B -m unittest tests.connect.test_mimir_connect_provisioning
"""
import importlib
import json
import stat
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'hermes-adapter'))

with patch.dict(sys.modules, {
    'hermes_constants': SimpleNamespace(get_hermes_home=lambda: Path('/disposable/profile')),
    'gateway': SimpleNamespace(),
    'gateway.platforms': SimpleNamespace(),
    'gateway.platforms._shared': SimpleNamespace(get_scoped_secret=lambda key, default=None: None),
}):
    connect_module = importlib.import_module('mimir.connect_command')
    pairing_module = importlib.import_module('mimir.pairing')

SITE, CONNECTOR = connect_module.SITE, connect_module.CONNECTOR
CODE = 'ABCD-EFGH'
FAILURE = 'Mimir pairing could not start. Check the verified local setup and try again.'


class Transport:
    """Record pairing requests and answer one valid start response."""

    def __init__(self, site):
        self.site = site
        self.requests = []

    async def __call__(self, origin, action, body, device_code=None):
        self.requests.append((str(origin), action, body, device_code))
        return {'device_code': 'd' * 40, 'user_code': CODE, 'expires_in': 600, 'interval': 1,
                'verification_uri_complete': f'{self.site}/connect#pair={CODE}'}, None


class FirstCommandProvisioningTest(unittest.TestCase):
    def command(self, home, transport):
        with patch.object(connect_module, 'get_hermes_home', return_value=home), patch.object(
            connect_module, '_authorized_local_source', return_value=True
        ), patch.object(pairing_module, 'pair_request', transport):
            return connect_module.connect_command('', source=object(), platform='local',
                                                  session_id='session', session_key='key')

    def test_first_command_writes_official_settings_and_starts_pairing(self):
        transport = Transport(SITE)
        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory)
            result = self.command(home, transport)
            root = home / 'mimir'
            release = root / 'release.json'
            self.assertEqual(result, f'Please enter this verification code in your Mimir workspace.\n{CODE}')
            self.assertEqual(json.loads(release.read_bytes()), {'site_origin': SITE, 'integration_origin': CONNECTOR})
            self.assertEqual(stat.S_IMODE(root.stat().st_mode), 0o700)
            self.assertEqual(stat.S_IMODE(release.stat().st_mode), 0o600)
            self.assertEqual([request[:2] for request in transport.requests], [(CONNECTOR, 'start')])
            self.assertEqual(json.loads((root / 'state.json').read_bytes())['phase'], 'pending')

    def test_existing_settings_are_used_and_never_replaced(self):
        transport = Transport('https://site.example.test')
        with tempfile.TemporaryDirectory() as directory:
            store = pairing_module.PairStore(Path(directory))
            store.provision('https://site.example.test', 'https://connector.example.test')
            result = self.command(Path(directory), transport)
            self.assertEqual(result, f'Please enter this verification code in your Mimir workspace.\n{CODE}')
            self.assertEqual(json.loads(store.settings.read_bytes()), {
                'site_origin': 'https://site.example.test', 'integration_origin': 'https://connector.example.test'})
            self.assertEqual([request[:2] for request in transport.requests],
                             [('https://connector.example.test', 'start')])

    def test_existing_state_is_never_bound_to_official_origins(self):
        transport = Transport(SITE)
        with tempfile.TemporaryDirectory() as directory:
            store = pairing_module.PairStore(Path(directory))
            store.root.mkdir(mode=0o700)
            store._write(store.state, {'phase': 'active', 'token': 't' * 40})
            before = {path.name: path.read_bytes() for path in store.root.iterdir()}
            result = self.command(Path(directory), transport)
            self.assertEqual(result, FAILURE)
            self.assertEqual({path.name: path.read_bytes() for path in store.root.iterdir()}, before)
            self.assertEqual(transport.requests, [])


if __name__ == '__main__':
    unittest.main()
