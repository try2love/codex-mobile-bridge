"""Read public voice data without cloning repositories or running project code."""

import base64
import hashlib
import http.client
import io
import json
import re
import secrets
import struct
import threading
import time
import urllib.error
import urllib.request
import zipfile
from functools import lru_cache
from pathlib import Path, PurePosixPath
from urllib.parse import quote

from bridge.features.auth.tls import client_context
from .mobile_packs import CHUNK

_LIMIT = 4 * 1024 * 1024
_PROJECT = re.compile(r'https://github\.com/([a-zA-Z0-9_-]{1,100}/[a-zA-Z0-9_.-]{1,100})/?')
_TERM = re.compile(r'[\w ·，、.-]{1,48}')
_PRIVATE = re.compile(r'^(?:github_pat_|gh[pousr]_|sk-|eyJ)|[a-z0-9]{24,}', re.I)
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


def _repo(url):
    match = _PROJECT.fullmatch(url.strip()) if isinstance(url, str) else None
    repo = match[1].removesuffix('.git') if match else ''
    return repo if repo.partition('/')[2].strip('.') else ''


def _search(term):
    # Search only on explicit request. Never use a local GitHub login or
    # forward repository URLs, API parameters or text from the conversation.
    if not isinstance(term, str) or not _TERM.fullmatch(term) or _PRIVATE.search(term) or not any(
            c.isalnum() for c in term):
        return {'state': 'invalid'}
    query = term.strip()
    if 'tts' not in query.lower().split():
        query += ' TTS'
    result = json.loads(_get(f'https://api.github.com/search/repositories?q={quote(query)}&per_page=5', 256 * 1024))
    repos = []
    for item in result['items'][:5]:
        name = _object(item).get('full_name')
        if isinstance(name, str) and _repo('https://github.com/' + name) == name and name and name not in repos:
            repos.append(name)
    return dict(state='results', repos=repos, partial=bool(result.get('incomplete_results')))


def _duration(data):
    # Check a public recording before offering its much larger base download.
    # The native reader independently validates the samples before import.
    if len(data) < 44 or data[:4] != b'RIFF' or data[8:12] != b'WAVE' or (
            int.from_bytes(data[4:8], 'little') + 8 != len(data)):
        raise ValueError('录音格式无效')
    pos, stride, length, speed = 12, 0, 0, 0
    while pos + 8 <= len(data):
        tag, size = struct.unpack_from('<4sI', data, pos)
        pos += 8
        if pos + size > len(data):
            raise ValueError('录音不完整')
        if tag == b'fmt ' and size >= 16 and not stride:
            kind, channels, rate, speed, stride, bits = struct.unpack_from('<HHIIHH', data, pos)
            if kind == 0xfffe and size >= 40:
                if data[pos+26:pos+40] != bytes.fromhex('000000001000800000aa00389b71'):
                    raise ValueError('录音格式无效')
                kind = int.from_bytes(data[pos+24:pos+26], 'little')
            if not (channels in (1, 2) and 16000 <= rate <= 48000 and stride * rate == speed
                    and stride * 8 == channels * bits and
                    (kind == 1 and bits in (16, 24, 32) or kind == 3 and bits == 32)):
                raise ValueError('录音格式无效')
        elif tag == b'data' and not length:
            length = size
        elif tag in (b'fmt ', b'data'):
            raise ValueError('录音格式无效')
        pos += size + size % 2
    if pos != len(data) or not stride or length % stride or not 2 * speed <= length <= 10 * speed:
        raise ValueError('请使用 2 到 10 秒的录音')
    return round(length / speed, 2)


class Project:
    def __init__(self, repo, seed=None):
        self.repo = repo
        self.pinned = seed is not None
        self.items = []
        self.refs = []
        self.seen = set()
        self.created = time.monotonic()
        self.last = None
        self.lock = threading.Lock()
        self.recipe = None
        self.captions = None
        if seed:
            self._pinned(seed)
            return
        tree = json.loads(_get(f'https://api.github.com/repos/{repo}/git/trees/HEAD?recursive=1', _LIMIT))
        self.revision = tree.get('sha', '')
        if not re.fullmatch('[a-f0-9]{40}', self.revision) or tree.get('truncated'):
            raise ValueError('无法读取完整的音色目录')
        self.weights = any(e.get('type') == 'blob' and e['path'].lower().endswith(
            ('.pth', '.ckpt', '.index', '.onnx', '.safetensors')) for e in tree['tree'])
        self.files = {e['path']: e for e in tree['tree'] if e.get('type') == 'blob'
                      and e.get('mode') in ('100644', '100755') and 0 < e.get('size', 0) < _LIMIT - 4096
                      and len(e['path']) <= 512 and not set(e['path'].split('/')) & {'', '.', '..'}
                      and '\\' not in e['path'] and e['path'].isprintable()}
        self._discover()
        keep = {path for audio, _, text, _ in self.refs for path in (audio, text) if path}
        if self.items:
            self.files = {path: self.files[path] for path in keep}

    def _pinned(self, seed):
        # A small, local index only. Fetch neither audio nor transcript on list.
        self.revision = seed['revision']
        self.files = {}
        if seed.get('recipe'):
            self.recipe, size, digest = seed['recipe']
            self.files[self.recipe] = dict(size=size, sha256=digest)
        for voice in seed['voices']:
            for i, (name, path, size, digest, *text) in enumerate(voice['items']):
                self.files[path] = dict(size=size, sha256=digest)
                caption = ''
                if text:
                    caption = str(PurePosixPath(path).with_suffix('.txt'))
                    self.files[caption] = dict(size=text[0], sha256=text[1])
                self._add(path, voice['name'], name, text_path=caption, digest=digest, primary=not i)
                self.items[-1].update(tone=voice['tone'], keywords=voice['keywords'])

    def unmatched(self):
        folders = {}
        for path in self.files:
            file = PurePosixPath(path)
            if file.suffix.lower() in ('.txt', '.wav'):
                folders.setdefault(file.parent, []).append(file.suffix.lower())
        if any(sorted(kinds) == ['.txt', '.wav'] for kinds in folders.values()):
            return 'unpaired'
        if any('.wav' in kinds for kinds in folders.values()):
            return 'audio'
        return 'weights' if self.weights else 'empty'

    def _blob(self, path, limit):
        file = self.files[path]
        if file['size'] > limit:
            raise ValueError('音色文件过大')
        data = _get(f'https://raw.githubusercontent.com/{self.repo}/{self.revision}/{quote(path)}', file['size'])
        # A Git blob ID covers the length and all bytes at the selected revision.
        if 'sha256' in file:
            matches = hashlib.sha256(data).hexdigest() == file['sha256']
        else:
            matches = hashlib.sha1(f'blob {len(data)}\0'.encode() + data, usedforsecurity=False).hexdigest() == file['sha']
        if len(data) != file['size'] or not matches:
            raise ValueError('音色文件与目录不符')
        return data

    def _add(self, path, group, name, words='', text_path='', digest='', primary=False):
        if not name or path not in self.files or not path.lower().endswith('.wav') or len(self.items) >= 128:
            return
        file = self.files[path]
        key = (file.get('sha', digest), words or self.files.get(text_path, {}).get('sha'))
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
        if self.recipe:
            if self.captions is None:
                recipes = json.loads(self._blob(self.recipe, 512 * 1024))['recipes']
                self.captions = {(e['ref_audio'], e['ref_sha256']): _label(e['ref_text'], 180)
                                 for styles in recipes.values() for e in styles.values()}
            words = self.captions[path, digest]
        data = self._blob(path, _LIMIT)
        sha = hashlib.sha256(data).hexdigest()
        if (digest and sha != digest) or data[:4] != b'RIFF' or data[8:12] != b'WAVE':
            raise ValueError('参考录音校验失败')
        if text_path:
            words = _label(self._blob(text_path, 4096).decode('utf-8-sig'), 180)
        if not words or not any(c.isalnum() for c in words):
            raise ValueError('参考录音缺少对应文字')
        item = self.items[index]
        name = ' · '.join(filter(None, (item['group'], item['name'])))[:48]
        meta = dict(format='cmb-voice/1', name=name, file='reference.wav', sha256=sha, transcript=words)
        output = io.BytesIO()
        with zipfile.ZipFile(output, 'w') as archive:
            # Identical bytes when another selection evicts the cached clip mid-transfer.
            archive.writestr(zipfile.ZipInfo('voice.json'), json.dumps(meta, ensure_ascii=False).encode())
            archive.writestr(zipfile.ZipInfo('reference.wav'), data)
        return index, output.getvalue(), data, words

    def part(self, index, offset, sample):
        if type(index) is not int or not 0 <= index < len(self.items) or type(offset) is not int or (
                offset < 0 or offset % CHUNK or offset >= _LIMIT or sample is not None and type(sample) is not bool):
            raise ValueError('音色选择无效')
        with self.lock:
            if not self.last or self.last[0] != index:
                self.last = self._prepare(index)
            if sample is None:
                try:
                    seconds = _duration(self.last[2])
                except ValueError:
                    return {'state': 'wave'}
                return dict(state='checked', seconds=seconds, words=self.last[3], bytes=len(self.last[1]))
            data = self.last[2 if sample else 1]
        if offset >= len(data):
            raise ValueError('音色位置无效')
        return dict(state='ready', offset=offset, size=len(data),
                    data=base64.b64encode(data[offset:offset + CHUNK]).decode('ascii'))


@lru_cache(maxsize=1)
def _directory():
    return json.loads(Path(__file__).with_name('references.json').read_text('utf-8'))


def _list(project, seed=None):
    with _LOCK:
        for ticket, cached in _LISTS.items():
            if (project.repo, project.revision, project.pinned) == (cached.repo, cached.revision, cached.pinned):
                project = cached
                break
        else:
            ticket = secrets.token_hex(16)
            if len(_LISTS) >= 12:
                del _LISTS[min(_LISTS, key=lambda key: (_LISTS[key].pinned, _LISTS[key].created))]
            _LISTS[ticket] = project
        project.created = time.monotonic()
    result = dict(state='listed', ticket=ticket, items=project.items, repo=project.repo, revision=project.revision)
    if seed:
        result.update(terms=seed['terms'], license=seed['license'])
    return result


def _read(body):
    if not isinstance(body, dict):
        return {'state': 'invalid'}
    if set(body) == {'search'}:
        return _search(body['search'])
    # The web page can select only a listed pair. Raw paths and download URLs
    # are never accepted. Drop old catalogs and keep at most one clip per list.
    now = time.monotonic()
    with _LOCK:
        for token, project in list(_LISTS.items()):
            if now - project.created > 1800:
                del _LISTS[token]
        project = _LISTS.get(body['ticket']) if isinstance(body.get('ticket'), str) else None
    if set(body) == {'catalog'} and body['catalog'] is True:
        return dict(state='directory', projects=[_list(Project(seed['repo'], seed), seed) for seed in _directory()])
    if project:
        if set(body) == {'ticket', 'check'}:
            return project.part(body['check'], 0, None)
        if set(body) == {'ticket', 'id', 'offset', 'sample'} and type(body['sample']) is bool:
            return project.part(body['id'], body['offset'], body['sample'])
        return {'state': 'invalid'}
    if set(body) != {'url'} or not isinstance(body['url'], str):
        return {'state': 'expired'}
    repo = _repo(body['url'])
    if not repo:
        return {'state': 'invalid'}
    project = Project(repo)
    if not project.items:
        return dict(state='empty', reason=project.unmatched(), revision=project.revision, repo=repo)
    return _list(project)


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
