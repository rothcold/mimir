"""HTTPS transport for the official Host's outbound Gateway integration."""

import json
from dataclasses import dataclass, field
from urllib.parse import urlsplit
from uuid import UUID

from aiohttp import (
    ClientError,
    ClientResponse,
    ClientSession,
    ClientTimeout,
    DummyCookieJar,
)
from gateway.platforms._shared import (
    get_scoped_secret,
)
from yarl import URL

MODE = 'ROTHCOLD_AGENT_MODE'
ENDPOINT = 'ROTHCOLD_AGENT_INTEGRATION_ENDPOINT'
CONNECTION_HEADER = 'X-Rothcold-Connection'
TURN_HEADER = 'X-Rothcold-Turn'
FILE_LIMIT = 25 * 1024 * 1024
JSON_LIMIT = 1024 * 1024


def _printable(value, minimum, maximum):
    return isinstance(value, str) and minimum <= len(value) <= maximum and all('!' <= c <= '~' for c in value)


@dataclass(frozen=True)
class IntegrationConfig:
    origin: URL
    token: str = field(repr=False)


class MultiConfig(IntegrationConfig):
    """A grant explicitly configured for v2. Never select v1 routes for this credential."""


def hosted_config():
    """Return None in local mode; invalid/partial settings must not fall back to local."""
    mode = get_scoped_secret(MODE, 'selfhost')
    endpoint = get_scoped_secret(ENDPOINT, None)
    token = get_scoped_secret('ROTHCOLD_AGENT_INTEGRATION_TOKEN', None)
    if mode == 'selfhost' and endpoint is None and token is None:
        return None
    if mode != 'hosted' or not _printable(token, 32, 512) or not isinstance(endpoint, str):
        raise ValueError('Invalid Mimir connection settings')
    try:
        origin = _https_origin(endpoint)
    except ValueError:
        raise ValueError('Mimir integration endpoint must be an HTTPS origin') from None
    return IntegrationConfig(origin, token)


def _https_origin(endpoint):
    if any(c.isspace() or ord(c) < 32 or ord(c) == 127 or c in '?#\\%@' for c in endpoint):
        raise ValueError
    parsed = urlsplit(endpoint)
    if (parsed.scheme != 'https' or not parsed.hostname or parsed.path not in ('', '/')
            or parsed.netloc.endswith(':') or parsed.port == 0):
        raise ValueError
    host, bracket, tail = parsed.netloc.partition(']')
    if bracket and (not host.startswith('[') or (tail and not tail.startswith(':'))):
        raise ValueError
    return URL(endpoint).origin()


def json_dumps(value):
    return json.dumps(value, ensure_ascii=False)


class HostedTransport:
    def __init__(self, config):
        self.origin = config.origin
        self.client = ClientSession(
            timeout=ClientTimeout(total=5),
            headers={'Authorization': 'Bearer ' + config.token, 'Accept-Encoding': 'identity'},
            cookie_jar=DummyCookieJar(), trust_env=False, auto_decompress=False,
            json_serialize=json_dumps,
        )

    def request(self, method, route, *, connection=None, headers=None, **body):
        headers = dict(headers or {})
        if connection is not None:
            headers[CONNECTION_HEADER] = connection
        elif route != 'connect':
            raise ClientError('No active Mimir integration connection')
        return self.client.request(method, self.origin / 'integration/v1' / route,
                                   headers=headers, allow_redirects=False, **body)

    async def connect(self, *, push_only=False):
        body = {'push_only': True} if push_only else {}
        result = await self.post('connect', body)
        connection = result.get('connection') if isinstance(result, dict) else None
        if not _printable(connection, 1, 512):
            raise ClientError('Invalid Mimir integration connection response')
        return connection

    async def post(self, route, data, connection=None):
        async with self.request('POST', route, connection=connection, json=data) as response:
            return await self.json_response(response)

    @staticmethod
    def check_status(response: ClientResponse):
        if not 200 <= response.status < 300:
            response.raise_for_status()
            raise ClientError('Unexpected Mimir integration response status')

    @classmethod
    async def json_response(cls, response: ClientResponse):
        cls.check_status(response)
        if response.content_type != 'application/json':
            raise ClientError('Invalid Mimir integration response type')
        body = await cls._bounded_body(response, JSON_LIMIT)
        try:
            return json.loads(body)
        except (ValueError, RecursionError):
            raise ClientError('Invalid Mimir integration response') from None

    def attachment(self, attachment_id, turn, connection):
        try:
            if str(UUID(attachment_id)) != attachment_id:
                raise ValueError
        except (ValueError, TypeError, AttributeError):
            raise ClientError('Invalid Mimir attachment ID') from None
        return self.request('GET', 'attachments/' + attachment_id, connection=connection,
                            headers={TURN_HEADER: turn})

    @classmethod
    async def attachment_bytes(cls, response, size):
        cls.check_status(response)
        if response.content_length is not None and response.content_length != size:
            raise ClientError('Incorrect Mimir attachment size')
        data = await cls._bounded_body(response, size)
        if len(data) != size:
            raise ClientError('Incorrect Mimir attachment size')
        return bytes(data)

    @staticmethod
    async def _bounded_body(response, maximum):
        if response.content_length is not None and response.content_length > maximum:
            raise ClientError('Mimir integration response exceeds size limit')
        data = bytearray()
        async for chunk in response.content.iter_chunked(65536):
            if len(data) + len(chunk) > maximum:
                raise ClientError('Mimir integration response exceeds size limit')
            data.extend(chunk)
        return data
