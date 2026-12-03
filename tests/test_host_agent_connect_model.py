"""The loopback model refuses slash-command text instead of faking native dispatch or pairing."""
import contextlib
import io
import unittest

from host_agent_connect_model import COMMAND, Handler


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
    def test_slash_command_reaching_model_is_refused_without_pairing_output(self):
        handler = RecordedHandler()
        request = {'messages': [{'role': 'user', 'content': COMMAND}], 'tools': [{'function': {'name': 'terminal'}}]}
        with contextlib.redirect_stdout(io.StringIO()):
            handler.completion_request(request)
        self.assertEqual(handler.status, 400)
        self.assertEqual(handler.result, {
            'message': 'RED: /rothcold-connect reached the model; native local slash dispatch did not intercept it'
        })
        self.assertNotIn('tool_calls', handler.result)


if __name__ == '__main__':
    unittest.main()
