#!/usr/bin/env python3
"""Reject builder paths in payloads and nested ZIP/tar members; print no matches."""
import argparse
import io
import json
import os
from pathlib import Path
import tarfile
import zipfile


def builder_paths():
    values = [('checkout', str(Path(__file__).resolve().parents[1])), ('builder-home', str(Path.home()))]
    for key in ('GITHUB_WORKSPACE', 'RUNNER_TEMP', 'CARGO_HOME', 'RUSTUP_HOME',
                'CMB_CLOUD_RUST_SYSROOT', 'CARGO_TARGET_DIR'):
        if os.environ.get(key):
            values.append((key.lower(), os.environ[key]))
    needles = []
    for label, value in values:
        for path in dict.fromkeys((value.rstrip('/\\') + os.sep, value.replace('\\', '/').rstrip('/') + '/')):
            needles.extend((label, path.encode(encoding)) for encoding in ('utf-8', 'utf-16-le'))
    return needles


def inspect_bytes(data, name, needles, findings, *, depth=0):
    for label, needle in needles:
        if needle in data:
            findings.append({'file': name, 'kind': label})
    if depth > 8:
        raise ValueError('Artifact archive nesting is too deep')
    stream = io.BytesIO(data)
    if zipfile.is_zipfile(stream):
        with zipfile.ZipFile(stream) as archive:
            for member in archive.infolist():
                if not member.is_dir():
                    inspect_bytes(archive.read(member), name + '!' + member.filename, needles, findings, depth=depth + 1)
    elif name.endswith(('.tar.gz', '.tgz', '.tar')):
        with tarfile.open(fileobj=stream) as archive:
            for member in archive:
                if member.isfile():
                    inspect_bytes(archive.extractfile(member).read(), name + '!' + member.name, needles, findings, depth=depth + 1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('paths', type=Path, nargs='+')
    parser.add_argument('--report', type=Path)
    args = parser.parse_args()
    needles, findings, files = builder_paths(), [], 0
    for root in args.paths:
        if not root.exists():
            raise SystemExit('Artifact scan input is missing: ' + root.name)
        candidates = sorted(root.rglob('*')) if root.is_dir() else [root]
        for path in candidates:
            if path.is_file() and not path.is_symlink():
                name = (root.name + '/' + path.relative_to(root).as_posix()) if root.is_dir() else root.name
                inspect_bytes(path.read_bytes(), name, needles, findings)
                files += 1
    report = {'ok': not findings and files > 0, 'files': files, 'findings': findings}
    if args.report:
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_text(json.dumps(report, indent=2) + '\n')
    print(json.dumps(report))
    return 0 if report['ok'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
