"""Checks the deterministic test model's setup tool protocol; not joined acceptance."""
import contextlib
import io
import json
import os
import unittest
from unittest.mock import patch

with patch.dict(os.environ, {
    'HOST_PAIR_FIXTURE_ORIGIN': 'https://workspace.rothcold.test:8765',
    'HOST_PAIR_FIXTURE_BEGIN_COMMAND': 'fixture-trusted-release-begin',
}):
    from host_agent_connect_model import GUIDE, SENTENCE, Handler

ORIGIN = 'https://workspace.rothcold.test:8765'
CODE = 'ABCD-2345'
LINK = f'{ORIGIN}/connect#pair={CODE}'


class RecordedHandler(Handler):
    def __init__(self):
        self.result: dict = {}
        self.status = 200

    def respond(self, data, mime='application/json'):
        self.result = data

    def send_error(self, code, message=None, explain=None):
        self.status = code
        self.result = {'message': message}


class PairingModelFixtureTest(unittest.TestCase):
    def request(self, *outputs, query=SENTENCE, tools=('terminal',), exit_code=0):
        handler = RecordedHandler()
        messages = [{'role': 'user', 'content': query}]
        messages += [{'role': 'tool', 'content': json.dumps({'exit_code': exit_code, 'output': result})} for result in outputs]
        request = {'messages': messages, 'tools': [{'function': {'name': tool}} for tool in tools]}
        with (contextlib.redirect_stdout(io.StringIO()),
              patch.dict(os.environ, {'HOST_PAIR_FIXTURE_BEGIN_COMMAND': 'fixture-trusted-release-begin'})):
            handler.completion_request(request)
        return handler.status, handler.result

    def command(self, *outputs):
        status, result = self.request(*outputs)
        self.assertEqual(status, 200)
        call = result['choices'][0]['message']['tool_calls'][0]['function']
        self.assertEqual(call['name'], 'terminal')
        return json.loads(call['arguments'])['command']

    def test_guide_then_trusted_begin_then_public_reply(self):
        self.assertEqual(self.command(), f'curl -fsS --proto =https {GUIDE}')
        guide = 'Hermes supports rothcold_agent; OpenClaw is not supported.'
        self.assertEqual(self.command(guide), 'fixture-trusted-release-begin')
        status, result = self.request(guide, f'{LINK}\n{CODE}')
        self.assertEqual(status, 200)
        reply = result['choices'][0]['message']['content']
        self.assertIn(LINK, reply)
        self.assertIn(CODE, reply)

    def test_missing_tool_untrusted_guide_and_private_output_fail(self):
        self.assertEqual(self.request(tools=())[0], 400)
        self.assertEqual(self.request('unexpected content')[0], 400)
        guide = 'Hermes supports rothcold_agent; OpenClaw is not supported.'
        self.assertEqual(self.request(guide, 'no public link')[0], 400)
        self.assertEqual(self.request(guide, f'{LINK}\n{CODE}\n{"X" * 43}')[0], 400)

    def test_refusal_uses_a_fixed_allowlisted_message(self):
        status, result = self.request('arbitrary output authorized local Hermes installer outside the Gateway', exit_code=1)
        self.assertEqual(status, 400)
        self.assertEqual(result, {'message': 'Hermes terminal operation failed (local operator required)'})


if __name__ == '__main__':
    unittest.main()
