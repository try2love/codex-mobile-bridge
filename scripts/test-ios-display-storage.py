#!/usr/bin/env python3
"""Exercise production Swift preference storage in a repository-local fixture."""
from pathlib import Path
import os
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
WORK = Path(os.environ.get('BRIDGE_MOBILE_TEST_WORK', ROOT / '.tmp/ios-display-storage-tests'))
WORK.mkdir(parents=True, exist_ok=True)
binary = WORK / 'display-storage-tests'
subprocess.run(['xcrun', 'swiftc', '-module-cache-path', str(WORK / 'cache'),
                str(ROOT / 'mobile/ios/BridgePreview/DisplayStorage.swift'),
                str(ROOT / 'mobile/ios/BridgePreview/AppStorage.swift'),
                str(ROOT / 'mobile/tests/DisplayStorageTests.swift'), '-o', str(binary)], check=True)
with tempfile.TemporaryDirectory(dir=WORK, prefix='fixture-') as fixture:
    subprocess.run([str(binary), fixture], check=True)
