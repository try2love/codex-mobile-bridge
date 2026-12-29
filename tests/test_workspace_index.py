"""Only a live, authorized workspace can reuse its names and status observation."""
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import unittest
from unittest.mock import patch

import test_bridge as support
from bridge.features.workspace.index import WorkspaceIndex, WorkspaceRead
from bridge.features.workspace.workspace import GitWorkspace, Workspace, operate


class WorkspaceIndexTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(dir=support.ROOT / '.tmp')
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve() / 'project'
        self.root.mkdir()
        self.index = WorkspaceIndex()
        self.reader = WorkspaceRead(self.index, ('login', 'provider', 'entry', 'session', 1))

    def page(self, path='', **options):
        return operate(self.root, 'list', dict(scope='host', path=path, view='1', **options), reader=self.reader)

    def test_names_only_reuse_preserves_filters_fresh_metadata_and_hidden_files(self):
        (self.root / '.hidden').touch()
        (self.root / '.bridge-upload-x').touch()
        name = self.root / 'Straße'
        name.write_text('a')
        (self.root / 'nested').mkdir()
        (self.root / 'nested/untouched').touch()
        first = self.page()
        self.assertEqual([e['name'] for e in first['entries']], ['nested', name.name])
        self.assertEqual(len(self.index.names), 1)
        name.write_text('changed')
        with patch('os.scandir', side_effect=AssertionError('hit must not enumerate')):
            result = self.page(search='STRASSE', sort='size-desc')
            self.assertEqual([e['size'] for e in result['entries']], [7])
            self.assertNotEqual(self.page()['viewVersion'], first['viewVersion'])
        self.assertEqual([e['name'] for e in self.page(hidden=True)['entries']], ['nested', '.hidden', name.name])
        name.rename(self.root / 'new')
        self.assertEqual(self.page()['entries'][1]['name'], 'new')
        self.assertFalse(self.page(search='Straße')['entries'])

    def test_large_or_outside_project_listing_is_not_retained(self):
        folder = self.root / 'many'
        folder.mkdir()
        for i in range(1001):
            (folder / str(i)).touch()
        self.assertEqual(self.page('many')['nextOffset'], 200)
        self.assertEqual(self.page('many', offset=1000)['total'], 1001)
        self.assertEqual(self.page(str(self.root.parent))['total'], 1)
        self.assertFalse(self.index.names)
        self.page(search='many')
        self.assertFalse(self.index.names)

    def test_capacity_recent_directories_and_authorization_scope(self):
        for i in range(8):
            (self.root / str(i)).mkdir()
            self.page(str(i))
        self.page('0')
        self.page()
        self.assertEqual(len(self.index.names), 8)
        with patch('os.scandir', wraps=os.scandir) as calls:
            self.page('0')
            self.page('1')
            self.assertEqual(calls.call_count, 1)
            for field in range(5):
                updated = list(self.reader.scope)
                updated[field] = 'changed'
                self.reader = WorkspaceRead(self.index, tuple(updated))
                self.page('0')
            self.assertEqual(calls.call_count, 6)
        for i in range(60):
            self.reader = WorkspaceRead(self.index, (str(i),))
            self.page()
        self.assertEqual(len(self.index.names), 48)
        with patch('bridge.features.workspace.index.time.monotonic', return_value=10**12):
            with patch('os.scandir', wraps=os.scandir) as calls:
                self.page()
                self.assertEqual(calls.call_count, 1)

    @unittest.skipIf(os.name == 'nt', 'POSIX symlinks')
    def test_cached_parent_cannot_authorize_a_replaced_link(self):
        (self.root / 'dir').mkdir()
        (self.root / 'dir/item').touch()
        self.page('dir')
        (self.root / 'dir').rename(self.root / 'old')
        (self.root / 'dir').symlink_to(self.root.parent, target_is_directory=True)
        with self.assertRaises((PermissionError, ValueError)):
            self.page('dir')
        self.assertEqual(next(e for e in self.page()['entries'] if e['name'] == 'dir')['kind'], 'blocked')

    def test_concurrent_status_filters_share_one_scan_and_writes_still_check_off_page_changes(self):
        def git(*args):
            subprocess.run(['git', *args], cwd=self.root, check=True, capture_output=True,
                           env={**os.environ, 'GIT_CONFIG_NOSYSTEM': '1', 'GIT_CONFIG_GLOBAL': os.devnull})
        git('init', '-q', '-b', 'main')
        (self.root / 'tracked').touch()
        git('add', 'tracked')
        (self.root / 'other').touch()
        project = Workspace(self.root)
        staged, untracked = GitWorkspace(project), GitWorkspace(project)
        entered, joined = threading.Event(), threading.Event()
        scan = staged.scan_status
        def hold(known):
            entered.set()
            self.assertTrue(joined.wait(4))
            return scan(known)
        with patch.object(staged, 'scan_status', hold), ThreadPoolExecutor(2) as pool:
            a = pool.submit(staged.status, limit=1, section='staged', reader=self.reader)
            self.assertTrue(entered.wait(4))
            task, = self.index.reads.values()
            original = task.result
            def wait():
                joined.set()
                return original()
            with patch.object(task, 'result', wait):
                b = pool.submit(untracked.status, limit=1, section='untracked', reader=self.reader)
                left, right = a.result(), b.result()
        self.assertEqual(left['version'], right['version'])
        self.assertEqual(left['entries'][0]['path'], 'tracked')
        self.assertEqual(right['entries'][0]['path'], 'other')
        self.assertFalse(self.index.reads)
        (self.root / 'other').write_text('new')
        with self.assertRaisesRegex(ValueError, '仓库已发生变化'):
            staged.status(limit=1, version=left['version'], reader=self.reader)
        with self.assertRaisesRegex(ValueError, '仓库已发生变化'):
            staged.mutate('stage-all', left['version'])

    def test_errors_and_distinct_keys_never_retain_a_failed_future(self):
        index = self.index
        with self.assertRaises(PermissionError):
            index.snapshot('a', lambda: (_ for _ in ()).throw(PermissionError()))
        self.assertEqual(index.snapshot('a', lambda: index.snapshot('b', lambda: 3)), 3)
        self.assertFalse(index.reads)


class WorkspaceHttpTests(unittest.TestCase):
    setUpClass = classmethod(support.HttpTests.setUpClass.__func__)
    request = support.HttpTests.request
    login = support.HttpTests.login

    def setUp(self):
        from types import SimpleNamespace
        from bridge.app.service import Bridge
        tmp = tempfile.TemporaryDirectory(dir=support.ROOT / '.tmp')
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        (self.root / 'readme.txt').write_text('one')
        support.HttpTests.setUp(self)
        self.addCleanup(support.HttpTests.tearDown, self)
        bridge = self.server.bridge
        bridge.local = True
        bridge.store = SimpleNamespace(get=lambda sid: {'cwd': str(self.root)})
        bridge.workspace = Bridge.workspace.__get__(bridge)
        self.url = '/api/sessions/' + support.THREAD + '/workspace?scope=host&view=1'
        self.auth = self.login()

    def test_only_authorized_opt_in_local_reads_contribute_names(self):
        index = self.server.workspace_index
        self.assertEqual(self.request('GET', self.url + '&observe=1')[0], 401)
        self.assertEqual(self.request('GET', self.url, headers=self.auth)[0], 200)
        self.assertFalse(index.names)
        for login in [self.auth, self.login()]:
            status, _, result = self.request('GET', self.url + '&observe=1', headers=login)
            self.assertEqual(status, 200)
            self.assertEqual(result['entries'][0]['name'], 'readme.txt')
        self.assertEqual(len(index.names), 2)
        self.server.bridge.local = False
        def remote(thread, action, params):
            self.assertNotIn('reader', params)
            return {'remote': True}
        self.server.bridge.workspace = remote
        self.assertEqual(self.request('GET', self.url + '&observe=1', headers=self.auth)[2], {'remote': True})
        self.assertEqual(len(index.names), 2)

    def test_all_desktop_routes_share_implementation_but_not_indexes(self):
        from types import SimpleNamespace
        from bridge.clients.manager import DesktopWorkspace
        providers = ['claude', 'deepseek', 'zcode', 'antigravity']
        manager = SimpleNamespace(client_lock=threading.RLock(), terminals=None, uploads=None,
                                  locks={k: threading.RLock() for k in providers},
                                  binding_epochs=dict.fromkeys(providers, 1), binding_changes=dict.fromkeys(providers, 0),
                                  require_enabled=lambda key: None)
        manager.resolve_instance = lambda *a, **kw: manager
        manager.workspace_bridge = lambda provider, sid, **kw: DesktopWorkspace(
            manager, provider, sid, str(self.root), epoch=manager.binding_epochs[provider])
        self.server.desktop_sessions = manager
        for provider in providers:
            url = '/api/desktop-sessions/' + provider + '/workspace?sessionId=test&scope=host&view=1&observe=1'
            routes = [url]
            if provider in ('claude', 'deepseek'):
                routes.append(url + '&entry=' + provider + ':' + 'a'*32)
            for route in routes:
                with self.subTest(route=route):
                    status, _, result = self.request('GET', route, headers=self.auth)
                    self.assertEqual(status, 200)
                    self.assertEqual(result['entries'][0]['name'], 'readme.txt')
        self.assertEqual(len(self.server.workspace_index.names), 6)
        manager.binding_epochs[provider] += 1
        self.assertEqual(self.request('GET', url, headers=self.auth)[0], 200)
        self.assertEqual(len(self.server.workspace_index.names), 7)
