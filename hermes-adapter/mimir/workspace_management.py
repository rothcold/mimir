"""Workspace management is available only while the adapter's admitted event is live."""

import asyncio
import json
import re
import weakref

from aiohttp import (
    ClientError,
    ClientResponseError,
)
from gateway.session_context import (
    _SESSION_TURN_EVENT,
    _bound_session_value,
    async_delivery_supported,
)

TOOL = 'mimir_workspace'
CATEGORY_ID_PATTERN = r'^[A-Za-z0-9_-]{1,36}$'
CURSOR_PATTERN = r'^[1-9][0-9]{0,18}$'
OPERATIONS = {
    'list': (),
    'list_categories': (),
    'list_threads': ('category_id',),
    'create_category': ('name',),
    'rename_category': ('target_id', 'name'),
    'archive_category': ('target_id',),
    'create_thread': ('target_id', 'name'),
    'rename_thread': ('target_id', 'name'),
    'archive_thread': ('target_id',),
}
SCHEMA = {
    'name': TOOL,
    'description': (
        'Manage categories and threads for the live Mimir owner. Use list_categories for active category IDs and names. '
        'Use list_threads with category_id for active thread IDs and titles in that category, not message history. '
        'Both return at most 32 entries. Omit cursor on the first call; pass next_cursor to the same query until null. '
        'list gives the legacy combined directory. Use exact IDs for mutations; create_thread makes an empty named thread.'
    ),
    'parameters': {
        'type': 'object',
        'properties': {
            'operation': {'type': 'string', 'enum': list(OPERATIONS)},
            'category_id': {'type': 'string', 'pattern': CATEGORY_ID_PATTERN,
                            'description': 'Required only for list_threads. Use an ID from list_categories.'},
            'cursor': {'type': 'string', 'pattern': CURSOR_PATTERN,
                       'description': 'Optional only for list_categories/list_threads. Copy next_cursor from the prior page.'},
            'target_id': {'type': 'string', 'description': 'Target category or thread ID for mutations; destination category for create_thread.'},
            'name': {'type': 'string', 'description': 'Name or title for create/rename, at most 80 characters.'},
        },
        'required': ['operation'],
        'additionalProperties': False,
    },
}
DENIED = {'error': 'Workspace management requires a live, admitted Mimir owner turn.'}
UNCERTAIN = {'error': 'Workspace request not confirmed. Check list before retrying; do not assume it failed.'}


class WorkspaceTurn:
    def __init__(self, adapter, event, capability, post=None, *, claim=None):
        self.adapter = adapter
        self.client = adapter.client
        self.post = adapter.post if post is None else post
        self.chat = event.source.chat_id
        self.turn = event.message_id
        self.capability = capability
        self.claim = claim
        self.admitted: asyncio.Future[bool] = asyncio.get_running_loop().create_future()
        self.task: asyncio.Task | None = None

    async def call(self, event, args):
        # Admission can yield while Hermes folds another actor into the bound event.
        if not await asyncio.shield(self.admitted) or _bound_owner_adapter(event) is not self.adapter:
            return DENIED
        if (self.task is None or self.task.done() or self.adapter.client is not self.client
                or self.adapter._workspace_turns.get(self.turn) is not self
                or event.source.chat_id != self.chat or event.message_id != self.turn):
            return DENIED
        try:
            if self.claim is not None:
                if (self.claim.delivery is None or self.adapter._live_hosted_claim(
                        self.chat, self.turn, claim=self.claim) is not self.claim):
                    return DENIED
                answer = await self.claim.delivery.call('workspace', action=args, expect=('workspace',))
                result = answer.get('result')
                return result if isinstance(result, dict) else UNCERTAIN
            return await self.post('workspace', {
                'chat': self.chat, 'turn': self.turn, 'capability': self.capability, 'action': args,
            })
        except ClientResponseError as exc:
            return {
                400: {'error': 'Invalid workspace operation, ID or name.'},
                401: DENIED,
                403: DENIED if self.claim is not None else UNCERTAIN,
                404: {'error': 'Workspace target does not exist.'},
                409: {'error': 'Workspace conflict: check active targets, duplicate category names, and limits. General cannot be archived.'},
            }.get(exc.status, UNCERTAIN)
        except (ClientError, TimeoutError):
            return UNCERTAIN


def _bound_owner_adapter(event):
    from .adapter import RothcoldAgent

    # Native Gateway turns bind an explicit non-cron marker. Never fall back to process env.
    if (event is None or event is not _SESSION_TURN_EVENT.get() or event.internal
            or _bound_session_value('HERMES_CRON_SESSION') != '' or not async_delivery_supported()
            or event.user_id != 'owner' or _bound_session_value('HERMES_SESSION_ACTOR_ID') != 'owner'):
        return None
    source = event.source
    if (source is None or source.platform is None or source.platform.value != 'mimir'
            or source.chat_type != 'dm' or source.thread_id or source.is_bot
            or source.delivered_via_upstream_relay or source.user_id != 'owner'
            or not event.message_id or event.message_id != source.message_id):
        return None
    # Hermes rehydrates the admitted event and restores the verified transport adapter reference.
    adapter_ref = getattr(source, '_transport_adapter_ref', None)
    adapter = adapter_ref() if isinstance(adapter_ref, weakref.ReferenceType) else None
    return adapter if isinstance(adapter, RothcoldAgent) else None


def _valid_action(args):
    operation = args.get('operation')
    required = OPERATIONS.get(operation) if isinstance(operation, str) else None
    if required is None:
        return False
    keys = set(args)
    if operation in ('list_categories', 'list_threads') and 'cursor' in keys:
        cursor = args['cursor']
        if not isinstance(cursor, str) or not re.fullmatch(CURSOR_PATTERN, cursor) or int(cursor) > 2**63 - 1:
            return False
        keys.remove('cursor')
    if keys != {'operation', *required} or not all(isinstance(args[k], str) for k in required):
        return False
    return operation != 'list_threads' or re.fullmatch(CATEGORY_ID_PATTERN, args['category_id']) is not None


def invoke(args, *, turn_origin=None, **_):
    event = _SESSION_TURN_EVENT.get()
    adapter = _bound_owner_adapter(event) if turn_origin is None else None
    if adapter is None:
        return json.dumps(DENIED)
    loop = adapter._workspace_loop
    if loop is None or loop.is_closed():
        return json.dumps(DENIED)
    if not _valid_action(args):
        return json.dumps({'error': 'Invalid workspace operation arguments. Use the documented fields only.'})

    async def call():
        scope = adapter._workspace_turns.get(event.message_id)
        return await scope.call(event, args) if scope is not None else DENIED

    # The model worker submits to the adapter loop, which owns the live task and HTTP client.
    try:
        running_loop = asyncio.get_running_loop()
    except RuntimeError:
        running_loop = None
    if running_loop is loop:
        return json.dumps(DENIED)
    request = call()
    try:
        future = asyncio.run_coroutine_threadsafe(request, loop)
    except RuntimeError:
        request.close()
        return json.dumps(DENIED)
    try:
        return json.dumps(future.result(timeout=12))
    except TimeoutError:
        future.cancel()
        return json.dumps(UNCERTAIN)
