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
from email.utils import parsedate_to_datetime
from math import ceil
from pathlib import Path

from aiohttp import (
    ClientConnectorError,
    ClientError,
    ClientResponseError,
    ClientSession,
    ClientTimeout,
    DummyCookieJar,
)
from gateway.platforms._shared import (
    get_scoped_secret,
)

from .integration import (
    ENDPOINT,
    MODE,
    HostedTransport,
    IntegrationConfig,
    _https_origin,
    _printable,
)

CODE = re.compile(r'[A-HJ-NP-Z2-9]{4}-[A-HJ-NP-Z2-9]{4}')
STATE_LIMIT = 8192


class PairStartLimited(Exception):
    """The connector exhausted the start budget. No automatic retry."""


def has_manual_config():
    return any(get_scoped_secret(key, None) is not None for key in (
        MODE, ENDPOINT, 'ROTHCOLD_AGENT_ADAPTER_TOKEN', 'ROTHCOLD_AGENT_INTEGRATION_TOKEN',
        'ROTHCOLD_AGENT_ALLOWED_USERS',
    ))


def public_url(site, code):
    return str(site) + '/connect#pair=' + code


def sync_directory(path):
    fd = os.open(path, os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def timestamp_seconds():
    return time.time_ns() // 1_000_000_000


def retry_after(value):
    """Return a bounded delay; nothing may extend an attempt beyond its 10-minute lifetime."""
    if not value or len(value) > 64:
        return 0
    try:
        if value.isascii() and value.isdigit():
            return min(600, int(value))
        timestamp = parsedate_to_datetime(value)
        if timestamp.tzinfo is not None:
            return max(0, min(600, ceil(timestamp.timestamp() - time.time())))
    except (ValueError, OverflowError):
        pass
    return 0


class PairStore:
    config_type = IntegrationConfig

    def __init__(self, home: Path):
        self.root = home / 'mimir'
        self.settings = self.root / 'release.json'
        self.state = self.root / 'state.json'

    def _check_root(self):
        info = self.root.lstat()
        if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or stat.S_IMODE(info.st_mode) != 0o700:
            raise ValueError('Mimir pairing state directory is not private')

    def _open(self, path, flags):
        fd = os.open(path, flags | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
        info = os.fstat(fd)
        if (not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid() or info.st_nlink != 1
                or stat.S_IMODE(info.st_mode) != 0o600):
            os.close(fd)
            raise ValueError('Mimir pairing state file is not private')
        return fd

    @contextmanager
    def locked(self, name='lock'):
        self._check_root()
        fd = self._open(self.root / name, os.O_CREAT | os.O_RDWR)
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
            raise ValueError('Invalid Mimir pairing state')
        try:
            value = json.loads(body)
        except (ValueError, RecursionError):
            raise ValueError('Invalid Mimir pairing state') from None
        if not isinstance(value, dict):
            raise TypeError('Invalid Mimir pairing state')
        return value

    def _write(self, path, value):
        fd, name = tempfile.mkstemp(prefix='.state-', dir=self.root)
        try:
            with os.fdopen(fd, 'w', encoding='utf-8') as stream:
                json.dump(value, stream, separators=(',', ':'))
                stream.flush()
                os.fsync(stream.fileno())
            os.replace(name, path)
            sync_directory(self.root)
        finally:
            Path(name).unlink(missing_ok=True)

    def origins(self):
        config = self._read(self.settings)
        if set(config) != {'site_origin', 'integration_origin'}:
            raise ValueError('Invalid Mimir pairing release settings')
        site, integration = config['site_origin'], config['integration_origin']
        if not isinstance(site, str) or not isinstance(integration, str):
            raise TypeError('Invalid Mimir pairing release origins')
        return _https_origin(site), _https_origin(integration)

    def provision(self, site, integration):
        self.root.mkdir(mode=0o700, exist_ok=True)
        sync_directory(self.root.parent)
        with self.locked():
            try:
                previous = self.origins()
            except FileNotFoundError:
                self._write(self.settings, {'site_origin': str(site), 'integration_origin': str(integration)})
            else:
                if previous != (site, integration):
                    raise ValueError('The profile already has a different Mimir setup')

    def snapshot(self):
        try:
            state = self._read(self.state)
        except FileNotFoundError:
            return {}
        phase = state.get('phase')
        if phase == 'active':
            if set(state) == {'phase', 'token'} and _printable(state['token'], 32, 512):
                return state
        elif phase in ('pending', 'polling', 'candidate'):
            secret = 'token' if phase == 'candidate' else 'device_code'
            fields = {'phase', 'code', 'expires', 'interval', 'next_poll', secret}
            if phase == 'candidate' and 'device_code' in state:
                if not _printable(state['device_code'], 32, 512):
                    raise ValueError('Invalid Mimir pairing state')
                fields.add('device_code')
            if (set(state) == fields
                    and isinstance(state['code'], str) and CODE.fullmatch(state['code'])
                    and type(state['expires']) is int and type(state['next_poll']) is int
                    and type(state['interval']) is int and 1 <= state['interval'] <= 60
                    and _printable(state[secret], 32, 512)):
                return state
        elif state == {}:
            return state
        raise ValueError('Invalid Mimir pairing state')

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

    def integration_origin(self):
        return self.origins()[1]

    def active_config(self):
        integration = self.integration_origin()
        state = self.snapshot()
        return self.config_type(integration, state['token']) if state.get('phase') == 'active' else None

    async def begin(self, instance_name):
        site, integration = self.origins()
        with self.locked():
            state = self.snapshot()
            now = timestamp_seconds()
            phase = state.get('phase')
            if phase == 'active' or (phase == 'candidate' and 'device_code' not in state):
                # A legacy candidate may already be active despite a lost connect receipt.
                return str(site) + '/connect', None
            previous = state.get('device_code') if phase == 'candidate' or state.get('expires', 0) > now else None
            try:
                result, backoff = await pair_request(integration, 'start', {
                    'platform': 'hermes', 'instance_name': instance_name,
                }, previous)
            except ClientResponseError as exc:
                if previous and exc.status == 409:
                    return str(site) + '/connect', None
                raise
            if backoff is not None:
                raise PairStartLimited(backoff)
            if not isinstance(result, dict):
                raise TypeError('Invalid Mimir pairing response')
            code, device = result.get('user_code'), result.get('device_code')
            ttl, interval = result.get('expires_in'), result.get('interval')
            if (not isinstance(code, str) or not CODE.fullmatch(code) or not _printable(device, 32, 512)
                    or type(ttl) is not int or not 1 <= ttl <= 600
                    or type(interval) is not int or not 1 <= interval <= 60
                    or result.get('verification_uri_complete') != public_url(site, code)):
                raise ValueError('Invalid Mimir pairing response')
            self._write(self.state, {'phase': 'pending', 'expires': now + ttl, 'interval': interval,
                                     'next_poll': ceil(time.time() + interval), 'code': code, 'device_code': device})
            return public_url(site, code), code

    async def _exchange(self, integration, device_code):
        return await pair_request(integration, 'poll', {}, device_code)

    async def _poll(self, integration, state):
        # Mark the exchange in flight *before* sending. If its receipt is ambiguous or we crash
        # before writing it, there is no safe/recoverable response to replay with this device code.
        state.update(phase='polling', next_poll=ceil(time.time() + state['interval']))
        self._write(self.state, state)
        try:
            result, backoff = await self._exchange(integration, state['device_code'])
        except ClientConnectorError:  # No request was sent (DNS/TLS/connection establishment failed).
            state['phase'] = 'pending'
        except (ClientError, TimeoutError):
            state = {}
        else:
            response = result if isinstance(result, dict) else {}
            status = response.get('status')
            if backoff is not None:
                state['interval'] = min(60, state['interval'] + 5)
                state.update(phase='pending', next_poll=ceil(time.time() + max(state['interval'], backoff)))
            elif status == 'pending':
                state['phase'] = 'pending'
            elif status == 'approved' and _printable(response.get('integration_token'), 32, 512):
                # Keep the private request credential until activation is confirmed.
                state.update(phase='candidate', token=response['integration_token'])
            else:
                state = {}
        self._write(self.state, state)
        return state

    async def next_connection(self, *, handoff=False):
        """Persist the one-time receipt before allowing normal connect; never log credentials."""
        try:
            integration = self.integration_origin()
        except FileNotFoundError:
            # No pairing request yet. The receive loop retries without writing files or contacting Hosted.
            await asyncio.sleep(1)
            return None
        while True:
            try:
                with self.locked():
                    state = self.snapshot()
                    phase = state.get('phase')
                    now = timestamp_seconds()
                    if phase == 'polling' or (phase == 'pending' and now >= state['expires']):
                        state = {}
                        self._write(self.state, state)
                    elif phase == 'pending' and now >= state['next_poll']:
                        state = await self._poll(integration, state)
                    if state.get('phase') == 'candidate':
                        # A previous rename may be visible despite a failed directory sync. Do not
                        # activate until it is durable. An expired local candidate may already have
                        # activated with a lost reply; let normal connect authenticate/reject it.
                        sync_directory(self.root)
                        sync_directory(self.root.parent)
                        return self.config_type(integration, state['token'])
                    if state.get('phase') == 'active' or (handoff and not state):
                        return None if handoff else self.config_type(integration, state['token'])
            except BlockingIOError:
                pass
            await asyncio.sleep(1)


async def pair_request(origin, action, body, device_code=None, *, version='v1'):
    headers = {'Accept-Encoding': 'identity'}
    if version == 'v2' and origin.scheme == 'http':
        headers['Origin'] = str(origin)
    if device_code is not None:
        headers['Authorization'] = 'Bearer ' + device_code
    async with (
        ClientSession(timeout=ClientTimeout(total=5), trust_env=False, cookie_jar=DummyCookieJar(),
                      auto_decompress=False, headers=headers) as client,
        client.post(origin / 'pair' / version / action, json=body, allow_redirects=False) as response,
    ):
        if response.status == 429:
            return None, retry_after(response.headers.get('Retry-After'))
        return await HostedTransport.json_response(response), None
