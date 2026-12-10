"""Confirmed, stopped-host repair of a structurally owned legacy installation."""
import hashlib
import json
import os
from pathlib import Path
import secrets

from bridge.clients.deepseek import provenance
from bridge.clients.deepseek.adapter import PLUGIN_ID
from bridge.clients.deepseek.setup import MARKER, insertion, connector_identity


def inspect(adapter, home):
    if adapter.home != Path(home):
        raise ValueError('Harness 配置目录已变化，请重新检查')
    patch = adapter.home/'profiles/desktop/cordis.patch.yml'
    provenance.plain_path(patch)
    raw = patch.read_bytes()
    text = raw.decode('utf-8')
    block = insertion(text)
    if len(raw) > 1024*1024 or not block or len(PLUGIN_ID.findall(text)) != 1:
        raise ValueError('无法唯一识别旧接入，尚未修改配置')
    directory, credentials, content = connector_identity(block[0], adapter.home)
    files = {name: (directory/name).read_bytes() for name in ('mobile-host.mjs', 'connection.json', 'installation.json')}
    receipt = provenance.receipt_path(adapter.home, directory)
    files['provenance'] = provenance.private_file(receipt) if receipt.exists() else None
    return {'kind': 'source', 'directory': str(directory), 'old': directory, 'entry': block[0],
            'patch': raw, 'files': files, 'generation': hashlib.sha256(raw).hexdigest()}


def repair(adapter, expected, check_stopped):
    current = inspect(adapter, adapter.home)
    if current != expected:
        raise ValueError('Harness 接入在预览后变化，请重新检查；尚未修改配置')
    check_stopped()
    directory = Path(current['directory'])
    backup = directory/('source-before-repair-'+secrets.token_hex(8))
    backup.mkdir(mode=0o700)
    for name, raw in {**current['files'], 'cordis.patch.yml': current['patch']}.items():
        if raw is not None:
            with (backup/name).open('xb') as stream:
                os.chmod(backup/name, 0o600)
                stream.write(raw)
    check_stopped()
    if inspect(adapter, adapter.home) != current:
        raise ValueError('Harness 接入在修复期间变化；备份已保留，尚未替换')
    source, metadata = provenance.packaged_source()
    target = directory/'mobile-host.mjs'
    temp = directory/('.source-repair-'+secrets.token_hex(8))
    try:
        with temp.open('xb') as stream:
            os.chmod(temp, 0o600)
            stream.write(source)
            stream.flush()
            os.fsync(stream.fileno())
        check_stopped()
        if inspect(adapter, adapter.home) != current:
            raise ValueError('Harness 接入在修复期间变化；备份已保留，尚未替换')
        previous = provenance.read_receipt(adapter.home, directory)
        credentials = json.loads(current['files']['connection.json'])
        if previous and previous['identity'] != provenance.identity(adapter.home, directory, current['entry'], credentials):
            raise ValueError('Harness 来源登记与原绑定不匹配，尚未替换')
        endpoint = directory/'endpoint.json'
        pending = json.loads(endpoint.read_text('utf-8')) if endpoint.is_file() else None
        os.replace(temp, target)
        provenance.write_receipt(adapter.home, directory, current['entry'], credentials, source,
                                 protocol=metadata['protocol'], revision=metadata['revision'],
                                 previous=previous, pending_endpoint=pending)
    finally:
        temp.unlink(missing_ok=True)
    adapter.directory = directory
    adapter.use_existing(directory)
    return backup
