"""Entrypoint embedded in a separately attested Rothcold Hermes release zipapp."""

import asyncio
import hashlib
import json
import os
import shutil
import socket
import stat
import sys
import tempfile
from pathlib import Path
from zipfile import ZipFile

from stage_wheel import PACKAGE, wheel_files


class SetupRefused(Exception):
    pass


def stage_plugin(files, home):
    plugins = home / 'plugins'
    plugins.mkdir(mode=0o700, exist_ok=True)
    check_dir(plugins)
    target = plugins / PACKAGE
    if target.exists() or target.is_symlink():
        check_dir(target)
        installed = {p.name for p in target.iterdir()} - {'__pycache__'}
        if installed == files.keys() and all(
            not (target / name).is_symlink() and (target / name).is_file()
            and (target / name).read_bytes() == body for name, body in files.items()
        ):
            return
        raise SetupRefused('A different Rothcold adapter is already installed; nothing was replaced.')
    temp = Path(tempfile.mkdtemp(prefix='.rothcold-install-', dir=plugins))
    try:
        for name, body in files.items():
            (temp / name).write_bytes(body)
        temp.rename(target)
    finally:
        if temp.exists():
            shutil.rmtree(temp)


def check_dir(path):
    info = path.lstat()
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o022:
        raise SetupRefused('Use the existing, private, user-owned Hermes profile.')


def authorize_local_context(home):
    """Hermes exports these context guards to the local execution tool, not as grant authority."""
    from hermes_constants import profile_name_for_home

    env = os.environ
    if any(env.get(key) for key in (
        'HERMES_DELEGATED_CHILD_CONTEXT', 'HERMES_KANBAN_TASK', 'HERMES_CRON_SESSION',
        'HERMES_SESSION_PARENT_CHAT_ID', 'HERMES_SESSION_THREAD_ID',
    )):
        raise SetupRefused('Rothcold setup is not allowed in delegated, background, or nested sessions.')
    if env.get('HERMES_SESSION_PLATFORM') not in (None, '', 'cli', 'local'):
        actor = env.get('HERMES_SESSION_ACTOR_ID')
        if env.get('HERMES_SESSION_CHAT_TYPE') != 'dm' or not actor or actor != env.get('HERMES_SESSION_USER_ID'):
            raise SetupRefused('Rothcold setup requires the current user’s private Hermes session.')
    profile = env.get('HERMES_SESSION_PROFILE')
    if profile and profile != profile_name_for_home(home):
        raise SetupRefused('The session and current Hermes profile do not match.')


def install(wheel):
    if not sys.flags.isolated or not os.environ.get('HERMES_HOME'):
        raise SetupRefused('Use the current Hermes profile’s native local installer with Python isolated mode.')
    with ZipFile(sys.argv[0]) as archive:
        manifest = json.loads(archive.read('manifest.json'))
    if (manifest['version'] != 1 or manifest['publisher'] != 'github.com/rothcold/rothcold-agent'
            or manifest['release'] != 'hermes-connect-v0.3.0'):
        raise SetupRefused('Rothcold Hermes release identity does not match.')
    hermes_source = Path(sys.executable).parent.parent.parent
    for path, expected in manifest['hermes_contract'].items():
        source = hermes_source / path
        if not source.is_file() or hashlib.sha256(source.read_bytes()).hexdigest() != expected:
            raise SetupRefused('This release does not support the current Hermes installation.')
    sys.path.insert(0, str(hermes_source))
    from agent.secret_scope import (
        build_profile_secret_scope,
        reset_secret_scope,
        set_secret_scope,
    )
    from hermes_cli.config import is_managed, read_raw_config, save_config
    from hermes_constants import get_hermes_home
    if wheel.name != manifest['wheel'] or wheel.stat().st_size > 1024 * 1024:
        raise SetupRefused('Rothcold adapter release artifact does not match.')
    data = wheel.read_bytes()
    if hashlib.sha256(data).hexdigest() != manifest['wheel_sha256']:
        raise SetupRefused('Rothcold adapter release digest did not verify.')
    files = wheel_files(wheel, data)
    if is_managed():
        raise SetupRefused('This Hermes installation does not permit profile-local setup.')
    home = get_hermes_home()
    check_dir(home)
    authorize_local_context(home)

    # Import verified wheel code without enabling any profile plugin beforehand.
    with tempfile.TemporaryDirectory() as directory:
        package = Path(directory) / PACKAGE
        package.mkdir()
        for name, body in files.items():
            (package / name).write_bytes(body)
        sys.path.insert(0, directory)
        from rothcold_agent.integration import _https_origin
        from rothcold_agent.pairing import PairStore, has_manual_config
        sys.path.remove(directory)

    scope = set_secret_scope(build_profile_secret_scope(home), profile_home=str(home))
    try:
        if has_manual_config():
            raise SetupRefused('This Hermes profile already uses manual Rothcold configuration; it was not changed.')
    finally:
        reset_secret_scope(scope)
    store = PairStore(home)
    site = _https_origin(manifest['site_origin'])
    integration = _https_origin(manifest['integration_origin'])
    if site == integration:
        raise SetupRefused('Rothcold site and connector origins must be separate.')
    stage_plugin(files, home)
    store.provision(site, integration)
    selection = read_raw_config().get('plugins') or {}
    enabled = list(selection.get('enabled') or [])
    disabled = list(selection.get('disabled') or [])
    if PACKAGE not in enabled or PACKAGE in disabled:
        # The verified wheel has no install-time actions. Use Hermes' atomic profile
        # config writer instead of its dependency installer; the interpreter already
        # imported the exact adapter and its local runtime dependencies above.
        save_config({'plugins': {'enabled': [*dict.fromkeys([*enabled, PACKAGE])],
                                 'disabled': [name for name in disabled if name != PACKAGE]}},
                    merge_existing=True)
        if PACKAGE not in (read_raw_config().get('plugins') or {}).get('enabled', []):
            raise SetupRefused('Hermes refused to enable the verified adapter in this profile.')
    host = re_safe_label(socket.gethostname())
    return asyncio.run(store.begin('Hermes · ' + host))


def re_safe_label(name):
    return ''.join(ch for ch in name if ch.isascii() and (ch.isalnum() or ch in '-.'))[:45] or 'Local profile'


def main():
    if len(sys.argv) != 2:
        print('Usage: <Hermes Python> rothcold-hermes-connect.pyz <verified adapter wheel>', file=sys.stderr)
        return 2
    try:
        url, code = install(Path(sys.argv[1]))
    except SetupRefused as error:
        print(error, file=sys.stderr)
        return 1
    except Exception:
        # Do not print network/library exceptions or private files to tools, logs or the model.
        print('Rothcold setup could not complete; check local permissions and verified HTTPS availability.',
              file=sys.stderr)
        return 1
    if code is None:
        print(f'Existing setup: {url}')
    else:
        print(url)
        print(code)
    return 0


if __name__ == '__main__':
    sys.exit(main())
