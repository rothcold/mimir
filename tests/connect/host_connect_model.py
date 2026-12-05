"""Loopback refusal for slash commands that reach a model instead of native dispatch."""
import os
from http.server import ThreadingHTTPServer
from pathlib import Path

import sys

sys.path[:0] = [str(Path(__file__).resolve().parents[1] / g) for g in ('hermes',)]

import fixture_model  # noqa: E402

COMMAND = '/rothcold-connect'


class Handler(fixture_model.Handler):
    def completion_request(self, request):
        messages = request.get('messages', [])
        latest = max((i for i, item in enumerate(messages) if item['role'] == 'user'), default=-1)
        if latest >= 0 and messages[latest]['content'] == COMMAND:
            return self.refuse('RED: /rothcold-connect reached the model; native local slash dispatch did not intercept it')
        return super().completion_request(request)

    def refuse(self, stage):
        print(f'Agent Connect setup model: {stage}', flush=True)
        return self.send_error(400, stage)


if __name__ == '__main__':
    fixture_model.release = Path(os.environ['HERMES_HOME']) / 'release-fixture'
    fixture_model.ANSWER = os.environ['HOST_PAIR_FIXTURE_ANSWER']
    ThreadingHTTPServer(('127.0.0.1', 8767), Handler).serve_forever()
