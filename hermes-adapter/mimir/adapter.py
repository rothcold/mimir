import asyncio
import hashlib
import logging
from contextlib import suppress
from contextvars import ContextVar
from dataclasses import dataclass
from functools import partial
from urllib.parse import quote
from uuid import uuid4

from aiohttp import (
    ClientError,
    ClientResponseError,
    ClientSession,
    ClientTimeout,
)
from gateway.config import Platform
from gateway.platforms._shared import (
    get_scoped_secret,
    seed_extra_from_env,
)
from gateway.platforms.base import (
    BasePlatformAdapter,
    SendResult,
    cache_audio_from_bytes_async,
    cache_document_from_bytes_async,
    cache_image_from_bytes_async,
    cache_video_from_bytes_async,
)
from gateway.platforms.event import (
    MessageEvent,
)
from gateway.session_context import (
    _SESSION_TURN_EVENT,
)
from hermes_constants import get_hermes_home

from . import knowledge, multi_agent
from .knowledge import USAGE_HINT as _KNOWLEDGE_HINT
from .integration import FILE_LIMIT, HostedTransport, hosted_config, json_dumps
from .pairing import PairStore, has_manual_config
from .slash_catalog import gateway_slash_catalog
from .thread_titles import run_title_jobs
from .workspace_management import WorkspaceTurn, _bound_owner_adapter

ORIGIN = 'http://127.0.0.1:8766'
BACKEND = 'hermes'
AVATAR_LIMIT = 5 * 1024 * 1024
MEDIA_CACHE = {
    'image': cache_image_from_bytes_async,
    'video': cache_video_from_bytes_async,
    'audio': cache_audio_from_bytes_async,
}
MEDIA_EXT = {
    'image/png': '.png', 'image/jpeg': '.jpg', 'image/gif': '.gif', 'image/webp': '.webp',
    'video/mp4': '.mp4', 'video/quicktime': '.mov', 'video/webm': '.webm', 'video/ogg': '.ogv',
    'audio/mpeg': '.mp3', 'audio/wav': '.wav', 'audio/ogg': '.ogg', 'audio/flac': '.flac',
    'audio/mp4': '.m4a', 'audio/aac': '.aac', 'audio/webm': '.webm',
}
log = logging.getLogger(__name__)


# Pinned Hermes agent/turn_context.py logs the preview before any LLM hook runs.
_TURN_LOG = 'conversation turn: session=%s model=%s provider=%s platform=%s history=%d msg=%r'


def _hide_mimir_preview(record: logging.LogRecord) -> bool:
    args = record.args
    if (record.msg in (_TURN_LOG, _TURN_LOG + ' origin=%s')
            and isinstance(args, tuple) and len(args) in (6, 7) and args[3] == 'mimir'):
        record.args = (*args[:5], '[redacted]', *args[6:])
    return True


@dataclass(eq=False)
class HostedClaim:
    chat: str
    turn: str
    connection: str
    final_attempted: bool = False
    processing_finished: bool = False
    delivery: multi_agent.Delivery | None = None
    session_key: str | None = None


# The Gateway processing task and its callbacks inherit the actual admission's context.
_hosted_delivery: ContextVar[HostedClaim | None] = ContextVar('rothcold_hosted_delivery', default=None)


def _profile_snapshot():
    from hermes_cli.profiles import (
        read_profile_meta,
    )
    from hermes_constants import (
        get_hermes_home,
        profile_name_for_home,
    )

    home = get_hermes_home()
    meta = read_profile_meta(home)
    profile = profile_name_for_home(home)
    name = meta['display_name'] or meta['bot_title'] or (profile if profile != 'default' else None) or 'Hermes'
    name = ''.join(c for c in name if not (ord(c) < 32 or 127 <= ord(c) <= 159)).strip()[:80] or 'Hermes'
    for ext, mime in [('png', 'image/png'), ('jpg', 'image/jpeg'), ('webp', 'image/webp')]:
        path = home / 'assets' / f'avatar.{ext}'
        try:
            if path.is_file() and path.stat().st_size <= AVATAR_LIMIT:
                with path.open('rb') as file:
                    data = file.read(AVATAR_LIMIT + 1)
                if 0 < len(data) <= AVATAR_LIMIT:
                    return name, (path.name, mime, data)
        except OSError:
            log.warning('Could not read Hermes profile avatar')
    return name, None


def _document_cache_name(filename):
    # Hermes prepends a cache key; leave space within the filesystem component limit.
    if len(filename.encode()) <= 220:
        return filename
    stem, dot, suffix = filename.rpartition('.')
    if not stem or len(suffix.encode()) > 20:
        return filename.encode()[:220].decode(errors='ignore')
    ext = dot + suffix
    return stem.encode()[:220 - len(ext.encode())].decode(errors='ignore') + ext


def _connection_config():
    if get_scoped_secret('ROTHCOLD_AGENT_ALLOWED_USERS', '') != 'owner':
        raise ValueError('Mimir requires owner-only Gateway access')
    hosted = hosted_config()
    if hosted is not None:
        return hosted, None
    token = get_scoped_secret('ROTHCOLD_AGENT_ADAPTER_TOKEN', '') or ''
    if not (32 <= len(token) <= 512 and token.isascii() and not any(c.isspace() for c in token)):
        raise ValueError('Mimir adapter credentials are not configured')
    return None, token


def _paired_store():
    if has_manual_config():
        return None
    store = PairStore(get_hermes_home())
    # The local command may provision this profile after Gateway startup.
    with suppress(FileNotFoundError):
        store.origins()
    return store


def ready():
    try:
        if multi_agent.enabled():
            multi_agent.configuration()
        elif _paired_store() is None:
            _connection_config()
    except (OSError, TypeError, ValueError):
        return False
    return True


def env_enablement():
    try:
        if multi_agent.enabled():
            multi_agent.configuration()
            return {'local_owner': True, 'allowed_users': ['owner']}
        paired = _paired_store() is not None
        if not paired:
            _connection_config()
    except (OSError, TypeError, ValueError):
        return None
    extra = {'local_owner': True, **seed_extra_from_env((), home_env='ROTHCOLD_AGENT_HOME_CHANNEL')}
    if paired:
        extra['allowed_users'] = ['owner']
    return extra


def _split_push_chunks(content, limit):
    if not isinstance(content, str) or limit < 1 or not content.strip():
        return None
    try:
        content.encode('utf-8')
    except UnicodeEncodeError:
        return None
    n = len(content)
    if n <= limit:
        return [content]
    last_non_ws = n - 1
    while last_non_ws >= 0 and content[last_non_ws].isspace():
        last_non_ws -= 1
    chunks = []
    start = 0
    while start < n:
        if n - start <= limit:
            chunk = content[start:]
            if not chunk.strip():
                return None
            chunks.append(chunk)
            break
        first_non_ws = start
        stop = min(n, start + limit)
        while first_non_ws < stop and content[first_non_ws].isspace():
            first_non_ws += 1
        if first_non_ws >= stop:
            return None
        max_end = min(start + limit, last_non_ws)
        if max_end <= first_non_ws:
            return None
        floor = max(first_non_ws + 1, start + limit // 2)
        cut = None
        for sep in ('\n', ' '):
            idx = content.rfind(sep, floor, max_end)
            if idx != -1:
                candidate = idx + 1
                if content[candidate:min(n, candidate + limit)].strip():
                    cut = candidate
                    break
        if cut is None:
            cut = max_end
            if (cut < n and content[cut - 1] == '\r' and content[cut] == '\n'
                    and cut - 1 > first_non_ws
                    and content[cut - 1:min(n, cut - 1 + limit)].strip()):
                cut -= 1
            if not content[cut:min(n, cut + limit)].strip():
                return None
        chunks.append(content[start:cut])
        start = cut
    return chunks


def _standalone_push_result(chat_id, delivered):
    result = {'success': True, 'platform': 'mimir', 'chat_id': chat_id, 'message_id': delivered[-1]}
    if len(delivered) > 1:
        result['delivered_message_ids'] = list(delivered)
    return result


def _standalone_partial_error(delivered, total):
    return {
        'error': f'Mimir platform did not confirm delivery after {len(delivered)} of {total} parts',
        'delivery': 'partial',
        'delivered_message_ids': list(delivered),
        'delivered_chunks': len(delivered),
        'total_chunks': total,
    }


async def standalone_send(pconfig, chat_id, message, *, thread_id=None, media_files=None,
                          force_document=False, **kwargs):
    if multi_agent.enabled():
        chunks = (_split_push_chunks(message, multi_agent.PUSH_LIMIT)
                  if isinstance(message, str) and '\0' not in message else None)
        if (thread_id or not isinstance(chat_id, str) or not multi_agent.SCOPED_CHAT.fullmatch(chat_id)
                or not chunks):
            return {'error': 'Invalid scoped chat_id, nested thread or message length for Mimir'}
        delivered = []
        try:
            await multi_agent.standalone_push(chat_id, chunks, delivered)
        except (ClientError, TimeoutError):
            if delivered:
                return _standalone_partial_error(delivered, len(chunks))
            return {'error': 'Mimir platform did not confirm delivery'}
        except (OSError, TypeError, ValueError):
            return {'error': 'Mimir adapter credentials are not configured'}
        return _standalone_push_result(chat_id, delivered)
    try:
        paired = _paired_store()
        if paired is None:
            hosted, token = _connection_config()
        else:
            hosted, token = paired.active_config(), None
            if hosted is None:
                raise ValueError
    except (OSError, TypeError, ValueError):
        return {'error': 'Mimir adapter credentials are not configured'}
    if thread_id:
        return {'error': 'Mimir does not support nested thread_id delivery'}
    target = str(chat_id or '').strip()
    chunks = (_split_push_chunks(message, RothcoldAgent.MAX_MESSAGE_LENGTH)
              if isinstance(message, str) and (hosted is None or '\0' not in message) else None)
    if not target or not chunks:
        return {'error': 'Invalid chat_id or message length for Mimir'}
    delivered = []
    try:
        if hosted is not None:
            transport = HostedTransport(hosted)
            async with transport.client:
                connection = await transport.connect(push_only=True)
                for chunk in chunks:
                    pid = str(uuid4())
                    await transport.post('push', {'chat': target, 'id': pid, 'text': chunk}, connection)
                    delivered.append(f'push:{pid}')
        else:
            headers = {'Origin': ORIGIN, 'Authorization': f'Bearer {token}'}
            async with ClientSession(timeout=ClientTimeout(total=5), headers=headers,
                                     json_serialize=json_dumps) as client:
                for chunk in chunks:
                    pid = str(uuid4())
                    payload = {'chat': target, 'id': pid, 'text': chunk}
                    async with client.post(ORIGIN + '/adapter/push', json=payload, allow_redirects=False) as response:
                        response.raise_for_status()
                        await response.json()
                    delivered.append(f'push:{pid}')
    except (ClientError, TimeoutError):
        if delivered:
            return _standalone_partial_error(delivered, len(chunks))
        return {'error': 'Mimir platform did not confirm delivery'}
    return _standalone_push_result(target, delivered)


class RothcoldAgent(BasePlatformAdapter):
    MAX_MESSAGE_LENGTH = 65536
    splits_long_messages = True
    DEGRADED_STATUS_MESSAGE = 'Waiting for an authenticated Mimir Gateway poll'

    @property
    def send_path_degraded(self):
        return (self._pairing is not None or self._multi is not None) and not self._paired_confirmed

    def __init__(self, config):
        super().__init__(config, Platform('mimir'))
        logging.getLogger('agent.turn_context').addFilter(_hide_mimir_preview)
        self.client = None
        self._hosted: HostedTransport | None = None
        self._multi: multi_agent.MultiRuntime | None = None
        self._pairing: PairStore | None = None
        self._paired_confirmed = False
        self._connection: str | None = None
        self._hosted_claims: dict[str, HostedClaim] = {}
        self._workspace_turns: dict[str, WorkspaceTurn] = {}
        self._workspace_loop: asyncio.AbstractEventLoop | None = None
        self.worker = None
        self.title_worker = None
        self._cards = {}
        self._avatar = None

    async def connect(self, *, is_reconnect=False):
        try:
            if multi_agent.enabled():
                self._multi = multi_agent.MultiRuntime(self, multi_agent.configuration())
                self.client = self._multi.client
                self._workspace_loop = asyncio.get_running_loop()
                self.worker = asyncio.create_task(self._multi.receive())
                self._mark_connected()
                return True
            self._pairing = _paired_store()
            if self._pairing is None:
                hosted, token = _connection_config()
                if hosted is not None:
                    self._hosted = HostedTransport(hosted)
                    self.client = self._hosted.client
                else:
                    self.client = ClientSession(timeout=ClientTimeout(total=5), json_serialize=json_dumps, headers={
                        'Origin': ORIGIN, 'Authorization': f'Bearer {token}'})
                    self.title_worker = asyncio.create_task(run_title_jobs(self.post))
        except (OSError, TypeError, ValueError):
            return False
        self._workspace_loop = asyncio.get_running_loop()
        self.worker = asyncio.create_task(self.receive())
        self._mark_connected()
        return True

    async def disconnect(self):
        if self.title_worker:
            self.title_worker.cancel()
            with suppress(asyncio.CancelledError):
                await self.title_worker
            self.title_worker = None
        if self.worker:
            self.worker.cancel()
            with suppress(asyncio.CancelledError):
                await self.worker
            self.worker = None
        if self.client:
            await self.client.close()
            self.client = None
        self._cards.clear()
        self._hosted_claims.clear()
        self._connection = None
        self._hosted = None
        self._multi = None
        self._pairing = None
        self._paired_confirmed = False
        self._workspace_turns.clear()
        self._workspace_loop = None
        self._mark_disconnected()

    async def post(self, route, data):
        client = self.client
        if client is None or self._multi is not None:
            raise ClientError('Adapter disconnected')
        if self._hosted is not None:
            return await self._hosted.post(route, data, self._connection)
        async with client.post(ORIGIN + '/adapter/' + route, json=data, allow_redirects=False) as response:
            response.raise_for_status()
            return await response.json()

    def _live_hosted_claim(self, chat, turn=None, *, claim=None):
        if self._hosted is None and self._multi is None:
            return None
        claim = claim or _hosted_delivery.get()
        if claim is None:
            event = _SESSION_TURN_EVENT.get()
            if _bound_owner_adapter(event) is self:
                claim = self._hosted_claims.get(event.message_id)
        if (claim is None or claim.chat != str(chat) or (turn is not None and claim.turn != str(turn))
                or self._hosted_claims.get(claim.turn) is not claim or claim.processing_finished
                or claim.final_attempted
                or (claim.delivery and (not self._multi or self._multi.current is not claim.delivery.binding))):
            return None
        return claim

    def _final_claim(self, chat, turn):
        claim = self._hosted_claims.get(turn)
        return claim if claim is not None and claim.chat == str(chat) else None

    async def _claim_post(self, route, data, *, claim):
        if self._multi is not None:
            if (not claim or not claim.delivery or self._hosted_claims.get(claim.turn) is not claim
                    or claim.chat != data['chat'] or claim.final_attempted):
                raise ClientError('Mimir multi claim expired')
            if route == 'update' and self._live_hosted_claim(claim.chat, claim=claim) is claim:
                return await claim.delivery.call('update', id=data['id'], text=data['text'])
            if route != 'final' or claim.turn != data['id']:
                raise ClientError('Invalid Mimir multi delivery')
            claim.final_attempted = True
            try:
                return await claim.delivery.call('finish', expect=('finished',),
                                                 result={'kind': 'reply', 'text': data['text'], 'delegation': None})
            finally:
                if claim.processing_finished and self._hosted_claims.get(claim.turn) is claim:
                    self._hosted_claims.pop(claim.turn)
        if self._hosted is None:
            if claim is not None or _hosted_delivery.get() is not None:
                raise ClientError('Mimir integration claim expired')
            return await self.post(route, data)
        if (claim is None or self._hosted_claims.get(claim.turn) is not claim
                or (route != 'final' and claim.connection != self._connection)):
            raise ClientError('Mimir integration claim expired')
        if route != 'final':
            return await self._hosted.post(route, data, claim.connection)
        if claim.final_attempted:
            raise ClientError('Mimir integration final already attempted')
        claim.final_attempted = True
        try:
            return await self._hosted.post(route, data, claim.connection)
        finally:
            if claim.processing_finished and self._hosted_claims.get(claim.turn) is claim:
                self._hosted_claims.pop(claim.turn)

    async def _connected_post(self, connection, route, data):
        if self._hosted is None or self._connection != connection:
            raise ClientError('Mimir integration connection expired')
        return await self._hosted.post(route, data, connection)

    async def _profile_avatar(self, image):
        filename, mime, data = image
        key = hashlib.sha256(data).digest()
        if self._avatar is not None and self._avatar[0] == key:
            return self._avatar[1]
        client = self.client
        if client is None or self._multi is not None:
            raise ClientError('Adapter disconnected')
        headers = {'X-Rothcold-Filename': quote(filename), 'Content-Type': mime}
        request = (self._hosted.request('POST', 'avatar', data=data, headers=headers, connection=self._connection)
                   if self._hosted is not None else
                   client.post(ORIGIN + '/adapter/avatar', data=data, headers=headers, allow_redirects=False))
        async with request as response:
            if response.status == 400:
                log.warning('Mimir rejected Hermes profile avatar')
                return None
            if self._hosted is not None:
                item = await self._hosted.json_response(response)
            else:
                response.raise_for_status()
                item = await response.json()
        self._avatar = (key, item['id'])
        return item['id']

    async def _publish_profile(self, sync_id=None):
        try:
            async with asyncio.timeout(2):
                name, image = await asyncio.to_thread(_profile_snapshot)
                avatar = await self._profile_avatar(image) if image is not None else None
                payload = {'backend': BACKEND, 'kind': BACKEND, 'name': name, 'avatar': avatar}
                if sync_id is not None:
                    payload['sync_id'] = sync_id
                try:
                    await self.post('profile', payload)
                except ClientResponseError as exc:
                    if self._hosted is not None or exc.status != 400 or avatar is None:
                        raise
                    # The same API can reconnect with a different data directory.
                    self._avatar = None
                    payload['avatar'] = await self._profile_avatar(image)
                    await self.post('profile', payload)
        except (ClientError, OSError, TimeoutError):
            log.warning('Mimir did not confirm Hermes profile sync')

    async def _download_attachment(self, attachment_id, size):
        if self._multi is not None:
            claim = _hosted_delivery.get()
            if (claim is None or claim.delivery is None
                    or self._live_hosted_claim(claim.chat, claim=claim) is not claim):
                raise ClientError('Missing live Mimir attachment claim')
            return await claim.delivery.attachment(attachment_id, size)
        client = self.client
        if client is None:
            raise ClientError('Adapter disconnected')
        url = ORIGIN + '/adapter/attachments/' + attachment_id
        hosted = self._hosted
        claim = _hosted_delivery.get()
        if hosted is not None and (claim is None or type(size) is not int or not 0 <= size <= FILE_LIMIT):
            raise ClientError('Missing Mimir attachment claim or invalid size')
        # Retry busy download slots only during staging, before handing the event to Hermes.
        delays = iter((0.1, 0.2, 0.4, 0.8, 0.8))
        while True:
            if hosted is None:
                request = client.get(url, allow_redirects=False)
            else:
                if claim is None or claim.connection != self._connection:
                    raise ClientError('Mimir integration claim expired')
                request = hosted.attachment(attachment_id, claim.turn, claim.connection)
            async with request as response:
                delay = next(delays, None) if response.status == 503 else None
                if delay is None:
                    if hosted is not None:
                        return await hosted.attachment_bytes(response, size)
                    response.raise_for_status()
                    return await response.read()
            await asyncio.sleep(delay)

    async def _stage_media(self, attachments, event):
        for item in attachments:
            data = await self._download_attachment(item['id'], item['size'])
            if len(data) != item['size']:
                raise ValueError('Incorrect Mimir attachment size')
            mime, filename = item['mime'], item['filename']
            cache = MEDIA_CACHE.get(item['kind'])
            if cache is None:
                path = await cache_document_from_bytes_async(data, _document_cache_name(filename))
            else:
                path = await cache(data, MEDIA_EXT[mime])
            event.media_urls.append(path)
            event.media_types.append(mime)
            event.media_filenames.append(filename)

    async def _publish_slash_catalog(self, post):
        while True:
            try:
                catalog = await asyncio.to_thread(gateway_slash_catalog, self.platform.value,
                                                  self.config.extra, 'owner')
            except Exception:
                log.debug('Gateway slash directory unavailable')
                catalog = None
            try:
                await post('slash-catalog', {'catalog': catalog})
            except (ClientError, TimeoutError):
                # An older API may lack this optional endpoint. Keep delivery independent.
                log.debug('Slash directory not published')
            await asyncio.sleep(10)

    async def receive(self):
        new_connection = True
        paired_config = None
        pairing = self._pairing
        publishers = []
        async with asyncio.TaskGroup() as tasks:
            while True:
                try:
                    if new_connection:
                        if pairing is not None and self._hosted is None:
                            paired_config = await pairing.next_connection()
                            if paired_config is None:
                                continue
                            self._hosted = HostedTransport(paired_config)
                            self.client = self._hosted.client
                        post = self.post
                        if self._hosted is None:
                            await post('connect', {})
                        else:
                            self._connection = await self._hosted.connect()
                            await self._knowledge_hello(self._connection, paired_config)
                            post = partial(self._connected_post, self._connection)
                            self._avatar = None
                            publishers.append(tasks.create_task(run_title_jobs(post)))
                        new_connection = False
                        publishers.append(tasks.create_task(self._publish_slash_catalog(post)))
                        await self._publish_profile()
                    cards = self._live_cards()
                    row = await self.post('claim', {'backend': BACKEND, **({'approvals': cards} if cards else {})})
                    if pairing is not None and not self._paired_confirmed:
                        self._paired_confirmed = True
                        self._mark_connected()
                    if paired_config is not None:
                        assert pairing is not None
                        try:
                            pairing.confirm(paired_config)
                        except (OSError, TypeError, ValueError):
                            log.warning('Mimir pairing confirmation could not be saved')
                        else:
                            paired_config = None
                    if row and row.get('sync_profile') is True:
                        sync_id = row.get('sync_id')
                        if isinstance(sync_id, str):
                            await self._publish_profile(sync_id)
                        continue
                    if row and row.get('knowledge_key') is True:
                        tasks.create_task(self._register_knowledge_key(row))
                        continue
                    if row and 'approval' in row:
                        await self._answer_card(row)
                        continue
                    if row:
                        tasks.create_task(self.admit(row, self._connection))
                        continue
                except (ClientError, TimeoutError) as error:
                    self._cards.clear()
                    self._connection = None
                    for publisher in publishers:
                        publisher.cancel()
                    publishers.clear()
                    if not new_connection:
                        log.warning('Lost platform connection; pending delivery will not be replayed')
                    if pairing is not None and self._paired_confirmed:
                        self._paired_confirmed = False
                        self._mark_degraded()
                    # A claim's connection can go stale even when its grant is still valid. Only
                    # an authentication failure from normal connect invalidates the saved grant.
                    if (new_connection and pairing is not None and self._hosted is not None
                            and isinstance(error, ClientResponseError) and error.status == 401):
                        try:
                            rejected = paired_config or pairing.active_config()
                            if rejected is not None:
                                pairing.reject(rejected)
                        except (OSError, TypeError, ValueError):
                            log.warning('Rejected Mimir credentials could not be cleared')
                        await self._hosted.client.close()
                        self._hosted = self.client = paired_config = None
                    new_connection = True
                except (OSError, TypeError, ValueError):
                    if pairing is None:
                        raise
                    log.warning('Mimir pairing state is unavailable')
                    await asyncio.sleep(4)
                await asyncio.sleep(1)

    async def dispatch_multi(self, delivery, text, context, attachments, summary, *, workspace_allowed):
        binding = delivery.binding
        chat = binding.prefix + delivery.chat
        rid = binding.prefix + delivery.delivery
        if rid in self._hosted_claims:
            return
        event = self.claim_event(chat, rid, text, 'Mimir')
        # Hermes uses channel_prompt as system instructions. Participant history
        # belongs in its untrusted backfill lane, separate from the command text.
        event.channel_context = context
        if binding.config.origin.scheme == 'https' and knowledge.key_store(binding.config).is_enabled():
            event.channel_prompt = _KNOWLEDGE_HINT
        event.allow_gateway_control = not summary and text.lstrip().startswith('/')
        key = self._event_session_key(event)
        claim = self._hosted_claims[rid] = HostedClaim(chat, rid, binding.connection,
                                                      delivery=delivery, session_key=key)
        token = _hosted_delivery.set(claim)
        workspace = task = None
        try:
            try:
                await self._stage_media(attachments, event)
            except (ClientError, TimeoutError, ValueError, OSError, KeyError, TypeError):
                # No Gateway input has run. Do not silently submit an incomplete message.
                claim.final_attempted = True
                await delivery.call('finish', result={'kind': 'failed'}, expect=('finished',))
                return
            # Server admission has succeeded. Tools must also wait for Gateway acceptance.
            if workspace_allowed:
                workspace = self._workspace_turns[rid] = WorkspaceTurn(self, event, None, claim=claim)
            if await self.dispatch(event) is True:
                task = self._session_tasks.get(key)
                if task is not None:
                    if workspace is not None:
                        workspace.task = task
                    task.add_done_callback(lambda _: self._forget_turn(rid, claim, workspace))
            elif not claim.final_attempted:
                claim.final_attempted = True
                await delivery.call('finish', result={'kind': 'failed'}, expect=('finished',))
        finally:
            if workspace is not None:
                workspace.admitted.set_result(task is not None)
            _hosted_delivery.reset(token)
            if task is None:
                self._forget_turn(rid, claim, workspace)

    async def admit(self, row, connection=None):
        chat, rid = row['chat'], row['id']
        claim = None
        if self._hosted is not None:
            if connection is None or connection != self._connection or rid in self._hosted_claims:
                return
            claim = self._hosted_claims[rid] = HostedClaim(chat, rid, connection)
        token = _hosted_delivery.set(claim)
        accepted = False
        workspace = task = None
        post = partial(self._claim_post, claim=claim)
        try:
            try:
                event = self.claim_event(chat, rid, row['text'], row['title'],
                                         knowledge=row.get('knowledge') is True)
                if capability := row.get('workspace_capability'):
                    workspace = self._workspace_turns[rid] = WorkspaceTurn(self, event, capability, post)
                accepted = await self.dispatch(event, row.get('attachments', ()))
                if accepted and (workspace is not None or claim is not None):
                    task = self._session_tasks.get(self._event_session_key(event))
                    if workspace is not None:
                        workspace.task = task
                    if task is not None:
                        task.add_done_callback(lambda _: self._forget_turn(rid, claim, workspace))
            except Exception:
                if self._hosted is None:
                    log.exception('Hermes admission did not complete')
                else:
                    log.warning('Hermes integration admission did not complete')
            confirmed = False
            try:
                await post('admission', {'id': rid, 'accepted': accepted is True})
                confirmed = accepted is True
            except (ClientError, TimeoutError):
                log.warning('Admission not confirmed to platform; request will not be replayed')
            finally:
                if workspace is not None:
                    workspace.admitted.set_result(confirmed)
                    if not confirmed and self._workspace_turns.get(rid) is workspace:
                        self._workspace_turns.pop(rid)
        finally:
            _hosted_delivery.reset(token)
            if task is None:
                self._forget_turn(rid, claim, workspace)
                if not accepted and claim is not None and self._hosted_claims.get(rid) is claim:
                    self._hosted_claims.pop(rid)

    def _forget_turn(self, rid, claim, workspace):
        if claim is not None:
            # The Gateway can hand off final delivery after the session task has exited.
            # Only the exact ledgered final retains authority; not progress or workspace.
            claim.processing_finished = True
            if claim.final_attempted and self._hosted_claims.get(rid) is claim:
                self._hosted_claims.pop(rid)
        if workspace is not None and self._workspace_turns.get(rid) is workspace:
            self._workspace_turns.pop(rid)

    def claim_event(self, chat, rid, text, title, *, knowledge=False):
        source = self.build_source(chat, chat_name=title, user_id='owner',
                                   user_name='Owner', message_id=rid)
        event = MessageEvent(text=text, source=source, message_id=rid, user_id='owner',
                             allow_gateway_control=True)
        if knowledge:
            # Ephemeral per-event system context (D7): not stored as the message, not a title input.
            event.channel_prompt = _KNOWLEDGE_HINT
        return event

    async def _knowledge_hello(self, connection, config=None):
        """Declares knowledge_v1 for this consumer; never blocks chat if it fails."""
        if self._hosted is None:
            return
        try:
            # A new pairing is confirmed only after its first claim; use the grant that just connected.
            if config is None:
                config = self._pairing.active_config() if self._pairing is not None else hosted_config()
            if config is None:
                return
            hello = await knowledge.request(config, {'op': 'hello', 'features': [knowledge.FEATURE]}, connection)
            store = knowledge.key_store()
            if hello.get('status') == 'ok' and hello.get('enabled') is True:
                store.save_hello(hello)
            else:
                store.clear()
        except (ClientError, TimeoutError, OSError, TypeError, ValueError):
            log.warning('Mimir knowledge base status is unavailable')

    async def _register_knowledge_key(self, row):
        """Generates (once per request ID) and reports the Agent's Git public key."""
        request_id = row.get('request_id')
        try:
            if not isinstance(request_id, str):
                return
            config = self._pairing.active_config() if self._pairing is not None else hosted_config()
            if config is None:
                return
            public_key = knowledge.key_store().public_key_for(request_id)
            result = await knowledge.request(config, {'op': 'register_key', 'request_id': request_id,
                                                      'public_key': public_key})
            if result.get('status') != 'ok':
                log.warning('Mimir did not accept the knowledge key report')
        except (ClientError, TimeoutError, OSError, TypeError, ValueError):
            log.warning('Mimir knowledge key report did not complete; it will be requested again')

    async def dispatch(self, event, attachments=()):
        if event.get_command() in ('approve', 'deny'):
            # Legacy or noncanonical slash input must never resolve today's prompt.
            await self._claim_post('final', {'chat': event.source.chat_id, 'id': event.message_id,
                                             'text': 'Expired approval reply. Not sent to Hermes.'},
                                   claim=_hosted_delivery.get())
            return True
        await self._stage_media(attachments, event)
        # The previous final can commit just before its Hermes session guard releases.
        previous = self._session_tasks.get(self._event_session_key(event))
        if previous is not None:
            await asyncio.wait({previous})
        claim = _hosted_delivery.get()
        if claim is not None and ((claim.delivery and self._live_hosted_claim(claim.chat, claim=claim) is not claim)
                                  or (not claim.delivery and claim.connection != self._connection)):
            raise ClientError('Mimir integration claim expired before delivery')
        await self.handle_message(event)
        return getattr(event, '_gateway_accepted', False)

    async def _send_exec_approval_prompt(self, prompt):
        if self._multi is not None:
            return self._multi.prompt(prompt, self._live_hosted_claim(prompt.chat_id))
        if not prompt.request_id or not prompt.session_key or (prompt.metadata or {}).get('thread_id'):
            return SendResult(success=False, error='Missing scoped approval request')
        key = str(uuid4())
        commands = {'once': '/approve', 'session': '/approve session', 'deny': '/deny'}
        offered = [commands[c] for c in prompt.choices if c in commands]
        text = (f'Hermes requests approval\n{prompt.description}\n\n{prompt.command}\n\n'
                f'Reply before the request expires: {", ".join(offered)}')
        if len(text) > self.MAX_MESSAGE_LENGTH:
            return SendResult(success=False, error='Approval command does not fit in full')
        claim = self._live_hosted_claim(prompt.chat_id)
        result = await self._post_update(prompt.chat_id, None, key, 'progress', text, claim=claim)
        if result and result.success:
            self._cards[key] = (prompt, claim)
        return result or SendResult(success=False, error='No active turn for approval')

    def _live_cards(self):
        from tools.approval import (
            ack_gateway_approval,
        )
        cards = []
        for key, (p, claim) in list(self._cards.items()):
            if (self._card_claim_live(p.chat_id, claim)
                    and ack_gateway_approval(p.session_key, p.request_id)):
                cards.append({'id': key, 'chat': p.chat_id,
                              'choices': [c for c in p.choices if c in ('once', 'session', 'deny')]})
            else:
                self._cards.pop(key)
        return cards

    def _card_claim_live(self, chat, claim):
        return self._hosted is None or (claim is not None and claim.connection == self._connection
                                       and self._live_hosted_claim(chat, claim=claim) is claim)

    async def _answer_card(self, row):
        from tools.approval import (
            resolve_gateway_approval_card,
        )
        key, choice = row['approval'], row['choice']
        card = self._cards.get(key)
        if card is None:
            return
        p, claim = card
        if (row['chat'] != p.chat_id or choice not in p.choices or choice not in ('once', 'session', 'deny')
                or not self._card_claim_live(p.chat_id, claim)):
            return
        self._cards.pop(key)
        count = resolve_gateway_approval_card(p.session_key, choice, p.request_id,
                                              actor_id='owner', extra=self.config.extra)
        status = f'Hermes received your decision: {choice}.' if count else 'Approval expired or not permitted. No decision applied.'
        await self._post_update(p.chat_id, None, key, 'progress', f'{status}\n\n{p.command}', claim=claim)

    async def get_chat_info(self, chat_id):
        return {'name': chat_id, 'type': 'dm'}

    async def send_final_ledgered(self, event, session_key, text_content, metadata, *, reply_to,
                                  is_ephemeral_response=False):
        # Tag only the core's final-text lane, not every notify-worthy/status send.
        # Bind the bytes too: core may try sending different plain fallback text.
        rid = event.ledger_message_id or event.message_id
        meta = dict(metadata or {})
        if rid and rid == reply_to and not event.source.thread_id and not is_ephemeral_response:
            meta['_rothcold_final'] = (event.source.chat_id, rid, text_content)
        return await super().send_final_ledgered(event, session_key, text_content, meta,
                                                 reply_to=reply_to, is_ephemeral_response=is_ephemeral_response)

    def _unconfirmed_send(self, operation):
        error = f'Mimir platform did not confirm {operation}'
        if self._hosted is not None or self._multi is not None:
            # The pinned Gateway treats a lost/timed-out receipt as terminal,
            # unlike generic failures that trigger a second, plain-text send.
            error += ' (receipt timed out or was not received)'
        return SendResult(success=False, error=error)

    async def _post_update(self, chat_id, turn_id, update_id, kind, content, *, claim=None):
        if self._multi is not None and (len(content) > 4000 or '\0' in content):
            return SendResult(success=False, error='Unsupported Mimir activity')
        payload = {'chat': str(chat_id), 'id': update_id, 'kind': kind, 'text': content}
        if self._hosted is not None or self._multi is not None:
            claim = self._live_hosted_claim(chat_id, turn_id, claim=claim)
            if claim is None:
                return None
            turn_id = claim.turn
        if turn_id:
            payload['turn'] = str(turn_id)
        try:
            await self._claim_post('update', payload, claim=claim)
        except ClientResponseError as exc:
            if exc.status == 409:
                return None
            return self._unconfirmed_send('update')
        except (ClientError, TimeoutError):
            return self._unconfirmed_send('update')
        return SendResult(success=True, message_id=update_id)

    async def edit_message(self, chat_id, message_id, content, *, finalize=False, metadata=None):
        meta = metadata or {}
        if (self.client and message_id and not meta.get('thread_id')
                and isinstance(content, str) and 0 < len(content) <= self.MAX_MESSAGE_LENGTH):
            # v2 activity IDs are immutable; a progress edit appends a new step.
            update_id = str(uuid4()) if self._multi is not None else str(message_id)
            result = await self._post_update(chat_id, None, update_id, 'progress', content)
            if result is not None:
                return result
        return SendResult(success=False, error='Unsupported progress edit')

    def _push_limit(self):
        return multi_agent.PUSH_LIMIT if self._multi is not None else self.MAX_MESSAGE_LENGTH

    def _partial_push_failure(self, delivered, total):
        error = f'Mimir platform did not confirm delivery after {len(delivered)} of {total} parts'
        if self._hosted is not None or self._multi is not None:
            error += ' (receipt timed out or was not received)'
        return SendResult(
            success=False,
            message_id=delivered[-1],
            error=error,
            continuation_message_ids=tuple(delivered[:-1]),
            raw_response={
                'partial_overflow': True,
                'delivered_chunks': len(delivered),
                'total_chunks': total,
                'last_message_id': delivered[-1],
                'delivered_message_ids': tuple(delivered),
                'continuation_message_ids': tuple(delivered[:-1]),
            },
        )

    async def on_processing_complete(self, event, outcome):
        chat = event.source.chat_id
        rid = event.ledger_message_id or event.message_id
        # If commentary dedup suppressed send_final_ledgered, commit the stashed final text here.
        streamed = getattr(event, '_streamed_final_response', None)
        if (self.client and rid and isinstance(streamed, str) and 0 < len(streamed) <= self._push_limit()):
            try:
                await self._claim_post('final', {'chat': chat, 'id': rid, 'text': streamed},
                                       claim=self._final_claim(chat, rid))
            except (ClientError, TimeoutError):
                log.warning('Mimir platform did not confirm deduped final delivery')

    async def _post_push(self, chat_id, content):
        if (self._hosted is not None or self._multi is not None) and '\0' in content:
            return SendResult(success=False, error='Unsupported or conflicting text delivery')
        chunks = _split_push_chunks(content, self._push_limit())
        if not chunks:
            return SendResult(success=False, error='Unsupported or conflicting text delivery')
        target = str(chat_id)
        delivered = []
        total = len(chunks)
        for chunk in chunks:
            pid = str(uuid4())
            try:
                claim = _hosted_delivery.get()
                if claim is not None and (self._live_hosted_claim(claim.chat, claim=claim) is not claim
                                          or (not claim.delivery and claim.connection != self._connection)):
                    raise ClientError('Mimir integration claim expired')
                if self._multi is not None:
                    await self._multi.push(target, chunk, pid)
                else:
                    await self.post('push', {'chat': target, 'id': pid, 'text': chunk})
            except (ClientError, TimeoutError):
                if delivered:
                    return self._partial_push_failure(delivered, total)
                return self._unconfirmed_send('delivery')
            delivered.append(f'push:{pid}')
        if len(delivered) == 1:
            return SendResult(success=True, message_id=delivered[0])
        return SendResult(
            success=True,
            message_id=delivered[-1],
            continuation_message_ids=tuple(delivered[:-1]),
            raw_response={'message_ids': list(delivered)},
        )

    async def send(self, chat_id, content, reply_to=None, metadata=None):
        meta = metadata or {}
        if not (self.client and not meta.get('thread_id') and not meta.get('non_conversational')
                and isinstance(content, str) and content):
            return SendResult(success=False, error='Unsupported or conflicting text delivery')
        if reply_to and meta.get('_rothcold_final') == (chat_id, reply_to, content):
            if len(content) > self._push_limit():
                return SendResult(success=False, error='Unsupported or conflicting text delivery')
            try:
                await self._claim_post('final', {'chat': chat_id, 'id': reply_to, 'text': content},
                                       claim=self._final_claim(chat_id, reply_to))
            except (ClientError, TimeoutError):
                return self._unconfirmed_send('delivery')
            return SendResult(success=True, message_id=f'reply:{reply_to}')
        if not reply_to and '_rothcold_final' not in meta:
            if meta.get('notify') or (isinstance(meta.get('job_id'), str) and bool(meta['job_id'])):
                return await self._post_push(chat_id, content)
            if meta.get('_interim_send'):
                if len(content) > self.MAX_MESSAGE_LENGTH:
                    return SendResult(success=False, error='Unsupported or conflicting text delivery')
                result = await self._post_update(
                    chat_id, meta.get('reply_to_message_id'), str(uuid4()), 'commentary', content)
                return result or SendResult(success=False, error='No active turn for interim update')
            if len(content) <= self.MAX_MESSAGE_LENGTH:
                result = await self._post_update(chat_id, None, str(uuid4()), 'progress', content)
                if result is not None:
                    return result
            elif self._hosted is None and self._multi is None and _SESSION_TURN_EVENT.get() is not None:
                return SendResult(success=False, error='Unsupported or conflicting text delivery')
            if self._hosted is None and self._multi is None:
                return await self._post_push(chat_id, content)
            # The pinned Gateway recovers deferred finals as unmarked sends,
            # indistinguishable from a bare home-channel message. Never relabel these as pushes.
            return SendResult(success=False, error='Hosted delivery requires an active turn or explicit push',
                              error_kind='forbidden')
        return SendResult(success=False, error='Unsupported or conflicting text delivery')
