import base64
import os
from pathlib import Path
import tempfile
import unittest

from bridge.features.workspace.workspace import operate

ROOT = Path(__file__).resolve().parents[1]


class HostFileNavigationTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=ROOT/'.tmp')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()
        self.project = self.root/'project'; self.project.mkdir()
        self.other = self.root/'other'; self.other.mkdir()
        (self.other/'报告.txt').write_text('host read', encoding='utf-8')
        self.history = self.root/'records'; self.history.mkdir()

    def read(self, action, path='', **params):
        return operate(str(self.project), action, {'scope': 'host', 'path': path, **params})

    def test_start_at_project_then_browse_and_preview_outside_it(self):
        start = self.read('list')
        self.assertEqual(start['path'], self.project.as_posix())
        self.assertEqual(start['project'], self.project.as_posix())
        self.assertEqual(start['projectPath'], '')
        self.assertEqual(start['parentPath'], self.root.as_posix())
        rows = self.read('list', self.other.as_posix())
        path = (self.other/'报告.txt').as_posix()
        self.assertEqual(rows['entries'][0]['path'], path)
        self.assertIsNone(rows['entries'][0]['projectPath'])
        self.assertEqual(self.read('preview', path)['text'], 'host read')
        info = self.read('info', path)
        self.assertEqual(info['absolutePath'], path)
        self.assertIsNone(info['projectPath'])
        with self.read('download-stream', path, range_header='bytes=0-3') as (meta, stream):
            self.assertEqual(meta['status'], 206)
            self.assertEqual(stream.read(), b'host')

    def test_conditional_directory_revalidates_later_pages_filters_and_access(self):
        for index in range(210):
            (self.project / f'file-{index:03d}').write_text('row')
        path = self.project.as_posix()
        legacy = self.read('list')
        self.assertNotIn('viewVersion', legacy)
        first = self.read('list', view='1')
        tag = first.pop('viewVersion')
        self.assertEqual(first, legacy)
        self.assertEqual(self.read('list', path, view=tag), {'viewVersion': tag, 'unchanged': True})
        second = self.read('list', path, view=tag, offset=200)
        self.assertEqual(second['viewVersion'], tag)
        self.assertEqual(len(second['entries']), 10)
        for options in ({'sort': 'name-desc'}, {'search': 'file'}, {'hidden': True}):
            self.assertNotEqual(self.read('list', path, view=tag, **options)['viewVersion'], tag)
        moved = operate(str(self.other), 'list', {'scope': 'host', 'path': path, 'view': tag})
        self.assertNotEqual(moved['viewVersion'], tag)
        (self.project / 'file-209').write_text('different size')
        self.assertNotEqual(self.read('list', path, view=tag)['viewVersion'], tag)
        with self.assertRaises(PermissionError):
            self.read('list', path + '/../other', view=tag)

    def test_no_project_starts_at_verified_record_directory(self):
        result = operate(None, 'list', {'scope': 'host', 'path': ''}, history_path=str(self.history/'chat.jsonl'))
        self.assertEqual(result['path'], self.history.as_posix())
        self.assertEqual(result['entries'], [])
        with self.assertRaises(ValueError):
            operate(None, 'list', {'scope': 'host', 'path': ''})

    def test_upload_uses_exact_host_directory_without_a_project_and_never_overwrites(self):
        path = (self.other/'uploaded.txt').as_posix()
        params = {'scope': 'host', 'path': path, 'encoded': base64.b64encode(b'new bytes').decode()}
        result = operate(None, 'upload', params)
        self.assertEqual(result['path'], path)
        self.assertEqual((self.other/'uploaded.txt').read_bytes(), b'new bytes')
        self.assertFalse((self.project/'uploaded.txt').exists())
        self.assertTrue(operate(None, 'upload', params)['existing'])
        with self.assertRaisesRegex(ValueError, '同名文件'):
            operate(None, 'upload', {**params, 'encoded': base64.b64encode(b'different').decode()})
        with self.assertRaises((ValueError, PermissionError)):
            operate(None, 'upload', {**params, 'path': str(self.other/'../project/escape.txt')})
        with self.assertRaises(PermissionError):
            operate(None, 'upload', {**params, 'path': str(self.other/'.git/config')})
        if os.name != 'nt':
            (self.other/'link').symlink_to(self.project, target_is_directory=True)
            with self.assertRaises((ValueError, PermissionError)):
                operate(None, 'upload', {**params, 'path': str(self.other/'link/escape.txt')})

    def test_project_operations_and_implicit_references_do_not_gain_host_scope(self):
        for action in ('git-status', 'git-action'):
            with self.subTest(action=action), self.assertRaises(PermissionError):
                self.read(action, (self.other/'报告.txt').as_posix())
        outside = (self.other/'报告.txt').as_posix()
        with self.assertRaises((ValueError, PermissionError)):
            self.read('references', references=[{'path': outside, 'absolutePath': outside}])
        with self.assertRaises(PermissionError):
            operate(str(self.project), 'preview', {'path': '../other/报告.txt'})
        (self.project/'inside.txt').write_text('inside')
        self.assertEqual(self.read('info', 'inside.txt')['projectPath'], 'inside.txt')
        self.assertEqual(self.read('list')['entries'][0]['projectPath'], 'inside.txt')

    @unittest.skipIf(os.name == 'nt', 'Creating symlinks requires a separate Windows capability')
    def test_global_browsing_still_rejects_symlink_reads(self):
        (self.project/'link').symlink_to(self.other, target_is_directory=True)
        rows = self.read('list')['entries']
        self.assertEqual(rows[0]['kind'], 'blocked')
        with self.assertRaises((ValueError, PermissionError)):
            self.read('preview', (self.project/'link/报告.txt').as_posix())

    def test_parent_navigation_stops_at_native_filesystem_root(self):
        root = Path(self.root.anchor).as_posix()
        self.assertIsNone(self.read('list', root)['parentPath'])
        with self.assertRaises((ValueError, PermissionError)):
            self.read('preview', self.other.as_posix()+'/../other/报告.txt')
