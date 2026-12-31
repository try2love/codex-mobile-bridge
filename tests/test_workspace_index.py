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
        reader = WorkspaceRead(self.index, self.reader.scope, lambda: True)
        result = operate(self.root, 'list', dict(path='many', search='1000', view='1'), reader=reader)
        self.assertEqual(result['total'], 1)
        self.assertNotIn('workspaceWatch', reader.response(result))

    def test_nested_current_ref_refreshes_history_without_running_git_in_the_watcher(self):
        from bridge.features.workspace.changes import WorkspaceWatch
        from bridge.features.workspace.index import Observation

        def git(*args):
            subprocess.run(['git', '-c', 'user.name=Test', '-c', 'user.email=test@example.invalid',
                            '-c', 'core.logAllRefUpdates=false', *args], cwd=self.root, check=True,
                           capture_output=True, env={**os.environ, 'GIT_CONFIG_NOSYSTEM': '1', 'GIT_CONFIG_GLOBAL': os.devnull})

        git('init', '-q', '-b', 'feature/nested/test')
        git('commit', '--allow-empty', '-m', 'first')
        reader = WorkspaceRead(self.index, self.reader.scope, lambda: True)
        reader.git(self.root, history=True)
        self.assertTrue(reader.groups)
        plan = Observation(reader.scope, reader.target, reader.groups, .01, reader.current, float('inf'))
        watcher = WorkspaceWatch(lambda: plan)
        self.addCleanup(watcher.close)
        with patch.object(GitWorkspace, 'run', side_effect=AssertionError('no background Git')):
            self.assertEqual(watcher.probe(), 0)
            git('commit', '--allow-empty', '-m', 'second')
            watcher.next_check = 0
            self.assertEqual(watcher.probe(), 1)

    def test_invalid_head_cannot_expand_the_history_watch(self):
        from bridge.features.workspace.changes import git_groups
        control = self.root / '.git'
        heads = control / 'refs/heads'
        heads.mkdir(parents=True)
        (control / 'outside').mkdir()
        for ref in ('ref: refs/heads/../../outside/value', 'ref: refs/heads/../bad',
                    'ref: refs/heads/dir/' + 'a' * 4096, 'f' * 40):
            (control / 'HEAD').write_text(ref + '\n')
            groups = git_groups(self.root, [], history=True)
            self.assertEqual([path for path, _, _ in groups], [control, heads])

    @unittest.skipIf(os.name == 'nt', 'POSIX symlinks')
    def test_nested_branch_watcher_does_not_follow_links(self):
        from bridge.features.workspace.changes import git_groups
        control = self.root / '.git'
        heads = control / 'refs/heads'
        heads.mkdir(parents=True)
        (heads / 'feature').symlink_to(self.root.parent, target_is_directory=True)
        (control / 'HEAD').write_text('ref: refs/heads/feature/test\n')
        self.assertEqual([path for path, _, _ in git_groups(self.root, [], True)], [control, heads])

    def test_cheap_and_expensive_refresh_windows_are_bounded(self):
        from bridge.features.workspace.changes import WorkspaceWatch, group
        from types import SimpleNamespace
        for seconds, delay, idle in [(0.001, .08, 4), (.4, .8, 12), (10, 2, 30)]:
            plan = SimpleNamespace(groups=(group(self.root, ()),), cost=seconds)
            watcher = WorkspaceWatch(lambda: plan)
            try:
                self.assertEqual(watcher.probe(), 0)
                self.assertEqual((watcher.delay, watcher.idle), (delay, idle))
            finally:
                watcher.close()

    def test_observation_is_bounded_to_the_sorted_visible_page(self):
        for i in range(205):
            (self.root / str(i)).touch()
        reader = WorkspaceRead(self.index, self.reader.scope, lambda: True)
        result = operate(self.root, 'list', dict(path='', sort='name-desc', view='1'), reader=reader)
        self.assertEqual(reader.groups[0][1], tuple(e['name'] for e in result['entries']))
        self.assertEqual(len(reader.groups[0][1]), 200)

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

    def test_desktop_status_does_not_block_binding_changes_or_release_a_revoked_read(self):
        from types import SimpleNamespace
        from bridge.clients.manager import DesktopWorkspace
        from bridge.clients.errors import BridgeUnavailable
        manager = SimpleNamespace(client_lock=threading.RLock(), terminals=None, locks={'claude': threading.Lock()},
                                  binding_epochs={'claude': 1}, binding_changes={'claude': 0},
                                  require_enabled=lambda key: None)
        resource = DesktopWorkspace(manager, 'claude', 'a', str(self.root), epoch=1)

        def scan(*args):
            self.assertTrue(manager.locks['claude'].acquire(timeout=1))
            manager.binding_epochs['claude'] += 1
            manager.locks['claude'].release()
            return {'available': False}
        with patch.object(GitWorkspace, 'scan_status', scan):
            with self.assertRaises(BridgeUnavailable):
                resource.workspace('a', 'git-status', {'view': '1'}, reader=self.reader)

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
        self.root = Path(tmp.name).resolve() / 'project'
        self.root.mkdir()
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

    def watch(self, tag, auth=None):
        import test_update_subscriptions as streams
        import test_terminal_websocket as wire
        conn, headers = streams.UpdateSubscriptionTests.websocket(self, auth or self.auth)
        self.assertIn(b'101 Switching Protocols', headers)
        wire.TerminalSocketTests.send(conn, {'specs': [{'kind': 'workspace', 'watch': tag}]})
        def read():
            for _ in range(2):
                op, value = wire.TerminalSocketTests.receive(conn)
                self.assertEqual(op, 1)
                if not value.get('heartbeat'):
                    return value
            self.fail('No workspace event')
        return conn, read

    def test_subscription_only_accepts_opaque_handle_and_one_foreground_view(self):
        from bridge.api.updates import parse_specs
        spec = {'kind': 'workspace', 'watch': 'a'*32}
        self.assertEqual(parse_specs({'specs': [spec]}), [spec])
        for specs in [[spec, spec], [{**spec, 'path': 'readme'}], [{**spec, 'watch': '../file'}]]:
            with self.assertRaises(ValueError):
                parse_specs({'specs': specs})

    def test_change_in_read_to_subscribe_gap_and_another_login(self):
        _, _, first = self.request('GET', self.url + '&observe=1', headers=self.auth)
        key = first['workspaceWatch']
        (self.root / 'readme.txt').write_text('updated during handshake')
        conn, read = self.watch(key)
        self.assertEqual(read(), {'changed': [0], 'unavailable': []})
        # The second viewer must not inherit the active source, even with a known ID.
        other, rejected = self.watch(key, self.login())
        self.assertEqual(rejected(), {'changed': [], 'unavailable': [0]})
        other.close()
        conn.close()

    def test_native_file_change_does_not_leak_paths_or_require_a_second_initial_request(self):
        from bridge.features.workspace import changes
        import test_terminal_websocket as wire
        from contextlib import contextmanager
        ready = threading.Event()
        released = threading.Event()
        native = changes.file_events
        @contextmanager
        def armed(*args, **kwargs):
            with native(*args, **kwargs) as watch:
                ready.set()
                try:
                    yield watch
                finally:
                    released.set()
        url = self.url + '&observe=1'
        _, _, first = self.request('GET', url, headers=self.auth)
        with patch.object(changes, 'file_events', armed):
            conn, read = self.watch(first['workspaceWatch'])
            self.assertTrue(ready.wait(2))
            self.assertEqual(wire.TerminalSocketTests.receive(conn), (1, {'heartbeat': True}))
            (self.root / 'readme.txt').write_text('two and more')
            self.assertEqual(read(), {'changed': [0], 'unavailable': []})
            self.assertTrue(released.wait(2))
            _, _, fresh = self.request('GET', url, headers=self.auth)
            self.assertEqual(fresh['workspaceWatch'], first['workspaceWatch'])
            self.assertNotEqual(fresh['viewVersion'], first['viewVersion'])
            (self.root / 'new.txt').touch()
            self.assertEqual(read(), {'changed': [0], 'unavailable': []})
            conn.close()

    def test_git_observation_detects_changes_without_background_git(self):
        subprocess.run(['git', 'init', '-q', '-b', 'main'], cwd=self.root, check=True,
                       env={**os.environ, 'GIT_CONFIG_NOSYSTEM': '1', 'GIT_CONFIG_GLOBAL': os.devnull})
        url = self.url.split('?')[0] + '/git-status?observe=1&view=1'
        status, _, first = self.request('GET', url, headers=self.auth)
        self.assertEqual(status, 200)
        with patch.object(GitWorkspace, 'run', side_effect=AssertionError('passive Git command')):
            conn, read = self.watch(first['workspaceWatch'])
            (self.root / 'readme.txt').write_text('again')
            self.assertEqual(read(), {'changed': [0], 'unavailable': []})
            conn.close()

    def observe(self, path):
        response, _, data = self.request('GET', path, headers=self.auth)
        self.assertEqual(response, 200)
        index = self.server.workspace_index
        key = data['workspaceWatch']
        owner = index.observers[key].scope[0]
        read, watch, _ = index.subscription(owner, key)
        self.addCleanup(watch.close)
        self.assertEqual(read(), 0)
        return read, watch, key

    def test_changes_are_relative_to_each_window_and_not_the_last_login_read(self):
        read, watch, key = self.observe(self.url + '&observe=' + 'a'*16)
        watch.deadline = watch.next_check = 0
        self.assertEqual(read(), 0)
        (self.root / 'readme.txt').write_text('updated in a different window')
        other, second, ticket = self.observe(self.url + '&observe=' + 'b'*16)
        self.assertNotEqual(key, ticket)
        watch.deadline = watch.next_check = 0
        self.assertEqual(read(), 1)
        self.assertEqual(read(), 1)
        second.next_check = 0
        self.assertEqual(other(), 0)

    def test_file_previews_only_track_the_file_that_was_explicitly_opened(self):
        from urllib.parse import urlencode
        url = self.url.split('?')[0] + '/preview?' + urlencode({'scope': 'host', 'path': self.root / 'readme.txt'})
        self.assertNotIn('workspaceWatch', self.request('GET', url, headers=self.auth)[2])
        read, watch, _ = self.observe(url + '&observe=1')
        (self.root / 'other').write_text('ignored')
        watch.deadline = watch.next_check = 0
        self.assertEqual(read(), 0)
        (self.root / 'other').replace(self.root / 'readme.txt')
        watch.deadline = watch.next_check = 0
        self.assertEqual(read(), 1)
        (self.root.parent / 'outside.txt').touch()
        outside = url.split('?')[0] + '?' + urlencode({
            'scope': 'host', 'path': self.root.parent / 'outside.txt', 'observe': 1})
        status, _, result = self.request('GET', outside, headers=self.auth)
        self.assertEqual(status, 200)
        self.assertNotIn('workspaceWatch', result)

    def test_watch_renews_only_while_active_and_checks_permission_before_probing(self):
        read, watch, key = self.observe(self.url + '&observe=1')
        index = self.server.workspace_index
        plan = index.observers[key]
        expires = plan.expires
        with patch('time.monotonic', return_value=expires - 15):
            self.assertEqual(read(), 0)
            self.assertGreater(plan.expires, expires)
        with patch('time.monotonic', return_value=plan.expires + 1):
            with self.assertRaises(PermissionError):
                index.subscription(plan.scope[0], key)
        with patch.object(plan, 'current', return_value=False), patch('os.stat', side_effect=AssertionError):
            with self.assertRaises(PermissionError):
                read()

    def test_git_reuses_a_validated_view_and_observes_nested_visible_files(self):
        subprocess.run(['git', 'init', '-q', '-b', 'main'], cwd=self.root, check=True,
                       env={**os.environ, 'GIT_CONFIG_NOSYSTEM': '1', 'GIT_CONFIG_GLOBAL': os.devnull})
        subfolder = self.root / 'src'
        subfolder.mkdir()
        file = subfolder / 'nested.txt'
        file.write_text('first')
        url = self.url.split('?')[0] + '/git-status?observe=1&view=1'
        response = self.request('GET', url + '&includeBranches=true', headers=self.auth)[2]
        plain = self.request('GET', url, headers=self.auth)[2]
        self.assertEqual(response['changesView'], plain['viewVersion'])
        read, watch, key = self.observe(url)
        self.assertEqual(key, plain['workspaceWatch'])
        file.write_text('update inside a nested directory')
        watch.deadline = watch.next_check = 0
        self.assertEqual(read(), 1)
