"""Read public voice data without cloning repositories or running project code."""

import base64
import hashlib
import http.client
import io
import json
import re
import secrets
import threading
import time
import urllib.error
import urllib.request
import zipfile
from pathlib import PurePosixPath
from urllib.parse import quote

from bridge.features.auth.tls import client_context
from .mobile_packs import CHUNK

_LIMIT = 4 * 1024 * 1024
_PROJECT = re.compile(r'https://github\.com/([a-zA-Z0-9_-]{1,100}/[a-zA-Z0-9_.-]{1,100})/?')
_LOCK = threading.Lock()
_DOWNLOADS = threading.BoundedSemaphore(3)
_LISTS = {}


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def _get(url, limit):
    opener = urllib.request.build_opener(_NoRedirect(), urllib.request.HTTPSHandler(context=client_context()))
    with opener.open(url, timeout=14) as response:
        data = response.read(limit + 1)
        if response.status != 200 or not 0 < len(data) <= limit:
            raise ValueError('音色文件大小无效')
        return data


def _label(value, limit=48):
    if not isinstance(value, str):
        return ''
    value = ' '.join(value.split())
    return value if len(value) <= limit and value.isprintable() else ''


def _object(value):
    return value if isinstance(value, dict) else {}


class Project:
    def __init__(self, repo):
        self.repo = repo
        tree = json.loads(_get(f'https://api.github.com/repos/{repo}/git/trees/HEAD?recursive=1', _LIMIT))
        self.revision = tree.get('sha', '')
        if not re.fullmatch('[a-f0-9]{40}', self.revision) or tree.get('truncated'):
            raise ValueError('无法读取完整的音色目录')
        self.files = {e['path']: e for e in tree['tree'] if e.get('type') == 'blob'
                      and e.get('mode') in ('100644', '100755') and 0 < e.get('size', 0) < _LIMIT - 4096
                      and len(e['path']) <= 512 and not set(e['path'].split('/')) & {'', '.', '..'}
                      and '\\' not in e['path'] and e['path'].isprintable()}
        self.items = []
        self.refs = []
        self.seen = set()
        self._discover()
        self.created = time.monotonic()
        self.last = None
        self.lock = threading.Lock()

    def _blob(self, path, limit):
        file = self.files[path]
        if file['size'] > limit:
            raise ValueError('音色文件过大')
        data = _get(f'https://raw.githubusercontent.com/{self.repo}/{self.revision}/{quote(path)}', file['size'])
        # A Git blob ID covers the length and all bytes at the selected revision.
        if (len(data) != file['size'] or
                hashlib.sha1(f'blob {len(data)}\0'.encode() + data, usedforsecurity=False).hexdigest() != file['sha']):
            raise ValueError('音色文件与目录不符')
        return data

    def _add(self, path, group, name, words='', text_path='', digest='', primary=False):
        if not name or path not in self.files or not path.lower().endswith('.wav') or len(self.items) >= 128:
            return
        file = self.files[path]
        key = (file['sha'], words or self.files[text_path]['sha'])
        if key in self.seen:
            return
        self.seen.add(key)
        self.items.append(dict(id=len(self.items), group=group, name=name, bytes=file['size'], primary=primary))
        self.refs.append((path, words, text_path, digest))

    def _discover(self):
        # Two common layouts: a character/style recipe, or adjacent WAV and TXT files.
        recipe = next((p for p in self.files if PurePosixPath(p).name == 'recipes.json'), None)
        if recipe:
            config = _object(json.loads(self._blob(recipe, 512 * 1024)))
            names = str(PurePosixPath(recipe).with_name('characters.json'))
            roles = _object(json.loads(self._blob(names, 128 * 1024))) if names in self.files else {}
            for role, styles in _object(config.get('recipes')).items():
                meta = _object(roles.get(role))
                group = _label(meta.get('display_name')) or _label(meta.get('name')) or _label(role)
                for key, entry in _object(styles).items():
                    entry = _object(entry)
                    path = entry.get('ref_audio')
                    words = _label(entry.get('ref_text'), 180)
                    if isinstance(path, str) and words and group:
                        self._add(path, group, _label(entry.get('label')) or _label(key), words=words,
                                  digest=entry.get('ref_sha256', ''), primary=key == meta.get('default_mood')
                                  or entry.get('recommended') is True)
        for path in self.files:
            stem, ext = path.rsplit('.', 1) if '.' in path else ('', '')
            if ext.lower() == 'wav' and stem + '.txt' in self.files and self.files[stem + '.txt']['size'] <= 4096:
                self._add(path, '', _label(PurePosixPath(stem).name), text_path=stem + '.txt')

    def _prepare(self, index):
        path, words, text_path, digest = self.refs[index]
        data = self._blob(path, _LIMIT)
        sha = hashlib.sha256(data).hexdigest()
        if (digest and sha != digest) or data[:4] != b'RIFF' or data[8:12] != b'WAVE':
            raise ValueError('参考录音校验失败')
        if text_path:
            words = _label(self._blob(text_path, 4096).decode('utf-8-sig'), 180)
        if not words:
            raise ValueError('参考录音缺少对应文字')
        item = self.items[index]
        name = ' · '.join(filter(None, (item['group'], item['name'])))[:48]
        meta = dict(format='cmb-voice/1', name=name, file='reference.wav', sha256=sha, transcript=words)
        output = io.BytesIO()
        with zipfile.ZipFile(output, 'w') as archive:
            archive.writestr('voice.json', json.dumps(meta, ensure_ascii=False).encode())
            archive.writestr('reference.wav', data)
        return index, output.getvalue(), data

    def part(self, index, offset, sample):
        if type(index) is not int or not 0 <= index < len(self.items) or type(offset) is not int or (
                offset < 0 or offset % CHUNK or offset >= _LIMIT or type(sample) is not bool):
            raise ValueError('音色选择无效')
        with self.lock:
            if not self.last or self.last[0] != index:
                self.last = self._prepare(index)
            data = self.last[2 if sample else 1]
        if offset >= len(data):
            raise ValueError('音色位置无效')
        return dict(state='ready', offset=offset, size=len(data),
                    data=base64.b64encode(data[offset:offset + CHUNK]).decode('ascii'))


def _read(body):
    # The web page can select only a listed pair. Raw paths and download URLs
    # are never accepted. Drop old catalogs and keep at most one clip per list.
    now = time.monotonic()
    with _LOCK:
        for token, project in list(_LISTS.items()):
            if now - project.created > 1800:
                del _LISTS[token]
        if set(body) == {'ticket', 'id', 'offset', 'sample'} and isinstance(body['ticket'], str):
            project = _LISTS.get(body['ticket'])
        else:
            project = None
    if project:
        return project.part(body['id'], body['offset'], body['sample'])
    if set(body) != {'url'} or not isinstance(body['url'], str):
        return {'state': 'expired'}
    match = _PROJECT.fullmatch(body['url'].strip())
    repo = match[1].removesuffix('.git') if match else ''
    if not repo or repo.partition('/')[2].strip('.') == '':
        return {'state': 'invalid'}
    project = Project(repo)
    if not project.items:
        return {'state': 'empty'}
    ticket = secrets.token_hex(16)
    with _LOCK:
        if len(_LISTS) >= 8:
            del _LISTS[next(iter(_LISTS))]
        _LISTS[ticket] = project
    return dict(state='listed', ticket=ticket, items=project.items, repo=repo, revision=project.revision)


def read(body):
    if not _DOWNLOADS.acquire(blocking=False):
        return {'state': 'busy'}
    try:
        return _read(body)
    except urllib.error.HTTPError as error:
        return {'state': {403: 'limited', 429: 'limited', 404: 'missing'}.get(error.code, 'failed')}
    except (OSError, ValueError, RuntimeError, http.client.HTTPException, KeyError, TypeError, AttributeError):
        return {'state': 'failed'}
    finally:
        _DOWNLOADS.release()
