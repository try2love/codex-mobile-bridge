#!/usr/bin/env python3
"""Run the Windows Direct Codex retirement contract without starting Codex."""
import json
import os
import subprocess
import sys
from pathlib import Path


ROOT = Path(__file__).resolve().parent
WORKER = ROOT / 'codex_cli_windows_native.py'
LOG = ROOT / 'run.log'
RESULT = ROOT / 'result.json'


def main():
    if os.name != 'nt':
        raise RuntimeError('This fixture requires Windows')
    if not WORKER.is_file():
        raise RuntimeError(f'Missing acceptance worker: {WORKER}')
    environment = os.environ.copy()
    environment['PYTHONUTF8'] = '1'
    environment['PYTHONDONTWRITEBYTECODE'] = '1'
    with LOG.open('w', encoding='utf-8') as output:
        completed = subprocess.run([sys.executable, '-B', str(WORKER)], cwd=ROOT,
                                   env=environment, stdout=output, stderr=subprocess.STDOUT, timeout=30)
    if RESULT.is_file():
        print(RESULT.read_text(encoding='utf-8'))
    else:
        print(json.dumps({'status': 'failed', 'stage': 'launcher',
                          'error': f'Worker did not write result.json; inspect {LOG}'}))
    print(f'Log: {LOG}')
    return completed.returncode


if __name__ == '__main__':
    try:
        sys.exit(main())
    except Exception as exc:
        failure = {'status': 'failed', 'stage': 'launcher',
                   'errorType': type(exc).__name__, 'error': str(exc)}
        (ROOT / 'result.json').write_text(json.dumps(failure, indent=2), encoding='utf-8')
        print(json.dumps(failure))
        sys.exit(1)
