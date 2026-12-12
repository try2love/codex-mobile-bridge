"""Build the locked tunnel source for the App's macOS deployment target."""
import hashlib
import os
import re
import shutil
import subprocess
import tarfile
from urllib.request import Request, urlopen

from scripts.macos_compat import minimum_version, verify_binary


def build(lock, arch, cache, target):
    source = lock['macosSource']
    commit = source['commit']
    if not re.fullmatch(r'[0-9a-f]{40}', commit):
        raise ValueError('Invalid cloudflared source revision')
    cache.mkdir(parents=True, exist_ok=True)
    archive = cache/('source-'+commit+'.tar.gz')
    expected = source['sha256']
    if not archive.exists() or hashlib.sha256(archive.read_bytes()).hexdigest() != expected:
        url = 'https://codeload.github.com/cloudflare/cloudflared/tar.gz/'+commit
        with urlopen(Request(url, headers={'User-Agent': 'Codex-Mobile-Bridge-build'}), timeout=180) as response:
            data = response.read(128*1024*1024)
        if hashlib.sha256(data).hexdigest() != expected:
            raise ValueError('cloudflared source SHA-256 mismatch')
        archive.write_bytes(data)
    directory = cache/('source-'+commit)
    directory.mkdir(exist_ok=True)
    with tarfile.open(archive, 'r:gz') as tar:
        # The pinned source contains only regular files and directories. Never
        # let an archive write through a link or outside its staging directory.
        for member in tar:
            path = (directory/member.name).resolve()
            if directory.resolve() not in path.parents or not (member.isfile() or member.isdir()):
                raise ValueError('Invalid cloudflared source archive member')
        for member in tar:
            path = directory/member.name
            if member.isdir():
                path.mkdir(parents=True, exist_ok=True)
            else:
                path.parent.mkdir(parents=True, exist_ok=True)
                with tar.extractfile(member) as source_file, path.open('wb') as destination:
                    shutil.copyfileobj(source_file, destination)
                path.chmod(member.mode & 0o777)
    minimum = minimum_version()
    env = dict(os.environ, GOOS='darwin', GOARCH=arch, CGO_ENABLED='1',
               GOTOOLCHAIN='local', GOFLAGS='', GOMAXPROCS='2',
               MACOSX_DEPLOYMENT_TARGET=minimum)
    env.setdefault('GOCACHE', str(cache/'go-cache'))
    env.setdefault('GOMODCACHE', str(cache/'go-modules'))
    for key in ('CGO_CFLAGS', 'CGO_CPPFLAGS', 'CGO_CXXFLAGS', 'CGO_LDFLAGS'):
        env[key] = '-mmacosx-version-min='+minimum
    target.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(['go', 'build', '-p', '2', '-mod=readonly', '-trimpath', '-buildvcs=false',
                    '-ldflags', '-s -w -X main.Version='+lock['version']+' -X main.BuildTime='+source['buildTime'],
                    '-o', str(target), './cmd/cloudflared'],
                   cwd=directory/('cloudflared-'+commit), env=env, check=True)
    verify_binary(target, minimum)
    return target.read_bytes()
