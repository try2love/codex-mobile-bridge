"""Session-scoped user-facing Markdown documents from the native client."""
import hashlib
import json
import os
from pathlib import PureWindowsPath
import re
import stat

from bridge.features.workspace.paths import file_uri_path, markdown_paths
from bridge.features.workspace.workspace import Workspace

_DOCUMENTS = {'plan': 'implementation_plan.md', 'tasks': 'task.md', 'walkthrough': 'walkthrough.md'}
_MAX_BYTES = 256 * 1024
_INVALID = '会话文档已更新或不可用，请刷新后重试。'


def _stat(stream, limit):
    info = os.fstat(stream.fileno())
    if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or not 0 < info.st_size <= limit:
        raise ValueError(_INVALID)
    return info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns


def _file(directory, fd, name, limit, *, read):
    with os.fdopen(Workspace.open_file(directory, fd, name, os.O_RDONLY), 'rb') as stream:
        stamp = _stat(stream, limit)
        if not read:
            return stamp, None
        data = stream.read(limit + 1)
        if len(data) != stamp[2] or b'\0' in data or _stat(stream, limit) != stamp:
            raise ValueError(_INVALID)
        return stamp, data.decode('utf-8-sig')


def _document(directory, fd, key, *, read):
    name = _DOCUMENTS[key]
    meta_stamp, data = _file(directory, fd, name + '.metadata.json', 16384, read=True)
    info = json.loads(data)
    if not isinstance(info, dict) or info.get('userFacing') is not True:
        raise ValueError(_INVALID)
    stamp, text = _file(directory, fd, name, _MAX_BYTES, read=read)
    version = hashlib.sha256(json.dumps([directory.name, key, stamp, meta_stamp]).encode()).hexdigest()
    return {'id': key, 'name': name, 'version': version, 'needsFeedback': info.get('requestFeedback') is True,
            **({'text': text} if read else {})}


def _directory(row):
    cid = row['nativeId']
    if not re.fullmatch(r'[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}', str(cid)):
        raise ValueError(_INVALID)
    return Workspace(row['surfaceRoot']).directory(['brain', cid])


def documents(row, messages):
    """Never enumerate arbitrary files or load document bodies into the history feed."""
    result = []
    try:
        with _directory(row) as (directory, fd):
            for key in _DOCUMENTS:
                try:
                    doc = _document(directory, fd, key, read=False)
                except (OSError, ValueError, RecursionError):
                    continue
                result.append(doc)
            if result:
                _link_documents(directory, result, messages)
    except (OSError, ValueError):
        return []
    return result


def _link_documents(directory, documents, messages):
    """Bind only spellings present in assistant links to the verified document ID."""
    available = {directory / doc['name']: doc for doc in documents}
    for message in messages:
        text = message.get('text')
        if message.get('role') != 'assistant' or not isinstance(text, str) or 'file:' not in text.lower():
            continue
        for ref in markdown_paths(text):
            if len(ref) > 8192:
                continue
            path = file_uri_path(ref, windows=isinstance(directory, PureWindowsPath),
                                 allow_unc=directory.drive.startswith('\\\\'))
            doc = available.get(path)
            if doc is None:
                continue
            refs = doc.setdefault('references', [])
            if len(refs) < 8 and ref not in refs:
                doc.setdefault('reference', ref)
                refs.append(ref)


def read_document(row, key, version):
    if isinstance(key, str) and key in _DOCUMENTS:
        try:
            with _directory(row) as (directory, fd):
                doc = _document(directory, fd, key, read=True)
                if doc['version'] == version:
                    return doc
        except (OSError, ValueError, RecursionError):
            pass
    raise ValueError(_INVALID)
