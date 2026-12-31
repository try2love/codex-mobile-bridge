import base64
import contextlib
import http.client
import io
import json
import os
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from bridge.features.workspace.workspace import Workspace, operate, MAX_TRANSFER, MAX_PREVIEW, display_absolute_path
from bridge.app.service import Bridge
from bridge.clients.codex.remote import RemoteStore
import test_bridge as support


class WorkspaceTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=support.ROOT / '.tmp')
        self.root = Path(self.temp.name) / 'project'; self.root.mkdir()
        self.work = Workspace(self.root)
        (self.root / 'folder').mkdir(); (self.root / 'hello.txt').write_bytes('你好\nworkspace🙂'.encode('utf-8'))
        (self.root / '.hidden').write_text('hidden')

    def test_path_based_list_and_diff_use_the_same_identity_as_lstat(self):
        source = self.root / 'hello.txt'
        info = source.lstat()
        expected = self.work.listing(search='hello')['entries'][0]['renameVersion']
        # The first scan on Windows may lack file IDs. The handle timestamp
        # can also differ from the creation time returned for a pathname.
        entry = SimpleNamespace(name=source.name, stat=lambda **kw: type(info)(
            (info.st_mode, 0, 0, *info[3:])))
        with patch('os.scandir', return_value=contextlib.nullcontext([entry])):
            row, = self.work._children(self.root, None, False, '', None, None)
        self.assertTrue(os.path.samestat(row[1], info))
        with patch.object(self.work, 'directory', return_value=contextlib.nullcontext((self.root, None))):
            self.assertEqual(self.work.listing(search='hello')['entries'][0]['renameVersion'], expected)
            handle = SimpleNamespace(st_mode=info.st_mode, st_size=info.st_size, st_ino=info.st_ino,
                                     st_dev=info.st_dev, st_mtime_ns=info.st_mtime_ns,
                                     st_ctime_ns=info.st_ctime_ns + 1)
            with patch('os.fstat', return_value=handle):
                data, viewed = self.work.working_snapshot(source.name)
                self.assertEqual(data, source.read_bytes())
                self.assertEqual(viewed.st_ctime_ns, info.st_ctime_ns)
                handle.st_ino += 1
                with self.assertRaisesRegex(ValueError, '已变化'):
                    self.work.working_snapshot(source.name)

    def test_references_resolve_metadata_without_copying_and_reject_changed_roots(self):
        refs = [{'path': path, 'absolutePath': self.work.info(path)['absolutePath']} for path in ['hello.txt', 'folder']]
        with patch.object(Path, 'read_bytes', side_effect=AssertionError('must not read contents')):
            files = self.work.references(refs)
        self.assertEqual([f['kind'] for f in files], ['file', 'directory'])
        self.assertEqual(files[0]['path'], str(self.root / 'hello.txt'))
        for invalid in [refs * 6, refs[:1] * 2, [{'path': 'hello.txt', 'absolutePath': '/wrong/project/hello.txt'}],
                        [{'path': '../outside', 'absolutePath': str(self.root.parent / 'outside')}]]:
            with self.assertRaises((ValueError, PermissionError)):
                self.work.references(invalid)
        (self.root / 'link').symlink_to(self.root / 'hello.txt')
        with self.assertRaises((ValueError, PermissionError, OSError)):
            self.work.references([{'path': 'link', 'absolutePath': str(self.root / 'link')}])

    def tearDown(self): self.temp.cleanup()

    def test_explicit_host_references_revalidate_outside_files_without_reading_contents(self):
        outside = self.root.parent/'outside.txt'
        outside.write_text('not uploaded')
        host_path = outside.as_posix()
        listing = operate(str(self.root), 'list', {'scope': 'host', 'path': self.root.parent.as_posix()})
        self.assertIs(listing['hostReferences'], True)
        info = operate(str(self.root), 'info', {'scope': 'host', 'path': host_path})
        self.assertIs(info['hostReferences'], True)
        self.assertIsNone(info['projectPath'])
        self.assertNotIn('hostReferences', self.work.info('hello.txt'))
        preview = operate(str(self.root), 'preview', {'scope': 'host', 'path': host_path})
        self.assertNotIn('hostReferences', preview)
        references = [{'scope': 'host', 'path': host_path, 'absolutePath': host_path},
                      {'path': 'folder', 'absolutePath': str(self.root/'folder')}]
        with patch.object(Path, 'read_bytes', side_effect=AssertionError('no content read')):
            result = operate(str(self.root), 'references', {'references': references})
        self.assertEqual([item['kind'] for item in result], ['file', 'directory'])
        self.assertEqual(result[0]['path'], host_path)
        for invalid in [[{**references[0], 'scope': 'unknown'}],
                        [{**references[0], 'absolutePath': str(self.root/'hello.txt')}],
                        [references[0], references[0]],
                        [{'path': str(outside), 'absolutePath': str(outside)}]]:
            with self.assertRaises((ValueError, PermissionError)):
                operate(str(self.root), 'references', {'references': invalid})
        outside.unlink()
        with self.assertRaises((ValueError, PermissionError)):
            operate(str(self.root), 'references', {'references': references})
        outside.symlink_to(self.root/'hello.txt')
        with self.assertRaises((ValueError, PermissionError)):
            operate(str(self.root), 'references', {'references': references})

    def test_display_absolute_path_only_normalizes_windows_drive_and_unc_prefixes(self):
        pairs = [
            (r'\\?\D:\sample_project', r'D:\sample_project'),
            (r'\\?\D:\sample_project\file.txt', r'D:\sample_project\file.txt'),
            (r'\\?\UNC\server\share\file.txt', r'\\server\share\file.txt'),
            (r'\\?\unc\server\share', r'\\server\share'),
            (r'\\server\share\file.txt', r'\\server\share\file.txt'),
            (r'\\?\GLOBALROOT\Device\HarddiskVolume1', r'\\?\GLOBALROOT\Device\HarddiskVolume1'),
            (r'\\?\Volume{test}\file', r'\\?\Volume{test}\file'),
            ('/workspace/sample', '/workspace/sample'),
        ]
        for original, expected in pairs:
            with self.subTest(path=original):
                self.assertEqual(display_absolute_path(original), expected)

    def test_info_absolute_path_uses_authorized_target_root(self):
        for path in ('hello.txt', 'folder'):
            self.assertEqual(operate(self.root, 'info', {'path': path})['absolutePath'], str(self.root / path))
        with self.assertRaises(PermissionError):
            self.work.info('../private')
    def test_listing_hidden_search_and_paging(self):
        self.assertEqual([x['name'] for x in self.work.listing()['entries']], ['folder', 'hello.txt'])
        self.assertEqual(self.work.listing(hidden=True)['total'], 3)
        self.assertEqual(self.work.listing(search='HELLO')['entries'][0]['path'], 'hello.txt')
        for i in range(205): (self.root / ('page-%03d' % i)).touch()
        page = self.work.listing(search='page-'); self.assertEqual(len(page['entries']), 200)
        self.assertEqual(len(self.work.listing(search='page-', offset=page['nextOffset'])['entries']), 5)

    def test_six_sort_orders_are_applied_globally_before_paging(self):
        for index in range(205):
            path = self.root/('page-%03d' % index)
            path.write_bytes(b'x' * (205-index))
            os.utime(path, (1000000+index, 1000000+index))
        (self.root/'zzz-folder').mkdir()
        for sort in ('name-asc','name-desc','modified-asc','modified-desc','size-asc','size-desc'):
            with self.subTest(sort=sort):
                first = self.work.listing(sort=sort)
                rows = first['entries'] + self.work.listing(sort=sort, offset=first['nextOffset'])['entries']
                self.assertEqual(len(rows), 208)
                self.assertTrue(all(row['kind']=='directory' for row in rows[:2]))
                field = sort.split('-')[0]
                keys = [(row['name'].casefold() if field=='name' else row[field], row['name'].casefold(), row['name']) for row in rows[2:]]
                self.assertEqual(keys, sorted(keys, reverse=sort.endswith('-desc')))
        with self.assertRaises(ValueError): self.work.listing(sort='unknown')

    def test_read_text_image_binary_and_large_preview(self):
        self.assertEqual(self.work.read('hello.txt')['text'], '你好\nworkspace🙂')
        (self.root / 'image.png').write_bytes(b'\x89PNG\r\n\x1a\nfixture')
        self.assertEqual(self.work.read('image.png')['kind'], 'image')
        (self.root / 'binary').write_bytes(b'\0\xff')
        self.assertEqual(self.work.read('binary')['kind'], 'binary')
        (self.root / 'big.txt').write_bytes(b'x' * (MAX_PREVIEW + 1))
        self.assertNotIn('text', self.work.read('big.txt'))
        self.assertEqual(base64.b64decode(self.work.read('big.txt', download=True)['data']), b'x' * (MAX_PREVIEW + 1))

    def test_traversal_and_symlinks_never_escape(self):
        outside = Path(self.temp.name) / 'private'; outside.mkdir(); (outside / 'secret').write_text('private')
        (self.root / 'link').symlink_to(outside, target_is_directory=True)
        (self.root / 'secret-link').symlink_to(outside / 'secret')
        for path in ('../private/secret', '/etc/passwd', 'folder/../../private', 'C:\\private', 'file:stream', 'folder//file'):
            with self.assertRaises((ValueError, PermissionError)): operate(str(self.root), 'preview', {'path': path})
        for path in ('link/secret', 'secret-link'):
            with self.assertRaises((ValueError, PermissionError)): operate(str(self.root), 'download', {'path': path})
        with self.assertRaises((ValueError, PermissionError)): operate(str(self.root), 'upload', {'path': 'link/new', 'encoded': 'YQ=='})
        self.assertFalse((outside / 'new').exists())
        self.assertEqual(next(x['kind'] for x in self.work.listing()['entries'] if x['name'] == 'link'), 'blocked')

    def test_rename_moves_only_the_listed_entry_in_place_without_overwriting(self):
        folder = self.root/'folder'
        (folder/'keep').write_bytes(b'unchanged')
        entry = self.work.listing()['entries'][0]
        rename = {'path': entry['path'], 'version': entry['renameVersion']}
        for name in ('', '.', '..', '../other', 'other/path', 'a\\b', 'x:y', '.Git', '.bridge-upload-x', 'a\n'):
            with self.subTest(name=name), self.assertRaises((ValueError, PermissionError)):
                self.work.rename(**rename, name=name)
        for name in ('hello.txt', 'existing'):
            if name == 'existing':
                (self.root/name).mkdir()
            with self.assertRaisesRegex(ValueError, '已存在'):
                self.work.rename(**rename, name=name)
        self.assertEqual(self.work.rename(**rename, name='新目录')['path'], '新目录')
        self.assertEqual((self.root/'新目录'/'keep').read_bytes(), b'unchanged')

    def test_rename_rechecks_versions_and_refuses_links_and_git(self):
        source = self.root/'hello.txt'
        version = self.work.listing(search='hello')['entries'][0]['renameVersion']
        source.write_bytes(b'replaced')
        with self.assertRaisesRegex(ValueError, '已变化'):
            self.work.rename('hello.txt', 'new', version)
        (self.root/'.git').mkdir()
        (self.root/'.git'/'config').touch()
        self.assertNotIn('renameVersion', self.work.listing('.git')['entries'][0])
        with self.assertRaises(PermissionError):
            self.work.rename('.git/config', 'new', version)
        if os.name != 'nt':
            (self.root/'link').symlink_to(source)
            with self.assertRaises(PermissionError):
                self.work.rename('link', 'new', version)
        self.assertFalse((self.root/'new').exists())

    def test_host_rename_protects_the_current_project_and_its_parents(self):
        base = str(self.root)
        page = operate(base, 'list', {'scope': 'host', 'path': str(self.root.parent)})
        project = next(item for item in page['entries'] if item['name'] == self.root.name)
        self.assertNotIn('renameVersion', project)
        for path in (self.root, self.root.parent, Path(self.root.anchor)):
            with self.assertRaises(PermissionError):
                operate(base, 'rename', {'scope': 'host', 'path': str(path), 'name': 'other', 'version': ''})

    def test_atomic_upload_retry_collision_and_git_boundary(self):
        data = base64.b64encode('文件🙂'.encode()).decode()
        self.assertFalse(self.work.upload('folder/new.txt', data)['existing'])
        self.assertTrue(self.work.upload('folder/new.txt', data)['existing'])
        with self.assertRaises(ValueError): self.work.upload('folder/new.txt', 'YQ==')
        self.assertEqual((self.root / 'folder/new.txt').read_text(encoding='utf-8'), '文件🙂')
        for bad in ('.git/config', '.GIT/hooks/pre-commit', 'sub/.Git/config'):
            with self.assertRaises(PermissionError): self.work.upload(bad, data)
        with patch('bridge.features.workspace.workspace.os.link', side_effect=OSError('disk error')):
            with self.assertRaises(ValueError): operate(str(self.root), 'upload', {'path': 'failed', 'encoded': data})
        self.assertFalse((self.root / 'failed').exists()); self.assertEqual(list(self.root.rglob('.bridge-upload-*')), [])

    def test_empty_files_and_limits(self):
        self.work.upload('empty', ''); self.assertEqual(self.work.read('empty')['text'], '')
        with self.assertRaises(ValueError): self.work.upload('big', base64.b64encode(b'x' * (MAX_TRANSFER + 1)).decode())
        with (self.root / 'oversize').open('wb') as f: f.truncate(MAX_TRANSFER + 1)
        with self.assertRaises(ValueError): self.work.read('oversize', download=True)

    def test_file_browsing_uses_metadata_without_activating_desktop(self):
        bridge = SimpleNamespace(host='local', local=True, store=SimpleNamespace(get=lambda _: {'cwd': str(self.root)}))
        result = Bridge.workspace(bridge, support.THREAD, 'list', {})
        self.assertEqual(result['project'], 'project')

    def test_remote_operations_execute_on_remote_root_and_preserve_errors(self):
        remote = Path(self.temp.name) / 'remote'; remote.mkdir(); (remote / 'remote.txt').write_text('remote')
        store = RemoteStore('fixture-host'); store.get = lambda _: {'cwd': str(remote)}
        bridge = SimpleNamespace(host='remote:fixture', local=False, store=store)
        def execute(alias, source, timeout):
            self.assertEqual(alias, 'fixture-host'); output = io.StringIO()
            with contextlib.redirect_stdout(output): exec(compile(source, '<remote-workspace>', 'exec'), {})
            return json.loads(output.getvalue())
        with patch('bridge.app.service.ssh_read', side_effect=execute):
            self.assertEqual(Bridge.workspace(bridge, support.THREAD, 'preview', {'path': 'remote.txt'})['text'], 'remote')
            self.assertEqual(Bridge.workspace(bridge, support.THREAD, 'info', {'path': 'remote.txt'})['absolutePath'], str(remote / 'remote.txt'))
            entry = Bridge.workspace(bridge, support.THREAD, 'list', {})['entries'][0]
            Bridge.workspace(bridge, support.THREAD, 'rename', {
                'path': entry['path'], 'name': 'new.txt', 'version': entry['renameVersion']})
            self.assertEqual((remote/'new.txt').read_text(), 'remote')
            with self.assertRaises(ValueError): Bridge.workspace(bridge, support.THREAD, 'info', {'path': '../project/hello.txt'})
            with self.assertRaises(ValueError): Bridge.workspace(bridge, support.THREAD, 'preview', {'path': '../project/hello.txt'})


class WorkspaceHttpTests(unittest.TestCase):
    setUpClass = classmethod(support.HttpTests.setUpClass.__func__)
    request = support.HttpTests.request
    login = support.HttpTests.login

    def setUp(self):
        support.HttpTests.setUp(self)
        self.temp = tempfile.TemporaryDirectory(dir=support.ROOT / '.tmp'); self.root = Path(self.temp.name)
        self.server.bridge.workspace = lambda thread, action, params: operate(str(self.root), action, params)
        self.path = '/api/sessions/' + support.THREAD + '/workspace'

    def tearDown(self): support.HttpTests.tearDown(self); self.temp.cleanup()

    def raw(self, path, data, headers):
        connection = http.client.HTTPConnection('127.0.0.1', self.port, timeout=5)
        connection.request('POST', path, body=data, headers={'Origin': self.origin, **headers})
        response = connection.getresponse(); result = response.status, json.loads(response.read()); connection.close(); return result

    def test_info_path_is_authenticated_and_workspace_bounded(self):
        (self.root / 'target.txt').write_text('target')
        target = self.path + '/info?path=target.txt'
        self.assertEqual(self.request('GET', target)[0], 401)
        auth = self.login()
        status, _, info = self.request('GET', target, headers=auth)
        self.assertEqual(status, 200)
        self.assertEqual(info['absolutePath'], str(self.root / 'target.txt'))
        status, _, info = self.request('GET', self.path + '/info?path=../secret', headers=auth)
        self.assertEqual(status, 403)
        self.assertNotIn('absolutePath', info)

    def test_host_directory_sort_parameter_is_validated(self):
        (self.root/'a').write_bytes(b'xx')
        (self.root/'b').write_bytes(b'x')
        from urllib.parse import quote
        target = self.path + '?scope=host&path=' + quote(str(self.root)) + '&sort=size-asc'
        status, _, result = self.request('GET', target, headers=self.login())
        self.assertEqual(status, 200)
        self.assertEqual([r['name'] for r in result['entries']], ['b', 'a'])
        self.assertEqual(self.request('GET', target.replace('size-asc','invalid'), headers=self.login())[0], 400)

    def test_host_rename_requires_login_csrf_and_current_source(self):
        from urllib.parse import quote
        source = self.root/'notes.md'
        source.write_bytes(b'hello')
        auth = self.login()
        path = self.path + '?scope=host&path=' + quote(str(self.root))
        entry = self.request('GET', path, headers=auth)[2]['entries'][0]
        url = self.path + '/rename?scope=host&path=' + quote(entry['path'])
        body = {'name': '笔记.md', 'version': entry['renameVersion']}
        self.assertEqual(self.request('GET', url, headers=auth)[0], 405)
        self.assertEqual(self.request('POST', url, body)[0], 401)
        self.assertEqual(self.request('POST', url, body, {'Cookie': auth['Cookie']})[0], 403)
        self.assertEqual(self.request('POST', url, dict(body, path='other'), auth)[0], 400)
        self.assertTrue(source.is_file())
        status, _, renamed = self.request('POST', url, body, auth)
        self.assertEqual(status, 200)
        self.assertEqual(renamed['path'], (self.root/'笔记.md').as_posix())
        self.assertEqual((self.root/'笔记.md').read_bytes(), b'hello')
        self.assertFalse(source.exists())

    def test_auth_csrf_and_origin_required_for_upload(self):
        self.assertEqual(self.request('GET', self.path)[0], 401)
        auth = self.login(); target = self.path + '/upload?path=test.txt'
        self.assertEqual(self.raw(target, b'text', {'Cookie': auth['Cookie']})[0], 403)
        self.assertEqual(self.raw(target, b'text', {**auth, 'Origin': 'https://evil.example'})[0], 403)
        self.assertFalse((self.root / 'test.txt').exists())
        self.assertEqual(self.raw(target, b'text', auth)[0], 200)
        self.assertEqual(self.request('GET', self.path + '/preview?path=test.txt', headers=auth)[2]['text'], 'text')

    def test_host_upload_keeps_auth_csrf_and_exact_target_without_project(self):
        from urllib.parse import quote
        self.server.bridge.workspace = lambda thread, action, params: operate(None, action, params)
        path = self.root/'host-upload.txt'
        target = self.path + '/upload?scope=host&path=' + quote(str(path))
        auth = self.login()
        self.assertEqual(self.raw(target, b'text', {'Cookie': auth['Cookie']})[0], 403)
        self.assertEqual(self.raw(target, b'text', {**auth, 'Origin': 'https://evil.example'})[0], 403)
        self.assertFalse(path.exists())
        self.assertEqual(self.raw(target, b'text', auth)[0], 200)
        self.assertEqual(path.read_bytes(), b'text')
        self.assertEqual(self.raw(target, b'changed', auth)[0], 400)

    def test_authenticated_binary_download_and_no_overwrite(self):
        auth = self.login(); data = b'\0binary\xff'; target = self.path + '/upload?path=test.apk'
        self.assertEqual(self.raw(target, data, auth)[0], 200)
        self.assertEqual(self.raw(target, b'changed', auth)[0], 400)
        connection = http.client.HTTPConnection('127.0.0.1', self.port)
        connection.request('GET', self.path + '/download?path=test.apk', headers=auth)
        response = connection.getresponse(); self.assertEqual(response.status, 200)
        self.assertIn('attachment', response.getheader('Content-Disposition')); self.assertEqual(response.read(), data); connection.close()
        self.assertEqual(self.request('GET', self.path + '/download?path=../outside', headers=auth)[0], 403)

    def test_static_assets_and_invalid_host(self):
        auth = self.login()
        self.assertEqual(self.request('GET', self.path + '?host=wrong', headers=auth)[0], 404)
        self.assertEqual(self.request('POST', self.path, {}, auth)[0], 405)
