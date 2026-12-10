"""Policy checks for the command handler; native Hermes dispatch is a separate acceptance gate."""
import importlib
import sys
import unittest
from pathlib import Path
from types import SimpleNamespace
from typing import ClassVar
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'hermes-adapter'))
profile_home = Path('/disposable/profile')


class PairStore:
    result: tuple[str, str | None] = ('https://site.example/connect#pair=ABCD-EFGH', 'ABCD-EFGH')
    instances: ClassVar[list] = []
    provisioned: ClassVar[list] = []
    missing: ClassVar[bool] = False

    def __init__(self, home):
        self.home = home
        self.state = home / 'state.json'
        self.settings = home / 'release.json'
        type(self).instances.append(self)

    def origins(self):
        if type(self).missing:
            raise FileNotFoundError(self.settings)
        return 'https://site.example', 'https://connector.example'

    def provision(self, site, integration):
        type(self).provisioned.append((site, integration))

    async def begin(self, instance_name):
        self.instance_name = instance_name
        return type(self).result


with patch.dict(sys.modules, {
    'hermes_constants': SimpleNamespace(get_hermes_home=lambda: profile_home),
    'mimir.pairing': SimpleNamespace(PairStartLimited=TimeoutError, PairStore=PairStore, has_manual_config=lambda: False),
}):
    connect_module = importlib.import_module('mimir.connect_command')
connect_command = connect_module.connect_command


class RothcoldConnectCommandTest(unittest.TestCase):
    def setUp(self):
        PairStore.instances.clear()
        PairStore.provisioned.clear()
        PairStore.missing = False
        PairStore.result = ('https://site.example/connect#pair=ABCD-EFGH', 'ABCD-EFGH')

    def test_verified_local_owner_context_can_begin_pairing(self):
        source = object()
        with patch.object(connect_module, '_authorized_local_source', return_value=True):
            result = connect_command('', source=source, platform='local', session_id='session', session_key='key')
        self.assertEqual(result, 'Please enter this verification code in your Mimir workspace.\nABCD-EFGH')
        self.assertEqual(len(PairStore.instances), 1)
        self.assertEqual(PairStore.instances[0].home, Path('/disposable/profile'))

    def test_rejects_arguments_and_untrusted_or_unscoped_dispatch_contexts(self):
        contexts = [
            ('--profile other', None, 'cli', 'session', 'key'),
            ('', object(), 'cli', 'session', 'key'),
            ('', None, 'telegram', 'session', 'key'),
            ('', None, 'cli', '', ''),
        ]
        for args, source, platform, session_id, session_key in contexts:
            with self.subTest(args=args, platform=platform):
                result = connect_command(args, source=source, platform=platform,
                                         session_id=session_id, session_key=session_key)
                self.assertIn('supported local Hermes owner session', result)
        self.assertEqual(PairStore.instances, [])

    def test_missing_bound_live_source_is_refused(self):
        with patch.object(connect_module, '_authorized_local_source', return_value=False):
            result = connect_command('', source=None, platform='local', session_id='session', session_key='key')
        self.assertIn('supported local Hermes owner session', result)
        self.assertEqual(PairStore.instances, [])

    def test_active_pairing_returns_status_not_store_contents(self):
        PairStore.result = ('https://site.example/connect', None)
        with patch.object(connect_module, '_authorized_local_source', return_value=True):
            result = connect_command('', source=object(), platform='local', session_id='session', session_key='key')
        self.assertEqual(result, 'This profile already has a connection or an activation in progress. Check the connection in Mimir.')
        self.assertNotIn('https://', result)

    def test_first_command_provisions_official_origins_for_a_profile_without_settings(self):
        PairStore.missing = True
        with patch.object(connect_module, '_authorized_local_source', return_value=True):
            result = connect_command('', source=object(), platform='local', session_id='session', session_key='key')
        self.assertEqual(result, 'Please enter this verification code in your Mimir workspace.\nABCD-EFGH')
        self.assertEqual(PairStore.provisioned, [(connect_module.SITE, connect_module.CONNECTOR)])

    def test_existing_settings_are_never_replaced(self):
        with patch.object(connect_module, '_authorized_local_source', return_value=True):
            result = connect_command('', source=object(), platform='local', session_id='session', session_key='key')
        self.assertEqual(result, 'Please enter this verification code in your Mimir workspace.\nABCD-EFGH')
        self.assertEqual(PairStore.provisioned, [])

    def test_existing_state_is_never_bound_to_official_origins(self):
        PairStore.missing = True
        with patch.object(connect_module, '_authorized_local_source', return_value=True), patch.object(
            Path, 'exists', return_value=True
        ), patch.object(PairStore, 'begin') as begin:
            result = connect_command('', source=object(), platform='local', session_id='session', session_key='key')
        self.assertIn('pairing could not start', result)
        self.assertEqual(PairStore.provisioned, [])
        begin.assert_not_awaited()

    def test_filesystem_failure_is_redacted_without_retry(self):
        with patch.object(connect_module, '_authorized_local_source', return_value=True), patch.object(
            PairStore, 'begin', side_effect=FileNotFoundError('/private/profile')
        ) as begin:
            result = connect_command('', source=object(), platform='local', session_id='session', session_key='key')
        self.assertIn('pairing could not start', result)
        self.assertNotIn('/private/profile', result)
        begin.assert_awaited_once()

    def test_rate_limit_returns_wait_time_without_retry(self):
        source = object()
        with patch.object(connect_module, '_authorized_local_source', return_value=True), patch.object(
            PairStore, 'begin', side_effect=connect_module.PairStartLimited(60)
        ) as begin:
            message = connect_command('', source=source, platform='local', session_id='session', session_key='key')
        self.assertIn('Wait 60 seconds', message)
        begin.assert_awaited_once()

    def test_manual_configuration_fails_closed(self):
        with patch.object(connect_module, '_authorized_local_source', return_value=True), patch.object(
            connect_module, 'has_manual_config', return_value=True
        ):
            result = connect_command('', source=object(), platform='local', session_id='session', session_key='key')
        self.assertEqual(result, 'Mimir pairing is unavailable while manual adapter configuration is present.')
        self.assertEqual(PairStore.instances, [])


if __name__ == '__main__':
    unittest.main()
