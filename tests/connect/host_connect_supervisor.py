"""Exercise a real interactive CLI and its already-installed plugin in the isolated Gateway namespace."""
import os
import pty
import re
import select
import subprocess
import sys
import termios
import time
from pathlib import Path

from gateway.control_socket import identify_gateway  # pyright: ignore[reportMissingImports]

GUIDANCE = b'Please enter this verification code in your Rothcold Agent workspace.'
CODE = re.compile(rb'(?<![A-Z0-9])[A-HJ-NP-Z2-9]{4}-[A-HJ-NP-Z2-9]{4}(?![A-Z0-9])')


def displayed_code(hermes, command, *, env=None):
    if command != '/rothcold-connect':
        raise AssertionError('Unexpected clipboard command')
    master, slave = pty.openpty()
    termios.tcsetwinsize(slave, (32, 130))
    try:
        proc = subprocess.Popen([hermes, 'chat', '--cli'], stdin=slave, stdout=slave, stderr=slave,
                                env=dict(os.environ if env is None else env, TERM='xterm-256color', PROMPT_TOOLKIT_NO_CPR='1'))
    finally:
        os.close(slave)
    captured = bytearray()
    try:
        sent = False
        deadline = time.monotonic() + 40
        while proc.poll() is None and time.monotonic() < deadline:
            if not select.select([master], [], [], .2)[0]:
                continue
            captured.extend(os.read(master, 65536))
            if not sent and b'\x1b[?2004h' in captured:
                os.write(master, command.encode() + b'\r')
                sent = True
            _, instruction, response = captured.partition(GUIDANCE)
            if sent and instruction and (match := CODE.search(response)):
                return match.group().decode('ascii')
            if b'Only a supported local' in captured:
                raise AssertionError('Native slash command rejected this session')
            if b'pairing could not start' in captured:
                raise AssertionError('Native slash command could not start pairing')
        raise AssertionError('No display code from interactive chat' if sent else 'CLI input was not ready')
    finally:
        proc.terminate()
        os.close(master)
        try:
            proc.wait(5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()


def main():
    home = Path(os.environ['HERMES_HOME'])
    run = Path(os.environ['XDG_RUNTIME_DIR'])
    hermes = sys.argv[1]
    with subprocess.Popen([hermes, 'gateway', 'run', '--external-supervisor']) as gateway:
        try:
            deadline = time.monotonic() + 90
            while gateway.poll() is None and time.monotonic() < deadline:
                identity = identify_gateway(home, timeout=1)
                if identity and identity.get('state') == 'ready' and (run / 'command').exists():
                    break
                time.sleep(.2)
            command = (run / 'command').read_text()
            if command != '/rothcold-connect':
                raise AssertionError('Unexpected clipboard value')
            # Exercise the stock CLI client and the same authenticated command dispatch the TUI uses.
            from uuid import uuid4

            from hermes_cli.gateway_connection import GatewayConnection
            from hermes_cli.gateway_session_store import session_store

            client = GatewayConnection.shared()
            try:
                session = client.call('session.create', source='cli', cwd=str(home), request_id=uuid4().hex,
                                      **session_store().client_env())['stored_session_id']
                reply = client.call('slash.exec', session_id=session, command=command + ' other-profile')
                refused = 'Only a supported local Hermes owner session can start Rothcold pairing.'
                if reply.get('output', '').strip() != refused or (home / 'rothcold-connect/state.json').exists():
                    raise AssertionError('Argument-bearing command did not fail closed')
                # A request omitting the client-env locality evidence must not inherit the caller's authority.
                unscoped = client.call('session.create', source='cli', cwd=str(home),
                                       request_id=uuid4().hex)['stored_session_id']
                reply = client.call('slash.exec', session_id=unscoped, command=command)
                if reply.get('output', '').strip() != refused or (home / 'rothcold-connect/state.json').exists():
                    raise AssertionError('Unscoped session could start pairing')
            finally:
                client.close()
            old_code = displayed_code(hermes, command)
            code = displayed_code(hermes, command)
            if code == old_code:
                raise AssertionError('Repeating the command did not replace the pending code')
            tmp = run / 'command-result.tmp'
            tmp.write_text(code)
            tmp.rename(run / 'command-result')
            gateway.wait(140)
        except AssertionError as exc:
            (run / 'command-failure').write_text(str(exc))
            raise
        finally:
            gateway.terminate()


if __name__ == '__main__':
    main()
