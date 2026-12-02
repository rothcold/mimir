"""Deterministic loopback model for the joined Hermes conversation, not a product hook."""
import json
import os
import re
import shlex
from http.server import ThreadingHTTPServer
from pathlib import Path

import fixture_model

GUIDE = os.environ['HOST_PAIR_FIXTURE_ORIGIN'] + '/connect.md'
SENTENCE = ('Connect me to Rothcold so I can send you tasks from my workspace. '
            f'Read the official setup guide at {GUIDE}, then send me the authorization link.')
LINK = re.compile(re.escape(os.environ['HOST_PAIR_FIXTURE_ORIGIN']) + r'/connect#pair=([A-Z0-9]{4}-[A-Z0-9]{4})\b')
SECRET = re.compile(r'(?<![A-Za-z0-9_-])[A-Za-z0-9_-]{43}(?![A-Za-z0-9_-])')
INSTALLER_ERRORS = {
    'authorized local Hermes installer outside the Gateway': 'local operator required',
    'native local installer with Python isolated mode': 'isolated interpreter required',
    'Use the existing user-owned Hermes profile': 'profile permissions refused',
    'delegated, background, or nested sessions': 'non-local execution context refused',
    'session and current Hermes profile do not match': 'session profile mismatch',
    'release manifest is missing or invalid': 'invalid release manifest',
    'release identity does not match': 'release identity mismatch',
    'does not support the current Hermes installation': 'pinned Hermes contract mismatch',
    'adapter release digest did not verify': 'wheel digest mismatch',
    'Hermes refused to enable the verified adapter': 'adapter enablement refused',
    'check local permissions and verified HTTPS availability': 'installer reported a local/HTTPS failure',
    'ModuleNotFoundError': 'installer import failed',
}



class Handler(fixture_model.Handler):
    def completion_request(self, request):
        messages = request.get('messages', [])
        most_recent = max((i for i, item in enumerate(messages) if item['role'] == 'user'), default=-1)
        if most_recent < 0 or SENTENCE not in str(messages[most_recent]['content']):
            return super().completion_request(request)
        stream = request.get('stream', False)
        tools = {item['function']['name'] for item in request.get('tools', [])}
        if 'terminal' not in tools:
            return self.refuse('Expected the Hermes terminal tool')
        results = [item['content'] for item in messages[most_recent + 1:] if item['role'] == 'tool']
        if not results:
            print('one setup prompt reached the model fixture', flush=True)
            return self.terminal(f'curl -fsS --proto =https {shlex.quote(GUIDE)}', 1, stream)
        outputs = []
        for result in results:
            terminal = json.loads(result)
            if terminal.get('exit_code') != 0 or not isinstance(terminal.get('output'), str):
                output = str(terminal.get('output', ''))
                known = next((stage for key, stage in INSTALLER_ERRORS.items() if key in output), None)
                return self.refuse('Hermes terminal operation failed' + (f' ({known})' if known else ''))
            outputs.append(terminal['output'])
        if len(outputs) == 1:
            if not all(marker in outputs[0] for marker in ('Hermes', 'OpenClaw', 'rothcold_agent')):
                return self.refuse('Trusted guide did not reach Hermes')
            print('trusted first-party guide reached the model fixture', flush=True)
            return self.terminal(os.environ['HOST_PAIR_FIXTURE_BEGIN_COMMAND'], 2, stream)
        if len(outputs) != 2 or not (link := LINK.search(outputs[1])) or SECRET.search(outputs[1]):
            return self.refuse('The installer tool must return only a public pairing link/code')
        print('public link reached the model fixture after trusted install', flush=True)
        return self.completion(f'Authorize Rothcold at {link[0]} . Your pairing code is {link[1]}.', stream=stream)

    def refuse(self, stage):
        print(f'Agent Connect setup model: {stage}', flush=True)
        return self.send_error(400, stage)

    def terminal(self, command, step, stream):
        return self.completion(None, stream=stream, tool_name='terminal',
                               tool=(step, {'command': command, 'timeout': 35}))


if __name__ == '__main__':
    fixture_model.release = Path(os.environ['HERMES_HOME']) / 'release-fixture'
    fixture_model.ANSWER = os.environ['HOST_PAIR_FIXTURE_ANSWER']
    ThreadingHTTPServer(('127.0.0.1', 8767), Handler).serve_forever()
