import base64
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import unittest
import tempfile
from unittest.mock import patch
from urllib.error import HTTPError, URLError

spec = importlib.util.spec_from_file_location('linux_bundle_fixture', Path(__file__).resolve().parents[1]/'scripts/bundle-cloudflared.py')
bundle = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bundle)


class LinuxBuildDownloadTests(unittest.TestCase):
    def test_windows_and_linux_keep_using_the_locked_binary_without_a_compiler(self):
        for system, name in (('win32', 'cloudflared-windows-amd64.exe'), ('linux', 'cloudflared-linux-amd64')):
            with self.subTest(platform=system), tempfile.TemporaryDirectory(dir=bundle.ROOT/'.tmp') as temporary:
                root = Path(temporary)
                (root/'scripts').mkdir()
                data = b'locked binary fixture'
                lock = {'version': '2026.9.3', 'assets': {name: hashlib.sha256(data).hexdigest()}}
                (root/'scripts/cloudflared-lock.json').write_text(json.dumps(lock))
                with patch.object(bundle, 'ROOT', root), patch.object(bundle.sys, 'platform', system), \
                        patch.object(bundle.platform, 'machine', return_value='x86_64'), \
                        patch.object(bundle, 'urlopen', return_value=io.BytesIO(data)), \
                        patch.object(bundle, 'license_data', return_value=b'license'):
                    executable = bundle.bundle()
                self.assertEqual(executable.read_bytes(), data)
                self.assertEqual(json.loads((executable.parent/'version.json').read_text())['sha256'], lock['assets'][name])

    def test_linux_timeout_uses_same_upstream_tag(self):
        item = {'name': 'LICENSE', 'encoding': 'base64', 'content': base64.b64encode(b'upstream license').decode()+'\n'}
        with patch.object(bundle.sys, 'platform', 'linux'), patch.object(bundle, 'urlopen', side_effect=[
                URLError('TLS timeout'), io.BytesIO(json.dumps(item).encode())]) as opened:
            self.assertEqual(bundle.license_data('2026.9.3', 'LICENSE'), b'upstream license')
            self.assertEqual(opened.call_args.args[0].full_url,
                'https://api.github.com/repos/cloudflare/cloudflared/contents/LICENSE?ref=2026.9.3')

    def test_other_platforms_do_not_use_linux_fallback(self):
        for platform in ('darwin', 'win32'):
            with patch.object(bundle.sys, 'platform', platform), patch.object(bundle, 'urlopen', side_effect=URLError('timeout')) as opened:
                with self.assertRaises(URLError): bundle.license_data('2026.9.3', 'LICENSE')
                self.assertEqual(opened.call_count, 1)

    def test_missing_notice_and_invalid_response_are_not_silently_replaced(self):
        with patch.object(bundle.sys, 'platform', 'linux'):
            with patch.object(bundle, 'urlopen', side_effect=HTTPError('https://fixture', 404, 'missing', {}, None)) as opened:
                with self.assertRaises(HTTPError): bundle.license_data('2026.9.3', 'NOTICE')
                self.assertEqual(opened.call_count, 1)
            for item in ({'name': 'wrong'}, {'name':'LICENSE','encoding':'base64','content':'invalid!'}):
                with patch.object(bundle, 'urlopen', side_effect=[URLError('timeout'), io.BytesIO(json.dumps(item).encode())]):
                    with self.assertRaises(ValueError): bundle.license_data('2026.9.3', 'LICENSE')
