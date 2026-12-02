"""Private, restart-safe state for the independently provisioned Hermes pairing profile."""

import asyncio
import fcntl
import json
import os
import re
import stat
import tempfile
import time
from contextlib import contextmanager
from pathlib import Path

from aiohttp import (
    ClientError,
    ClientSession,
    ClientTimeout,
    DummyCookieJar,
)
from gateway.platforms._shared import (
    get_scoped_secret,
)

from .integration import ENDPOINT, MODE, HostedTransport, IntegrationConfig, _https_origin, _printable

CODE = re.compile(r'[A-Z2-9]{4}-[A-Z2-9]{4}')
STATE_LIMIT = 8192


def has_manual_config():
    return any(get_scoped_secret(key, None) is not None for key in (
        MODE, ENDPOINT, 'ROTHCOLD_AGENT_ADAPTER_TOKEN', 'ROTHCOLD_AGENT_INTEGRATION_TOKEN',
        'ROTHCOLD_AGENT_ALLOWED_USERS',
    ))


def public_url(site, code):
    return str(site) + '/connect#pair=' + code


class PairStore:
    def __init__(self, home: Path):
        self.root = home / 'rothcold-connect'
        self.settings = self.root / 'release.json'
        self.state = self.root / 'state.json'

    def _check_root(self):
        info = self.root.lstat()
        if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or stat.S_IMODE(info.st_mode) != 0o700:
            raise ValueError('Rothcold pairing state directory is not private')

    def _open(self, path, flags):
        fd = os.open(path, flags | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
        info = os.fstat(fd)
        if (not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid() or info.st_nlink != 1
                or stat.S_IMODE(info.st_mode) != 0o600):
            os.close(fd)
            raise ValueError('Rothcold pairing state file is not private')
        return fd

    @contextmanager
    def locked(self):
        self._check_root()
        fd = self._open(self.root / 'lock', os.O_CREAT | os.O_RDWR)
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            yield
        finally:
            os.close(fd)

    def _read(self, path):
        self._check_root()
        with os.fdopen(self._open(path, os.O_RDONLY), 'rb') as stream:
            body = stream.read(STATE_LIMIT + 1)
        if len(body) > STATE_LIMIT:
            raise ValueError('Invalid Rothcold pairing state')
        try:
            value = json.loads(body)
        except (ValueError, RecursionError):
            raise ValueError('Invalid Rothcold pairing state') from None
        if not isinstance(value, dict):
            raise ValueError('Invalid Rothcold pairing state')
        return value

    def _write(self, path, value):
        fd, name = tempfile.mkstemp(prefix='.state-', dir=self.root)
        try:
            with os.fdopen(fd, 'w', encoding='utf-8') as stream:
                json.dump(value, stream, separators=(',', ':'))
                stream.flush()
                os.fsync(stream.fileno())
            os.replace(name, path)
            directory = os.open(self.root, os.O_DIRECTORY | os.O_NOFOLLOW)
            try:
                os.fsync(directory)
            finally:
                os.close(directory)
        finally:
            Path(name).unlink(missing_ok=True)

    def origins(self):
        config = self._read(self.settings)
        if set(config) != {'site_origin', 'integration_origin'}:
            raise ValueError('Invalid Rothcold pairing release settings')
        site, integration = config['site_origin'], config['integration_origin']
        if not isinstance(site, str) or not isinstance(integration, str):
            raise ValueError('Invalid Rothcold pairing release origins')
        return _https_origin(site), _https_origin(integration)

    def provision(self, site, integration):
        self.root.mkdir(mode=0o700, exist_ok=True)
        with self.locked():
            try:
                previous = self.origins()
            except FileNotFoundError:
                self._write(self.settings, {'site_origin': str(site), 'integration_origin': str(integration)})
            else:
                if previous != (site, integration):
                    raise ValueError('The profile already has a different Rothcold setup')

    def snapshot(self):
        try:
            state = self._read(self.state)
        except FileNotFoundError:
            return {}
        phase = state.get('phase')
        if phase == 'active':
            if set(state) == {'phase', 'token'} and _printable(state['token'], 32, 512):
                return state
        elif phase in ('pending', 'candidate'):
            secret = 'device_code' if phase == 'pending' else 'token'
            if (set(state) == {'phase', 'code', 'expires', 'interval', 'next_poll', secret}
                    and isinstance(state['code'], str) and CODE.fullmatch(state['code'])
                    and type(state['expires']) is int and type(state['next_poll']) is int
                    and type(state['interval']) is int and 1 <= state['interval'] <= 60
                    and _printable(state[secret], 32, 512)):
                return state
        elif state == {}:
            return state
        raise ValueError('Invalid Rothcold pairing state')

    def confirm(self, config):
        with self.locked():
            state = self.snapshot()
            if state.get('phase') == 'candidate' and state['token'] == config.token:
                self._write(self.state, {'phase': 'active', 'token': config.token})

    def reject(self, config):
        with self.locked():
            state = self.snapshot()
            if state.get('token') == config.token:
                self._write(self.state, {})

    def active_config(self):
        _, integration = self.origins()
        state = self.snapshot()
        return IntegrationConfig(integration, state['token']) if state.get('phase') == 'active' else None

    async def begin(self, instance_name):
        site, integration = self.origins()
        with self.locked():
            state = self.snapshot()
            now = int(time.time())
            if state.get('phase') == 'active' or (state.get('phase') == 'candidate' and state['expires'] <= now):
                return str(site) + '/connect', None
            if state and state['expires'] > now:
                return public_url(site, state['code']), state['code']
            result, _ = await pair_request(integration, 'start', {'platform': 'hermes', 'instance_name': instance_name})
            if not isinstance(result, dict):
                raise ValueError('Invalid Rothcold pairing response')
            code, device = result.get('user_code'), result.get('device_code')
            ttl, interval = result.get('expires_in'), result.get('interval')
            if (not isinstance(code, str) or not CODE.fullmatch(code) or not _printable(device, 32, 512)
                    or type(ttl) is not int or not 1 <= ttl <= 600
                    or type(interval) is not int or not 1 <= interval <= 60
                    or result.get('verification_uri_complete') != public_url(site, code)):
                raise ValueError('Invalid Rothcold pairing response')
            self._write(self.state, {'phase': 'pending', 'expires': now + ttl, 'interval': interval,
                                     'next_poll': now + interval, 'code': code, 'device_code': device})
            return public_url(site, code), code

    async def next_connection(self):
        """Only the Gateway polls. Persist the one-time receipt before allowing normal connect."""
        _, integration = self.origins()
        while True:
            try:
                with self.locked():
                    state = self.snapshot()
                    phase = state.get('phase')
                    now = int(time.time())
                    # A candidate may already be activated if the connect/claim reply was lost. Let
                    # normal connect authenticate it even after the local pending timer elapses.
                    if phase in ('active', 'candidate'):
                        return IntegrationConfig(integration, state['token'])
                    if phase == 'pending' and now >= state['expires']:
                        self._write(self.state, {})
                    elif phase == 'pending' and now >= state['next_poll']:
                        state['next_poll'] = now + state['interval']
                        self._write(self.state, state)
                        result, slowed = await pair_request(integration, 'poll', {}, state['device_code'])
                        if slowed:
                            state['interval'] = min(60, state['interval'] + 5)
                            state['next_poll'] = now + state['interval']
                            self._write(self.state, state)
                        elif isinstance(result, dict):
                            result_status = result.get('status')
                            if result_status in ('denied', 'expired', 'consumed'):
                                self._write(self.state, {})
                            elif result_status == 'approved' and _printable(result.get('integration_token'), 32, 512):
                                del state['device_code']
                                state.update(phase='candidate', token=result['integration_token'])
                                self._write(self.state, state)
                                return IntegrationConfig(integration, state['token'])
            except (BlockingIOError, ClientError, TimeoutError):
                pass
            await asyncio.sleep(1)


async def pair_request(origin, action, body, device_code=None):
    headers = {'Accept-Encoding': 'identity'}
    if device_code is not None:
        headers['Authorization'] = 'Bearer ' + device_code
    async with (
        ClientSession(timeout=ClientTimeout(total=5), trust_env=False, cookie_jar=DummyCookieJar(),
                      auto_decompress=False, headers=headers) as client,
        client.post(origin / 'pair/v1' / action, json=body, allow_redirects=False) as response,
    ):
        if response.status == 429:
            return None, True
        return await HostedTransport.json_response(response), False
