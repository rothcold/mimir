"""Workspace management is available only while the adapter's admitted event is live."""

import asyncio
import json
import weakref

from aiohttp import ClientError, ClientResponseError
from gateway.session_context import (  # pyright: ignore[reportMissingImports]
    _SESSION_TURN_EVENT,
    _bound_session_value,
    async_delivery_supported,
)

TOOL = 'rothcold_workspace'
OPERATIONS = {
    'list': (),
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
        'Manage categories and threads for the live Rothcold owner. List active names and stable IDs, '
        'or create, rename or archive by exact ID. Creating a thread makes an empty named thread; '
        'target_id is its destination category ID. Do not guess IDs; use list to resolve them.'
    ),
    'parameters': {
        'type': 'object',
        'properties': {
            'operation': {'type': 'string', 'enum': list(OPERATIONS)},
            'target_id': {'type': 'string', 'description': 'Exact category or thread ID from list.'},
            'name': {'type': 'string', 'description': 'Name or title for create/rename, at most 80 characters.'},
        },
        'required': ['operation'],
        'additionalProperties': False,
    },
}
DENIED = {'error': 'Workspace management requires a live, admitted Rothcold owner turn.'}
UNCERTAIN = {'error': 'Workspace request not confirmed. Check list before retrying; do not assume it failed.'}


class WorkspaceTurn:
    def __init__(self, adapter, event, capability):
        self.adapter = adapter
        self.client = adapter.client
        self.event = event
        self.chat = event.source.chat_id
        self.turn = event.message_id
        self.capability = capability
        self.admitted: asyncio.Future[bool] = asyncio.get_running_loop().create_future()
        self.task: asyncio.Task | None = None

    async def call(self, source, args):
        # The model worker can start before /adapter/admission returns.
        if (not await asyncio.shield(self.admitted) or self.task is None or self.task.done()
                or self.adapter.client is not self.client or self.event.user_id != 'owner'
                or source.chat_id != self.chat or source.message_id != self.turn):
            return DENIED
        try:
            return await self.adapter.post('workspace', {
                'chat': self.chat, 'turn': self.turn, 'capability': self.capability, 'action': args,
            })
        except ClientResponseError as exc:
            return {
                400: {'error': 'Invalid workspace operation, ID or name.'},
                401: DENIED,
                404: {'error': 'Workspace target does not exist.'},
                409: {'error': 'Workspace conflict: check active targets, duplicate category names, and limits. General cannot be archived.'},
            }.get(exc.status, UNCERTAIN)
        except (ClientError, TimeoutError):
            return UNCERTAIN


def invoke(args, *, turn_origin=None, **_):
    from .adapter import RothcoldAgent

    # Hermes rehydrates its admitted event; restore_provenance reinstates the owning adapter
    # reference. Both that reference and the bound actor are required, never env fallbacks.
    event = _SESSION_TURN_EVENT.get()
    if (turn_origin is not None or event is None or event.internal or not async_delivery_supported()
            or event.user_id != 'owner' or _bound_session_value('HERMES_SESSION_ACTOR_ID') != 'owner'):
        return json.dumps(DENIED)
    source = event.source
    if (source.platform.value != 'rothcold_agent' or source.chat_type != 'dm' or source.thread_id
            or source.is_bot or source.delivered_via_upstream_relay or source.user_id != 'owner'
            or not event.message_id or event.message_id != source.message_id):
        return json.dumps(DENIED)
    adapter_ref = getattr(source, '_transport_adapter_ref', None)
    adapter = adapter_ref() if isinstance(adapter_ref, weakref.ReferenceType) else None
    if not isinstance(adapter, RothcoldAgent):
        return json.dumps(DENIED)
    loop = adapter._workspace_loop
    if loop is None or loop.is_closed():
        return json.dumps(DENIED)
    operation = args.get('operation')
    fields = OPERATIONS.get(operation) if isinstance(operation, str) else None
    if (fields is None or set(args) != {'operation', *fields}
            or any(not isinstance(args[key], str) for key in fields)):
        return json.dumps({'error': 'Invalid workspace operation arguments. Use the documented fields only.'})

    async def call():
        scope = adapter._workspace_turns.get(event.message_id)
        return await scope.call(source, args) if scope is not None else DENIED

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
