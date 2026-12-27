"""Isolated Mimir v2 contract checks using the pinned Hermes adapter dispatch and approval queue."""

import asyncio
import json
import os
import secrets
import ssl
import sys
import unittest
import weakref
from contextlib import asynccontextmanager
from dataclasses import replace
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch
from uuid import uuid4

ROOT = Path(__file__).resolve().parents[2]
PROFILE = Path(os.environ.get('HERMES_HOME', '/'))
if PROFILE.parent.parent != ROOT or not PROFILE.parent.name.startswith('.test-hermes-multi.'):
    raise RuntimeError('Run script/test-hermes-multi in a disposable home')


def local_only(event, args):
    if event in ('socket.connect', 'socket.bind') and (isinstance(args[1], str) or args[1][0] != '127.0.0.1'):
        raise AssertionError('Only the loopback fixture is permitted')
    if event == 'socket.connect' and args[1][1] == 8766:
        raise AssertionError('Never contact an existing Mimir listener')
    if event == 'socket.getaddrinfo' and args[0] != '127.0.0.1':
        raise AssertionError('External lookup refused')


sys.addaudithook(local_only)
from aiohttp import ClientError, ClientSession, TCPConnector, web  # noqa: E402
from gateway.authz_mixin import GatewayAuthorizationMixin  # noqa: E402
from gateway.config import GatewayConfig, Platform, PlatformConfig  # noqa: E402
from gateway.delivery import DeliveryRouter, DeliveryTarget, PartialDeliveryError  # noqa: E402
from gateway.platform_registry import platform_registry  # noqa: E402
from gateway.platforms._shared import PARTIAL, delivery_state  # noqa: E402
from gateway.platforms.base import BasePlatformAdapter, SendResult  # noqa: E402
from gateway.run_inbound import GatewayInboundMixin  # noqa: E402
from gateway.session_context import reset_session_vars, set_session_vars  # noqa: E402
from hermes_cli.plugins import PluginManager  # noqa: E402
from tools.approval_gateway_wait import _await_gateway_decision  # noqa: E402

ORIGIN = 'http://127.0.0.1:8766'
TOKEN = secrets.token_urlsafe(32)
DEVICE = secrets.token_urlsafe(32)
ENV = {'ROTHCOLD_AGENT_MODE': 'multi', 'ROTHCOLD_AGENT_INTEGRATION_ENDPOINT': ORIGIN,
       'ROTHCOLD_AGENT_ALLOWED_USERS': 'owner', 'ROTHCOLD_AGENT_INTEGRATION_TOKEN': TOKEN}


def setUpModule():
    manager = PluginManager()
    manifest, = manager._scan_directory(PROFILE / 'plugins', 'user')
    assert manager._gate_manifest(manifest, set(), {'mimir'})
    manager._load_plugin(manifest)
    assert platform_registry.get('mimir')


def task(rid='delivery', **values):
    return {'op': 'task', 'task': {'chat': 'thread', 'delivery': rid, 'claim': 'claim-' + rid,
                                   'round': 'current', 'author': None, 'text': 'Hello',
                                   'mode': 'direct', 'attachments': [], **values}}


class Runtime(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.enterContext(patch.dict(os.environ, ENV))
        adapter = platform_registry.create_adapter('mimir', PlatformConfig(enabled=True))
        if adapter is None:
            self.fail('Pinned Hermes did not create the staged Mimir adapter')
        self.adapter = adapter
        self.module = sys.modules[type(self.adapter).__module__]
        self.multi = self.module.multi_agent
        self.workspace = sys.modules[self.module.WorkspaceTurn.__module__]
        self.enterContext(patch.object(self.multi, 'gateway_slash_catalog', return_value={
            'commands': ['help', 'approve', 'deny'], 'skills': ['fixture']}))
        self.requests = []
        self.jobs = []
        self.errors = []
        self.generation = 'one'
        self.agent = str(uuid4())
        self.connection = None
        self.push_connection = None
        self.poll_status = 'approved'
        self.drop = None
        self.drop_on_push = None
        self.push_attempts = 0
        self.decision = 'once'
        app = web.Application()
        self.knowledge = self.module.knowledge
        self.key_request = str(uuid4())
        self.knowledge_enabled = True
        self.reject_knowledge = False
        self.https_port = None
        self.file = {'id': str(uuid4()), 'size': 4, 'kind': 'file', 'mime': 'text/plain', 'filename': 'fixture.txt'}
        app.router.add_get('/integration/v2/attachments/{id}', self.download)
        app.router.add_post('/{path:.*}', self.handle)
        runner = web.AppRunner(app)
        self.runner = runner
        await runner.setup()
        self.addAsyncCleanup(runner.cleanup)
        await web.TCPSite(runner, '127.0.0.1', 0).start()
        port = runner.addresses[0][1]
        resolve = TCPConnector._resolve_host

        # Preserve the exact production URL, Host and Origin without touching an existing API.
        async def fixture(connector, host, requested_port, *args, **kwargs):
            if self.https_port and requested_port == self.https_port:
                return await resolve(connector, host, requested_port, *args, **kwargs)
            self.assertEqual((host, requested_port), ('127.0.0.1', 8766))
            return await resolve(connector, host, port, *args, **kwargs)

        self.enterContext(patch.object(TCPConnector, '_resolve_host', fixture))
        self.addAsyncCleanup(self.adapter.disconnect)

    async def asyncTearDown(self):
        self.assertEqual(self.errors, [])

    async def hosted(self):
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tmp = PROFILE.parent / 'tmp'
        tls.load_cert_chain(tmp / 'cert.pem', tmp / 'key.pem')
        old = set(self.runner.addresses)
        await web.TCPSite(self.runner, '127.0.0.1', 0, ssl_context=tls).start()
        self.https_port = (set(self.runner.addresses) - old).pop()[1]
        os.environ['ROTHCOLD_AGENT_INTEGRATION_ENDPOINT'] = f'https://127.0.0.1:{self.https_port}'

    async def download(self, request):
        try:
            self.assertEqual(request.match_info['id'], self.file['id'])
            self.assertEqual(request.headers.get('Origin'), None if request.secure else ORIGIN)
            self.assertEqual(request.headers.get('Authorization'), 'Bearer ' + TOKEN)
            self.assertEqual(request.headers.get('X-Rothcold-Connection'), self.connection)
            self.assertEqual(request.headers.get('X-Rothcold-Delivery'), 'file')
            self.assertEqual(request.headers.get('X-Rothcold-Claim'), 'claim-file')
            self.assertEqual(self.calls('admit')[0]['delivery'], 'file')
            self.requests.append(('download', {}))
            return web.Response(body=b'data')
        except Exception as error:
            self.errors.append(str(error))
            raise

    async def knowledge_call(self, request, body, connection):
        self.assertTrue(request.secure)
        self.assertEqual(request.headers.get('Authorization'), 'Bearer ' + TOKEN)
        if self.reject_knowledge:
            return web.Response(status=403)
        if request.path.endswith('/attachment'):
            self.assertIsNone(connection)
            self.assertEqual(request.path, '/integration/v2/knowledge/attachment')
            self.assertEqual(body['id'], self.file['id'])
            return web.Response(body=b'linked')
        self.assertEqual(request.path, '/integration/v2/knowledge')
        op = body['op']
        if op in ('hello', 'register_key'):
            self.assertEqual(connection, self.connection)
            self.assertTrue(connection)
            if op == 'hello':
                self.assertEqual(body['features'], ['knowledge_v1'])
                return web.json_response({'status': 'ok', 'enabled': self.knowledge_enabled,
                                          'git': {'known_hosts': ['test.example ssh-ed25519 AAAA']},
                                          'request_id': self.key_request})
            self.assertEqual(body['request_id'], self.key_request)
            self.assertTrue(body['public_key'].startswith('ssh-ed25519 '))
        else:
            self.assertIsNone(connection)
            if op == 'libraries':
                return web.json_response({'status': 'ok', 'libraries': [{'clone_url': 'ssh://git.example/lib'}]})
            self.assertIn(op, ('read', 'stage_conflict'))
        return web.json_response({'status': 'ok'})

    async def handle(self, request):
        try:
            raw = await request.read()
            if request.path == '/integration/v2/agent':
                self.assertEqual(request.headers.get('Content-Type'), 'application/json')
                self.assertLessEqual(len(raw), 256 * 1024)
            body = json.loads(raw)
            op = body.get('op') or request.path.rsplit('/', 1)[-1]
            self.requests.append((op, body))
            if request.secure:
                self.assertNotIn('Origin', request.headers)
            else:
                self.assertEqual(request.headers['Host'], '127.0.0.1:8766')
                self.assertEqual(request.headers['Origin'], ORIGIN)
            connection = request.headers.get('X-Rothcold-Connection')
            if request.path.startswith('/integration/v2/knowledge'):
                return await self.knowledge_call(request, body, connection)
            if op in ('start', 'poll'):
                self.assertEqual(request.path, '/pair/v2/' + op)
                self.assertIsNone(connection)
                if op == 'start':
                    self.assertNotIn('Authorization', request.headers)
                    self.assertEqual(body, {'backend': 'hermes', 'host': 'fixture', 'features': list(self.multi.FEATURES)})
                    return web.json_response({'user_code': 'ABCD-EFGH', 'device_code': DEVICE,
                                              'interval': 5, 'expires_in': 600})
                self.assertEqual(body, {})
                self.assertEqual(request.headers['Authorization'], 'Bearer ' + DEVICE)
                if self.drop == op:
                    request.transport.close()
                return web.json_response({'status': self.poll_status, 'integration_token': TOKEN})
            self.assertEqual(request.path, '/integration/v2/agent')
            self.assertEqual(request.headers['Authorization'], 'Bearer ' + TOKEN)
            if op == 'push_connect':
                self.assertIsNone(connection)
                self.assertEqual(body, {'op': 'push_connect'})
                self.push_connection = secrets.token_urlsafe(32)
                return web.json_response({'op': 'push_connected', 'connection': self.push_connection,
                                          'agent': self.agent, 'generation': self.generation})
            if op == 'connect':
                self.assertIsNone(connection)
                features = ['chat', 'history', 'approval', 'commands', 'title', 'push', 'attachments']
                self.assertEqual(body['features'], features + (['knowledge'] if request.secure else []))
                self.connection = secrets.token_urlsafe(32)
                if self.drop == 'connect':
                    self.drop = None
                    request.transport.close()
                return web.json_response({'op': 'connected', 'connection': self.connection,
                                          'agent': self.agent, 'generation': self.generation})
            if op == 'push' and self.push_connection:
                self.assertEqual(connection, self.push_connection)
            else:
                self.assertEqual(connection, self.connection)
            if op == 'claim':
                return web.json_response(self.jobs.pop(0) if self.jobs else {'op': 'idle'})
            if op in ('history', 'members'):
                key = 'older' if op == 'history' else 'after'
                cursor = body[key]
                if op == 'history':
                    self.assertEqual(body['chat'], 'thread')
                records = [{'author': 'other', 'round': 'old', 'text': '/not-executable'}] if cursor else [
                    {'round': 'previous', 'text': 'previous-page'}, {'round': 'current', 'text': 'current-round'},
                    {'round': 'later', 'text': 'queued-message'}]
                return web.json_response({'op': op, 'items': records,
                                          'older' if op == 'history' else 'next': None if cursor else '2'})
            if op in ('admit', 'update', 'approve', 'finish', 'workspace'):
                self.assertEqual(body['claim'], 'claim-' + body['delivery'])
            if op == 'push':
                self.push_attempts += 1
                self.assertTrue(isinstance(body.get('text'), str) and body['text'].strip())
                self.assertLessEqual(len(body['text']), 32000)
                self.assertNotIn('\0', body['text'])
                if self.drop_on_push == self.push_attempts:
                    request.transport.close()
            if self.drop == op:
                request.transport.close()
            if op == 'workspace':
                self.assertEqual(set(body), {'op', 'delivery', 'claim', 'action'})
                self.assertIn(body['delivery'], [item['delivery'] for item in self.calls('admit')])
                result = {'categories': [], 'threads': []} if body['action']['operation'] == 'list' else {'id': 'new'}
                return web.json_response({'op': 'workspace', 'result': result})
            if op == 'approve':
                return web.json_response({'op': 'decision', 'choice': self.decision})
            if op in ('finish', 'push'):
                return web.json_response({'op': 'finished', 'fresh': True, 'delegated': False})
            self.assertIn(op, ('admit', 'catalog', 'update', 'title'))
            return web.json_response({'op': 'ok'})
        except Exception as error:
            self.errors.append(str(error))
            raise

    def calls(self, op):
        return [body for name, body in self.requests if name == op]

    async def wait(self, op, count=1):
        try:
            async with asyncio.timeout(30):
                while len(self.calls(op)) < count:
                    await asyncio.sleep(.02)
        except TimeoutError:
            self.fail(f'Missing {op}; observed operations: {[name for name, _ in self.requests]}')

    async def test_mode_requires_explicit_safe_configuration_and_no_v1_fallback(self):
        self.assertTrue(self.module.ready())
        self.assertEqual(self.module.env_enablement()['allowed_users'], ['owner'])
        self.assertIn('error', await self.module.standalone_send(None, 'thread', 'x'))
        for endpoint in ['http://localhost:8766', ORIGIN + '/', 'https://user@host', 'https://host/path', '']:
            with patch.dict(os.environ, ROTHCOLD_AGENT_INTEGRATION_ENDPOINT=endpoint):
                self.assertFalse(self.module.ready())
                self.assertFalse(await self.adapter.connect())
        with patch.dict(os.environ, ROTHCOLD_AGENT_ADAPTER_TOKEN='x' * 32):
            self.assertFalse(self.module.ready())
        with patch.dict(os.environ, ROTHCOLD_AGENT_ALLOWED_USERS='any'):
            self.assertFalse(self.module.ready())
        with patch.dict(os.environ, ROTHCOLD_AGENT_MODE='hosted', ROTHCOLD_AGENT_INTEGRATION_ENDPOINT='https://fixture.invalid'):
            self.assertTrue(self.module.ready())
            self.assertFalse(self.multi.enabled())
        self.assertEqual(self.requests, [])

    async def test_https_has_no_origin_no_redirects_and_only_uses_v2(self):
        with patch.dict(os.environ, ROTHCOLD_AGENT_INTEGRATION_ENDPOINT='https://fixture.invalid:8769'):
            config = self.multi.configuration()

        @asynccontextmanager
        async def post(url, *, headers, allow_redirects, **kwargs):
            self.assertEqual(str(url), 'https://fixture.invalid:8769/integration/v2/agent')
            self.assertNotIn('Origin', headers)
            self.assertFalse(allow_redirects)
            self.assertEqual(headers['Authorization'], 'Bearer ' + TOKEN)
            self.assertEqual(headers['X-Rothcold-Connection'], 'session')
            yield object()

        with patch.object(self.multi.HostedTransport, 'json_response', return_value={'op': 'idle'}):
            await self.multi._request(SimpleNamespace(post=post), config, {'op': 'claim'}, 'session')
        self.assertEqual(self.requests, [])

    async def test_fresh_gateway_waits_quietly_for_first_pairing_without_creating_state(self):
        del os.environ['ROTHCOLD_AGENT_INTEGRATION_TOKEN']
        home = PROFILE / 'fresh'
        home.mkdir()
        self.enterContext(patch.object(self.multi, 'get_hermes_home', return_value=home))
        store = self.multi.configuration()
        with self.assertNoLogs(self.multi.log, level='WARNING'):
            self.assertTrue(await self.adapter.connect())
            await asyncio.sleep(0)
            self.assertFalse(store.root.exists())
            self.assertEqual(self.requests, [])
            await store.begin_multi('fixture')
            state = store.snapshot()
            state['next_poll'] = 0
            store._write(store.state, state)
            await self.wait('claim')
        self.assertEqual(store.snapshot(), {'phase': 'active', 'token': TOKEN})
        self.assertEqual(len(self.calls('poll')), 1)

    async def test_one_time_pairing_storage_endpoint_and_lost_receipt(self):
        del os.environ['ROTHCOLD_AGENT_INTEGRATION_TOKEN']
        store = self.multi.configuration()
        self.addCleanup(store.state.unlink, missing_ok=True)
        self.assertEqual((await store.begin_multi('fixture'))[1], 'ABCD-EFGH')
        self.assertEqual(store.state.stat().st_mode & 0o777, 0o600)
        self.assertNotIn(TOKEN, store.state.read_text())
        self.drop = 'poll'
        with store.locked():
            self.assertEqual(await store._poll(store.origin, store.snapshot()), {})
        self.assertEqual(store.snapshot(), {})
        self.drop = None
        await store.begin_multi('fixture')
        state = store.snapshot()
        state['next_poll'] = 0
        store._write(store.state, state)
        config = await asyncio.wait_for(store.next_connection(), 2)
        self.assertEqual(store.snapshot()['phase'], 'candidate')
        self.assertEqual(config.token, TOKEN)
        self.assertNotIn(TOKEN, repr(config))
        with patch.dict(os.environ, ROTHCOLD_AGENT_INTEGRATION_ENDPOINT='https://fixture.invalid'):
            self.assertEqual(self.multi.configuration().snapshot(), {})
        self.drop = 'connect'
        self.assertTrue(await self.adapter.connect())
        await self.wait('claim')
        self.assertEqual(store.snapshot(), {'phase': 'active', 'token': TOKEN})
        self.assertEqual(len(self.calls('connect')), 2)
        self.assertEqual(len(self.calls('poll')), 2)

    async def test_standalone_push_does_not_take_over_polling_or_replay(self):
        await self.hosted()
        self.assertTrue(await self.adapter.connect())
        await self.wait('claim')
        binding = self.adapter._multi.current
        target = binding.prefix + 'thread'
        send = self.module.standalone_send
        for invalid in ('thread', binding.prefix, target + ' ', ' ' + target, target + '/sub'):
            self.assertIn('error', await send(None, invalid, 'test'))
        self.assertIn('error', await send(None, target, 'test', thread_id='nested'))
        self.assertIn('error', await send(None, target, ''))
        self.assertEqual(self.calls('push_connect'), [])
        result = await send(None, target, 'notice')
        self.assertTrue(result['success'])
        self.assertEqual(result['chat_id'], target)
        self.assertEqual(self.calls('push'), [{'op': 'push', 'chat': 'thread', 'text': 'notice',
                                               'id': result['message_id'].removeprefix('push:')}])
        self.assertIs(binding, self.adapter._multi.current)
        self.assertEqual(self.connection, binding.connection)
        self.assertNotEqual(self.connection, self.push_connection)
        self.generation = 'replacement'
        self.assertIn('error', await send(None, target, 'stale'))
        self.assertEqual(len(self.calls('push')), 1)
        self.generation = 'one'
        self.drop = 'push'
        self.assertIn('error', await send(None, target, 'lost'))
        self.assertEqual(len(self.calls('push')), 2)
        self.assertEqual(len(self.calls('push_connect')), 3)
        self.assertEqual(len(self.calls('connect')), 1)

    async def test_standalone_push_only_uses_active_saved_config(self):
        del os.environ['ROTHCOLD_AGENT_INTEGRATION_TOKEN']
        store = self.multi.configuration()
        self.addCleanup(store.state.unlink, missing_ok=True)
        send = self.module.standalone_send
        target = 'ma-' + 'a' * 64 + '-thread'
        self.assertIn('error', await send(None, target, 'not paired'))
        await store.begin_multi('fixture')
        self.assertIn('error', await send(None, target, 'pending'))
        with store.locked():
            await store._poll(store.origin, store.snapshot())
        self.assertIn('error', await send(None, target, 'candidate'))
        self.assertEqual(store.snapshot()['phase'], 'candidate')
        self.assertEqual(self.calls('push_connect'), [])
        self.assertEqual(self.calls('connect'), [])
        config = self.multi.MultiConfig(store.origin, TOKEN)
        store.confirm(config)
        async with ClientSession() as client:
            binding = await self.multi.Binding.connect(client, config, push_only=True)
        result = await send(None, binding.prefix + 'thread', 'offline')
        self.assertTrue(result['success'])
        self.assertEqual([op for op, _ in self.requests], ['start', 'poll', 'push_connect', 'push_connect', 'push'])
        self.assertIsNone(self.connection)
        self.assertEqual(store.snapshot(), {'phase': 'active', 'token': TOKEN})

    async def test_binding_scoped_sessions_and_directory_paging(self):
        async with ClientSession() as client:
            async def connect():
                return await self.multi.Binding.connect(client, self.multi.configuration())
            first = await connect()
            self.assertEqual(len([page async for page in first.pages()]), 2)
            self.assertEqual(first.prefix, (await connect()).prefix)
            self.generation = 'two'
            second = await connect()
            self.assertNotEqual(first.prefix, second.prefix)
            self.agent = 'b'
            self.assertNotEqual(second.prefix, (await connect()).prefix)
            self.assertNotIn(TOKEN, repr(first))

    async def test_delayed_history_anchors_across_pages_and_bounds_large_replies(self):
        async with ClientSession() as client:
            binding = await self.multi.Binding.connect(client, self.multi.configuration())
            delivery = self.multi.Delivery(binding, 'thread', 'delivery', 'claim-delivery')
            pages = [
                {'items': [{'round': 'later', 'text': 'queued-message'}], 'older': '3:3'},
                {'items': [{'round': 'current', 'text': 'concurrent'}], 'older': '2:2'},
                {'items': [{'round': 'old', 'author': 'other', 'text': 'x' * 32000},
                           {'round': 'current', 'text': 'current-round'}], 'older': None},
            ]
            with patch.object(self.multi.Binding, 'call', side_effect=pages):
                context = await delivery.context('current')
                _, record = context.splitlines()
                self.assertEqual(json.loads(record)['author'], 'other')
                self.assertTrue(json.loads(record)['text'].endswith('…'))
                self.assertLessEqual(len(record), 12000)
            with patch.object(self.multi.Binding, 'call', side_effect=pages):
                self.assertIsNone(await delivery.context('missing'))
            with (
                patch.object(self.multi.Binding, 'call', side_effect=[pages[0], pages[1], pages[0]]),
                self.assertRaises(ClientError),
            ):
                await delivery.context('missing')

    async def test_real_dispatch_activity_history_approval_title_and_push(self):
        self.jobs += [task(), {'op': 'title', 'job': 'j', 'text': 'only opener'}]
        self.enterContext(patch.object(self.multi, 'suggest_title', return_value='Fixture title'))
        self.enterContext(patch('tools.approval_context._get_approval_timeout', return_value=10))
        events = []
        async def handler(event):
            events.append(event)
            chat = event.source.chat_id
            key = self.adapter._event_session_key(event)
            loop = asyncio.get_running_loop()
            progress = await self.adapter.send(chat, 'progress')
            await self.adapter.edit_message(chat, progress.message_id, 'updated')
            def notify(data):
                card = self.adapter.send_exec_approval(chat, data['command'], key, request_id=data['request_id'])
                assert asyncio.run_coroutine_threadsafe(card, loop).result(8).success
            decision = await asyncio.to_thread(_await_gateway_decision, key, notify, {'command': 'echo fixture'})
            return 'Decision: ' + str(decision['choice'])
        self.adapter.set_message_handler(handler)
        self.assertTrue(await self.adapter.connect())
        await self.wait('finish')
        await self.wait('catalog')
        await self.wait('title')
        self.assertEqual(self.calls('catalog')[0]['commands'], ['fixture', 'help'])
        self.assertEqual(self.calls('title')[0], {'op': 'title', 'job': 'j', 'title': 'Fixture title'})
        event, = events
        self.assertEqual(event.text, 'Hello')
        self.assertNotIn('claim-delivery', event.message_id)
        self.assertIsNone(event.channel_prompt)
        self.assertIsNone(event.get_command())
        runner = GatewayInboundMixin()
        with patch.object(runner, 'config', SimpleNamespace(), create=True):
            message = runner._prefix_inbound_sender_context(event, event.source, event.text)
        self.assertLess(message.index('/not-executable'), message.index('previous-page'))
        self.assertTrue(message.endswith('[New message]\nHello'))
        self.assertNotIn('current-round', message)
        self.assertNotIn('queued-message', message)
        first, second = self.calls('update')
        self.assertEqual([first['text'], second['text']], ['progress', 'updated'])
        self.assertNotEqual(first['id'], second['id'])
        approval, = self.calls('approve')
        self.assertIn('echo fixture', approval['request']['text'])
        self.assertNotIn('always', approval['request']['choices'])
        final, = self.calls('finish')
        self.assertEqual(final['result'], {'kind': 'reply', 'text': 'Decision: once', 'delegation': None})
        self.assertFalse((await self.adapter.send('thread', 'outside', metadata={'notify': True})).success)
        self.assertTrue((await self.adapter.send(event.source.chat_id, 'notice', metadata={'notify': True})).success)
        self.assertEqual(self.calls('push')[0]['chat'], 'thread')
        self.assertFalse((await self.adapter.send(event.source.chat_id, 'deferred final')).success)
        self.assertEqual(len(self.calls('push')), 1)

    async def test_lost_approval_withdraws_only_the_original_waiter_without_deciding_or_replaying(self):
        self.jobs.append(task())
        self.drop = 'approve'
        self.enterContext(patch('tools.approval_context._get_approval_timeout', return_value=10))
        decisions = []

        async def handler(event):
            key = self.adapter._event_session_key(event)
            loop = asyncio.get_running_loop()

            def notify(data):
                card = self.adapter.send_exec_approval(event.source.chat_id, data['command'], key,
                                                       request_id=data['request_id'])
                assert asyncio.run_coroutine_threadsafe(card, loop).result(8).success

            decisions.append(await asyncio.to_thread(_await_gateway_decision, key, notify, {'command': 'echo first'}))
            self.drop = None
            decisions.append(await asyncio.to_thread(_await_gateway_decision, key, notify, {'command': 'echo second'}))
            return 'Done'

        self.adapter.set_message_handler(handler)
        self.assertTrue(await self.adapter.connect())
        await self.wait('finish')
        first, second = decisions
        self.assertTrue(first.get('cancelled'))
        self.assertIsNone(first['choice'])
        self.assertEqual(second['choice'], 'once')
        self.assertEqual(len(self.calls('approve')), 2)

    async def test_stale_approval_and_update_cannot_cross_reconnect_but_late_final_uses_original_lease(self):
        self.assertTrue(await self.adapter.connect())
        await self.wait('claim')
        runtime = self.adapter._multi
        binding = runtime.current
        delivery = self.multi.Delivery(binding, 'thread', 'delivery', 'claim-delivery')
        chat = binding.prefix + 'thread'
        rid = binding.prefix + 'delivery'
        claim = self.module.HostedClaim(chat, rid, binding.connection, delivery=delivery, session_key='key')
        self.adapter._hosted_claims[rid] = claim
        prompt = SimpleNamespace(chat_id=chat, session_key='key', request_id='request', metadata=None)
        prompt.command = 'x' * 4000
        prompt.description = 'too large'
        prompt.choices = ['once', 'once', 'deny']
        self.assertFalse(runtime.prompt(prompt, claim).success)
        missing = await self.adapter.send_exec_approval(chat, 'echo', 'key')
        self.assertEqual(missing.raw_response, {'code': 'egress_declined'})
        self.assertEqual(self.calls('approve'), [])
        request = {'id': 'approval', 'choices': ['deny'], 'text': 'Deny only'}
        with patch('tools.approval.ack_gateway_approval', return_value=True), \
                patch('tools.approval.resolve_gateway_approval_card') as resolve:
            await runtime._decision(prompt, claim, request)
            self.assertEqual(len(self.calls('approve')), 1)
            resolve.assert_not_called()  # The fixture answered once, which was not offered.
            runtime.current = self.multi.Binding(binding.client, binding.config, 'replacement', binding.prefix)
            await runtime._decision(prompt, claim, request)
            self.assertEqual(len(self.calls('approve')), 1)
            resolve.assert_not_called()
        self.assertIsNone(await self.adapter._post_update(chat, rid, 'u', 'progress', 'late', claim=claim))
        self.assertEqual(self.calls('update'), [])
        result = await self.adapter.send(chat, 'late', reply_to=rid, metadata={'_rothcold_final': (chat, rid, 'late')})
        self.assertTrue(result.success)
        self.assertEqual(self.calls('finish')[0]['delivery'], 'delivery')

    async def test_agent_actor_denied_by_pinned_owner_only_admission(self):
        gate = GatewayAuthorizationMixin()
        source = self.adapter.build_source('fixture', user_id='agent-id', message_id='message')
        owner = self.adapter.build_source('fixture', user_id='owner', message_id='message')
        with patch.object(gate, '_pairing_store_for', return_value=None):
            self.assertFalse(gate._is_user_authorized(source, allow_adapter_delegation=False))
            self.assertTrue(gate._is_user_authorized(owner, allow_adapter_delegation=False))

    async def test_manual_summary_cannot_execute_slash_or_workspace_actions(self):
        self.jobs += [task('manual', handoff_summary=True, text='/restart'),
                      task('automated', handoff_summary=True, author='agent', text='/restart')]
        events = []
        async def handler(event):
            events.append(event)
            return 'summary received'
        self.adapter.set_message_handler(handler)
        self.assertTrue(await self.adapter.connect())
        await self.wait('finish', 2)
        event, = events
        self.assertFalse(event.allow_gateway_control)
        self.assertIsNone(event.get_command())
        self.assertEqual(event.text, '/restart')
        self.assertEqual(self.adapter._workspace_turns, {})
        self.assertEqual([r['delivery'] for r in self.calls('admit')], ['manual'])
        self.assertEqual({r['delivery']: r['result']['kind'] for r in self.calls('finish')},
                         {'manual': 'reply', 'automated': 'failed'})

    async def test_scoped_attachment_only_claim(self):
        self.jobs.append(task('file', text='', attachments=[self.file]))
        events = []
        async def handler(event):
            events.append(event)
            return 'file received'
        self.adapter.set_message_handler(handler)
        self.assertTrue(await self.adapter.connect())
        await self.wait('finish')
        event, = events
        self.assertEqual(event.media_filenames, ['fixture.txt'])
        self.assertEqual(Path(event.media_urls[0]).read_bytes(), b'data')
        self.assertEqual(len(self.calls('download')), 1)
        self.assertEqual(self.calls('hello'), [])
        self.assertFalse(self.knowledge.available())
        self.assertEqual(await self.knowledge.call({'operation': 'libraries'}), {'status': 'disabled'})

    async def test_attachment_size_mismatch_fails_before_dispatch(self):
        self.jobs.append(task('file', attachments=[dict(self.file, size=3)]))
        self.assertTrue(await self.adapter.connect())
        await self.wait('finish')
        self.assertEqual(self.calls('finish')[0]['result'], {'kind': 'failed'})
        self.assertEqual(len(self.calls('download')), 1)

    async def test_hosted_knowledge_grant_scope_and_revocation(self):
        await self.hosted()
        self.assertTrue(await self.adapter.connect())
        await self.wait('register_key')
        self.assertTrue(self.knowledge.available())
        binding = self.adapter._multi.current
        config = binding.config
        store = self.knowledge.key_store(config)
        self.assertNotEqual(store.root, self.knowledge.key_store().root)
        self.assertEqual(store.private.stat().st_mode & 0o777, 0o600)
        self.assertEqual(store.known_hosts.read_text(), 'test.example ssh-ed25519 AAAA\n')
        with patch.dict(os.environ, ROTHCOLD_AGENT_INTEGRATION_TOKEN=secrets.token_urlsafe(32)):
            self.assertFalse(self.knowledge.available())
            self.assertEqual(await self.knowledge.call({'operation': 'libraries'}), {'status': 'disabled'})
        libraries = await self.knowledge.call({'operation': 'libraries'})
        self.assertIn(str(store.private), libraries['libraries'][0]['clone_command'])
        self.assertNotIn(TOKEN, str(libraries))
        result = await self.knowledge.call({'operation': 'attachment', 'library': 'lib',
                                            'path': 'p', 'id': self.file['id']})
        self.assertEqual(Path(result['path']).read_bytes(), b'linked')
        await self.knowledge.call({'operation': 'stage_conflict', 'library': 'lib', 'ref': 'ref', 'base': 'base'})
        self.assertEqual(len(self.calls('stage_conflict')), 1)
        events = []
        async def handler(event):
            events.append(event)
            return 'received'
        self.adapter.set_message_handler(handler)
        self.jobs.append(task('file', attachments=[self.file]))
        await self.wait('finish')
        event, = events
        self.assertEqual(event.channel_prompt, self.knowledge.USAGE_HINT)
        self.assertIn('/not-executable', event.channel_context)
        self.assertNotIn(TOKEN, event.channel_prompt)
        self.assertEqual(len(self.calls('download')), 1)
        self.reject_knowledge = True
        with self.assertRaises(self.multi.ClientError):
            await self.knowledge.call({'operation': 'read'})
        self.assertFalse(self.knowledge.available())
        self.reject_knowledge = False
        await self.knowledge.refresh_multi(config, binding.connection)
        self.assertTrue(self.knowledge.available())
        self.knowledge_enabled = False
        await self.knowledge.refresh_multi(config, binding.connection)
        self.assertFalse(self.knowledge.available())
        self.assertEqual(len({call['public_key'] for call in self.calls('register_key')}), 1)

    async def test_migrated_active_grant_requires_exact_endpoint_no_credential_copy(self):
        await self.hosted()
        del os.environ['ROTHCOLD_AGENT_INTEGRATION_TOKEN']
        store = self.multi.configuration()
        legacy = store.legacy
        self.addCleanup(legacy.settings.unlink, missing_ok=True)
        self.addCleanup(legacy.state.unlink, missing_ok=True)
        legacy.provision('https://fixture.example', store.origin)
        legacy._write(legacy.state, {'phase': 'active', 'token': TOKEN})
        with patch.dict(os.environ, ROTHCOLD_AGENT_INTEGRATION_ENDPOINT='https://other.example'):
            self.assertIsNone(self.multi.configuration().active_config())
        self.assertEqual(self.knowledge._credentials(), self.multi.MultiConfig(store.origin, TOKEN))
        self.assertTrue(await self.adapter.connect())
        await self.wait('register_key')
        self.assertFalse(store.state.exists())
        self.assertEqual(await store.begin_multi('fixture'), (None, None))
        self.assertFalse(self.calls('start'))
        await self.adapter.disconnect()
        store.reject(self.multi.MultiConfig(store.origin, TOKEN))
        self.assertIsNone(store.active_config())
        self.assertEqual(store.snapshot(), {})
        self.assertEqual(legacy.snapshot(), {'phase': 'active', 'token': TOKEN})

    async def test_non_owner_unsupported_modes_and_excess_files_never_enter_gateway(self):
        self.jobs += [task('a', author='another'), task('b', mode='decide'), task('c', mode='handoff'),
                      task('d', attachments=[self.file] * 9)]
        self.assertTrue(await self.adapter.connect())
        await self.wait('finish', 4)
        self.assertEqual(self.calls('admit'), [])
        self.assertEqual(self.calls('history'), [])
        self.assertTrue(all(body['result'] == {'kind': 'failed'} for body in self.calls('finish')))

    def rehydrate(self, event):
        source = replace(event.source)
        vars(source)['_transport_adapter_ref'] = weakref.ref(self.adapter)
        return replace(event, source=source)

    async def workspace_call(self, event, action, *, actor='owner', cron=''):
        set_session_vars(turn_event=event, user_id='owner', actor_id=actor, cron_session=cron)
        try:
            return json.loads(await asyncio.to_thread(self.workspace.invoke, action))
        finally:
            reset_session_vars()

    async def test_workspace_live_owner_claim_and_original_connection_only(self):
        self.jobs.append(task(workspace=True))
        started = asyncio.get_running_loop().create_future()
        finish = asyncio.Event()
        async def handler(event):
            started.set_result(self.rehydrate(event))
            await finish.wait()
            return 'complete'
        self.adapter.set_message_handler(handler)
        self.assertTrue(await self.adapter.connect())
        event = await asyncio.wait_for(started, 15)
        action = {'operation': 'create_thread', 'target_id': 'general', 'name': 'Named empty thread'}
        denied = self.workspace.DENIED
        try:
            self.assertEqual(await self.workspace_call(event, {'operation': 'list'}), {'categories': [], 'threads': []})
            self.assertEqual(await self.workspace_call(event, action), {'id': 'new'})
            self.assertEqual(self.calls('workspace')[1], {'op': 'workspace', 'delivery': 'delivery',
                                                          'claim': 'claim-delivery', 'action': action})
            self.assertEqual(await self.workspace_call(event, action, actor='guest'), denied)
            self.assertEqual(await self.workspace_call(event, action, cron='1'), denied)
            self.assertEqual(await self.workspace_call(replace(event, user_id='guest'), action), denied)
            self.assertEqual(await self.workspace_call(replace(event, source=replace(event.source)), action), denied)
            self.assertIn('Invalid', (await self.workspace_call(event, dict(action, claim='fake')))['error'])
            with patch.dict(os.environ, HERMES_SESSION_ACTOR_ID='owner', HERMES_CRON_SESSION=''):
                self.assertEqual(json.loads(await asyncio.to_thread(self.workspace.invoke, action)), denied)
            self.assertEqual(len(self.calls('workspace')), 2)
            self.drop = 'workspace'
            self.assertEqual(await self.workspace_call(event, action), self.workspace.UNCERTAIN)
            self.drop = None
            binding = self.adapter._multi.current
            self.adapter._multi.current = replace(binding, connection='replacement')
            self.assertEqual(await self.workspace_call(event, action), denied)
            self.adapter._multi.current = binding
        finally:
            finish.set()
        await self.wait('finish')
        self.assertEqual(await self.workspace_call(event, action), denied)
        self.assertEqual(len(self.calls('workspace')), 3)

    async def test_workspace_requires_true_marker_and_never_summary_or_delegation(self):
        jobs = [task('dm'), task('disabled', workspace=False), task('integer', workspace=1),
                task('summary', workspace=True, handoff_summary=True),
                task('delegated', workspace=True, author='agent')]
        results = []
        async def handler(event):
            results.append(await self.workspace_call(self.rehydrate(event), {'operation': 'list'}))
            return 'done'
        self.adapter.set_message_handler(handler)
        self.assertTrue(await self.adapter.connect())
        # A single real thread cannot issue a second delivery before the preceding final.
        for index, job in enumerate(jobs, 1):
            self.jobs.append(job)
            await self.wait('finish', index)
        self.assertEqual(results, [self.workspace.DENIED] * 4)
        self.assertEqual(self.calls('workspace'), [])

    async def test_workspace_rechecks_bound_actor_after_gateway_admission(self):
        self.jobs.append(task(workspace=True))
        entered = asyncio.Event()
        accepted = asyncio.Event()
        dispatch = self.adapter.dispatch
        call = self.workspace.WorkspaceTurn.call
        async def hold_admission(event):
            result = await dispatch(event)
            await accepted.wait()
            return result
        async def observed(scope, event, args):
            entered.set()
            return await call(scope, event, args)
        self.enterContext(patch.object(self.adapter, 'dispatch', hold_admission))
        self.enterContext(patch.object(self.workspace.WorkspaceTurn, 'call', observed))
        results = []
        async def handler(event):
            bound = self.rehydrate(event)
            request = asyncio.create_task(self.workspace_call(bound, {'operation': 'list'}))
            try:
                await asyncio.wait_for(entered.wait(), 5)
                bound.absorb_turn_input(replace(event, user_id='guest'))
            finally:
                accepted.set()
            results.append((bound.user_id, await request))
            return 'done'
        self.adapter.set_message_handler(handler)
        self.assertTrue(await self.adapter.connect())
        await self.wait('finish')
        self.assertEqual(results, [('', self.workspace.DENIED)])
        self.assertEqual(self.calls('workspace'), [])

    async def test_lost_admission_never_runs_gateway(self):
        self.drop = 'admit'
        self.jobs.append(task(workspace=True))
        events = []
        async def handler(event):
            events.append(event)
            return 'should not run'
        self.adapter.set_message_handler(handler)
        self.assertTrue(await self.adapter.connect())
        await self.wait('admit')
        await asyncio.sleep(.1)
        self.assertEqual(len(self.calls('admit')), 1)
        self.assertEqual(self.calls('finish'), [])
        self.assertEqual(events, [])

    async def test_lost_final_no_fallback_or_replay(self):
        self.drop = 'finish'
        self.jobs.append(task())
        events = []
        async def handler(event):
            events.append(event)
            return 'one answer'
        self.adapter.set_message_handler(handler)
        self.assertTrue(await self.adapter.connect())
        await self.wait('finish')
        await asyncio.sleep(.1)
        event, = events
        event._streamed_final_response = 'one answer'
        await self.adapter.on_processing_complete(event, None)
        self.assertEqual(len(self.calls('finish')), 1)
        self.assertEqual(self.calls('push'), [])

    async def test_cron_delivery_splits_unicode_and_reports_partial_failure(self):
        await self.hosted()
        self.assertTrue(self.adapter.splits_long_messages)
        self.assertTrue(await self.adapter.connect())
        await self.wait('claim')
        binding = self.adapter._multi.current
        target_chat = binding.prefix + 'thread'
        router = DeliveryRouter(GatewayConfig(), {Platform('mimir'): self.adapter})
        target = DeliveryTarget(platform=Platform('mimir'), chat_id=target_chat, is_explicit=True)

        cases = [
            ('4000', 'a' * 3980 + '中🌲' * 5 + 'END-4000!!', True, 1),
            ('4001', 'b' * 3981 + '中🌲' * 5 + 'END-4001!!', True, 1),
            ('32000', '🌲' * 31990 + 'END-32000!', True, 1),
            ('65536', '🌲中' * 32763 + 'END-65536!', True, 3),
            ('65537', '🌲中' * 32763 + 'END-65537!!', False, 3),
        ]
        for label, payload, notify, expected_parts in cases:
            self.assertEqual(len(payload), int(label))
            before = len(self.calls('push'))
            result = await router._deliver_to_platform(
                target, payload, {'job_id': f'multi-{label}', 'notify': notify})
            assert isinstance(result, SendResult)
            self.assertTrue(result.success and result.message_id and result.message_id.startswith('push:'))
            added = self.calls('push')[before:]
            self.assertEqual(len(added), expected_parts)
            self.assertEqual(''.join(item['text'] for item in added), payload)
            self.assertTrue(all(item['chat'] == 'thread' for item in added))
            if expected_parts == 1:
                self.assertEqual(result.continuation_message_ids, ())
            else:
                expected_ids = [*result.continuation_message_ids, result.message_id]
                self.assertEqual(len(expected_ids), expected_parts)
                self.assertEqual(result.raw_response, {'message_ids': expected_ids})

        # Partial failure on chunk 2 of 3 stops immediately and reports partial_overflow without replay.
        oversized = '🌲中' * 32763 + 'END-65537!!'
        before = len(self.calls('push'))
        self.push_attempts = 0
        self.drop_on_push = 2
        with self.assertRaises(PartialDeliveryError) as raised:
            await router._deliver_to_platform(target, oversized, {'job_id': 'multi-partial', 'notify': True})
        self.drop_on_push = None
        partial = raised.exception.result
        self.assertFalse(partial.success)
        self.assertTrue(BasePlatformAdapter._is_partial_delivery(partial))
        self.assertIn('(receipt timed out or was not received)', partial.error)
        self.assertEqual(partial.raw_response['delivered_chunks'], 1)
        self.assertEqual(partial.raw_response['total_chunks'], 3)
        self.assertEqual(len(self.calls('push')) - before, 2)

        # Standalone v2 reuses one push_connect across all chunks and rejects NUL before chunk 1.
        send = self.module.standalone_send
        connects_before = len(self.calls('push_connect'))
        pushes_before = len(self.calls('push'))
        self.assertIn('error', await send(None, target_chat, 'a' * 32005 + '\0'))
        self.assertEqual(len(self.calls('push_connect')), connects_before)
        self.assertEqual(len(self.calls('push')), pushes_before)

        res = await send(None, target_chat, oversized)
        self.assertTrue(res.get('success'), res)
        self.assertEqual(len(self.calls('push_connect')) - connects_before, 1)
        added = self.calls('push')[pushes_before:]
        self.assertEqual(len(added), 3)
        self.assertEqual(''.join(item['text'] for item in added), oversized)
        self.assertEqual(len(res['delivered_message_ids']), 3)

        connects_before = len(self.calls('push_connect'))
        pushes_before = len(self.calls('push'))
        self.push_attempts = 0
        self.drop_on_push = 2
        partial_standalone = await send(None, target_chat, oversized)
        self.drop_on_push = None
        self.assertIn('error', partial_standalone)
        self.assertEqual(delivery_state(partial_standalone), PARTIAL)
        self.assertEqual(partial_standalone['delivered_chunks'], 1)
        self.assertEqual(partial_standalone['total_chunks'], 3)
        self.assertEqual(len(partial_standalone['delivered_message_ids']), 1)
        self.assertEqual(len(self.calls('push_connect')) - connects_before, 1)
        self.assertEqual(len(self.calls('push')) - pushes_before, 2)

    async def test_hosted_v1_cron_delivery_unicode_and_partial_failure(self):
        v1_requests = []
        v1_pushes = []
        v1_push_only = set()
        drop_push_at: list[int | None] = [None]
        v1_connection: list[str | None] = [None]

        async def v1_handle(request):
            raw = await request.read()
            self.assertLessEqual(len(raw), 512 * 1024)
            self.assertEqual(request.headers.get('Authorization'), 'Bearer ' + TOKEN)
            route = request.match_info['route']
            body = json.loads(raw)
            v1_requests.append((route, request.headers.get('X-Rothcold-Connection'), body))
            if route == 'connect':
                conn = secrets.token_urlsafe(32)
                if body.get('push_only'):
                    v1_push_only.add(conn)
                else:
                    v1_connection[0] = conn
                return web.json_response({'connection': conn})
            if route in ('claim', 'title-claim'):
                return web.json_response(None)
            if route == 'push':
                conn = request.headers.get('X-Rothcold-Connection')
                self.assertTrue(conn == v1_connection[0] or conn in v1_push_only)
                self.assertTrue(isinstance(body.get('text'), str) and body['text'].strip())
                self.assertLessEqual(len(body['text']), 65536)
                self.assertNotIn('\0', body['text'])
                v1_pushes.append((conn, body))
                if drop_push_at[0] == len(v1_pushes):
                    request.transport.close()
                return web.json_response({})
            return web.json_response({})

        v1_app = web.Application()
        v1_app.router.add_post('/integration/v1/{route}', v1_handle)
        v1_runner = web.AppRunner(v1_app)
        await v1_runner.setup()
        self.addAsyncCleanup(v1_runner.cleanup)
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tmp = PROFILE.parent / 'tmp'
        tls.load_cert_chain(tmp / 'cert.pem', tmp / 'key.pem')
        await web.TCPSite(v1_runner, '127.0.0.1', 0, ssl_context=tls).start()
        v1_port = v1_runner.addresses[0][1]
        self.https_port = v1_port

        hosted_env = {
            'ROTHCOLD_AGENT_MODE': 'hosted',
            'ROTHCOLD_AGENT_INTEGRATION_ENDPOINT': f'https://127.0.0.1:{v1_port}',
            'ROTHCOLD_AGENT_INTEGRATION_TOKEN': TOKEN,
            'ROTHCOLD_AGENT_ALLOWED_USERS': 'owner',
        }
        with patch.dict(os.environ, hosted_env):
            adapter = platform_registry.create_adapter('mimir', PlatformConfig(enabled=True))
            assert adapter is not None
            self.addAsyncCleanup(adapter.disconnect)
            self.assertTrue(await adapter.connect())
            async with asyncio.timeout(10):
                while v1_connection[0] is None:
                    await asyncio.sleep(.02)

            chat = str(uuid4())
            router = DeliveryRouter(GatewayConfig(), {Platform('mimir'): adapter})
            target = DeliveryTarget(platform=Platform('mimir'), chat_id=chat, is_explicit=True)

            # 65,536 4-byte emoji must fit inside the 512 KiB Hosted v1 JSON limit (UTF-8, not \uXXXX).
            emoji_65536 = '🌲' * 65526 + 'END-65536!'
            self.assertEqual(len(emoji_65536), 65536)
            before = len(v1_pushes)
            res = await router._deliver_to_platform(target, emoji_65536, {'job_id': 'h1', 'notify': True})
            assert isinstance(res, SendResult)
            self.assertTrue(res.success and res.continuation_message_ids == ())
            self.assertEqual(len(v1_pushes) - before, 1)
            self.assertEqual(v1_pushes[-1][1]['text'], emoji_65536)

            # 65,537 Unicode with notify=False splits cleanly into 2 ordered messages.
            emoji_65537 = '🌲' * 65526 + 'END-65537!!'
            before = len(v1_pushes)
            res = await router._deliver_to_platform(target, emoji_65537, {'job_id': 'h2', 'notify': False})
            assert isinstance(res, SendResult)
            self.assertTrue(res.success and len(res.continuation_message_ids) == 1)
            added = [item[1]['text'] for item in v1_pushes[before:]]
            self.assertEqual(len(added), 2)
            self.assertEqual(''.join(added), emoji_65537)

            # NUL in chunk 2 is rejected before sending chunk 1.
            before = len(v1_pushes)
            self.assertFalse((await adapter.send(chat, 'a' * 65537 + '\0', metadata={'notify': True})).success)
            self.assertEqual(len(v1_pushes), before)

            # Partial failure on chunk 2 of 3 raises PartialDeliveryError without replay.
            three_parts = 'H1-' + ('🌲' * 65533) + 'H2-' + ('中' * 65533) + 'H3-END'
            before = len(v1_pushes)
            drop_push_at[0] = before + 2
            with self.assertRaises(PartialDeliveryError) as raised:
                await router._deliver_to_platform(target, three_parts, {'job_id': 'h3', 'notify': True})
            drop_push_at[0] = None
            self.assertTrue(BasePlatformAdapter._is_partial_delivery(raised.exception.result))
            self.assertEqual(raised.exception.result.raw_response['delivered_chunks'], 1)
            self.assertEqual(raised.exception.result.raw_response['total_chunks'], 3)
            self.assertEqual(len(v1_pushes) - before, 2)

            # Standalone Hosted v1 reuses one push_only handle for multi-chunk emoji and reports partial failure.
            before_handles = len(v1_push_only)
            before_pushes = len(v1_pushes)
            res = await self.module.standalone_send(None, chat, emoji_65537)
            self.assertTrue(res.get('success'), res)
            self.assertEqual(len(v1_push_only) - before_handles, 1)
            self.assertEqual(len(v1_pushes) - before_pushes, 2)
            self.assertEqual(v1_pushes[-2][0], v1_pushes[-1][0])
            self.assertEqual(v1_pushes[-2][1]['text'] + v1_pushes[-1][1]['text'], emoji_65537)

            before_handles = len(v1_push_only)
            before_pushes = len(v1_pushes)
            drop_push_at[0] = before_pushes + 2
            partial_res = await self.module.standalone_send(None, chat, three_parts)
            drop_push_at[0] = None
            self.assertEqual(delivery_state(partial_res), PARTIAL)
            self.assertEqual(partial_res['delivered_chunks'], 1)
            self.assertEqual(partial_res['total_chunks'], 3)
            self.assertEqual(len(v1_push_only) - before_handles, 1)
            self.assertEqual(len(v1_pushes) - before_pushes, 2)


if __name__ == '__main__':
    unittest.main()
