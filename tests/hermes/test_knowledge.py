"""Adapter side of the knowledge base with the pinned Hermes environment: key storage and
reuse (D8, D9), the fixed usage hint (D7) and tool argument validation. Synthetic data only."""
import json
import os
import stat
import tempfile
import unittest
from pathlib import Path
from uuid import uuid4

from mimir import knowledge
from mimir.adapter import RothcoldAgent


class KeyStoreTest(unittest.TestCase):
    def test_one_private_key_per_request_and_a_new_key_on_regenerate(self):
        with tempfile.TemporaryDirectory() as home:
            store = knowledge.KeyStore(Path(home))
            first = str(uuid4())
            public = store.public_key_for(first)
            self.assertEqual(store.root, Path(home) / 'mimir' / 'knowledge')
            self.assertEqual(stat.S_IMODE(store.root.parent.stat().st_mode), 0o700)
            self.assertFalse((Path(home) / 'rothcold-connect').exists())
            self.assertTrue(public.startswith('ssh-ed25519 '))
            self.assertEqual(store.public_key_for(first), public)
            self.assertEqual(stat.S_IMODE(store.root.stat().st_mode), 0o700)
            self.assertEqual(stat.S_IMODE(store.private.stat().st_mode), 0o600)
            self.assertIn(b'OPENSSH PRIVATE KEY', store.private.read_bytes())
            self.assertNotIn('PRIVATE', public)
            self.assertNotEqual(store.public_key_for(str(uuid4())), public)
            with self.assertRaises(ValueError):
                store.public_key_for('not-a-request')

    def test_enabled_marker_and_known_hosts_follow_hello(self):
        with tempfile.TemporaryDirectory() as home:
            store = knowledge.KeyStore(Path(home))
            self.assertFalse(store.is_enabled())
            store.save_hello({'status': 'ok', 'enabled': True,
                              'git': {'known_hosts': ['[git.example]:2222 ssh-ed25519 AAAA', 'bad\nline']}})
            self.assertTrue(store.is_enabled())
            self.assertEqual(store.known_hosts.read_text(), '[git.example]:2222 ssh-ed25519 AAAA\n')
            self.assertIn('StrictHostKeyChecking=yes', store.ssh_command())
            store.clear()
            self.assertFalse(store.is_enabled())


class HintAndToolTest(unittest.TestCase):
    def test_hint_is_fixed_and_only_on_knowledge_claims(self):
        adapter = RothcoldAgent.__new__(RothcoldAgent)
        adapter.build_source = lambda chat, **kwargs: None
        plain = RothcoldAgent.claim_event(adapter, 'chat', str(uuid4()), 'original words', 'title')
        hinted = RothcoldAgent.claim_event(adapter, 'chat', str(uuid4()), 'original words', 'title', knowledge=True)
        self.assertIsNone(plain.channel_prompt)
        self.assertEqual(hinted.channel_prompt, knowledge.USAGE_HINT)
        self.assertEqual(hinted.text, 'original words')

    def test_invalid_arguments_never_reach_the_server(self):
        for args in [{}, {'operation': 'write'}, {'operation': 'read', 'token': 'x'},
                     {'operation': 'search', 'query': 1}]:
            self.assertIn('error', json.loads(knowledge.invoke(args)))

    def test_stage_conflict_sends_the_branch_and_base_with_a_request_id(self):
        import asyncio
        from unittest import mock

        sent = []

        async def fake(config, body, connection=None):
            sent.append(body)
            return {'status': 'ok', 'pending': str(uuid4())}

        args = {'operation': 'stage_conflict', 'library': str(uuid4()),
                'ref': 'refs/heads/work/x/notes', 'base': 'a' * 40}
        with mock.patch.object(knowledge, '_credentials', return_value=object()), \
                mock.patch.object(knowledge, 'request', fake):
            self.assertEqual(asyncio.run(knowledge.call(args))['status'], 'ok')
            self.assertIn('error', asyncio.run(knowledge.call({'operation': 'stage_conflict'})))
        self.assertEqual(len(sent), 1)
        body = sent[0]
        self.assertEqual({k: body[k] for k in ('op', 'library', 'ref', 'base')},
                         {'op': 'stage_conflict', 'library': args['library'], 'ref': args['ref'],
                          'base': args['base']})
        self.assertEqual(str(uuid4().__class__(body['request_id'])), body['request_id'])


class HelloTest(unittest.TestCase):
    def test_a_new_pairing_declares_knowledge_before_it_is_confirmed(self):
        import asyncio
        from unittest import mock

        sent = []

        async def fake(config, body, connection=None):
            sent.append((config, body, connection))
            return {'status': 'ok', 'enabled': True, 'git': {'known_hosts': []}}

        adapter = RothcoldAgent.__new__(RothcoldAgent)
        adapter._hosted = object()
        # The pairing is still a candidate: the first claim has not confirmed it.
        adapter._pairing = mock.Mock(active_config=mock.Mock(return_value=None))
        granted = object()
        with tempfile.TemporaryDirectory() as home:
            store = knowledge.KeyStore(Path(home))
            with mock.patch.object(knowledge, 'request', fake), mock.patch.object(knowledge, 'key_store', lambda: store):
                asyncio.run(RothcoldAgent._knowledge_hello(adapter, 'connection-1', granted))
            self.assertEqual(sent, [(granted, {'op': 'hello', 'features': ['knowledge_v1']}, 'connection-1')])
            self.assertTrue(store.is_enabled())


if __name__ == '__main__':
    os.environ.setdefault('PYTHONDONTWRITEBYTECODE', '1')
    unittest.main()
