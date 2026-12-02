"""Disposable single-profile Hermes external supervisor; never requests a restart."""
import os
import subprocess
import sys
import time
from contextlib import ExitStack
from pathlib import Path

from gateway.control_socket import identify_gateway, launch_supervisor  # pyright: ignore[reportMissingImports]


def launch(stack, command, **kwargs):
    child = subprocess.Popen(command, **kwargs)

    def stop():
        if child.poll() is None:
            child.terminate()
            try:
                child.wait(5)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait(5)

    stack.callback(stop)
    return child


def ready_gateway(home):
    identity = identify_gateway(home, timeout=1)
    return (identity and identity.get('hermes_home') == str(home) and identity.get('state') == 'ready'
            and launch_supervisor(identity) == 'external')


def main():
    hermes = sys.argv[1]
    operator_bootstrap = sys.argv[2:] == ['--operator-bootstrap']
    home = Path(os.environ['HERMES_HOME'])
    run = Path(os.environ['XDG_RUNTIME_DIR'])
    command = [hermes, 'gateway', 'run', '--external-supervisor']
    deadline = time.monotonic() + 250
    reloaded = False
    ready = False
    dialogue = None
    with ExitStack() as stack:
        gateway = launch(stack, command)
        while time.monotonic() < deadline:
            result = gateway.poll()
            if result is not None:
                if result != 75 or reloaded:
                    raise RuntimeError(f'Disposable Gateway exited unexpectedly ({result})')
                # Match Hermes' documented external-supervisor contract; this fixture never sends
                # a signal or control-socket restart request in response to browser/test state.
                reloaded = True
                (run / 'pair-gateway-handoff').touch()
                gateway = launch(stack, command)
            if not ready and ready_gateway(home):
                ready = True
                (run / 'pair-gateway-ready').touch()
            prompt = run / 'pair-dialogue-input'
            if ready and dialogue is None and prompt.exists():
                request = prompt.read_text()
                setup = (['/bin/sh', '-c', request] if operator_bootstrap else
                         [hermes, 'chat', '-t', 'terminal', '-q', request])
                with (run / 'pair-dialogue.log').open('w') as log:
                    dialogue = launch(stack, setup, stdout=log, stderr=log, stdin=subprocess.DEVNULL)
            if dialogue is not None and dialogue.poll() is not None and not (run / 'pair-dialogue-done').exists():
                status = run / 'pair-dialogue-status'
                status.write_text(str(dialogue.returncode))
                status.rename(run / 'pair-dialogue-done')
            time.sleep(.12)
        raise TimeoutError('Disposable external supervisor exceeded its test budget')


if __name__ == '__main__':
    main()
