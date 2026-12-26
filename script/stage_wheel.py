"""Verify the adapter wheel allowlist and RECORD before staging (never pip-install).

Import `wheel_files` and `stage`, or run `python -I -S script/stage_wheel.py WHEEL PLUGINS_DIR`.
"""

import base64
import csv
import hashlib
import io
import re
import sys
from pathlib import Path
from zipfile import ZipFile

PACKAGE = 'mimir'
WHEEL_NAME = re.compile(r'hermes_mimir-[0-9]+\.[0-9]+\.[0-9]+-py3-none-any\.whl')
FILES = frozenset({
    '__init__.py', 'adapter.py', 'connect_command.py', 'integration.py', 'pairing.py', 'plugin.yaml', 'slash_catalog.py',
    'knowledge.py', 'multi_agent.py', 'thread_titles.py', 'workspace_management.py',
})


def wheel_files(wheel, data=None):
    if not WHEEL_NAME.fullmatch(wheel.name):
        raise ValueError('Unexpected adapter wheel identity')
    package = {f'{PACKAGE}/{name}' for name in FILES}
    metadata = wheel.name.removesuffix('-py3-none-any.whl') + '.dist-info'
    license_file = f'{metadata}/licenses/LICENSE'
    record = f'{metadata}/RECORD'
    expected = package | {license_file, record, f'{metadata}/WHEEL', f'{metadata}/METADATA'}
    with ZipFile(wheel if data is None else io.BytesIO(data)) as archive:
        files = [member.filename for member in archive.infolist() if not member.is_dir()]
        if set(files) != expected or len(files) != len(expected):
            raise ValueError('Unexpected adapter wheel contents')
        rows = list(csv.reader(io.StringIO(archive.read(record).decode())))
        if len(rows) != len(expected) or any(len(row) != 3 for row in rows) or {r[0] for r in rows} != expected:
            raise ValueError('Incomplete wheel RECORD')
        for name, digest, length in rows:
            body = archive.read(name)
            actual = base64.urlsafe_b64encode(hashlib.sha256(body).digest()).decode().rstrip('=')
            if name == record:
                if digest or length:
                    raise ValueError('Invalid wheel RECORD entry for RECORD')
            elif digest != 'sha256=' + actual or length != str(len(body)):
                raise ValueError(f'Invalid wheel RECORD: {name}')
        return {Path(key).name: archive.read(key) for key in sorted(package | {license_file})}


def stage(wheel, plugins):
    files = wheel_files(wheel)
    target = plugins / PACKAGE
    target.mkdir(parents=True, exist_ok=False)
    for name, body in files.items():
        (target / name).write_bytes(body)
    return len(files)


if __name__ == '__main__':
    wheel, plugins = map(Path, sys.argv[1:])
    print(f'Staged {stage(wheel, plugins)} verified files from {wheel.name}')
