"""One deployment floor for native build inputs and the finished Mac bundle."""
import json
import plistlib
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MACHO_MAGIC = {bytes.fromhex(value) for value in (
    'feedface', 'cefaedfe', 'feedfacf', 'cffaedfe',
    'cafebabe', 'bebafeca', 'cafebabf', 'bfbafeca')}


def version(value):
    if not re.fullmatch(r'\d+\.\d+(?:\.\d+)?', value):
        raise ValueError('Invalid macOS deployment version: '+value)
    return tuple(int(part) for part in value.split('.')) + (0,) * (3-len(value.split('.')))


def minimum_version():
    value = json.loads((ROOT/'package.json').read_text())['build']['mac']['minimumSystemVersion']
    version(value)
    return value


def deployment_versions(commands):
    """Inspect every slice; the SDK version is deliberately not the OS minimum."""
    slices = re.split(r'^.*\(architecture [^)]+\):\s*\n', commands, flags=re.MULTILINE)
    if len(slices) > 1:
        return [value for block in slices[1:] for value in deployment_versions(block)]
    versions = []
    for block in re.split(r'\bLoad command \d+\s*\n', commands):
        if re.search(r'^\s*cmd LC_BUILD_VERSION\s*$', block, re.MULTILINE):
            platform = re.search(r'^\s*platform (\S+)\s*$', block, re.MULTILINE)
            if not platform or platform.group(1).lower() not in ('1', 'macos'):
                raise ValueError('Native binary targets a platform other than macOS')
            found = re.search(r'^\s*minos (\S+)\s*$', block, re.MULTILINE)
        elif re.search(r'^\s*cmd LC_VERSION_MIN_MACOSX\s*$', block, re.MULTILINE):
            found = re.search(r'^\s*version (\S+)\s*$', block, re.MULTILINE)
        else:
            continue
        if not found:
            raise ValueError('Missing macOS minimum in native load command')
        value = found.group(1)
        version(value)
        versions.append(value)
    if not versions:
        raise ValueError('Native binary has no macOS deployment version')
    return versions


def verify_binary(binary, minimum=None):
    minimum = minimum or minimum_version()
    # otool treats a trailing '(GPU)' or '(Renderer)' as an archive member.
    # An inherited descriptor inspects the same file without that path grammar.
    with Path(binary).open('rb') as stream:
        descriptor = stream.fileno()
        commands = subprocess.check_output(['/usr/bin/otool', '-arch', 'all', '-l',
                                            '/dev/fd/'+str(descriptor)],
                                           pass_fds=(descriptor,), text=True)
    versions = deployment_versions(commands)
    if any(version(value) > version(minimum) for value in versions):
        raise ValueError(f'{Path(binary).name} requires macOS {max(versions, key=version)}; package supports {minimum}')
    return versions


def verify_python(library):
    """A deployment flag cannot lower the floor of a precompiled Python."""
    if not library:
        raise ValueError('No Python shared library available for the Mac package')
    binaries = [Path(sys.executable).resolve(), Path(library)]
    try:
        for binary in binaries:
            verify_binary(binary)
    except (ValueError, OSError) as exc:
        raise ValueError('Python build cannot target macOS '+minimum_version()+
                         '; use a compatible CPython distribution instead of Xcode Python: '+str(exc)) from exc


def verify_bundle(app):
    minimum = minimum_version()
    info = plistlib.loads((app/'Contents/Info.plist').read_bytes())
    if version(info.get('LSMinimumSystemVersion', '')) != version(minimum):
        raise ValueError('App minimum macOS version does not match the native build target')
    for metadata in app.rglob('*.app/Contents/Info.plist'):
        required = plistlib.loads(metadata.read_bytes()).get('LSMinimumSystemVersion')
        if required and version(required) > version(minimum):
            raise ValueError(f'{metadata.parent.parent.name} declares macOS {required}; package supports {minimum}')
    rows = []
    for binary in sorted(app.rglob('*')):
        if binary.is_symlink() or not binary.is_file():
            continue
        with binary.open('rb') as stream:
            if stream.read(4) not in MACHO_MAGIC:
                continue
        rows.append({'path': binary.relative_to(app).as_posix(), 'minimum': verify_binary(binary, minimum)})
    if not rows:
        raise ValueError('Mac package contains no native binaries')
    return rows
