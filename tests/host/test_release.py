"""Synthetic GitHub responses and service commands; no access to a running deployment."""

import fcntl
import hashlib
import json
import runpy
import shutil
import subprocess
import tarfile
import tempfile
import textwrap
import unittest
from pathlib import Path
from unittest.mock import patch

UPDATE = runpy.run_path(str(Path(__file__).resolve().parents[2] / 'host-podman/bin/rothcold-update'))['update']
SHA = 'b' * 40
NAME = f'rothcold-host-{SHA[:12]}'
TAG = 'v1.10.0'


def release(tag, **flags):
    return {'tag_name': tag, 'draft': False, 'prerelease': False, 'immutable': True, **flags}


class PublishTest(unittest.TestCase):
    def verify(self, *errors, success=True):
        workflow = (Path(__file__).resolve().parents[2] / '.github/workflows/release.yml').read_text()
        step = workflow.split('- name: Verify the published release and its assets\n', 1)[1].split('\n      - ', 1)[0]
        settings, script = step.split('run: |\n', 1)
        self.assertIn('timeout-minutes: 2\n', settings)
        # Each gh invocation consumes one response. An empty line or EOF means success.
        stubs = '''
gh() {
    echo "$*" >> calls
    local error
    IFS= read -r error || return 0
    if [[ -n $error ]]; then echo "$error" >&2; return 1; fi
}
sleep() { echo "sleep $*" >> calls; }
'''
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / 'release').mkdir()
            for name in ('a', 'b'):
                (root / 'release' / name).touch()
            result = subprocess.run(['bash', '-c', stubs + textwrap.dedent(script)], cwd=root,
                                    env={'GITHUB_REF_NAME': TAG}, input=''.join(e + '\n' for e in errors),
                                    text=True, capture_output=True, check=False, timeout=5)
            self.assertEqual(result.returncode == 0, success, result.stderr)
            return (root / 'calls').read_text().splitlines()

    def test_wait_for_release_and_asset_attestations(self):
        verify = f'release verify {TAG}'
        first = f'release verify-asset {TAG} release/a'
        last = f'release verify-asset {TAG} release/b'
        self.assertEqual(self.verify(), [verify, first, last])
        calls = self.verify(f'no attestations for tag {TAG} (sha1:abc)', '',
                            f'no attestations found for tag {TAG} (sha1:abc)')
        self.assertEqual(calls, [verify, 'sleep 5', verify, first, 'sleep 5', first, last])

    def test_invalid_attestations_stop_verification(self):
        self.assertEqual(self.verify('failed to verify attestations', success=False), [f'release verify {TAG}'])
        self.assertEqual(self.verify('', 'attestation does not contain subject', success=False),
                         [f'release verify {TAG}', f'release verify-asset {TAG} release/a'])


class ReleaseTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.home = Path(temp.name).resolve()
        self.releases = self.home / 'releases'
        self.old = self.releases / 'rothcold-host-aaaaaaaaaaaa'
        self.old.mkdir(parents=True)
        for link in ('current', 'previous'):
            (self.releases / link).symlink_to(self.old.name)
        (self.home / 'host.env').write_text('#ROTHCOLD_HOST_KNOWLEDGE=1\n')
        (self.home / 'web.env').write_text('ROTHCOLD_WEB_PORT=8765\nROTHCOLD_WEB_ORIGIN=https://example.test\n')
        self.config = self.home / 'web.json'
        self.config.write_text(json.dumps({'official': {'pin': '1' * 64, 'pairing': {'guideSha256': '0' * 64}}}))
        self.archive = self.home / f'mimir-host-{SHA[:12]}.tar.gz'
        root = self.home / NAME
        (root / 'web/dist').mkdir(parents=True)
        (root / 'web/connect.md').write_text('approved guide')
        (root / 'web/dist/app.js').write_text('new app')
        digest = hashlib.sha256(b'new app').hexdigest()
        (root / 'SHA256SUMS').write_text(f'{digest}  ./web/dist/app.js\n')
        with tarfile.open(self.archive, 'w:gz') as package:
            package.add(root, arcname=NAME)
        self.pages = [[release('hermes-plugin-v9.0.0'), release('v1.9.0'), release('v3.0.0', draft=True)],
                      [release('v2.0.0', prerelease=True), release('v2.0.0-rc1'), release(TAG)]]
        self.commands = []
        self.failure = None
        self.git = False
        self.status = 'ahead'
        self.real_run = subprocess.run
        self.enterContext(patch.dict(UPDATE.__globals__, github=self.github, check_web=self.web))
        self.enterContext(patch.object(subprocess, 'run', self.command))

    def github(self, *args):
        self.commands.append(args)
        if args[:2] == self.failure:
            raise ValueError('failed verification')
        if args[0] == 'api':
            if args[1].endswith('releases?per_page=100'):
                self.assertEqual(args[2:], ('--paginate', '--slurp'))
                return json.dumps(self.pages)
            if '/commits/' in args[1]:
                self.assertTrue(args[1].endswith(TAG))
                return json.dumps({'sha': SHA})
            self.assertIn('/compare/', args[1])
            return json.dumps({'status': self.status})
        if args[:2] == ('release', 'download'):
            self.assertEqual(args[2:5], (TAG, '--pattern', self.archive.name))
            shutil.copy(self.archive, args[-1])
        if args[:2] == ('attestation', 'verify'):
            self.assertIn('rothcold/mimir/.github/workflows/release.yml', args)
            self.assertIn(f'refs/tags/{TAG}', args)
            self.assertIn(SHA, args)
        return ''

    def command(self, args, **kwargs):
        if args[0] == 'sha256sum':
            return self.real_run(args, **kwargs)
        self.assertIn(args[0], ('systemctl', 'podman'))
        self.commands.append(args)
        if args[2:4] == ('start', 'rothcold-host'):
            self.assertTrue(UPDATE.__globals__['can_start'](self.home))
        if args == self.failure:
            raise subprocess.CalledProcessError(1, args)
        if args[2:] == ('is-active', '--quiet', 'rothcold-git') and not self.git:
            return subprocess.CompletedProcess(args, 3)
        return subprocess.CompletedProcess(args, 0)

    def web(self, host, port, root):
        self.assertEqual((host, port, root), ('example.test', 8765, self.releases / NAME))
        if self.failure == 'web':
            raise RuntimeError('stale web assets')

    def test_verified_cutover_preserves_pin_and_previous(self):
        self.git = True
        UPDATE(self.home, False)
        self.assertEqual((self.releases / 'previous').resolve(), self.old)
        self.assertEqual((self.releases / 'current').resolve(), self.releases / NAME)
        config = json.loads(self.config.read_text())['official']
        self.assertEqual(config['pin'], '1' * 64)
        self.assertEqual(config['pairing']['guideSha256'], hashlib.sha256(b'approved guide').hexdigest())
        backup = self.commands.index(('systemctl', '--user', 'start', 'rothcold-backup.service'))
        stop = self.commands.index(('systemctl', '--user', 'stop', 'rothcold-git', 'rothcold-web', 'rothcold-host'))
        self.assertLess(backup, stop)
        self.assertIn(('systemctl', '--user', 'start', 'rothcold-web', 'rothcold-git'), self.commands)
        self.commands.clear()
        UPDATE(self.home, False)
        self.assertEqual(len(self.commands), 1)

    def test_check_only_and_no_downgrade(self):
        before = self.config.read_bytes()
        UPDATE(self.home, True)
        self.assertIn(('release', 'verify'), [c[:2] for c in self.commands])
        self.assertIn(('release', 'verify-asset'), [c[:2] for c in self.commands])
        self.assertIn(('attestation', 'verify'), [c[:2] for c in self.commands])
        self.assertEqual(self.config.read_bytes(), before)
        self.assertEqual((self.releases / 'current').resolve(), self.old)
        self.assertFalse(any(c[0] in ('systemctl', 'podman') for c in self.commands))
        (self.old / '.mimir-tag').write_text('v1.11.0')
        self.commands.clear()
        UPDATE(self.home, False)
        self.assertEqual(len(self.commands), 1)

    def test_verification_or_backup_failure_leaves_live_installation_alone(self):
        for self.failure in [('release', 'verify'), ('release', 'verify-asset'), ('attestation', 'verify'),
                             ('systemctl', '--user', 'start', 'rothcold-backup.service')]:
            with self.subTest(fail=self.failure), self.assertRaises((ValueError, subprocess.CalledProcessError)):
                UPDATE(self.home, False)
        self.assertFalse(any('stop' in c or 'tag' in c for c in self.commands))
        self.assertEqual((self.releases / 'current').resolve(), self.old)
        self.assertFalse((self.home / 'update-failed').exists())

    def test_mutable_and_divergent_releases_are_refused(self):
        self.pages = [[release(TAG, immutable=False)]]
        with self.assertRaisesRegex(ValueError, 'immutable'):
            UPDATE(self.home, False)
        self.pages = [[release(TAG)]]
        self.status = 'diverged'
        with self.assertRaisesRegex(ValueError, 'fast-forward'):
            UPDATE(self.home, False)

    def test_unsafe_archive_rejected_before_build(self):
        with tarfile.open(self.archive, 'w:gz') as package:
            package.addfile(tarfile.TarInfo(f'{NAME}/../outside'))
        with self.assertRaisesRegex(ValueError, 'Unexpected path'):
            UPDATE(self.home, False)
        self.assertFalse(any(c[0] == 'podman' for c in self.commands))

    def assert_stopped(self):
        self.assertEqual(self.commands[-1], ('systemctl', '--user', 'stop', 'rothcold-web', 'rothcold-host'))
        self.assertTrue((self.home / 'update-failed').is_file())
        self.assertEqual((self.releases / 'current').resolve(), self.releases / NAME)
        self.assertFalse(any('rothcold-git' in c for c in self.commands if 'is-active' not in c))
        self.commands.clear()
        with self.assertRaisesRegex(RuntimeError, 'manual recovery'):
            UPDATE(self.home, False)
        self.assertEqual(self.commands, [])

    def test_migration_failure_stops_without_database_restore(self):
        self.failure = ('systemctl', '--user', 'start', 'rothcold-host')
        with self.assertRaises(subprocess.CalledProcessError):
            UPDATE(self.home, False)
        self.assert_stopped()

    def test_stale_web_stops_without_rollback(self):
        self.failure = 'web'
        with self.assertRaisesRegex(RuntimeError, 'stale web assets'):
            UPDATE(self.home, False)
        self.assert_stopped()

    def test_application_start_guard_survives_loss_of_the_updater(self):
        can_start = UPDATE.__globals__['can_start']
        self.assertTrue(can_start(self.home))
        with (self.home / 'update-pending').open('x') as marker:
            self.assertFalse(can_start(self.home))
            fcntl.flock(marker, fcntl.LOCK_EX)
            self.assertTrue(can_start(self.home))
        self.assertFalse(can_start(self.home))
        (self.home / 'update-pending').rename(self.home / 'update-failed')
        self.assertFalse(can_start(self.home))

    def test_concurrent_and_interrupted_updates_are_blocked(self):
        with (self.home / 'update.lock').open('a') as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            with self.assertRaises(BlockingIOError):
                UPDATE(self.home, False)
        (self.home / 'update-pending').touch()
        with self.assertRaisesRegex(RuntimeError, 'manual recovery'):
            UPDATE(self.home, False)
        self.assertEqual(self.commands, [])


if __name__ == '__main__':
    unittest.main()
