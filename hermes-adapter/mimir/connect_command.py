"""Native local-session command for starting first-party Hermes pairing."""

import asyncio
import socket
from pathlib import Path

from hermes_constants import get_hermes_home

from . import multi_agent
from .pairing import PairStartLimited, PairStore, has_manual_config

# Official Mimir Hosted authorities; the local owner asks for them by sending /mimir-connect.
SITE = 'https://mimir.rothcold.me'
CONNECTOR = 'https://mimir-connect.rothcold.me'


def _instance_name():
    host = ''.join(char for char in socket.gethostname() if char.isascii() and (char.isalnum() or char in '-.'))[:45]
    return 'Hermes · ' + (host or 'Local profile')


def _authorized_local_source(source, session_id, session_key):
    """Require Hermes' bound live LOCAL owner route; CLI fallback arguments are not authority."""
    from gateway.config import Platform
    from gateway.owner_identity import host_owner_subject
    from gateway.plugin_messages import bound_route
    from gateway.run_api import _ACTIVE_RUNNER
    from gateway.session_context import _bound_session_value, bound_session_key
    from gateway.session_policy import policy_for_source
    from gateway.session_setting_commands import local_authority_live

    if source is None or source is not bound_route() or source.platform != Platform.LOCAL:
        return False
    if (source.chat_type != 'dm' or source.thread_id or source.parent_chat_id or source.scope_id
            or source.profile_route_rejected or source.chat_id != session_id or not session_key
            or bound_session_key() != session_key):
        return False
    expected = {
        'HERMES_SESSION_PLATFORM': Platform.LOCAL.value,
        'HERMES_SESSION_KEY': session_key,
        'HERMES_SESSION_ID': session_id,
        'HERMES_SESSION_PROFILE': source.profile or '',
        'HERMES_SESSION_USER_ID': source.user_id or '',
        'HERMES_SESSION_THREAD_ID': '',
        'HERMES_SESSION_PARENT_CHAT_ID': '',
        'HERMES_CRON_SESSION': '',
    }
    if any(_bound_session_value(name) != value for name, value in expected.items()):
        return False
    if source.user_id != host_owner_subject() or _ACTIVE_RUNNER is None:
        return False
    authority, live = local_authority_live(_ACTIVE_RUNNER, source)
    if (authority is None or live is None or live.source is not source or live.route != session_key
            or Path(authority.profile_id).resolve() != get_hermes_home().resolve()):
        return False
    policy = policy_for_source(_ACTIVE_RUNNER, source)
    # On this pin the CLI sends its client_env even when empty. A missing map is not
    # proof of locality: only a connection admitted as local can carry a non-remote map.
    return (policy is not None and policy.source in ('cli', 'tui')
            and policy.client_env_json is not None and not policy.client_env_remote)


def _provision_official_settings(store):
    """Write the official origins for a profile that has none; never replace settings or bind existing state."""
    try:
        store.origins()
    except FileNotFoundError:
        if store.state.exists() or store.state.is_symlink() or store.settings.is_symlink():
            # Never attach an old pending request or grant to new origins.
            raise ValueError('Cannot bind existing Mimir state to the official origins.') from None
        store.provision(SITE, CONNECTOR)


def connect_command(raw_args, *, source=None, platform=None, session_id=None, session_key=None):
    """Request a fresh code only from the owner's bound, live Gateway LOCAL session."""
    if raw_args.strip() or platform != 'local' or not session_id or not session_key:
        return 'Only a supported local Hermes owner session can start Mimir pairing.'
    try:
        if not _authorized_local_source(source, session_id, session_key):
            return 'Only a supported local Hermes owner session can start Mimir pairing.'
        if multi_agent.enabled():
            store = multi_agent.configuration()
            if not isinstance(store, multi_agent.MultiPairStore):
                return 'Mimir pairing is unavailable while a manual credential is present.'
            _url, code = asyncio.run(store.begin_multi(_instance_name()))
        else:
            if has_manual_config():
                return 'Mimir pairing is unavailable while manual adapter configuration is present.'
            store = PairStore(get_hermes_home())
            _provision_official_settings(store)
            _url, code = asyncio.run(store.begin(_instance_name()))
        if code is None:
            return 'This profile already has a connection or an activation in progress. Check the connection in Mimir.'
        return f'Please enter this verification code in your Mimir workspace.\n{code}'
    except PairStartLimited as exc:
        return f'Too many pairing requests. Wait {max(1, exc.args[0])} seconds before requesting another code.'
    except BlockingIOError:
        return 'Pairing is busy. Try /mimir-connect again in a moment.'
    except Exception:  # noqa: BLE001 - never reveal private state or an unredacted exception
        return 'Mimir pairing could not start. Check the verified local setup and try again.'
