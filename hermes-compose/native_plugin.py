"""Install or verify the reviewed Git plugin in this Compose project's volume."""

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

PROFILE = Path('/opt/data')
NAME = 'rothcold_agent'
REVISION = 'fca9299d1b8fd1518e04dfe6a85944aa69fffdb9'
BUNDLE = Path('/opt/rothcold/plugin.bundle')
SOURCE = PROFILE / 'rothcold-sources' / f'{REVISION}.git'
PLUGIN = PROFILE / 'plugins' / NAME
HERMES = '/opt/hermes/bin/hermes'


def check_checkout():
    metadata = PLUGIN.parent / '.install-metadata.json'
    if not (PLUGIN / '.git').is_dir() or not metadata.is_file() or PLUGIN.is_symlink():
        raise SystemExit('No native installation. Run ./gateway PROJECT install on a fresh test project.')
    try:
        record = json.loads(metadata.read_bytes()).get(NAME, {})
    except (OSError, ValueError, AttributeError) as exc:
        raise SystemExit('Cannot read the native plugin install record. No changes made.') from exc
    if not (record.get('source') == SOURCE.as_uri() and record.get('revision') == REVISION
            and record.get('pinned') is True):
        raise SystemExit('Different plugin source or pin. Nothing was replaced; use a fresh test project.')
    if subprocess.check_output(['git', '-C', PLUGIN, 'rev-parse', 'HEAD'], text=True).strip() != REVISION:
        raise SystemExit('The installed plugin checkout does not match the approved commit.')
    if subprocess.run(['git', '-C', PLUGIN, 'diff', '--quiet', REVISION, '--'], check=False).returncode:
        raise SystemExit('Installed plugin files differ from the approved commit. Nothing was replaced.')


def enabled():
    try:
        rows = json.loads(subprocess.check_output([HERMES, 'plugins', 'list', '--user', '--enabled', '--json']))
    except (ValueError, subprocess.CalledProcessError) as exc:
        raise SystemExit('Cannot confirm plugin enablement with hermes plugins list.') from exc
    return any(row['name'] == NAME and row['status'] == 'enabled' for row in rows)


def require_enabled():
    check_checkout()
    if not enabled():
        raise SystemExit('Plugin is not enabled. Review the Hermes output before running ./gateway PROJECT install --enable.')


def install(enable):
    if os.getuid() == 0 or Path(os.environ.get('HERMES_HOME', '/')) != PROFILE:
        raise SystemExit('Use the unprivileged Compose test profile.')
    if PLUGIN.exists() or PLUGIN.is_symlink():
        check_checkout()
        if not enabled() and enable:
            subprocess.run([HERMES, 'plugins', 'enable', NAME], check=True)
    else:
        if not enable and not sys.stdin.isatty():
            raise SystemExit('Use an interactive terminal or explicitly request install --enable.')
        config = PROFILE / 'config.yaml'
        template = Path('/opt/rothcold/config.yaml').read_bytes()
        if config.is_symlink() or config.read_bytes() not in (template, Path('/opt/hermes/cli-config.yaml.example').read_bytes()):
            raise SystemExit('Existing profile configuration was not replaced. Use a new Compose project name.')
        advertised = subprocess.check_output(['git', 'bundle', 'list-heads', BUNDLE, 'HEAD'], text=True).split()
        if advertised != [REVISION, 'HEAD']:
            raise SystemExit('Bundle HEAD does not match the approved plugin commit. No plugin installed.')
        if not SOURCE.exists():
            SOURCE.parent.mkdir(mode=0o700, exist_ok=True)
            subprocess.run(['git', 'clone', '--bare', BUNDLE, SOURCE], check=True)
        if subprocess.check_output(['git', '-C', SOURCE, 'rev-parse', 'HEAD'], text=True).strip() != REVISION:
            raise SystemExit('Plugin source is not at the approved commit; refusing installation.')
        config.write_bytes(template)  # Seed Gateway settings; only Hermes enables the plugin.
        args = ['--enable'] if enable else []
        subprocess.run([HERMES, 'plugins', 'install', SOURCE.as_uri(), '--ref', REVISION, *args], check=True)
    require_enabled()
    print(f'{NAME} enabled at {REVISION}. No Gateway was started.')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--check', action='store_true', help='verify without installing or enabling')
    mode.add_argument('--enable', action='store_true', help='explicitly enable the verified plugin without the enable prompt')
    args = parser.parse_args()
    if args.check:
        require_enabled()
    else:
        install(args.enable)
