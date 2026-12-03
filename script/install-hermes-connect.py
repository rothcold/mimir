"""Entrypoint embedded in a separately attested Rothcold Hermes release zipapp."""

import asyncio
import hashlib
import json
import os
import re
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


def verified_plugin_tree(target, files):
    check_dir(target)
    # A byte-matching, manually staged directory is not a native checkout.
    if not (target / '.git').is_dir():
        return False
    for entry in target.iterdir():
        if entry.name in {'.git', '__pycache__'}:
            check_dir(entry)
        elif (entry.name not in files or entry.is_symlink() or not entry.is_file()
              or entry.read_bytes() != files[entry.name]):
            return False
    return all((target / name).is_file() for name in files)


def local_git_source(directory, files, git):
    # Seed git from the wheel bytes alone; only the seed commands ignore local Git config.
    # The actual Hermes install still uses the operator's normal native Git policy.
    source = directory / PACKAGE
    source.mkdir()
    env = {
        'PATH': os.defpath, 'HOME': str(directory), 'GIT_CONFIG_NOSYSTEM': '1',
        'GIT_CONFIG_GLOBAL': os.devnull, 'GIT_ATTR_NOSYSTEM': '1',
        'GIT_AUTHOR_NAME': 'Rothcold verified wheel', 'GIT_AUTHOR_EMAIL': 'wheel@rothcold.invalid',
        'GIT_COMMITTER_NAME': 'Rothcold verified wheel', 'GIT_COMMITTER_EMAIL': 'wheel@rothcold.invalid',
        'GIT_AUTHOR_DATE': '2000-01-01T00:00:00Z', 'GIT_COMMITTER_DATE': '2000-01-01T00:00:00Z',
    }

    def run(*args):
        return subprocess.run([git, *args], cwd=source, env=env, stdin=subprocess.DEVNULL,
                              capture_output=True, text=True, check=True, timeout=10).stdout.strip()

    run('init', '--quiet', '--template=', '--object-format=sha1')
    for name, body in files.items():
        (source / name).write_bytes(body)
    run('add', '--', *sorted(files))
    run('commit', '--quiet', '-m', 'Verified Rothcold adapter wheel')
    return source.as_uri(), run('rev-parse', 'HEAD')


def plugin_is_enabled(target):
    from hermes_cli import plugins_cmd
    from pm.workspace import enabled_plugin_dirs

    return (PACKAGE in plugins_cmd._get_enabled_set() and PACKAGE not in plugins_cmd._get_disabled_set()
            and target.resolve() in enabled_plugin_dirs())


def install_native_plugin(target, files):
    from hermes_cli import plugins_cmd
    from hermes_cli.plugins_cmd_remove import _remove_plugin_core
    from hermes_cli.runtime_state import runtime_lock
    from pm.paths import repo_root

    git = plugins_cmd._resolve_git_executable()
    if not git:
        raise SetupRefused('Hermes needs Git to install the verified adapter.')
    with tempfile.TemporaryDirectory(prefix='rothcold-verified-wheel-') as directory:
        source, revision = local_git_source(Path(directory), files, git)
        record = {'source': source, 'revision': revision, 'pinned': True}
        try:
            # Neither enablement nor dependency/capability consent is supplied by this bootstrap.
            plugins_cmd.cmd_install(source, ref=revision)
        except SystemExit:
            raise SetupRefused('Hermes did not install the verified adapter.') from None
        finally:
            # Hermes may publish the checkout before asking whether to enable. Undo only
            # this run's exact disabled checkout (never remove an existing plugin or rewrite config).
            with runtime_lock(repo_root(), timeout=None) as held:
                if (held and plugins_cmd._read_install_metadata().get(PACKAGE) == record and target.exists()
                        and verified_plugin_tree(target, files) and PACKAGE not in plugins_cmd._get_enabled_set()):
                    _remove_plugin_core(target)
        if not target.exists() or not verified_plugin_tree(target, files) or not plugin_is_enabled(target):
            raise SetupRefused('Hermes did not enable the verified adapter; pairing was not started.')


def enable_verified_plugin(home, files):
    from hermes_cli import plugins_cmd
    from hermes_cli.plugins_auto_update import plugin_update_lock

    if not plugins_cmd._is_tty():
        raise SetupRefused('Run the verified installer from the operator’s interactive local terminal.')
    plugins = home / 'plugins'
    if plugins.exists() or plugins.is_symlink():
        check_dir(plugins)
    target = plugins / PACKAGE
    with plugin_update_lock(target):
        entry = plugins_cmd._find_plugin_entry(PACKAGE)
        if target.exists() or target.is_symlink():
            if entry is None or entry[4] != target or entry[5] != PACKAGE or not verified_plugin_tree(target, files):
                raise SetupRefused('A different Rothcold adapter is already installed; nothing was replaced.')
            if not plugin_is_enabled(target):
                raise SetupRefused('Hermes has not enabled the verified adapter in this profile.')
            plugins_cmd._refuse_recalled_entry(entry)
            return
        selection = plugins_cmd._get_enabled_set() | plugins_cmd._get_disabled_set()
        if entry is not None or PACKAGE in selection or PACKAGE in plugins_cmd._read_install_metadata():
            raise SetupRefused('An existing Hermes plugin or selection conflicts with the verified adapter.')
        install_native_plugin(target, files)


def check_dir(path):
    info = path.lstat()
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o022:
        raise SetupRefused('Use the existing user-owned Hermes profile, not a shared writable directory.')


def authorize_local_context(home):
    """Hermes exports these context guards to the local execution tool, not as grant authority."""
    from gateway.control_socket import identify_gateway
    from hermes_constants import profile_name_for_home

    env = os.environ
    if any(env.get(key) for key in (
        'HERMES_DELEGATED_CHILD_CONTEXT', 'HERMES_KANBAN_TASK', 'HERMES_CRON_SESSION',
        'HERMES_SESSION_PARENT_CHAT_ID', 'HERMES_SESSION_THREAD_ID',
    )):
        raise SetupRefused('Rothcold setup is not allowed in delegated, background, or nested sessions.')
    if env.get('HERMES_SESSION_PLATFORM') not in (None, '', 'cli', 'local') or env.get('_HERMES_GATEWAY'):
        raise SetupRefused('Use the current profile’s authorized local Hermes installer outside the Gateway.')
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
    ancestor = os.getpid()
    while ancestor > 1:
        if ancestor == pid:
            return True
        try:
            # /proc stat places the parent after the closing parenthesis of the process name.
            stat_line = (Path('/proc') / str(ancestor) / 'stat').read_text()
            ancestor = int(stat_line.rsplit(')', 1)[-1].split()[1])
        except (OSError, ValueError, IndexError):
            return True
    return False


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


async def handoff(wheel, expected_instance):
    home, _, store, _, _, _ = load_release(wheel)
    from gateway.control_socket import pause_gateway_for_update, query_gateway_control

    if gateway_target(home) != expected_instance:
        return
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

    scope = set_secret_scope(build_profile_secret_scope(home), profile_home=str(home))
    try:
        if has_manual_config():
            raise SetupRefused('This Hermes profile already uses manual Rothcold configuration; it was not changed.')
    finally:
        reset_secret_scope(scope)
    with suppress(FileNotFoundError):
        if store.origins() != (site, integration):
            raise SetupRefused('This Hermes profile already has a different Rothcold setup; it was not changed.')
    enable_verified_plugin(home, files)
    store.provision(site, integration)
    host = safe_label(socket.gethostname())
    url, code = asyncio.run(store.begin('Hermes · ' + host))
    target = gateway_target(home) if code is not None else None
    return url, code, target


def safe_label(name):
    return ''.join(ch for ch in name if ch.isascii() and (ch.isalnum() or ch in '-.'))[:45] or 'Local profile'


def main():
    if len(sys.argv) == 4 and sys.argv[1] == '--handoff':
        try:
            asyncio.run(handoff(Path(sys.argv[2]), sys.argv[3]))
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
        # This outlives the terminal action without holding its stdout/stderr (or the original turn).
        # Arguments are local artifact paths and the Gateway instance ID, never a pairing secret.
        with suppress(OSError):  # Otherwise pending resumes on the next same-profile Gateway start.
            subprocess.Popen([sys.executable, '-I', str(Path(sys.argv[0]).absolute()), '--handoff',
                              str(Path(sys.argv[1]).absolute()), target], stdin=subprocess.DEVNULL,
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
    return 0


if __name__ == '__main__':
    sys.exit(main())
