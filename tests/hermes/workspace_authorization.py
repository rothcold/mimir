"""Synthetic pinned Hermes events, checked against the isolated Gateway's real bridge."""

import asyncio
import json
import os
import weakref
from dataclasses import replace
from pathlib import Path
from typing import Any
from unittest.mock import patch

from gateway.config import Platform, PlatformConfig
from gateway.platforms.event import MessageEvent
from gateway.session import SessionSource
from gateway.session_context import (
    _SESSION_TURN_EVENT,
    reset_session_vars,
    set_session_vars,
)
from hermes_cli.plugins import discover_plugins
from rothcold_agent.adapter import RothcoldAgent
from rothcold_agent.workspace_management import WorkspaceTurn, _valid_action, invoke


async def assert_workspace_authorization(adapter_post, proof):
    posted = []

    class FixtureAdapter(RothcoldAgent):
        async def post(self, route, data):
            posted.append((route, data['action']['operation']))
            status, body = await asyncio.to_thread(adapter_post, route, data)
            assert status == 200
            return body

    class ObservedAdmission(WorkspaceTurn):
        async def call(self, event, args):
            entered.set()
            return await super().call(event, args)

    discover_plugins()
    adapter = FixtureAdapter(PlatformConfig())
    adapter._workspace_loop = asyncio.get_running_loop()
    original = MessageEvent(text='Synthetic owner input', user_id='owner', message_id=proof['turn'],
                            source=SessionSource(platform=adapter.platform, chat_id=proof['chat'],
                                                 user_id='owner', message_id=proof['turn']))
    live = asyncio.create_task(asyncio.Event().wait())
    entered = asyncio.Event()
    actions = [{'operation': 'list'}, {'operation': 'list_categories'}, {'operation': 'list_threads', 'category_id': 'general'},
               {'operation': 'create_category', 'name': 'Unauthorized boundary fixture'}]
    denied = {'error': 'Workspace management requires a live, admitted Rothcold owner turn.'}

    def rehydrate(*, platform=adapter.platform, chat_type='dm', internal=False, user_id='owner'):
        source = replace(original.source, platform=platform, chat_type=chat_type)
        vars(source)['_transport_adapter_ref'] = weakref.ref(adapter)
        return replace(original, source=source, internal=internal, user_id=user_id)

    async def invoke_bound(event, args, **bound):
        set_session_vars(turn_event=event, user_id='owner', **bound)
        try:
            return json.loads(await asyncio.to_thread(invoke, args))
        finally:
            reset_session_vars()

    def claim(*, admitted=True, task: asyncio.Task[Any] | None = live):
        scope = ObservedAdmission(adapter, original, proof['capability'])
        scope.task = task
        if admitted:
            scope.admitted.set_result(True)
        adapter._workspace_turns[proof['turn']] = scope
        return scope

    try:
        claim()
        # Positive control: the matching rehydrated owner event can read through the real bridge.
        before = await invoke_bound(rehydrate(), actions[0], actor_id='owner', cron_session='')
        assert set(before) == {'categories', 'threads'}
        for action, key in [(actions[1], 'categories'), (actions[2], 'threads')]:
            page = await invoke_bound(rehydrate(), {**action, 'cursor': '9223372036854775807'}, actor_id='owner', cron_session='')
            assert page == {key: [], 'next_cursor': None}
        vectors = json.loads((Path(__file__).resolve().parents[1] / 'fixtures/workspace-listing.json').read_text())
        for action in vectors['valid']:
            assert _valid_action(action), action
        for action in vectors['invalid']:
            reply = await invoke_bound(rehydrate(), action, actor_id='owner', cron_session='')
            assert 'Invalid workspace operation arguments' in reply.get('error', ''), (action, reply)
            # Bypass plugin validation, not authorization: the same accepted claim must reach the HTTP parser.
            status, _ = await asyncio.to_thread(adapter_post, 'workspace', {**proof, 'action': action})
            assert status == 400, (action, status)
        reply = await invoke_bound(rehydrate(), {'operation': 'create_category', 'name': 'Bad cursor', 'cursor': '1'},
                                   actor_id='owner', cron_session='')
        assert 'Invalid workspace operation arguments' in reply.get('error', '')
        cases = [
            ('group', rehydrate(chat_type='group'), 'owner', ''),
            ('other platform', rehydrate(platform=Platform.SLACK), 'owner', ''),
            ('internal', rehydrate(internal=True), 'owner', ''),
            ('cron', rehydrate(), 'owner', '1'),
            ('non-owner event', rehydrate(user_id='guest'), 'owner', ''),
            ('non-owner bound actor', rehydrate(), 'guest', ''),
            ('mixed actor', rehydrate(user_id=''), 'owner', ''),
        ]
        for name, event, actor, cron in cases:
            for action in actions:
                assert await invoke_bound(event, action, actor_id=actor, cron_session=cron) == denied, name

        with patch.dict(os.environ, HERMES_SESSION_ACTOR_ID='owner', HERMES_CRON_SESSION=''):
            # A real-looking event without bound actor/cron context cannot borrow either from env.
            token = _SESSION_TURN_EVENT.set(rehydrate())
            try:
                for action in actions:
                    assert json.loads(await asyncio.to_thread(invoke, action)) == denied
            finally:
                _SESSION_TURN_EVENT.reset(token)

        done = asyncio.create_task(asyncio.sleep(0))
        await done
        for task in (None, done):
            claim(task=task)
            for action in actions:
                assert await invoke_bound(rehydrate(), action, actor_id='owner', cron_session='') == denied

        # The initial worker check succeeds. Hermes then folds another sender into the bound event
        # while the adapter is waiting for admission. The separate original event stays unchanged.
        for action in actions:
            entered.clear()
            scope = claim(admitted=False)
            event = rehydrate()
            request = asyncio.create_task(invoke_bound(event, action, actor_id='owner', cron_session=''))
            try:
                await asyncio.wait_for(entered.wait(), timeout=5)
                event.absorb_turn_input(rehydrate(user_id='guest'))
                assert event.user_id == '' and original.user_id == 'owner'
            finally:
                scope.admitted.set_result(True)
                result = await request
            assert result == denied

        assert posted == [('workspace', action['operation']) for action in actions[:3]], posted
        assert await asyncio.to_thread(adapter_post, 'workspace', proof) == (200, before)
    finally:
        live.cancel()
        await asyncio.gather(live, return_exceptions=True)
