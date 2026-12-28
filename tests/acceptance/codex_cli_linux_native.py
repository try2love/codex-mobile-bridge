#!/usr/bin/env python3
"""Verify that the Python gateway has no Direct Codex SSH fallback."""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from bridge.clients.codex.cli_session import CodexCliRuntime


def main():
    sessions = CodexCliRuntime(Path.cwd() / '.retired-direct-codex-fixture', alias='retired-direct-host')
    try:
        assert sessions.available() is False
        assert not hasattr(sessions, 'attach')
        assert not hasattr(sessions, 'create')
        assert not hasattr(sessions, 'observe')
        assert not hasattr(sessions, 'archive_call')
        assert not hasattr(sessions, 'delete_call')
        assert sessions.client.process is None
        print('DIRECT_CODEX_RETIRED=ok', flush=True)
    finally:
        sessions.close()


if __name__ == '__main__':
    main()
