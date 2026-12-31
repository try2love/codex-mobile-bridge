import base64
import hashlib
import io
import json
import unittest
import zipfile
from unittest.mock import patch
from urllib.parse import unquote

from bridge.features.voice import sources
from relay.protocol import validate


class Sources(unittest.TestCase):
    def setUp(self):
        self.files = {
            'samples/One.wav': b'RIFF1234WAVEa',
            'demo/中文.txt': '中文测试'.encode(),
            'demo/中文.wav': b'RIFF1234WAVE' + bytes(sources.CHUNK),
            'samples/no-text.wav': b'RIFF1234WAVEb',
            'samples/../escape.wav': b'no',
            'samples/../escape.txt': b'no',
            'setup.py': b'never read',
        }
        entry = dict(label='轻柔', ref_audio='samples/One.wav', ref_text='新的一天',
                     ref_sha256=hashlib.sha256(self.files['samples/One.wav']).hexdigest())
        self.files['data/characters.json'] = json.dumps({'example': {'name': 'Sample'}}).encode()
        self.files['data/recipes.json'] = json.dumps({'recipes': {'example': {'one': entry, 'two': entry}}}).encode()
        self.requested = []
        self.url = {'url': 'https://github.com/example/test.git'}
        hook = patch.object(sources, '_get', self.fetch)
        hook.start()
        self.addCleanup(hook.stop)
        self.addCleanup(sources._LISTS.clear)

    def fetch(self, url, limit):
        revision = '2' * 40
        if url == 'https://api.github.com/repos/example/test/git/trees/HEAD?recursive=1':
            def blob(k, v):
                sha = hashlib.sha1(f'blob {len(v)}\0'.encode() + v, usedforsecurity=False).hexdigest()
                return dict(type='blob', mode='100644', path=k, size=len(v), sha=sha)
            return json.dumps(dict(sha=revision, tree=[blob(k, v) for k, v in self.files.items()])).encode()
        prefix = f'https://raw.githubusercontent.com/example/test/{revision}/'
        self.assertTrue(url.startswith(prefix))
        path = unquote(url[len(prefix):])
        self.requested.append(path)
        self.assertLessEqual(len(self.files[path]), limit)
        return self.files[path]

    def test_only_selected_pairs_and_no_scripts(self):
        result = sources.read(self.url)
        self.assertEqual([i['name'] for i in result['items']], ['轻柔', '中文'])
        self.assertEqual(self.requested, ['data/recipes.json', 'data/characters.json'])
        for index, label in enumerate(['Sample · 轻柔', '中文']):
            contents = []
            for sample in (False, True):
                data = bytearray()
                while True:
                    r = sources.read(dict(ticket=result['ticket'], id=index, offset=len(data), sample=sample))
                    data.extend(base64.b64decode(r['data']))
                    if len(data) == r['size']:
                        break
                contents.append(data)
            with zipfile.ZipFile(io.BytesIO(contents[0])) as z:
                self.assertEqual(json.loads(z.read('voice.json'))['name'], label)
                self.assertEqual(z.read('reference.wav'), contents[1])
        self.assertNotIn('setup.py', self.requested)

    def test_reject_unknown_sources_and_unbounded_requests(self):
        path = '/api/mobile/voice-source'
        validate('POST', path, 100)
        for args in [('GET', path, 0), ('POST', path + '?url', 23), ('POST', path, 1025)]:
            with self.assertRaises(PermissionError):
                validate(*args)
        for url in ['https://github.com@localhost/a/b', 'https://github.com/../x',
                    'https://github.com/x/..', 'file:///a', 'https://github.com/x/a?b=c',
                    'http://github.com/a/b', 'https://github.com:8080/a/b', 'https://evil.github.com/a/b']:
            self.assertEqual(sources.read(dict(url=url))['state'], 'invalid')
        self.assertFalse(self.requested)
        ticket = sources.read(self.url)['ticket']
        self.files['samples/One.wav'] = b'RIFF1234WAVEb'
        for i, pos in [(0, 0), (-1, 0), (1, 56), (2, 0)]:
            self.assertEqual(sources.read(dict(ticket=ticket, id=i, offset=pos, sample=False))['state'], 'failed')
        sources._LISTS.clear()
        self.assertEqual(sources.read(dict(ticket=ticket, id=1, offset=0, sample=False))['state'], 'expired')
