import base64
import hashlib
import io
import tempfile
import threading
import time
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

from bridge.features.voice import mobile_packs as packs
from relay.protocol import validate


def source(name, data):
    return dict(url='https://github.com/releases/' + name, size=len(data), sha256=hashlib.sha256(data).hexdigest())


class Response(io.BytesIO):
    status = 200
    headers = {}


class MobilePacks(unittest.TestCase):
    def test_only_small_pinned_requests_cross_the_relay(self):
        path = '/api/mobile/voice-pack'
        validate('POST', path, 46)
        for args in [('POST',path,129), ('POST',path,0), ('GET',path,0), ('POST',path+'?url',10),
                     ('POST','/api/voice',10), ('POST',path+'/file',10)]:
            with self.assertRaises(PermissionError):
                validate(*args)

    def test_redirects_stay_with_the_publisher(self):
        for base, sources in packs.catalog().items():
            for asset in sources:
                self.assertTrue(packs._allowed(asset['url']))
        for url in ['http://github.com', 'https://github.com.evil.invalid/', 'https://github.com@evil.org',
                    'https://github.com:1234', 'https://user@github.com/', 'https://127.0.0.1/']:
            self.assertFalse(packs._allowed(url))
        self.assertTrue(packs._allowed('https://release-assets.githubusercontent.com/download'))

    def test_interrupted_asset_resumes_from_the_verified_prefix_or_skips_a_repeated_prefix(self):
        original = source('voice', b'123456')
        for mode in ['partial', 'full', 'wrong-offset', 'wrong-content']:
            seen = []
            def fetch(request, timeout):
                if isinstance(request, str):
                    return Response(b'1234')
                seen.append(request.get_header('Range'))
                if mode == 'full':
                    return Response(b'123456')
                reply = Response(b'56' if mode != 'wrong-content' else b'66')
                reply.status = 206
                reply.headers = {'Content-Range': 'bytes 4-5/6' if mode != 'wrong-offset' else 'bytes 3-4/6'}
                return reply
            with patch.object(packs.urllib.request, 'build_opener') as build, patch.object(packs.time, 'sleep'):
                build.return_value.open.side_effect = fetch
                dest, progress = io.BytesIO(), []
                if mode.startswith('wrong'):
                    with self.assertRaises(ValueError):
                        packs._prepare([original], dest, progress.append)
                else:
                    self.assertEqual(packs._prepare([original], dest, progress.append), 6)
                    self.assertEqual(dest.getvalue(), b'123456')
                    self.assertEqual(sum(progress), 6)
                self.assertEqual(seen,['bytes=4-'])

    def test_merged_archive_contains_only_verified_original_files(self):
        files = {'one.tar.bz2': b'archive', 'two.onnx': b'vocoder', 'three.txt': b'dictionary'}
        rows = [source(*entry) for entry in files.items()]
        def retrieve(url, timeout):
            return Response(files[getattr(url, 'full_url', url).rsplit('/', 1)[1]])
        with patch.object(packs.urllib.request, 'build_opener') as build:
            build.return_value.open.side_effect = retrieve
            output = io.BytesIO()
            self.assertLessEqual(packs._prepare(rows, output, lambda _: None), 4096 + sum(map(len, files.values())))
            with zipfile.ZipFile(output) as archive:
                self.assertEqual({name: archive.read(name) for name in archive.namelist()}, files)
                for member in archive.infolist():
                    self.assertEqual(member.compress_type, zipfile.ZIP_STORED)
            for bad in [b'archivf', b'archive!', b'arc']:
                files['one.tar.bz2'] = bad
                with self.assertRaises(ValueError):
                    packs._prepare(rows, io.BytesIO(), lambda _: None)

    def test_explicit_retry_only_replaces_a_cached_failure_at_the_start(self):
        with tempfile.TemporaryDirectory() as root, patch.object(packs, '_JOBS', {}), \
                patch.object(packs, 'catalog', return_value={'reader': [source('test', b'abc')]}), \
                patch.object(packs.threading.Thread, 'start') as start:
            body = dict(base='reader', offset=0)
            packs.read(root, body)
            job = packs._JOBS[Path(root), 'reader']
            job.state = 'failed'
            for invalid in (dict(body, retry=1), dict(body, retry=True, offset=packs.CHUNK)):
                with self.assertRaises(ValueError):
                    packs.read(root, invalid)
            self.assertEqual(packs.read(root, body)['state'], 'failed')
            self.assertEqual(packs.read(root, dict(body, retry=True))['state'], 'preparing')
            self.assertEqual(packs.read(root, dict(body, retry=True))['state'], 'preparing')
            self.assertEqual(start.call_count, 2)
            self.assertIsNot(job, packs._JOBS[Path(root), 'reader'])

    def test_cache_coalesces_streams_expires_and_does_not_serve_partial_data(self):
        body = dict(base='reader', offset=0)
        contents = b'1' * packs.CHUNK + b'234'
        ready = threading.Event()
        def fetch(url, timeout):
            ready.wait(2)
            return Response(contents)
        with tempfile.TemporaryDirectory() as root, patch.object(packs, 'catalog', return_value={
                'reader':[source('reader', contents)]}), patch.object(packs.urllib.request, 'build_opener') as build, \
                patch.object(packs, '_TTL', .25):
            build.return_value.open.side_effect = fetch
            def read(offset=0):
                return packs.read(root, dict(body, offset=offset))
            self.assertEqual(read()['state'], 'preparing')
            self.assertNotIn('data', read())
            ready.set()
            deadline = time.monotonic() + 3
            while read()['state'] == 'preparing' and time.monotonic() < deadline:
                time.sleep(.02)
            self.assertEqual(base64.b64decode(read()['data']), contents[:packs.CHUNK])
            self.assertEqual(base64.b64decode(read(packs.CHUNK)['data']), b'234')
            with self.assertRaises(ValueError):
                read(2 * packs.CHUNK)
            self.assertEqual(build.return_value.open.call_count, 1)
            while (Path(root), 'reader') in packs._JOBS and time.monotonic() < deadline:
                time.sleep(.03)
            with self.assertRaises(ValueError):
                read(packs.CHUNK)
            self.assertEqual(list(Path(root).iterdir()), [])
