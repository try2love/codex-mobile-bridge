"""Reviewed dependency identities; never learn an expected digest from a download."""
import argparse
import hashlib
import json
from pathlib import Path


def dependency(name):
    return json.loads(Path(__file__).with_name('build-dependencies.json').read_text('utf-8'))[name]


def verify(name, path):
    digest = hashlib.sha256()
    with Path(path).open('rb') as stream:
        for block in iter(lambda: stream.read(1024*1024), b''):
            digest.update(block)
    if digest.hexdigest() != dependency(name)['sha256']:
        raise ValueError('Dependency checksum mismatch: '+name)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('action', choices=('url', 'verify'))
    parser.add_argument('name')
    parser.add_argument('path', nargs='?')
    args = parser.parse_args()
    if args.action == 'url':
        print(dependency(args.name)['url'])
    elif args.path:
        verify(args.name, args.path)
    else:
        parser.error('verify requires a file path')


if __name__ == '__main__':
    main()
