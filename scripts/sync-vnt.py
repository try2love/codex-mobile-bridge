"""Synchronize the application-only VNT core; every snapshot file is SHA-256 checked."""
import argparse
import hashlib
import json
import shutil
from pathlib import Path

root = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser()
parser.add_argument('--check', action='store_true')
parser.add_argument('--app', type=Path, default=root.parent / 'codex-mobile-bridge-app')
parser.add_argument('--server', type=Path, default=root.parent / 'codex-mobile-bridge-server')
args = parser.parse_args()
source = root / 'native/bridge-vnt'


def file_hashes(tree):
    return {
        p.relative_to(tree).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest()
        for p in sorted(tree.rglob('*'))
        if p.is_file() and p.relative_to(tree).parts[0] != 'target' and p.name != '.DS_Store'
        and p != tree / 'source.json'
    }


hashes = file_hashes(source)
manifest = json.dumps({'source': 'codex-mobile-bridge/native/bridge-vnt',
                       'revision': 'aaf23b965f07b89e1c6a6a5948ea271490f57126', 'sha256': hashes}, indent=2) + '\n'
for repo in (args.app, args.server):
    destination = repo / 'third_party/bridge-vnt'
    current = file_hashes(destination)
    stamp = destination / 'source.json'
    if args.check:
        assert stamp.read_text() == manifest, f'stale VNT manifest: {repo.name}'
        assert current == hashes, f'stale VNT source: {repo.name}'
    else:
        previous = json.loads(stamp.read_text())['sha256'] if stamp.is_file() else {}
        for name, digest in current.items():
            if digest not in (hashes.get(name), previous.get(name)):
                raise SystemExit(f'unexpected VNT snapshot edit: {destination / name}')
        for name in current.keys() - hashes.keys():
            (destination / name).unlink()
        for name, digest in hashes.items():
            target = destination / name
            target.parent.mkdir(parents=True, exist_ok=True)
            if current.get(name) != digest:
                shutil.copyfile(source / name, target)
        stamp.write_text(manifest)
    print(('Verified' if args.check else 'Synchronized') + ': ' + str(destination))
