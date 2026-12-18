"""Manual offline Gateway check only. Not imported or started by the plugin."""
import json
import os
import re
import shlex
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

MODEL = 'local-fixture'
ANSWER = 'Local fixture reply.'
# The fixed knowledge usage hint (D7) and the files tests/host/host_e2e_knowledge.py seeds.
KNOWLEDGE_HINT = 'Mimir knowledge base: the owner keeps reference material'
KNOWLEDGE_GLOBAL = 'guides/release.md'
KNOWLEDGE_AGENT = 'notes/agent.md'
# Seeded into every library file; the model sees it only in a mimir_knowledge result.
KNOWLEDGE_BODY = 'KNOWLEDGE_BODY_7f3c'
KNOWLEDGE_ATTACHMENT = b'Synthetic knowledge attachment bytes.\n'
PRIVATE_KEY_MARKERS = (b'PRIVATE KEY-----', b'openssh-key-v1', b'b3BlbnNzaC1rZXktdjE')
MODEL_AUDIT_CHECKED = 'knowledge audit checked'
MODEL_AUDIT_FAILED = 'knowledge audit failed:'
MODEL_AUTH_VALUE = re.compile(
    r'\bBearer [A-Za-z0-9_+=/-]{16,}|'
    r'"(?:authorization|x-rothcold-connection|device_code|user_code|credential|password|token)"\s*:\s*"[^"\s]{8,}',
    re.IGNORECASE,
)
TITLE_CASES = {
    'opener': ('麻烦想一想怎么让家里闲置的矮柜装得下更多的书，还能随手拿取。', '矮柜图书收纳'),
    'race': ('先想想把一整周的开销分成食物、出行和其他费用。', '每周预算分类'),
    'failure': ('Help me outline the causes of the dry creek.', None),
}


def reads_knowledge_text(call):
    function = call.get('function', {})
    return (function.get('name') == 'mimir_knowledge'
            and json.loads(function['arguments']).get('operation') in ('read', 'search'))


class Handler(BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        pass  # never log headers, URLs, or prompts

    def respond(self, data, mime='application/json'):
        body = data.encode() if isinstance(data, str) else json.dumps(data).encode()
        self.send_response(200)
        self.send_header('Content-Type', mime)
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path != '/v1/models':
            return self.send_error(404)
        self.respond({'object':'list', 'data':[{'id':MODEL,'object':'model','owned_by':'fixture'}]})

    def do_POST(self):
        if self.path != '/v1/chat/completions':
            return self.send_error(404)
        size = int(self.headers.get('Content-Length', '0'))
        if not 0 < size <= 2_000_000:
            return self.send_error(413)
        raw = self.rfile.read(size)
        audit = os.environ.get('HOST_E2E_KNOWLEDGE_AUDIT') == '1'
        try:
            request = json.loads(raw)
        except ValueError:
            if audit:
                print(f'{MODEL_AUDIT_FAILED} JSON decoding', flush=True)
            raise
        if audit:
            try:
                self.audit_knowledge_request(request)
            except (AttributeError, KeyError, TypeError, ValueError):
                print(f'{MODEL_AUDIT_FAILED} request shape', flush=True)
        self.completion_request(request)

    def audit_knowledge_request(self, request):
        # Report only fixed verdicts to the parent. This does not change the model response.
        payload = json.dumps(request)
        if any(marker.decode('ascii') in payload for marker in PRIVATE_KEY_MARKERS):
            print(f'{MODEL_AUDIT_FAILED} private-key format', flush=True)
        if (MODEL_AUTH_VALUE.search(payload) or MODEL_AUTH_VALUE.search(payload.replace(r'\"', '"'))
                or 'X-Rothcold-Connection' in self.headers):
            print(f'{MODEL_AUDIT_FAILED} Mimir credential form', flush=True)
        if KNOWLEDGE_ATTACHMENT.strip().decode('ascii') in payload:
            print(f'{MODEL_AUDIT_FAILED} attachment bytes', flush=True)
        messages = request.get('messages', [])
        if KNOWLEDGE_BODY in json.dumps({k: v for k, v in request.items() if k != 'messages'}):
            print(f'{MODEL_AUDIT_FAILED} knowledge body outside messages', flush=True)
        knowledge_calls = set()
        for message in messages:
            tool_result = message.get('role') == 'tool' and message.get('tool_call_id') in knowledge_calls
            fields = {k: v for k, v in message.items() if not (tool_result and k == 'content')}
            if KNOWLEDGE_BODY in json.dumps(fields):
                print(f'{MODEL_AUDIT_FAILED} knowledge body outside its tool result', flush=True)
            if message.get('role') == 'assistant':
                knowledge_calls.update(call['id'] for call in message.get('tool_calls') or ()
                                       if call.get('id') and reads_knowledge_text(call))
        print(MODEL_AUDIT_CHECKED, flush=True)

    def completion_request(self, request):
        name = request.get('response_format', {}).get('json_schema', {}).get('name')
        if name == 'rothcold_thread_title':
            return self.thread_title(request)
        if name == 'session_title':
            return self.completion(json.dumps({'title': 'Hermes Session'}))
        messages = request['messages']
        user_index = max((i for i, m in enumerate(messages) if m['role'] == 'user'), default=0)
        text = str(messages[user_index].get('content'))
        if re.search(r'Second plain owner message, 中文原话 kb[0-9a-f]{12}', text):
            print('owner text reached model', flush=True)
        hints = sum(str(m.get('content')).count(KNOWLEDGE_HINT) for m in messages)
        if hints:
            print(f'knowledge hints {hints}', flush=True)
        if 'KNOWLEDGE_TASK' in text:
            return self.knowledge_task(request, messages[user_index + 1:])
        if 'KNOWLEDGE_FIXTURE' in text:
            return self.knowledge(request, messages[user_index + 1:], text)
        if KNOWLEDGE_BODY in json.dumps(messages):
            print('knowledge body outside a tool result', flush=True)
        if 'WORKSPACE_FIXTURE' in text:
            return self.workspace(request, messages[user_index + 1:], text)
        print('completion requested', flush=True)
        if 'KNOWLEDGE_CHECK_TOOLS' in text:
            offered = any(t['function']['name'] == 'mimir_knowledge' for t in request.get('tools', []))
            print(f'knowledge offered {offered}', flush=True)
        if any('rothcold-attachment-fixture.txt' in str(message.get('content', ''))
               for message in request.get('messages', []) if message.get('role') == 'user'):
            print('attachment reached model fixture', flush=True)
        if any('SYNTHETIC_SLASH_SKILL_BODY' in str(message.get('content', ''))
               and 'explicit skill invocation' in str(message.get('content', ''))
               for message in request.get('messages', []) if message.get('role') == 'user'):
            print('slash skill reached model fixture', flush=True)
        until = time.monotonic() + 60
        while not release.is_file():
            if time.monotonic() >= until:
                return self.send_error(503)
            time.sleep(.05)
        self.completion(ANSWER, stream=request.get('stream'))

    def thread_title(self, request):
        messages = request['messages']
        assert [m['role'] for m in messages] == ['system', 'user']
        assert 'same language as that message' in messages[0]['content']
        assert 'Japanese' not in messages[0]['content'] and not request.get('tools')
        case = next((name for name, (text, _) in TITLE_CASES.items() if text == messages[1]['content']), None)
        if case is None:
            print('unexpected title request', flush=True)
            return self.send_error(400)
        print(f'title requested {case}', flush=True)
        if case != 'failure':
            marker = release.with_name(f'release-title-{case}')
            until = time.monotonic() + 15
            while not marker.is_file():
                if time.monotonic() >= until:
                    return self.send_error(503)
                time.sleep(.05)
        title = TITLE_CASES[case][1]
        self.completion(json.dumps({'title': title}, ensure_ascii=False) if title else 'invalid JSON')
        print(f'title sent {case}', flush=True)

    def knowledge(self, request, history, text):
        """Reads the seeded files through mimir_knowledge; the answer reports what the tool returned."""
        stream = request.get('stream', False)
        names = [t['function']['name'] for t in request.get('tools', [])]
        if 'mimir_knowledge' not in names:
            return self.completion('knowledge tool missing: ' + ', '.join(names), stream=stream)
        results = [json.loads(m['content']) for m in history if m['role'] == 'tool']
        if not results:
            return self.completion(None, stream=stream, tool=(0, {'operation': 'libraries'}), tool_name='mimir_knowledge')
        libraries = {row['kind']: row['id'] for row in results[0].get('libraries', [])}
        word = re.search(r'kb[0-9a-f]{12}', text)
        assert word is not None, 'Missing knowledge search term'
        steps = [
            {'operation': 'read', 'library': libraries.get('global', ''), 'path': KNOWLEDGE_GLOBAL},
            {'operation': 'read', 'library': libraries.get('agent', ''), 'path': KNOWLEDGE_AGENT},
            {'operation': 'search', 'query': word[0]},
        ]
        if len(results) <= len(steps):
            return self.completion(None, stream=stream, tool=(len(results), steps[len(results) - 1]),
                                   tool_name='mimir_knowledge')
        print('knowledge fixture read', flush=True)
        return self.completion(json.dumps({'libraries': results[0], 'global': results[1], 'agent': results[2],
                                           'search': results[3]}, ensure_ascii=False), stream=stream)

    def knowledge_task(self, request, history):
        profile = release.parent
        task = json.loads((profile / 'knowledge-task.json').read_text())
        name = task['name']
        # Hermes may append a reminder after an error. Check the JSON tool result itself.
        results = [json.JSONDecoder().raw_decode(m['content'])[0] for m in history if m['role'] == 'tool']
        names = {t['function']['name'] for t in request.get('tools', [])}
        stream = request.get('stream', False)
        reads = [
            {'operation': 'read', 'library': task['global'], 'path': KNOWLEDGE_GLOBAL},
            {'operation': 'read', 'library': task['agent'], 'path': KNOWLEDGE_AGENT},
            {'operation': 'attachment', 'library': task['global'], 'path': 'guides/evidence.md', 'id': task['attachment']},
        ]
        step = len(results)
        print(f'knowledge task {name} step {step}', flush=True)
        if step == 4:
            for result, kind in zip(results[:2], ('global', 'agent'), strict=True):
                assert result.get('commit') == task[kind + '_commit'] and KNOWLEDGE_BODY in result['text']
            assert results[2].get('status') == 'ok' and results[2]['path'] == str(profile / 'cache' / 'mimir-knowledge' / task['attachment'])
            assert results[3].get('exit_code') == 0 and 'Git checks passed' in results[3]['output']
            print(f'knowledge task {name} published', flush=True)
            if name != 'foreground':
                until = time.monotonic() + 45
                while not (profile / f'release-{name}').exists():
                    if time.monotonic() >= until:
                        return self.send_error(503)
                    time.sleep(.05)
        if step == 8:
            for result in results[4:7]:
                if name == 'rotation':
                    assert result in ({'error': 'Mimir knowledge base did not answer. Retry later.'}, {'status': 'disabled'})
                else:
                    assert result == {'status': 'disabled'}
            assert results[7].get('exit_code') == 0 and 'Git checks passed' in results[7]['output']
            print(f'knowledge task {name} denied', flush=True)
        if (step == 4 and name == 'foreground') or step >= 8:
            if name == 'kanban' and step == 8:
                return self.completion(None, stream=stream, tool=(step, {'summary': 'Knowledge checks passed.'}),
                                       tool_name='kanban_complete')
            return self.completion(ANSWER, stream=stream)
        tool = 'mimir_knowledge'
        if step % 4 == 3:
            tool = 'terminal'
            driver = Path(__file__).resolve().parents[1] / 'host' / 'knowledge_task_git.py'
            command = shlex.join(['/usr/bin/python3', '-I', str(driver), str(profile), 'write' if step == 3 else 'denied'])
            args = {'command': command, 'timeout': 60}
        else:
            args = reads[step % 4]
        assert tool in names, f'{name}: missing {tool}'
        return self.completion(None, stream=stream, tool=(step, args), tool_name=tool)

    def workspace(self, request, history, text):
        stream = request.get('stream', False)
        names = [t['function']['name'] for t in request.get('tools', [])]
        assert 'mimir_workspace' in names, names
        results = [json.loads(m['content']) for m in history if m['role'] == 'tool']
        if 'WORKSPACE_FIXTURE_DENIED' in text:
            if results:
                assert results == [{'error': 'Workspace management requires a live, admitted Mimir owner turn.'}], results
                return self.completion('Workspace denied by handler.', stream=stream)
            return self.completion(None, stream=stream, tool=(0, {'operation': 'create_category', 'name': 'Forbidden fixture'}))
        category = results[1].get('id') if len(results) > 1 else None
        thread = results[4].get('id') if len(results) > 4 else None
        steps = [
            ('list', {}),
            ('create_category', {'name': 'Workspace fixture'}),
            ('create_category', {'name': 'workspace fixture'}),
            ('rename_category', {'target_id': category, 'name': 'Workspace renamed'}),
            ('create_thread', {'target_id': category, 'name': 'Fixture initial title'}),
            ('rename_thread', {'target_id': thread, 'name': 'Fixture archived thread'}),
            ('archive_thread', {'target_id': thread}),
            ('archive_thread', {'target_id': thread}),
            ('archive_category', {'target_id': category}),
            ('create_thread', {'target_id': category, 'name': 'Forbidden attachment'}),
            ('archive_category', {'target_id': 'general'}),
            ('create_thread', {'target_id': 'general', 'name': 'Fixture empty thread'}),
            ('list', {}),
            ('list_categories', {}),
            ('list_threads', {'category_id': 'general'}),
        ]
        if results:
            assert set(results[0]) == {'categories', 'threads'} and {'id': 'general', 'name': 'General'} in results[0]['categories'], results
            assert all(set(t) == {'id', 'title', 'category_id'} for t in results[0]['threads']), results[0]
        if len(results) < len(steps):
            op, fields = steps[len(results)]
            return self.completion(None, stream=stream, tool=(len(results), {'operation': op, **fields}))
        assert set(results[1]) == set(results[4]) == set(results[11]) == {'id'}, results
        assert results[3] == results[8] == {'id': category}, results
        assert results[5:8] == [{'id': thread}] * 3, results
        assert all('error' in results[i] for i in (2, 9, 10)), results
        assert all(row['id'] != category for row in results[12]['categories']), results
        assert all(row['id'] != thread for row in results[12]['threads']), results
        empty = results[11]['id']
        assert {'id': empty, 'title': 'Fixture empty thread', 'category_id': 'general'} in results[12]['threads'], results
        assert set(results[13]) == {'categories', 'next_cursor'} and results[13]['next_cursor'] is None
        assert results[13]['categories'] == results[12]['categories']
        assert set(results[14]) == {'threads', 'next_cursor'} and results[14]['next_cursor'] is None
        assert {'id': empty, 'title': 'Fixture empty thread', 'category_id': 'general'} in results[14]['threads']
        assert all(set(t) == {'id', 'title', 'category_id'} and t['category_id'] == 'general' for t in results[14]['threads'])
        print('Workspace fixture observed separate category and scoped thread lists', flush=True)
        return self.completion(json.dumps({'category': category, 'archived': thread, 'empty': empty}), stream=stream)

    def completion(self, text, *, stream=False, tool=None, tool_name='mimir_workspace'):
        common = {'id':'fixture-1', 'model':MODEL, 'created':1}
        message = {'role':'assistant','content':text}
        finish = 'stop'
        if tool is not None:
            step, args = tool
            call = {'id': f'fixture-call-{step}', 'type': 'function',
                    'function': {'name': tool_name, 'arguments': json.dumps(args)}}
            message['tool_calls'] = [dict(call, index=0) if stream else call]
            finish = 'tool_calls'
        if stream:
            chunks = [dict(common, object='chat.completion.chunk', choices=[{'index': 0, 'delta': d, 'finish_reason': r}])
                      for d,r in [(message,None), ({},finish)]]
            self.respond(''.join('data: '+json.dumps(c)+'\n\n' for c in chunks)+'data: [DONE]\n\n', 'text/event-stream')
        else:
            self.respond(dict(common, object='chat.completion', choices=[{'index': 0, 'message': message, 'finish_reason': finish}],
                              usage={'prompt_tokens': 10, 'completion_tokens': 4, 'total_tokens': 14}))


if __name__ == '__main__':
    release = Path(os.environ['HERMES_HOME']) / 'release-fixture'
    ThreadingHTTPServer(('127.0.0.1', 8767), Handler).serve_forever()
