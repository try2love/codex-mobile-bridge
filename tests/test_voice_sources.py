import base64
import hashlib
import io
import json
import unittest
import wave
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

    def test_offline_directory_pins_pairs_and_reuses_tickets(self):
        with patch.object(sources, '_get', side_effect=AssertionError('network')):
            projects = sources.read({'catalog': True})['projects']
            self.assertEqual(projects, sources.read({'catalog': True})['projects'])
        self.assertGreaterEqual(len(projects), 2)
        for p in projects:
            self.assertRegex(p['revision'], r'^[a-f0-9]{40}$')
            self.assertTrue(p['terms'] and p['license'])
            self.assertGreater(len(p['items']), 0)
            catalog = sources._LISTS[p['ticket']]
            self.assertTrue(catalog.pinned)
            self.assertEqual(len(catalog.refs), len(catalog.seen))
            for path, meta in catalog.files.items():
                self.assertRegex(meta['sha256'], r'^[a-f0-9]{64}$')
                self.assertNotIn('..', path.split('/'))
                self.assertLess(meta['size'], sources._LIMIT)
            for item in p['items']:
                self.assertFalse({'words', 'data', 'path'} & item.keys())
        p = next(p for p in projects if not sources._LISTS[p['ticket']].recipe)
        size = p['items'][0]['bytes']
        with patch.object(sources, '_get', return_value=bytes(size)):
            self.assertEqual(sources.read({'ticket': p['ticket'], 'check': 0})['state'], 'failed')

    def test_query_is_explicit_bounded_and_never_follows_result_urls(self):
        for term in ['https://localhost', 'hello@example.com', 'x?token', 'sk-test', 'A'*26,
                     'github_pat_test', 'a\nb', ' ', 't'*49, 7, []]:
            self.assertEqual(sources.read({'search': term})['state'], 'invalid')
        result = {'items': [{'full_name': x} for x in ('aa/aa', 'aa/aa', '../abc', 'bad/b?c', 'b/c', 'd/e')],
                  'incomplete_results': True}
        with patch.object(sources, '_get', return_value=json.dumps(result).encode()) as get:
            self.assertEqual(sources.read({'search': '明月'}), dict(state='results', repos=['aa/aa','b/c'], partial=True))
            self.assertEqual(get.call_count, 1)
            self.assertEqual(unquote(get.call_args.args[0]), 'https://api.github.com/search/repositories?q=明月 TTS&per_page=5')

    def test_different_stems_and_weights_never_offer_installation(self):
        self.files = {'a.wav': b'sample', 'prompt.txt': b'candidate', 'model.pth': b'weights'}
        for reason, path in [('unpaired','prompt.txt'), ('audio','a.wav'), ('weights','model.pth')]:
            r = sources.read(self.url)
            self.assertEqual((r['state'],r['reason']), ('empty',reason))
            self.assertNotIn('ticket', r)
            del self.files[path]
        self.assertFalse(self.requested)

    def test_check_one_pair_before_downloading_model(self):
        def recording(seconds):
            raw = io.BytesIO()
            with wave.open(raw,'wb') as clip:
                clip.setparams((1,2,24000,0,'NONE','not compressed'))
                clip.writeframes(b'\x10\x20' * 24000 * seconds)
            return raw.getvalue()
        self.files = {'voice.wav': recording(5), 'voice.txt': '样本'.encode(),
                      'long.wav': recording(11), 'long.txt': b'long'}
        ticket = sources.read(self.url)['ticket']
        self.assertFalse(self.requested)
        info = sources.read({'ticket':ticket,'check':0})
        self.assertEqual((info['state'], info['seconds'], info['words']), ('checked',5,'样本'))
        self.assertEqual(self.requested, ['voice.wav','voice.txt'])
        chunk = sources.read(dict(ticket=ticket,id=0,sample=False,offset=0))
        self.assertEqual(chunk['size'],info['bytes'])
        self.assertEqual(sources.read({'ticket':ticket,'check':1})['state'],'wave')
        self.assertEqual(sources.read({'ticket':ticket,'check':False})['state'],'failed')
        self.assertEqual(sources.read(dict(ticket=ticket,id=1,sample=None,offset=0))['state'],'invalid')
        sources._LISTS[ticket].created -= 2000
        self.assertEqual(sources.read({'ticket':ticket,'check':1})['state'],'expired')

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
