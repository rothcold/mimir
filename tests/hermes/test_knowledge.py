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


if __name__ == '__main__':
    os.environ.setdefault('PYTHONDONTWRITEBYTECODE', '1')
    unittest.main()
