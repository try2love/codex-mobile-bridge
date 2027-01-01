"""Check both the native online shell and the offline files in an Android APK."""
import argparse
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
OFFLINE = 'assets/offline-shell/'
LIBRARY = 'lib/arm64-v8a/libcmb_cloud.so'


def verify(apk, work):
    # Recreate both payloads from this checkout, never from the supplied Rust build.
    online, offline = work / 'online', work / 'offline'
    online.mkdir()
    for script, destination in [('mobile/shared/cloud/assets.py', online),
                                ('scripts/build-offline-shell.py', offline)]:
        subprocess.run([sys.executable, '-B', ROOT / script, destination], check=True)
    with zipfile.ZipFile(apk) as archive:
        if len(set(archive.namelist())) != len(archive.namelist()):
            raise ValueError('Duplicate APK entries')
        expected = {OFFLINE + p.relative_to(offline).as_posix(): p for p in offline.rglob('*') if p.is_file()}
        packaged = {p for p in archive.namelist() if p.startswith(OFFLINE) and not p.endswith('/')}
        if packaged != expected.keys():
            raise ValueError('Offline shell file list differs from the current checkout')
        for name, path in expected.items():
            if archive.read(name) != path.read_bytes():
                raise ValueError('Stale offline resource: ' + name)
        # Direct and cloud WebViews use include_bytes! in this library, even online.
        library = archive.read(LIBRARY)
        resources = [*online.glob('cloud-web-*'), ROOT / 'mobile/shared/cloud/src/host.js']
        stale = [p.name for p in resources if p.read_bytes() not in library]
        if stale:
            raise ValueError(f'{LIBRARY} has {len(stale)} stale or missing resources. '
                             'Rebuild the Android native library from this checkout.')
    print(f'Android web resources verified: {len(resources)} online, {len(expected)} offline')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('apk', type=Path)
    args = parser.parse_args()
    (ROOT / '.tmp').mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=ROOT / '.tmp') as temporary:
        verify(args.apk, Path(temporary))
