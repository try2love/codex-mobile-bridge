"""Short-lived, verified publisher files shared by authenticated mobile readers."""

import base64
import hashlib
import http.client
import json
import tempfile
import threading
import time
import urllib.error
import urllib.request
import zipfile
from functools import lru_cache
from pathlib import Path
from urllib.parse import urlsplit

from bridge.features.auth.tls import client_context
from bridge.resources import project_root

# One small reply at a time, including over the encrypted mobile relay.
CHUNK = 384 * 1024
_TTL = 15 * 60
_JOBS = {}
_LOCK = threading.Lock()


@lru_cache(maxsize=1)
def catalog():
    path = project_root() / 'mobile/shared/cloud/voice/catalog.json'
    return {key: value['sources'] for key, value in json.loads(path.read_text('utf-8')).items()}


def _allowed(url):
    parsed = urlsplit(url)
    host = parsed.hostname or ''
    if (parsed.scheme != 'https' or parsed.username is not None or parsed.port not in (None, 443)
            or parsed.fragment or '\\' in url or any(ord(c) < 32 for c in url)):
        return False
    return host in ('github.com', 'release-assets.githubusercontent.com', 'objects.githubusercontent.com')


class _Redirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        if not _allowed(newurl):
            return None
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def _copy(asset, output, progress, deadline):
    url = asset['url']
    if not _allowed(url):
        raise ValueError('语音包地址无效')
    # Never pass login, proxy-view or app headers on to the publisher.
    opener = urllib.request.build_opener(_Redirect(), urllib.request.HTTPSHandler(context=client_context()))
    digest = hashlib.sha256()
    size = remaining = asset['size']
    # Preserve already verified members and the current hash. Some CDNs
    # ignore Range. In that case consume the old prefix without appending it.
    for attempt in range(3):
        if time.monotonic() > deadline:
            raise TimeoutError
        start = size - remaining
        request = urllib.request.Request(url, headers={'Range': f'bytes={start}-'}) if start else url
        try:
            with opener.open(request, timeout=18) as response:
                skip = start if response.status == 200 else 0
                if response.status != 200 and not (start and response.status == 206 and
                        response.headers.get('Content-Range') == f'bytes {start}-{size - 1}/{size}'):
                    raise ValueError('语音包位置无效')
                expected = remaining + skip
                if int(response.headers.get('Content-Length', expected)) != expected:
                    raise ValueError('语音包大小无效')
                while part := response.read(min(256 * 1024, remaining + skip + 1)):
                    if time.monotonic() > deadline:
                        raise TimeoutError
                    if skip:
                        discard = min(skip, len(part))
                        part, skip = part[discard:], skip - discard
                        if not part:
                            continue
                    remaining -= len(part)
                    if remaining < 0:
                        raise ValueError('语音包下载失败')
                    digest.update(part)
                    output.write(part)
                    progress(len(part))
            if not remaining:
                break
        except urllib.error.HTTPError as exc:
            if exc.code not in (408, 429, 500, 502, 503, 504):
                raise
        except (http.client.HTTPException, ConnectionError, TimeoutError, urllib.error.URLError):
            if not remaining:
                raise
        if attempt < 2:
            time.sleep(.4 * (attempt + 1))
    if remaining or digest.hexdigest() != asset['sha256']:
        raise ValueError('语音包校验失败')


def _prepare(sources, target, progress):
    deadline = time.monotonic() + 900
    if len(sources) == 1:
        _copy(sources[0], target, progress, deadline)
    else:
        # The mobile reader validates each member of the stored publisher bundle.
        with zipfile.ZipFile(target, 'w') as archive:
            for asset in sources:
                name = asset['url'].rsplit('/', 1)[-1]
                with archive.open(zipfile.ZipInfo(name), 'w') as member:
                    _copy(asset, member, progress, deadline)
    target.flush()
    return target.tell()


class _Job:
    def __init__(self, sources):
        self.total = sum(asset['size'] for asset in sources)
        self.received = 0
        self.state = 'preparing'
        self.file = None
        self.used = time.monotonic()

    def progress(self, count):
        with _LOCK:
            self.received += count

    def run(self, key, sources):
        target = None
        try:
            # Keep a private handle, never a caller-selected file or persistent
            # model in the gateway's account data or backup directory.
            target = tempfile.TemporaryFile(dir=key[0])
            size = _prepare(sources, target, self.progress)
            with _LOCK:
                self.file, target = target, None
                self.state = 'ready'
                self.total = size
        except (OSError, ValueError, RuntimeError, http.client.HTTPException, zipfile.BadZipFile):
            with _LOCK:
                self.state = 'failed'
        finally:
            if target is not None:
                target.close()
            with _LOCK:
                if self.state == 'preparing':
                    self.state = 'failed'
                self.used = time.monotonic()
                self.expire_after(key, 30 if self.state == 'failed' else _TTL)

    def expire_after(self, key, seconds):
        def expire():
            with _LOCK:
                if _JOBS.get(key) is not self:
                    return
                left = self.used + _TTL - time.monotonic()
                if self.state == 'ready' and left > 0:
                    self.expire_after(key, left)
                    return
                del _JOBS[key]
                if self.file:
                    self.file.close()
        timer = threading.Timer(seconds, expire)
        timer.daemon = True
        timer.start()


def read(directory, body):
    base = body.get('base')
    offset = body.get('offset')
    retry = body.get('retry') is True and offset == 0
    fields = {'base', 'offset', 'retry'} if retry else {'base', 'offset'}
    if (set(body) != fields or not isinstance(base, str) or base not in catalog()
            or type(offset) is not int or offset < 0 or offset % CHUNK):
        raise ValueError('语音包请求无效')
    key = (Path(directory), base)
    with _LOCK:
        job = _JOBS.get(key)
        # A user retry may replace a cached failure, never another phone's download.
        if retry and job and job.state == 'failed':
            del _JOBS[key]
            job = None
        if job is None:
            if offset:
                raise ValueError('语音包传输已过期')
            if len(_JOBS) >= len(catalog()) or sum(j.state == 'preparing' for j in _JOBS.values()) >= 2:
                return {'state': 'busy'}
            sources = catalog()[base]
            job = _JOBS[key] = _Job(sources)
            threading.Thread(target=job.run, args=(key, sources), name='mobile-voice-pack', daemon=True).start()
        if job.state != 'ready':
            return {'state': job.state, 'downloaded': job.received, 'size': job.total}
        if offset >= job.total:
            raise ValueError('语音包位置无效')
        job.used = time.monotonic()
        job.file.seek(offset)
        data = job.file.read(CHUNK)
    return {'state': 'ready', 'offset': offset, 'size': job.total, 'data': base64.b64encode(data).decode('ascii')}
