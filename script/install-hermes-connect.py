"""Entrypoint embedded in a separately attested Rothcold Hermes release zipapp."""

import asyncio
import hashlib
import json
import os
import re
import select
import shutil
import socket
import stat
import subprocess
import sys
import tempfile
from contextlib import suppress
from pathlib import Path
from zipfile import BadZipFile, ZipFile

from hermes_connect_contract import (
    HERMES_CONTRACT,
    PUBLISHER,
    RELEASE_TAG,
    RELEASE_WHEEL,
)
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
        raise SetupRefused('Use the existing user-owned Hermes profile, not a shared writable directory.')


def process_ancestors():
    pid = os.getpid()
    while pid > 1:
        proc = Path('/proc') / str(pid)
        yield proc
        # /proc stat places the parent after the closing parenthesis of the process name.
        stat_line = (proc / 'stat').read_text()
        pid = int(stat_line.rsplit(')', 1)[-1].split()[1])


def native_chat_ancestor(home):
    """An import can set _HERMES_GATEWAY in CLI chat; trust its actual local launcher, not that marker."""
    launcher = Path(sys.executable).parent / 'hermes'
    matched = False
    try:
        for proc in process_ancestors():
            if proc.stat().st_uid != os.getuid():
                break
            with (proc / 'cmdline').open('rb') as stream:
                argv = stream.read(65536).split(b'\0')
            if len(argv) < 3 or not argv[1] or not os.path.samefile(proc / 'exe', sys.executable):
                continue
            invoked = Path(os.fsdecode(argv[1]))
            if not invoked.is_absolute():
                invoked = proc / 'cwd' / invoked
            if invoked.resolve() != launcher.resolve():
                continue
            # A nested local chat under a Gateway does not acquire installer permission.
            if argv[2] == b'gateway':
                return False
            if argv[2] == b'chat':
                with (proc / 'environ').open('rb') as stream:
                    entries = stream.read(1024 * 1024).split(b'\0')
                launch_home = next((entry[12:] for entry in entries if entry.startswith(b'HERMES_HOME=')), b'')
                if launch_home and Path(os.fsdecode(launch_home)).resolve(strict=True) == home.resolve(strict=True):
                    matched = True
    except (OSError, ValueError, IndexError):
        return False
    return matched


def authorize_local_context(home):
    """Hermes exports these context guards to the local execution tool, not as grant authority."""
    from hermes_constants import profile_name_for_home

    env = os.environ
    if any(env.get(key) for key in (
        'HERMES_DELEGATED_CHILD_CONTEXT', 'HERMES_KANBAN_TASK', 'HERMES_CRON_SESSION',
        'HERMES_SESSION_PARENT_CHAT_ID', 'HERMES_SESSION_THREAD_ID',
    )):
        raise SetupRefused('Rothcold setup is not allowed in delegated, background, or nested sessions.')
    if (env.get('HERMES_SESSION_PLATFORM') not in (None, '', 'cli', 'local')
            or (env.get('_HERMES_GATEWAY') and not native_chat_ancestor(home))):
        raise SetupRefused('Use the current profile’s authorized local Hermes installer outside the Gateway.')
    from gateway.control_socket import identify_gateway
    identity = identify_gateway(home, timeout=2)
    if identity and type(identity.get('pid')) is int and gateway_is_ancestor(identity['pid']):
        raise SetupRefused('Use the current profile’s authorized local Hermes installer outside the Gateway.')
    profile = env.get('HERMES_SESSION_PROFILE')
    if profile and profile != profile_name_for_home(home):
        raise SetupRefused('The session and current Hermes profile do not match.')


def release_manifest(bootstrap):
    try:
        with ZipFile(bootstrap) as archive:
            if archive.getinfo('manifest.json').file_size > 8192:
                raise ValueError
            manifest = json.loads(archive.read('manifest.json'))
    except (BadZipFile, OSError, KeyError, ValueError, RecursionError):
        raise SetupRefused('Rothcold Hermes release manifest is missing or invalid.') from None
    if not isinstance(manifest, dict) or set(manifest) != {
        'version', 'publisher', 'release', 'wheel', 'wheel_sha256', 'site_origin', 'integration_origin',
        'hermes_contract',
    }:
        raise SetupRefused('Rothcold Hermes release manifest is missing or invalid.')
    if (type(manifest['version']) is not int or manifest['version'] != 1 or manifest['publisher'] != PUBLISHER
            or manifest['release'] != RELEASE_TAG or manifest['wheel'] != RELEASE_WHEEL
            or manifest['hermes_contract'] != HERMES_CONTRACT):
        raise SetupRefused('Rothcold Hermes release identity does not match.')
    if (not isinstance(manifest['wheel_sha256'], str) or not re.fullmatch(r'[0-9a-f]{64}', manifest['wheel_sha256'])
            or not all(isinstance(manifest[key], str) and len(manifest[key]) <= 512
                       for key in ('site_origin', 'integration_origin'))):
        raise SetupRefused('Rothcold Hermes release manifest is missing or invalid.')
    return manifest


def load_release(wheel):
    if not sys.flags.isolated or not os.environ.get('HERMES_HOME'):
        raise SetupRefused('Use the current Hermes profile’s native local installer with Python isolated mode.')
    if sys.platform != 'linux' or sys.version_info[:2] != (3, 14):
        raise SetupRefused('Use the qualified native Linux Hermes Python 3.14 environment.')
    manifest = release_manifest(sys.argv[0])
    hermes_source = Path(sys.executable).parent.parent.parent
    for path, expected in HERMES_CONTRACT.items():
        source = hermes_source / path
        if not source.is_file() or hashlib.sha256(source.read_bytes()).hexdigest() != expected:
            raise SetupRefused('This release does not support the current Hermes installation.')
    sys.path.insert(0, str(hermes_source))
    from hermes_cli.config import is_managed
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

    site = _https_origin(manifest['site_origin'])
    integration = _https_origin(manifest['integration_origin'])
    if site == integration:
        raise SetupRefused('Rothcold site and connector origins must be separate.')
    return home, files, PairStore(home), site, integration, has_manual_config


def gateway_is_ancestor(pid):
    """Reject a terminal child of the live gateway even if it lost a Hermes env marker."""
    try:
        return any(proc.name == str(pid) for proc in process_ancestors())
    except (OSError, ValueError, IndexError):
        return True


def gateway_target(home):
    from gateway.control_socket import identify_gateway, launch_supervisor
    from hermes_cli.config import read_raw_config

    gateway = read_raw_config().get('gateway') or {}
    if gateway.get('multiplex_profiles') is not False:
        return None
    identity = identify_gateway(home, timeout=2)
    if (not identity or identity.get('hermes_home') != str(home) or identity.get('state') != 'ready'
            or not identity.get('instance_id') or len(identity.get('served_profiles') or []) > 1
            or launch_supervisor(identity) not in ('systemd', 'external')
            or type(identity.get('pid')) is not int or gateway_is_ancestor(identity['pid'])):
        return None
    return identity['instance_id']


async def handoff(wheel, expected_instance, ready_fd):
    home, _, store, _, _, _ = load_release(wheel)
    from gateway.control_socket import pause_gateway_for_update, query_gateway_control

    if gateway_target(home) != expected_instance:
        return
    # The invoking bootstrap stays alive until we independently verified its real ancestry.
    os.write(ready_fd, b'1')
    os.close(ready_fd)
    with store.locked('handoff'):
        # Approval requires the human to have received and opened the public link. No pause is
        # requested before it, and Hermes waits for all foreground/background work to go idle.
        if await store.next_connection(handoff=True) is None:
            return
        # Honor the same no-live-work guard as the native CLI. The native non-forced
        # transition also protects against new work arriving after this observation.
        for _ in range(600):
            if gateway_target(home) != expected_instance:
                return
            work = query_gateway_control(home, 'active-work', timeout=2)
            if work and work.get('active_agents') == 0 and work.get('active_work') == []:
                pause_gateway_for_update(home, force=False, timeout=5)
                return
            await asyncio.sleep(1)


def install(wheel):
    home, files, store, site, integration, has_manual_config = load_release(wheel)
    from agent.secret_scope import (
        build_profile_secret_scope,
        reset_secret_scope,
        set_secret_scope,
    )
    from hermes_cli.config import read_raw_config, save_config

    scope = set_secret_scope(build_profile_secret_scope(home), profile_home=str(home))
    try:
        if has_manual_config():
            raise SetupRefused('This Hermes profile already uses manual Rothcold configuration; it was not changed.')
    finally:
        reset_secret_scope(scope)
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
    host = safe_label(socket.gethostname())
    url, code = asyncio.run(store.begin('Hermes · ' + host))
    target = gateway_target(home) if code is not None else None
    return url, code, target


def safe_label(name):
    return ''.join(ch for ch in name if ch.isascii() and (ch.isalnum() or ch in '-.'))[:45] or 'Local profile'


def start_handoff(target):
    ready, notification = os.pipe()
    try:
        try:
            worker = subprocess.Popen([sys.executable, '-I', str(Path(sys.argv[0]).absolute()), '--handoff',
                                       str(Path(sys.argv[1]).absolute()), target, str(notification)],
                                      stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                      pass_fds=(notification,), start_new_session=True)
        finally:
            os.close(notification)
        if not select.select([ready], [], [], 10)[0] or os.read(ready, 1) != b'1':
            worker.terminate()
    finally:
        os.close(ready)


def main():
    if len(sys.argv) == 5 and sys.argv[1] == '--handoff':
        try:
            asyncio.run(handoff(Path(sys.argv[2]), sys.argv[3], int(sys.argv[4])))
        except (OSError, SetupRefused, TypeError, ValueError):
            return 1
        return 0
    if len(sys.argv) != 2:
        print('Usage: <Hermes Python> rothcold-hermes-connect.pyz <verified adapter wheel>', file=sys.stderr)
        return 2
    try:
        url, code, target = install(Path(sys.argv[1]))
    except SetupRefused as error:
        print(error, file=sys.stderr)
        return 1
    except Exception:  # noqa: BLE001 - redaction boundary for a program invoked by an agent tool
        # Do not print network/library exceptions or private files to tools, logs or the model.
        print('Rothcold setup could not complete; check local permissions and verified HTTPS availability.',
              file=sys.stderr)
        return 1
    if code is None:
        print(f'Existing setup: {url}')
    else:
        print(url)
        print(code, flush=True)
    if target:
        with suppress(OSError):  # Otherwise pending resumes on the next same-profile Gateway start.
            start_handoff(target)
    return 0


if __name__ == '__main__':
    sys.exit(main())
