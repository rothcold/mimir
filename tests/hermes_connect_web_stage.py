"""Exercise private Web staging with the same release builder and a synthetic wheel."""

import base64
import hashlib
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

ROOT = Path(__file__).resolve().parents[1]
ADAPTER = ROOT / 'hermes-adapter'
SITE = 'https://handtest.example.test'
INTEGRATION = 'https://connector.example.test:9443'
TAG = 'hermes-connect-v0.3.0'
ZIPAPP = 'rothcold-hermes-connect.pyz'
WHEEL = 'hermes_rothcold_agent-0.3.0-py3-none-any.whl'
METADATA = 'hermes_rothcold_agent-0.3.0.dist-info'
NAMES = (ZIPAPP, WHEEL, 'manifest.json', 'SHA256SUMS')


def digest(data):
    return hashlib.sha256(data).hexdigest()


def write_archive(path, entries):
    with ZipFile(path, 'w', compression=ZIP_DEFLATED) as archive:
        for name, content in entries.items():
            archive.writestr(name, content)


def archive_entries(path):
    with ZipFile(path) as archive:
        return {name: archive.read(name) for name in archive.namelist()}


def make_wheel(path, changes=None):
    entries = {f'rothcold_agent/{file.name}': file.read_bytes() for file in (ADAPTER / 'rothcold_agent').iterdir()
               if file.suffix in {'.py', '.yaml'}}
    entries[f'{METADATA}/licenses/LICENSE'] = (ADAPTER / 'LICENSE').read_bytes()
    entries[f'{METADATA}/WHEEL'] = b'Wheel-Version: 1.0\nTag: py3-none-any\n'
    entries[f'{METADATA}/METADATA'] = b'Name: hermes-rothcold-agent\nVersion: 0.3.0\n'
    entries.update(changes or {})
    record = ''.join(f'{name},sha256={base64.urlsafe_b64encode(hashlib.sha256(body).digest()).decode().rstrip("=")},'
                     f'{len(body)}\n' for name, body in entries.items())
    entries[f'{METADATA}/RECORD'] = f'{record}{METADATA}/RECORD,,\n'.encode()
    write_archive(path, entries)


class HermesConnectWebStageTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix='hermes-connect-web-')
        self.addCleanup(temp.cleanup)
        self.directory = Path(temp.name)
        self.candidate = self.directory / 'candidate'
        wheel = self.directory / WHEEL
        make_wheel(wheel)
        subprocess.run([
            sys.executable, ROOT / 'script/build-hermes-connect', '--wheel', wheel,
            '--hermes-source', os.environ['HERMES_SOURCE'], '--site-origin', SITE,
            '--integration-origin', INTEGRATION, '--out', self.candidate,
        ], check=True, capture_output=True, text=True)

    def prepared_web(self, name='web'):
        web = self.directory / name
        web.mkdir()
        for file in ('server.mjs', 'deployment.mjs'):
            (web / file).write_bytes((ROOT / 'web' / file).read_bytes())
        return web

    def stage(self, web, site=SITE, integration=INTEGRATION):
        return subprocess.run([
            sys.executable, ROOT / 'script/stage-hermes-connect-web', '--candidate', self.candidate,
            '--web-stage', web, '--site-origin', site, '--integration-origin', integration,
        ], check=False, capture_output=True, text=True)

    def reject(self, pattern, **origins):
        web = self.prepared_web()
        result = self.stage(web, **origins)
        self.assertEqual(result.returncode, 2)
        self.assertRegex(result.stderr, pattern)
        self.assertEqual(result.stdout, '')
        self.assertEqual({p.name for p in web.iterdir()}, {'deployment.mjs', 'server.mjs'})
        for path in web.iterdir():
            path.unlink()
        web.rmdir()

    def replace_manifest(self, **changes):
        path = self.candidate / 'manifest.json'
        manifest = json.loads(path.read_bytes())
        manifest.update(changes)
        path.write_text(json.dumps(manifest, indent=2, sort_keys=True) + '\n', encoding='utf-8')
        bootstrap = self.candidate / ZIPAPP
        write_archive(bootstrap, {**archive_entries(bootstrap), 'manifest.json': path.read_bytes()})

    def test_reproducible_current_environment_guide_and_exact_trusted_hash_chain(self):
        canonical = (ADAPTER / 'connect.md').read_bytes()
        stages = [self.prepared_web(name) for name in ('web-one', 'web-two')]
        outputs = [self.stage(web) for web in stages]
        self.assertEqual([result.returncode for result in outputs], [0, 0])
        self.assertEqual(outputs[0].stdout, outputs[1].stdout)
        for web in stages:
            release = web / 'downloads' / TAG
            self.assertEqual({p.name for p in (web / 'downloads').iterdir()}, {TAG})
            self.assertEqual({p.name for p in release.iterdir()}, set(NAMES))
            sums = b''
            guide = (web / 'connect.md').read_bytes()
            for name in NAMES[:-1]:
                body = (release / name).read_bytes()
                self.assertEqual(body, (self.candidate / name).read_bytes())
                sums += f'{digest(body)}  {name}\n'.encode()
            for name in NAMES:
                self.assertIn(f']({SITE}/downloads/{TAG}/{name})'.encode(), guide)
            self.assertEqual((release / 'SHA256SUMS').read_bytes(), sums)
            self.assertEqual(json.loads(outputs[0].stdout), {
                'version': 1, 'origin': SITE, 'guideSha256': digest(guide),
                'handtestDownloads': {'version': 1, 'sumsSha256': digest(sums)},
            })
            for text in (SITE, INTEGRATION, 'separate trusted channel', 'sha256sum --check --strict',
                         'outside the Gateway', 'not one-prompt setup', 'Hermes venv Python',
                         'native plugin installer at an exact commit', 'No separate Rothcold installation confirmation',
                         'Only Allow on Rothcold grants access to your workspace'):
                self.assertIn(text.encode(), guide)
            self.assertNotIn(b'gh release', guide)
            self.assertNotIn(b'not available', guide.lower())
        self.assertEqual((ADAPTER / 'connect.md').read_bytes(), canonical)
        self.assertIn(b'gh release verify-asset', canonical)
        self.assertIn(b'gh release download', canonical)

    def test_stale_output_is_never_replaced(self):
        web = self.prepared_web()
        result = self.stage(web)
        self.assertEqual(result.returncode, 0, result.stderr)
        snapshot = {p: p.read_bytes() for p in web.rglob('*') if p.is_file()}
        for path in (web / 'connect.md', web / 'downloads' / TAG / ZIPAPP):
            path.write_bytes(b'stale')
            snapshot[path] = b'stale'
        for expected_error in ('already has connect.md', 'File exists'):
            failed = self.stage(web)
            self.assertEqual(failed.returncode, 2)
            self.assertIn(expected_error, failed.stderr)
            self.assertEqual(failed.stdout, '')
            self.assertEqual({p: p.read_bytes() for p in web.rglob('*') if p.is_file()}, snapshot)
            if web / 'connect.md' in snapshot:
                (web / 'connect.md').unlink()
                del snapshot[web / 'connect.md']

    def test_refuse_origin_mixups_bad_origin_and_unqualified_manifest(self):
        self.reject('manifest does not match', site=INTEGRATION, integration=SITE)
        self.reject('separate HTTPS origin', integration=SITE)
        self.reject('manifest does not match', integration='https://different.example.test')
        for site in ('http://example.test', SITE + '/', SITE + ':443', 'https://person@example.test', SITE + '?'):
            self.reject('canonical HTTPS origin', site=site)
        self.replace_manifest(hermes_contract={})
        self.reject('manifest does not match')

    def test_refuse_unexpected_candidate_files_and_symlink(self):
        extra = self.candidate / 'extra.bin'
        extra.write_bytes(b'unexpected')
        self.reject('exactly the three')
        extra.unlink()
        path = self.candidate / ZIPAPP
        path.rename(self.directory / ZIPAPP)
        path.symlink_to(self.directory / ZIPAPP)
        self.reject('Too many levels of symbolic links')

    def test_refuse_changed_embedded_manifest_unreviewed_bootstrap_and_extra_members(self):
        path = self.candidate / ZIPAPP
        entries = archive_entries(path)
        write_archive(path, {**entries, 'manifest.json': b'{}'})
        self.reject('reviewed bytes: manifest.json')
        # This would leave a marker if the stage command executed the payload.
        marker = self.directory / 'unexpected-execution'
        body = f'from pathlib import Path\nPath({str(marker)!r}).touch()\n'.encode()
        write_archive(path, {**entries, '__main__.py': body})
        self.reject('reviewed bytes: __main__.py')
        self.assertFalse(marker.exists())
        write_archive(path, {**entries, 'extra.py': body})
        self.reject('Unexpected connector zipapp contents')

    def test_refuse_wrong_wheel_digest_record_source_and_version(self):
        wheel = self.candidate / WHEEL
        entries = archive_entries(wheel)
        write_archive(wheel, {**entries, f'{METADATA}/RECORD': b''})
        self.reject('manifest does not match')
        self.replace_manifest(wheel_sha256=digest(wheel.read_bytes()))
        self.reject('Incomplete wheel RECORD')
        make_wheel(wheel, {'rothcold_agent/adapter.py': b'# not checked-in source\n'})
        self.replace_manifest(wheel_sha256=digest(wheel.read_bytes()))
        self.reject('does not match reviewed source: adapter.py')
        make_wheel(wheel, {f'{METADATA}/METADATA': b'Name: hermes-rothcold-agent\nVersion: 9.9.9\n'})
        self.replace_manifest(wheel_sha256=digest(wheel.read_bytes()))
        self.reject('Wheel metadata does not match')


if __name__ == '__main__':
    unittest.main()
