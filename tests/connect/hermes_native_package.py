"""Run from the existing disposable Hermes/PM fixture, never an operator profile."""

import hashlib
import json
import os
import subprocess
import sys
from zipfile import ZipFile

from hermes_connect import (
    CORE,
    PROFILE,
    SITE,
    SOURCE,
    TMP,
    promote_candidate,
    run_installer,
    seed_pinned_pm_cache,
)


def main():
    seed_pinned_pm_cache()
    wheel, = TMP.glob('*.whl')
    bundle = TMP / 'rothcold_agent.bundle'
    build = [str(SOURCE / 'script/build-hermes-plugin'), str(wheel), str(bundle)]
    # A rewritten wheel can have a valid RECORD and still not match the reviewed adapter.
    from hermes_connect_web_stage import make_wheel

    tampered = TMP / 'tampered'
    tampered.mkdir()
    make_wheel(tampered / wheel.name, {'rothcold_agent/adapter.py': b'# not the reviewed module\n'})
    rejected = subprocess.run([build[0], tampered / wheel.name, bundle], check=False, capture_output=True, timeout=10)
    assert rejected.returncode and b'differs from reviewed source' in rejected.stderr and not bundle.exists()
    revision = subprocess.check_output(build, text=True).strip()
    before = hashlib.sha256(bundle.read_bytes()).digest()
    assert subprocess.check_output(build, text=True).strip() == revision
    assert hashlib.sha256(bundle.read_bytes()).digest() == before
    # The hydrated download and the builder's ready-to-clone source are interchangeable.
    hydrated = TMP / 'rothcold_agent.git'
    subprocess.run(['git', 'clone', '--bare', str(bundle), str(hydrated)], check=True, capture_output=True)
    for repo in (hydrated, TMP / f'rothcold_agent-{revision}.git'):
        assert subprocess.check_output(['git', '-C', str(repo), 'rev-parse', 'HEAD'], text=True).strip() == revision
    source = hydrated.as_uri()
    command = [str(CORE / 'venv/bin/hermes'), 'plugins', 'install', source, '--ref']
    target = PROFILE / 'plugins/rothcold_agent'
    refused = subprocess.run([*command, 'not-a-commit'], capture_output=True, check=False, timeout=30)
    assert refused.returncode and not target.exists()
    code, output, error = run_installer([*command, revision], os.environ.copy(), b'y\n')
    assert code == 0 and "Enable 'rothcold_agent' now?" in output, (output, error)
    meta = json.loads((target.parent / '.install-metadata.json').read_bytes())['rothcold_agent']
    assert meta['source'] == source and meta['pinned'] and meta['revision'] == revision
    assert subprocess.check_output(['git', '-C', str(target), 'rev-parse', 'HEAD'], text=True).strip() == revision
    with ZipFile(wheel) as archive:
        files = {n.split('/')[1]: archive.read(n) for n in archive.namelist() if n.startswith('rothcold_agent/') and not n.endswith('/')}
        files['LICENSE'] = archive.read(next(n for n in archive.namelist() if n.endswith('/licenses/LICENSE')))
    installed = {p.name for p in target.iterdir()} - {'.git', '__pycache__'}
    assert installed == set(files), sorted(installed ^ set(files))
    assert all((target / name).read_bytes() == data for name, data in files.items())
    assert not (PROFILE / 'rothcold-connect').exists()
    print('Native CLI installed all verified plugin bytes and recorded the exact source and commit.', flush=True)
    from hermes_cli import plugins_cmd
    from pm.workspace import enabled_plugin_dirs

    assert 'rothcold_agent' in plugins_cmd._get_enabled_set() and target in enabled_plugin_dirs(), output
    print('Native PM enabled the plugin after interactive operator consent. Pairing was not started.')

    # A separately verified Hosted bootstrap must recognize this exact installed tree,
    # not replace it or obtain a grant. Its original profile authority checks still apply.
    integration = 'https://connector.example.test:9443'
    bootstrap, artifact = promote_candidate(integration)
    receipt = (target.parent / '.install-metadata.json').read_bytes()
    code, output, error = run_installer([sys.executable, '-I', str(bootstrap), str(artifact)], os.environ.copy(), b'')
    assert code == 0 and 'current profile provisioned' in output and "Enable 'rothcold_agent'" not in output, (output, error)
    assert (target.parent / '.install-metadata.json').read_bytes() == receipt
    settings = PROFILE / 'rothcold-connect'
    assert json.loads((settings / 'release.json').read_bytes()) == {'site_origin': SITE, 'integration_origin': integration}
    assert not (settings / 'state.json').exists()
    print('Verified separate Hosted provisioning without reinstalling, pairing or changing the Git pin.')


if __name__ == '__main__':
    main()
