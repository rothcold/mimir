"""Fixed terminal action for the isolated model. Never evaluate a prompt or a clone command."""
import json
import shlex
import subprocess
import sys
from pathlib import Path
from uuid import UUID


def main():
    profile = Path(sys.argv[1])
    if profile.name != 'profile' or not profile.parent.name.startswith('rothcold-host-e2e.'):
        raise ValueError('Expected a disposable Host fixture')
    task = json.loads((profile / 'knowledge-task.json').read_text())
    name = task['name']
    if name not in ('foreground', 'cron', 'kanban', 'rotation'):
        raise ValueError('Unknown fixture task')
    store = profile / 'mimir' / 'knowledge'
    # ProxyCommand=false prevents a new connection if the authenticated control socket is lost.
    ssh = shlex.join(['ssh', '-F', '/dev/null', '-S', str(store / 'control'), '-o', 'ProxyCommand=false'])
    subprocess.run(['ssh', '-F', '/dev/null', '-S', str(store / 'control'), '-O', 'check', 'git@git.rothcold.test'],
                   capture_output=True, check=True, timeout=5)
    env = {'PATH': '/usr/bin:/bin', 'HOME': str(profile), 'GIT_CONFIG_NOSYSTEM': '1',
           'GIT_CONFIG_GLOBAL': '/dev/null', 'GIT_SSH_COMMAND': ssh, 'GIT_SSH_VARIANT': 'ssh'}
    for kind in ('agent', 'global'):
        work = profile / f'{name}-{kind}'
        url = f'ssh://git@git.rothcold.test:2222/{UUID(task[kind])}.git'
        target = 'main' if kind == 'agent' else task['prefix'] + name

        def git(*args, cwd=work, check=True):
            return subprocess.run(['git', *args], cwd=cwd, env=env, check=check, timeout=20,
                                  capture_output=True, text=True)

        if sys.argv[2] == 'denied':
            if not git('fetch', 'origin', check=False).returncode:
                raise AssertionError('Revoked fetch succeeded')
            git('-c', 'user.name=Agent', '-c', 'user.email=agent@example.invalid', 'commit', '--allow-empty', '-m', 'Late')
            if not git('push', 'origin', 'HEAD:' + target, check=False).returncode:
                raise AssertionError('Revoked push succeeded')
            continue
        git('clone', '--quiet', url, str(work), cwd=profile)
        (work / f'{name}.md').write_text(f'{name} from the Agent.\n')
        git('add', f'{name}.md')
        git('-c', 'user.name=Agent', '-c', 'user.email=agent@example.invalid', 'commit', '-m', name)
        if kind == 'global' and not git('push', 'origin', 'HEAD:main', check=False).returncode:
            raise AssertionError('The Agent wrote global main')
        git('push', 'origin', 'HEAD:' + target)
        if git('ls-remote', 'origin', target).stdout.split()[0] != git('rev-parse', 'HEAD').stdout.strip():
            raise AssertionError('Remote commit differs')
    print('Git checks passed')


if __name__ == '__main__':
    main()
