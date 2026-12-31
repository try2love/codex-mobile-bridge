"""Installation receipts, separate from the connector's self-reported metadata.

Only an installer/checkpoint writes these private, home-scoped records. Passive
discovery never blesses unknown source. The registry survives gateway upgrades
and is shared by stable/Test, while each connector keeps its original identity.
"""
import hashlib
import json
import os
from pathlib import Path
import secrets
import stat
import tempfile

PROTOCOL = 1
SUPPORTED_REVISIONS = (9, 10, 11, 12, 13)
# Order compatible fixes independently of the wire handshake shared by other gateways.
SOURCE_REVISION = 1


class ProvenanceError(ValueError):
    pass


def plain_path(path):
    for item in (path, *path.parents):
        try:
            info = item.lstat()
        except FileNotFoundError:
            continue
        if stat.S_ISLNK(info.st_mode) or getattr(info, 'st_file_attributes', 0) & 0x400:
            raise ProvenanceError('Harness 接入路径包含链接，尚未修改配置')


def private_file(path):
    plain_path(path)
    info = path.lstat()
    if (not stat.S_ISREG(info.st_mode) or info.st_size > 65536 or
            os.name != 'nt' and (info.st_uid != os.getuid() or info.st_mode & 0o077)):
        raise ProvenanceError('Harness 来源登记权限无效，尚未修改配置')
    return path.read_bytes()


def source_digest(content):
    # Treat the two complete platform encodings alike, never mixed line endings.
    lf = content.replace(b'\r\n', b'\n')
    if b'\r' in lf or content not in (lf, lf.replace(b'\n', b'\r\n')):
        raise ProvenanceError('Harness 接入源码换行格式异常，尚未修改配置')
    return hashlib.sha256(lf).hexdigest()


def packaged_source():
    source = Path(__file__).with_name('host.mjs').read_bytes()
    metadata = json.loads(Path(__file__).with_name('plugin').joinpath('package.json').read_text('utf-8'))
    wire = metadata['dshBridge']
    # Only the manual entry point defaults to the legacy handshake.
    return source, {'protocol': wire['protocol'], 'revision': wire.get('preferredRevision', wire['revision'])}


def receipt_path(home, directory):
    key = hashlib.sha256(str(directory).encode('utf-8')).hexdigest()
    return home/'.codex-mobile-bridge'/'installations'/(key+'.json')


def identity(home, directory, entry, credentials):
    # No plaintext token in the receipt or errors. Bind identity to the original
    # native profile, insertion and credentials, not a replaceable gateway app.
    credential = json.dumps({'token': credentials['token'], 'endpoint': credentials['endpoint']}, sort_keys=True)
    return {'home': str(home), 'directory': str(directory), 'entry': entry,
            'credentials': hashlib.sha256(credential.encode('utf-8')).hexdigest()}


def read_receipt(home, directory):
    path = receipt_path(home, directory)
    plain_path(path)
    if not path.exists():
        return None
    if os.name == 'nt':
        from bridge.platforms.windows.local_service import read_record
        value = read_record(path)
    else:
        for folder in (path.parent.parent, path.parent):
            info = folder.stat()
            if info.st_uid != os.getuid() or info.st_mode & 0o077:
                raise ProvenanceError('Harness 来源登记目录权限无效，尚未修改配置')
        value = json.loads(private_file(path))
    if (not isinstance(value, dict) or value.get('schema') != 1 or
            not isinstance(value.get('installationId'), str) or not value['installationId'] or
            not isinstance(value.get('source'), dict) or type(value.get('protocol')) is not int or
            type(value.get('revision')) is not int or type(value['source'].get('revision', 0)) is not int):
        raise ProvenanceError('Harness 来源登记格式无效，尚未修改配置')
    return value


def verify(home, directory, entry, credentials, content):
    digest = source_digest(content)
    receipt = read_receipt(home, directory)
    if receipt is not None:
        if receipt.get('identity') != identity(home, directory, entry, credentials):
            raise ProvenanceError('Harness 接入身份或凭据已变化，尚未修改配置')
        if receipt['source'].get('sha256') != digest:
            raise ProvenanceError('Harness 接入源码与安装记录不符，请退出 DSH 后预览修复；尚未修改配置')
        return receipt
    # An old record with exactly the currently shipped source has independent
    # evidence. Reading it still does not create a receipt as a side effect.
    source, protocol = packaged_source()
    if digest == source_digest(source):
        return {'schema': 1, 'identity': identity(home, directory, entry, credentials),
                'source': {'sha256': digest, 'revision': SOURCE_REVISION}, **protocol}
    raise ProvenanceError('Harness 旧接入缺少来源记录，请退出 DSH 后预览修复；尚未修改配置')


def write_receipt(home, directory, entry, credentials, content, *, protocol, revision,
                  previous=None, pending_endpoint=None, source_revision=SOURCE_REVISION):
    """Installer-only: content must be the trusted artifact it just installed.

    A checkpoint instead passes the bytes and protocol of its already verified
    + unchanged installation. This is never an HTTP import or a scan fallback.
    """
    path = receipt_path(home, directory)
    plain_path(path)
    for folder in (path.parent.parent, path.parent):
        if os.name == 'nt':
            from bridge.platforms.windows.local_service import directory as private_directory
            private_directory(folder, create=True)
            continue
        folder.mkdir(mode=0o700, exist_ok=True)
        info = folder.stat()
        if os.name != 'nt' and (info.st_uid != os.getuid() or info.st_mode & 0o077):
            raise ProvenanceError('Harness 来源登记目录权限无效，尚未修改配置')
    value = {'schema': 1, 'installationId': (previous or {}).get('installationId') or secrets.token_hex(16),
             'identity': identity(home, directory, entry, credentials),
             'source': {'sha256': source_digest(content)}, 'protocol': protocol, 'revision': revision}
    if source_revision:
        value['source']['revision'] = source_revision
    if pending_endpoint is not None:
        value['pendingEndpoint'] = pending_endpoint
    if path.exists() and read_receipt(home, directory) == value:
        return value
    if os.name == 'nt':
        from bridge.platforms.windows.local_service import write_record
        write_record(path, value)
        return value
    descriptor, name = tempfile.mkstemp(prefix='.installation-', dir=path.parent)
    try:
        with os.fdopen(descriptor, 'w', encoding='utf-8') as stream:
            os.chmod(name, 0o600)
            json.dump(value, stream, ensure_ascii=False)
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(name, path)
    finally:
        Path(name).unlink(missing_ok=True)
    return value


def checkpoint(adapter):
    """Called on the upgrade path, never by passive inventory."""
    from bridge.clients.deepseek.setup import connector_identity
    entry = json.loads(adapter._line()[2:])
    directory, credentials, content = connector_identity(entry, adapter.home)
    previous = verify(adapter.home, directory, entry, credentials, content)
    # Re-read through the same validation immediately before publishing evidence.
    if connector_identity(entry, adapter.home) != (directory, credentials, content):
        raise ProvenanceError('Harness 接入在登记期间变化，请重新检查')
    return write_receipt(adapter.home, directory, entry, credentials, content,
                         protocol=previous['protocol'], revision=previous['revision'], previous=previous,
                         pending_endpoint=previous.get('pendingEndpoint'), source_revision=previous['source'].get('revision'))


def checkpoint_configurations(files, data):
    """Handoff from the installed gateway before replacing its verified code.

    The update coordinator supplies its own configuration snapshot, not a client
    request containing a source hash. Unproven installations remain unproven.
    """
    from bridge.clients.deepseek.adapter import DeepSeek
    result = []
    seen = set()
    for name, raw in files.items():
        path = Path(name)
        if path.parent.name != 'desktop-sessions' or path.name not in ('settings.json', 'settings.user.json'):
            continue
        settings = json.loads(raw)
        if not isinstance(settings, dict):
            continue
        if settings.get('deepseekManualBinding'):
            continue
        directory = Path(settings.get('deepseekAdapterDirectory') or data/path.parent/'deepseek').expanduser().resolve()
        if directory in seen or not (directory/'installation.json').is_file():
            continue
        seen.add(directory)
        try:
            saved = json.loads(private_file(directory/'installation.json'))
            adapter = DeepSeek(directory, settings.get('deepseekHome') or saved['home'])
            receipt = adapter.checkpoint_installation()
            result.append({'directory': str(directory), 'installationId': receipt['installationId'], 'recorded': True})
        except (OSError, ValueError, KeyError, TypeError):
            # Updating the gateway does not require adopting an unknown plugin.
            result.append({'directory': str(directory), 'recorded': False})
    return result
