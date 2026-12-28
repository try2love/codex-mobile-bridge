#!/usr/bin/env python3
"""Verify that the Windows Python gateway cannot resume Direct Codex sessions."""
import json
import os
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from bridge.clients.codex.cli_session import CodexCliRuntime


def main():
    if os.name != 'nt':
        raise RuntimeError('This retirement contract requires Windows')
    with tempfile.TemporaryDirectory() as folder:
        sessions = CodexCliRuntime(Path(folder) / 'isolated-codex-home', alias='retired-direct-host')
        try:
            assert sessions.available() is False
            assert sessions.client.process is None
            assert not hasattr(sessions, 'attach')
            assert not hasattr(sessions, 'create')
            assert not hasattr(sessions, 'observe')
            result = {'status': 'passed', 'directCodex': 'retired', 'runtimeStarted': False}
        finally:
            sessions.close()
    (Path(__file__).resolve().parent / 'result.json').write_text(
        json.dumps(result, indent=2), encoding='utf-8')
    print(json.dumps(result), flush=True)
    return 0


if __name__ == '__main__':
    sys.exit(main())
