"""Verify the wheel and stage only the native plugin in an isolated Python process."""

import sys
from pathlib import Path

# Python's -I deliberately omits the script directory. Import only our sibling verifier.
sys.path.insert(0, str(Path(__file__).resolve().parent))
from stage_wheel import stage

if __name__ == '__main__':
    wheel, plugins = map(Path, sys.argv[1:])
    print(f'Staged {stage(wheel, plugins)} verified files from {wheel.name}')
