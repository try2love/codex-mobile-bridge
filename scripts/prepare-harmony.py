#!/usr/bin/env python3
"""Stage the shared, repository-owned phone scripts for DevEco; no SDK install."""
import argparse
from pathlib import Path
import shutil
import importlib.util
from harmony_native_ui import prepare as prepare_native_ui

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ('channel-link.js', 'mobile-ui.js', 'mobile-clipboard.js', 'mobile-system-bars.js')


def prepare(destination):
    destination.mkdir(parents=True, exist_ok=True)
    prepare_native_ui(ROOT, destination)
    for name in SCRIPTS:
        shutil.copyfile(ROOT / 'mobile/shared/web' / name, destination / name)
    shutil.copyfile(ROOT / 'mobile/shared/web/mobile-offline.js', destination / 'mobile-offline.js')
    licenses = destination / 'licenses'
    licenses.mkdir(exist_ok=True)
    for source, name in (('LICENSE', 'LICENSE'), ('NOTICE', 'NOTICE'),
                         ('mobile/NOTICE.md', 'Mobile-NOTICE.md'),
                         ('mobile/shared/cloud/LICENSE.upstream', 'LICENSE.upstream'),
                         ('native/bridge-vnt/vendor/vnt-core/LICENSE', 'VNT-Apache-2.0.txt')):
        shutil.copyfile(ROOT / source, licenses / name)
    spec = importlib.util.spec_from_file_location('harmony_offline_shell', ROOT / 'scripts/build-offline-shell.py')
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    module.build(destination / 'offline-shell')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--destination', type=Path,
                        default=ROOT / 'mobile/harmony/entry/src/main/resources/rawfile/generated')
    prepare(parser.parse_args().destination)
