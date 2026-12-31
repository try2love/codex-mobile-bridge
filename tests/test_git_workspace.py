import contextlib
import io
import http.client
import json
import os
from pathlib import Path
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from bridge.features.workspace.workspace import Workspace, GitWorkspace, operate, MAX_PREVIEW
from bridge.app.service import Bridge
from bridge.clients.codex.remote import RemoteStore
import test_bridge as support


class GitWorkspaceTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=support.ROOT / '.tmp')
        self.root = Path(self.temp.name) / 'project'; self.root.mkdir()
        self.git('init', '-q', '-b', 'main')
        self.git('config', 'user.name', 'Fixture'); self.git('config', 'user.email', 'fixture@example.invalid')
        self.git('config', 'commit.gpgsign', 'false'); self.git('config', 'core.hooksPath', '.git/hooks')
        self.work = Workspace(self.root)

    def tearDown(self): self.temp.cleanup()
    def git(self, *args, check=True):
        return subprocess.run(['git', *args], cwd=self.root, env={**os.environ, 'GIT_CONFIG_NOSYSTEM': '1', 'GIT_CONFIG_GLOBAL': os.devnull}, capture_output=True, check=check)
    def status(self): return GitWorkspace(self.work).status()
    def diff(self, path, section): return GitWorkspace(self.work).diff(path, section)
    def baseline(self):
        (self.root / 'hello.txt').write_text('first\nsecond\n')
        self.git('add', '.'); self.git('commit', '-qm', 'fixture baseline')

    def test_unborn_clean_and_detached(self):
        self.assertEqual(self.status()['commit'], '(initial)')
        (self.root / 'new.txt').write_text('new\n'); self.git('add', '.')
        self.assertIn('+new', self.diff('new.txt', 'staged')['text'])
        self.git('commit', '-qm', 'first')
        self.assertEqual(self.status()['entries'], [])
        self.git('checkout', '-q', '--detach')
        self.assertEqual(self.status()['branch'], '(detached)')

    def test_staged_unstaged_and_read_only_index(self):
        self.baseline(); target = self.root / 'hello.txt'
        target.write_text('staged\nsecond\n'); self.git('add', '.')
        target.write_text('working\nsecond\n')
        before = (self.root / '.git/index').read_bytes()
        self.assertEqual(self.status()['entries'][0]['index'], 'M')
        self.assertEqual(self.status()['entries'][0]['worktree'], 'M')
        self.assertIn('+staged', self.diff('hello.txt', 'staged')['text'])
        self.assertNotIn('+working', self.diff('hello.txt', 'staged')['text'])
        self.assertIn('-staged', self.diff('hello.txt', 'unstaged')['text'])
        self.assertIn('+working', self.diff('hello.txt', 'unstaged')['text'])
        self.assertEqual(before, (self.root / '.git/index').read_bytes())

    def test_untracked_ignored_binary_large_and_no_newline(self):
        self.baseline(); (self.root / '.gitignore').write_text('ignored.txt\n'); (self.root / 'ignored.txt').write_text('private')
        name = '中文 [x].txt' if os.name == 'nt' else '中文 [x]*.txt'
        (self.root / name).write_text('<img src=x>')
        self.assertIn('+<img src=x>\n\\ No newline', self.diff(name, 'untracked')['text'])
        self.assertNotIn('ignored.txt', [e['path'] for e in self.status()['entries']])
        with self.assertRaises(ValueError): self.diff('ignored.txt', 'untracked')
        (self.root / 'binary').write_bytes(b'\x00\xff')
        self.assertEqual(self.diff('binary', 'untracked')['kind'], 'binary')
        (self.root / 'big').write_bytes(b'a' * (MAX_PREVIEW + 1))
        self.assertEqual(self.diff('big', 'untracked')['kind'], 'large')
        self.git('add', 'big')
        self.assertEqual(self.diff('big', 'staged')['kind'], 'large')

    def test_diff_versions_validate_only_matching_inputs_and_never_replace_write_checks(self):
        self.baseline()
        target = self.root / 'hello.txt'
        target.write_text('staged\n'); self.git('add', 'hello.txt')
        target.write_text('working\n')
        other = self.root / 'other.txt'; other.write_text('second\n')
        git = GitWorkspace(self.work)
        initial = git.status()
        self.assertNotIn('keptDiffs', initial)
        with patch.object(git, 'status', side_effect=AssertionError('full status for a diff')):
            staged = git.diff('hello.txt', 'staged', versioned=True)
            working = git.diff('hello.txt', 'unstaged', versioned=True)
            untracked = git.diff('other.txt', 'untracked', versioned=True)
        versions = [item['diffVersion'] for item in (staged, working, untracked)]
        self.assertEqual(len(set(versions)), 3)
        self.assertNotIn('diffVersion', self.diff('hello.txt', 'unstaged'))
        self.assertEqual(git.status(known_diffs=versions), {**initial, 'keptDiffs': sorted(versions)})
        other.write_text('now changed\n')
        changed = git.status(known_diffs=versions)
        self.assertEqual(changed['keptDiffs'], sorted(versions[:2]))
        with self.assertRaisesRegex(ValueError, '仓库已发生变化'):
            git.mutate('stage', initial['version'], 'other.txt', known_diffs=versions)
        result = git.mutate('stage', changed['version'], 'other.txt', limit=200, known_diffs=versions)
        self.assertEqual(result['state']['keptDiffs'], sorted(versions[:2]))
        target.write_text('modified working copy\n')
        self.assertEqual(git.status(known_diffs=versions)['keptDiffs'], versions[:1])
        self.git('add', 'hello.txt')
        self.assertEqual(git.status(known_diffs=versions)['keptDiffs'], [])

    def test_versioned_diff_preserves_rename_and_subproject_boundaries(self):
        child = self.root / 'nested'; child.mkdir()
        (child / 'inside.txt').write_text('before\n')
        self.baseline()
        self.git('mv', 'nested/inside.txt', 'nested/moved.txt')
        self.git('mv', 'hello.txt', 'nested/new.txt')
        git = GitWorkspace(Workspace(child))
        rename = git.diff('moved.txt', 'staged', versioned=True)
        self.assertEqual(rename['oldPath'], 'inside.txt')
        self.assertTrue(rename['metadataOnly'])
        added = git.diff('new.txt', 'staged', versioned=True)
        self.assertIsNone(added['oldPath'])
        self.assertNotIn('-first', added['text'])
        tags = [item['diffVersion'] for item in (rename, added)]
        self.assertEqual(git.status(known_diffs=tags)['keptDiffs'], sorted(tags))
        with self.assertRaises(PermissionError):
            git.diff('../hello.txt', 'staged', versioned=True)

    def test_rename_delete_and_intent_to_add(self):
        self.baseline(); self.git('mv', 'hello.txt', 'renamed.txt')
        entry = self.status()['entries'][0]; self.assertEqual(entry['oldPath'], 'hello.txt')
        self.assertTrue(self.diff('renamed.txt', 'staged')['metadataOnly'])
        (self.root / 'renamed.txt').unlink()
        self.assertIn('-first', self.diff('renamed.txt', 'unstaged')['text'])
        (self.root / 'intent.txt').write_text('intent\n'); self.git('add', '-N', 'intent.txt')
        self.assertIn('+intent', self.diff('intent.txt', 'unstaged')['text'])

    def test_project_subdirectory_scope_and_inherited_git_environment(self):
        self.baseline(); (self.root / 'nested').mkdir(); (self.root / 'nested/file.txt').write_text('nested\n')
        self.git('add', '.'); self.git('commit', '-qm', 'nested')
        (self.root / 'hello.txt').write_text('outside\n'); (self.root / 'nested/file.txt').write_text('inside\n')
        nested = GitWorkspace(Workspace(self.root / 'nested'))
        state = nested.status(); self.assertEqual([e['path'] for e in state['entries']], ['file.txt'])
        self.assertIn('+inside', nested.diff('file.txt', 'unstaged')['text'])
        for path in ('../hello.txt', '/etc/passwd', 'file.txt/../../hello.txt'):
            with self.assertRaises((ValueError, PermissionError)): nested.diff(path, 'unstaged')
        with patch.dict(os.environ, {'GIT_DIR': '/nonexistent', 'GIT_WORK_TREE': '/nonexistent'}):
            self.assertTrue(self.status()['available'])

    def test_conflicts_and_symlink_boundary(self):
        self.baseline(); self.git('checkout', '-qb', 'other'); (self.root / 'hello.txt').write_text('other\n'); self.git('commit', '-qam', 'other')
        self.git('checkout', '-q', 'main'); (self.root / 'hello.txt').write_text('main\n'); self.git('commit', '-qam', 'main')
        self.git('merge', 'other', check=False)
        self.assertTrue(self.status()['entries'][0]['conflict'])
        self.assertIn('<<<<<<<', self.diff('hello.txt', 'conflict')['text'])
        with self.assertRaises(ValueError): self.diff('hello.txt', 'staged')
        (self.root / 'external').symlink_to(self.root.parent / 'private.txt')
        (self.root.parent / 'private.txt').write_text('secret')
        with self.assertRaises((ValueError, OSError)): self.diff('external', 'untracked')

    def test_configured_filters_are_not_executed(self):
        self.baseline(); marker = self.root / 'filter-ran'
        (self.root / '.gitattributes').write_text('hello.txt filter=fixture\n')
        self.git('config', 'filter.fixture.clean', 'touch filter-ran; cat')
        self.git('config', 'filter.fixture.required', 'true')
        (self.root / 'hello.txt').write_text('changed content\n')
        self.status(); self.diff('hello.txt', 'unstaged')
        self.assertFalse(marker.exists())
        self.assertEqual(self.git('config', 'filter.fixture.required').stdout.strip(), b'true')

    def test_nonrepo_and_missing_git(self):
        plain = Path(self.temp.name) / 'plain'; plain.mkdir()
        # Stop discovery at this fixture rather than finding the enclosing source repo.
        subprocess.run(['git', 'init', '--bare', '-q', str(plain)], check=True)
        self.assertFalse(GitWorkspace(Workspace(plain)).status()['available'])
        with patch('bridge.features.workspace.workspace.subprocess.Popen', side_effect=FileNotFoundError):
            with self.assertRaisesRegex(ValueError, '未安装 Git'): self.status()

    def test_large_status_pages_and_untracked_groups_keep_full_fingerprint(self):
        folder = self.root / 'bulk'; folder.mkdir()
        for index in range(10000):
            (folder / ('\u6d4b' * 70 + str(index).zfill(5) + '.txt')).touch()
        raw = self.git('status', '--porcelain=v2', '--branch', '-z', '--untracked-files=all').stdout
        self.assertGreater(len(raw), 2 * 1024 * 1024)
        owner = GitWorkspace(self.work)
        grouped = owner.status(limit=200, collapse_untracked=True)
        self.assertEqual(grouped['counts']['untracked'], 10000)
        self.assertEqual(len(grouped['entries']), 1)
        self.assertEqual(grouped['entries'][0]['path'], 'bulk/')
        self.assertEqual(grouped['entries'][0]['count'], 10000)
        self.assertTrue(grouped['entries'][0]['directory'])
        first = owner.status(limit=200, section='untracked', untracked_path='bulk/', version=grouped['version'])
        second = owner.status(limit=200, offset=200, section='untracked', untracked_path='bulk/', version=first['version'])
        self.assertEqual(first['nextOffset'], 200)
        self.assertEqual(len(second['entries']), 200)
        self.assertEqual(first['version'], second['version'])
        self.assertFalse(set(e['path'] for e in first['entries']) & set(e['path'] for e in second['entries']))
        (self.root / second['entries'][0]['path']).write_text('changed after listing')
        with self.assertRaisesRegex(ValueError, '已发生变化'):
            owner.status(limit=200, offset=400, version=first['version'])
        with self.assertRaisesRegex(ValueError, '已发生变化'):
            owner.mutate('stage-all', first['version'], limit=200)
        self.assertEqual(self.git('diff', '--cached').stdout, b'')

    def test_paged_mutations_and_commit_cover_all_staged_files(self):
        self.baseline()
        for index in range(240):
            (self.root / ('file-' + str(index).zfill(3) + '.txt')).write_text('fixture')
        owner = GitWorkspace(self.work)
        before = owner.status(limit=30)
        self.assertEqual(len(before['entries']), 30)
        staged = owner.mutate('stage-all', before['version'], limit=30)['state']
        self.assertEqual(staged['counts']['staged'], 240)
        self.assertEqual(len(staged['entries']), 30)
        review = owner.status(limit=30, offset=210, section='staged', version=staged['version'])
        self.assertEqual(len(review['entries']), 30)
        self.assertEqual(review['counts']['staged'], 240)
        result = owner.mutate('commit', review['version'], message='All staged files', limit=30)
        self.assertEqual(result['state']['counts']['total'], 0)
        names = self.git('ls-tree', '-r', '--name-only', 'HEAD').stdout.splitlines()
        self.assertEqual(len(names), 241)
        for bad in (True, 0, 201, '20'):
            with self.assertRaises(ValueError):
                owner.mutate('stage-all', result['state']['version'], limit=bad)

    def test_remote_routing_does_not_activate_owner(self):
        self.baseline(); (self.root / 'hello.txt').write_text('remote change\n')
        store = RemoteStore('fixture-host'); store.get = lambda _: {'cwd': str(self.root)}
        bridge = SimpleNamespace(host='remote:fixture', local=False, store=store)
        def execute(alias, source, timeout):
            self.assertEqual(alias, 'fixture-host'); output = io.StringIO()
            with contextlib.redirect_stdout(output): exec(compile(source, '<remote-git>', 'exec'), {})
            return json.loads(output.getvalue())
        with patch('bridge.app.service.ssh_read', side_effect=execute):
            read = lambda action, **options: Bridge.workspace(bridge, support.THREAD, action, options)
            status = read('git-status', view='1')
            self.assertEqual(status['branch'], 'main')
            diff = read('git-diff', path='hello.txt', section='unstaged', versioned=True)
            self.assertIn('+remote change', diff['text'])
            same = read('git-status', view=status['viewVersion'], known_diffs=[diff['diffVersion']])
            self.assertTrue(same['unchanged'])
            self.assertEqual(same['keptDiffs'], [diff['diffVersion']])
            self.assertIn('+first', read('git-commit', revision=status['commit'], first_diff=True)['firstDiff']['text'])

    def mutate(self, action, **params):
        return GitWorkspace(self.work).mutate(action, self.status()['version'], **params)

    def test_management_staging_commit_preserves_unstaged_content(self):
        self.baseline(); path = self.root / 'hello.txt'; path.write_text('staged version\n')
        self.mutate('stage', path='hello.txt'); path.write_text('later working version\n')
        snapshot = self.status()['version']
        result = GitWorkspace(self.work).mutate('commit', snapshot, message='Commit staged content')
        self.assertEqual(result['outcome'], 'success')
        self.assertEqual(self.git('show', 'HEAD:hello.txt').stdout, os.linesep.join(['staged version', '']).encode())
        self.assertEqual(path.read_text(), 'later working version\n')
        self.assertEqual(self.status()['entries'][0]['worktree'], 'M')
        with self.assertRaisesRegex(ValueError, '已发生变化'):
            GitWorkspace(self.work).mutate('commit', snapshot, message='Do not duplicate')
        self.assertEqual(self.git('rev-list', '--count', 'HEAD').stdout.strip(), b'2')
        self.mutate('stage-all'); self.mutate('unstage-all')
        self.assertEqual(self.git('diff', '--cached').stdout, b'')

    def test_management_unborn_unstage_and_deleted_directory(self):
        (self.root / 'new.txt').write_text('first')
        self.mutate('stage', path='new.txt'); (self.root / 'new.txt').write_text('second')
        self.mutate('unstage', path='new.txt')
        self.assertEqual((self.root / 'new.txt').read_text(), 'second')
        self.mutate('stage-all'); self.mutate('commit', message='First commit')
        (self.root / 'folder').mkdir(); (self.root / 'folder/a.txt').write_text('file')
        self.mutate('stage-all'); self.mutate('commit', message='Folder')
        (self.root / 'folder/a.txt').unlink(); (self.root / 'folder').rmdir()
        # Exercise the Windows path-walking fallback on every CI platform.
        with patch('bridge.features.workspace.workspace.os.supports_dir_fd', set()):
            self.mutate('stage', path='folder/a.txt')
        self.assertEqual(self.status()['entries'][0]['index'], 'D')

    def test_management_rejects_stale_state_and_dirty_branch_switch(self):
        self.baseline(); self.mutate('create-branch', branch='feature/demo')
        self.assertEqual(self.status()['branch'], 'feature/demo')
        path = self.root / 'hello.txt'; path.write_text('one')
        stale = self.status()['version']; path.write_text('two changed')
        with self.assertRaisesRegex(ValueError, '已发生变化'):
            GitWorkspace(self.work).mutate('stage', stale, path='hello.txt')
        with self.assertRaisesRegex(ValueError, '未提交'):
            self.mutate('switch-branch', branch='main')
        self.assertEqual(path.read_text(), 'two changed')
        with self.assertRaises(ValueError): self.mutate('reset', branch='main')

    def test_management_merge_conflict_abort_and_resolved_commit(self):
        self.baseline(); self.mutate('create-branch', branch='feature/demo')
        (self.root / 'hello.txt').write_text('feature\n'); self.mutate('stage-all'); self.mutate('commit', message='Feature')
        self.mutate('switch-branch', branch='main')
        (self.root / 'hello.txt').write_text('main\n'); self.mutate('stage-all'); self.mutate('commit', message='Main')
        result = self.mutate('merge', branch='feature/demo')
        self.assertEqual(result['outcome'], 'conflict'); self.assertEqual(self.status()['operation'], 'merge')
        with self.assertRaisesRegex(ValueError, '冲突'): self.mutate('commit', message='Cannot commit unresolved conflict')
        self.mutate('abort-merge'); self.assertEqual((self.root / 'hello.txt').read_text(), 'main\n')
        self.assertIsNone(self.status()['operation'])
        self.mutate('merge', branch='feature/demo'); (self.root / 'hello.txt').write_text('main\n')
        self.mutate('stage-all'); self.assertEqual(self.status()['entries'], [])
        self.mutate('commit', message='Resolve merge while retaining current content')
        self.assertIsNone(self.status()['operation'])
        self.assertEqual(len(self.git('show', '-s', '--format=%P', 'HEAD').stdout.split()), 2)

    def test_history_graph_details_and_first_parent_merge_diff(self):
        self.baseline(); initial = self.git('rev-parse', 'HEAD').stdout.decode().strip()
        self.mutate('create-branch', branch='feature/demo')
        (self.root / 'feature.txt').write_text('feature\n'); self.mutate('stage-all'); self.mutate('commit', message='Feature work')
        self.mutate('switch-branch', branch='main')
        (self.root / 'main.txt').write_text('main\n'); self.mutate('stage-all'); self.mutate('commit', message='Main work')
        self.mutate('merge', branch='feature/demo'); self.git('tag', 'fixture-v1')
        work = GitWorkspace(self.work); history = work.history(limit=2)
        self.assertEqual(len(history['commits']), 2); self.assertTrue(history['hasMore'])
        tip = history['commits'][0]; self.assertEqual(len(tip['parents']), 2); self.assertIn('fixture-v1', tip['refs'])
        self.assertEqual({c['id'] for c in work.history(limit=40)['commits']}, set(self.git('rev-list', '--all').stdout.decode().split()))
        detail = work.commit_detail(tip['id']); self.assertEqual([e['path'] for e in detail['entries']], ['feature.txt'])
        self.assertIn('+feature', work.historical_diff(tip['id'], 'feature.txt')['text'])
        self.assertIn('+first', work.historical_diff(initial, 'hello.txt')['text'])
        with self.assertRaises(ValueError): work.historical_diff(tip['id'], 'hello.txt')
        with self.assertRaises(ValueError): work.commit_detail('--all')
        self.assertEqual(len(work.branches()['branches']), 2)

    def test_conditional_views_validate_fresh_status_and_do_not_mask_stale_mutations(self):
        self.baseline()
        (self.root / 'hello.txt').write_text('pending\n')
        patch_info = operate(str(self.root), 'git-diff', {'path': 'hello.txt', 'section': 'unstaged', 'versioned': True})
        tag = patch_info['diffVersion']
        for action in ('git-status', 'git-history', 'git-branches'):
            first = operate(str(self.root), action, {'view': '1'})
            previous = first.pop('viewVersion')
            self.assertEqual(first, operate(str(self.root), action, {}))
            extra = {'known_diffs': [tag]} if action == 'git-status' else {}
            expected = {'keptDiffs': [tag], 'version': first['version']} if extra else {}
            self.assertEqual(operate(str(self.root), action, {'view': previous, **extra}),
                             {'viewVersion': previous, 'unchanged': True, **expected})
        status = operate(str(self.root), 'git-status', {'view': '1'})
        (self.root / 'hello.txt').write_text('another revision\n')
        same_rows = operate(str(self.root), 'git-status', {'view': status['viewVersion'], 'known_diffs': [tag]})
        self.assertTrue(same_rows['unchanged'])
        self.assertNotIn('entries', same_rows)
        self.assertNotEqual(same_rows['version'], status['version'])
        self.assertEqual(same_rows['keptDiffs'], [])
        (self.root / 'hello.txt').write_text('pending\n')
        tag = operate(str(self.root), 'git-diff', {'path': 'hello.txt', 'section': 'unstaged', 'versioned': True})['diffVersion']
        (self.root / 'new.txt').write_text('another file\n')
        changed = operate(str(self.root), 'git-status', {'view': status['viewVersion'], 'known_diffs': [tag]})
        self.assertNotEqual(status['viewVersion'], changed['viewVersion'])
        self.assertEqual(changed['keptDiffs'], [tag])
        with self.assertRaisesRegex(ValueError, '仓库已发生变化'):
            operate(str(self.root), 'git-action', {'version': status['version'], 'action': 'stage-all'})

    def test_combined_branch_read_uses_one_status_and_detects_ref_only_changes(self):
        self.baseline()
        options = {'limit': 200, 'view': '1', 'include_branches': True}
        with patch.object(GitWorkspace, 'require_repository', side_effect=AssertionError('second status')):
            combined = operate(str(self.root), 'git-status', options)
        self.assertEqual(combined['branches'], operate(str(self.root), 'git-branches', {})['branches'])
        self.git('branch', 'second')
        refreshed = operate(str(self.root), 'git-status', {**options, 'view': combined['viewVersion']})
        self.assertEqual(len(refreshed['branches']), 2)
        self.assertNotEqual(refreshed['viewVersion'], combined['viewVersion'])

    def test_commit_can_include_first_scoped_diff_from_the_same_tree(self):
        child = self.root / 'sub'; child.mkdir()
        (child / 'one.txt').write_text('inside\n')
        (child / 'two.txt').write_text('second\n')
        self.baseline()
        revision = self.git('rev-parse', 'HEAD').stdout.decode().strip()
        git = GitWorkspace(Workspace(child))
        legacy = git.commit_detail(revision)
        self.assertNotIn('firstDiff', legacy)
        with patch.object(git, 'run', wraps=git.run) as run:
            detail = git.commit_detail(revision, first_diff=True)
            self.assertEqual(sum(c.args[0][0] == 'diff-tree' for c in run.call_args_list), 1)
        first = detail.pop('firstDiff')
        self.assertEqual(legacy, detail)
        self.assertEqual(first, git.historical_diff(revision, 'one.txt'))
        self.assertIn('+inside', first['text'])
        with self.assertRaises(ValueError):
            git.historical_diff(revision, 'hello.txt')
        with patch.object(git, 'blob', side_effect=ValueError('unavailable')):
            self.assertEqual(git.commit_detail(revision, first_diff=True), {**legacy, 'firstDiffError': 'unavailable'})
        self.git('commit', '--allow-empty', '-qm', 'empty')
        empty = git.commit_detail(self.git('rev-parse', 'HEAD').stdout.decode().strip(), first_diff=True)
        self.assertEqual(empty['entries'], [])
        self.assertNotIn('firstDiff', empty)

    def test_history_remains_available_when_worktree_status_exceeds_output_limit(self):
        self.baseline()
        (self.root / 'hello.txt').write_text('second\n')
        self.git('add', 'hello.txt'); self.git('commit', '-qm', 'second commit')
        directory = self.root / 'untracked'
        directory.mkdir()
        for index in range(23000):
            (directory / (f'{index:05d}-' + 'x' * 80)).write_text('untracked\n')

        work = GitWorkspace(self.work)
        code, _, truncated = work.run(['status', '--porcelain=v2', '--branch', '-z',
                                       '--untracked-files=all', '--renames',
                                       '--ignore-submodules=dirty', '--', '.'])
        self.assertTrue(truncated, 'fixture reproduces the oversized change-list condition')
        history = work.history(limit=1)
        self.assertEqual(len(history['commits']), 1)
        self.assertTrue(history['hasMore'])
        self.assertEqual(work.commit_detail(history['commits'][0]['id'])['id'], history['commits'][0]['id'])

    def test_management_subdirectory_cannot_commit_other_project_files(self):
        self.baseline(); (self.root / 'nested').mkdir(); (self.root / 'nested/a.txt').write_text('nested')
        self.git('add', 'hello.txt'); (self.root / 'hello.txt').write_text('outside'); self.git('add', 'hello.txt')
        nested = GitWorkspace(Workspace(self.root / 'nested'))
        state = nested.status(); nested.mutate('stage-all', state['version'])
        with self.assertRaisesRegex(ValueError, '仓库根目录'):
            nested.mutate('commit', nested.status()['version'], message='Do not include outside files')
        self.assertIn(b'hello.txt', self.git('diff', '--cached', '--name-only').stdout)
        self.assertEqual(self.git('rev-list', '--count', 'HEAD').stdout.strip(), b'1')

    def test_management_commit_hooks_are_respected_and_failures_keep_index(self):
        self.baseline(); hook = self.root / '.git/hooks/pre-commit'
        hook.write_text('#!/bin/sh\nexit 1\n'); hook.chmod(0o700)
        (self.root / 'hello.txt').write_text('pending'); self.mutate('stage-all')
        with self.assertRaisesRegex(ValueError, '未完成'): self.mutate('commit', message='Blocked by hook')
        self.assertEqual(self.git('rev-list', '--count', 'HEAD').stdout.strip(), b'1')
        self.assertEqual(self.status()['entries'][0]['index'], 'M')


    def test_remote_management_and_history_use_remote_repository(self):
        self.baseline(); (self.root / 'hello.txt').write_text('remote staged change\n')
        store = RemoteStore('fixture-host'); store.get = lambda _: {'cwd': str(self.root)}
        bridge = SimpleNamespace(host='remote:fixture', local=False, store=store)
        def execute(alias, source, timeout):
            self.assertEqual(alias, 'fixture-host'); output = io.StringIO()
            with contextlib.redirect_stdout(output): exec(compile(source, '<remote-git>', 'exec'), {})
            return json.loads(output.getvalue())
        with patch('bridge.app.service.ssh_read', side_effect=execute):
            state = Bridge.workspace(bridge, support.THREAD, 'git-status', {})
            staged = Bridge.workspace(bridge, support.THREAD, 'git-action', {'action':'stage-all', 'version':state['version']})
            committed = Bridge.workspace(bridge, support.THREAD, 'git-action', {'action':'commit', 'version':staged['state']['version'], 'message':'Remote fixture commit'})
            self.assertEqual(committed['outcome'], 'success')
            history = Bridge.workspace(bridge, support.THREAD, 'git-history', {})
            self.assertEqual(history['commits'][0]['subject'], 'Remote fixture commit')

    def test_concurrent_mobile_writes_are_serialized(self):
        self.baseline(); (self.root / 'hello.txt').write_text('pending')
        owner = GitWorkspace(self.work); state = owner.require_repository()
        with owner.mutation_lock():
            with self.assertRaisesRegex(ValueError, '另一个 Git 操作'):
                GitWorkspace(self.work).mutate('stage-all', state['version'])
        self.assertEqual(self.git('diff', '--cached').stdout, b'')

    def test_stage_and_unstage_reject_case_variants_of_git_directory(self):
        self.baseline(); owner = GitWorkspace(self.work); state = owner.require_repository()
        for action in ('stage', 'unstage'):
            for path in ('.git/config', '.GIT/hooks/pre-commit', 'nested/.Git/HEAD'):
                with self.subTest(action=action, path=path):
                    with self.assertRaisesRegex(ValueError, '请选择项目中的变更文件'):
                        owner.mutate(action, state['version'], path)


class GitHttpTests(unittest.TestCase):
    setUpClass = classmethod(support.HttpTests.setUpClass.__func__)
    request = support.HttpTests.request
    login = support.HttpTests.login
    def setUp(self):
        support.HttpTests.setUp(self)
        self.calls = []
        def workspace(thread, action, params):
            self.calls.append((thread, action, params)); return {'available': True, 'entries': []}
        self.server.bridge.workspace = workspace
        self.path = '/api/sessions/' + support.THREAD + '/workspace/'
    def tearDown(self): support.HttpTests.tearDown(self)
    def test_auth_routing_and_no_write_endpoint(self):
        self.assertEqual(self.request('GET', self.path + 'git-status')[0], 401)
        auth = self.login()
        self.assertEqual(self.request('GET', self.path + 'git-status', headers=auth)[0], 200)
        self.assertEqual(self.calls[-1][1:], ('git-status', {}))
        self.assertEqual(self.request('GET', self.path + 'git-diff?path=a.txt&section=staged', headers=auth)[0], 200)
        self.assertEqual(self.calls[-1][2], {'path': 'a.txt', 'section': 'staged'})
        self.assertEqual(self.request('POST', self.path + 'git-diff', {}, auth)[0], 405)
        self.assertEqual(self.request('GET', self.path + 'git-status?host=wrong', headers=auth)[0], 404)
        connection = http.client.HTTPConnection('127.0.0.1', self.port)
        connection.request('GET', '/git-panel.js'); response = connection.getresponse()
        self.assertEqual(response.status, 200); self.assertIn(b'class GitPanel', response.read()); connection.close()

    def test_first_diff_is_opt_in_and_object_ids_are_never_forwarded(self):
        auth = self.login()
        revision = 'b' * 40
        for query, extra in (('', {}), ('&firstDiff=true&oldId=fake&newId=fake', {'first_diff': True})):
            self.assertEqual(self.request('GET', self.path + 'git-commit?revision=' + revision + query, headers=auth)[0], 200)
            self.assertEqual(self.calls[-1][1:], ('git-commit', {'revision': revision, **extra}))

    def test_workspace_validators_follow_all_desktop_and_explicit_entry_routes(self):
        auth = self.login()
        routes = []
        def workspace(provider, sid, **options):
            routes.append((provider, sid))
            return SimpleNamespace(identifier=support.THREAD, workspace=self.server.bridge.workspace)
        manager = SimpleNamespace(workspace_bridge=workspace, uploads=None)
        def select(provider, key, *, require_enabled):
            self.assertTrue(require_enabled)
            self.assertEqual(key, provider + ':' + 'b' * 32)
            return manager
        manager.resolve_instance = select
        self.server.desktop_sessions = manager
        for provider in ('claude', 'deepseek', 'zcode', 'antigravity'):
            for explicit in ((False, True) if provider in ('claude', 'deepseek') else (False,)):
                query = '?sessionId=synthetic&view=1'
                if explicit: query += '&entry=' + provider + ':' + 'b' * 32
                path = '/api/desktop-sessions/' + provider + '/workspace/'
                with self.subTest(provider=provider, explicit=explicit):
                    self.assertEqual(self.request('GET', path + 'git-status' + query + '&includeBranches=true', headers=auth)[0], 200)
                    self.assertEqual(routes[-1], (provider, 'synthetic'))
                    self.assertEqual(self.calls[-1][1:], ('git-status', {'view': '1', 'include_branches': True}))
                    self.assertEqual(self.request('GET', path[:-1] + query + '&scope=host', headers=auth)[0], 200)
                    self.assertEqual(self.calls[-1][1], 'list')
                    self.assertEqual(self.calls[-1][2]['view'], '1')
        manager.resolve_instance = lambda *args, **kwargs: self.fail('invalid entry reached manager')
        self.assertEqual(self.request('GET', '/api/desktop-sessions/claude/workspace?sessionId=s&entry=bad&view=1', headers=auth)[0], 400)

    def test_diff_hints_are_bounded_and_not_accepted_as_write_fields(self):
        auth = self.login()
        tag = 'a' * 24
        self.assertEqual(self.request('GET', self.path + 'git-diff?versioned=true&path=a', headers=auth)[0], 200)
        self.assertEqual(self.calls[-1][2], {'versioned': True, 'path': 'a', 'section': 'unstaged'})
        for value in ['bad', '&keepDiff='.join([tag] * 17)]:
            self.assertEqual(self.request('GET', self.path + 'git-status?keepDiff=' + value, headers=auth)[0], 200)
            self.assertEqual(self.calls[-1][2], {})
        body = {'action': 'stage-all', 'version': 'old'}
        self.assertEqual(self.request('POST', self.path + 'git-action', {**body, 'known_diffs': []}, auth)[0], 400)
        self.assertEqual(self.request('POST', self.path + 'git-action?keepDiff=' + tag, body, auth)[0], 200)
        self.assertEqual(self.calls[-1][2], {**body, 'known_diffs': [tag]})

    def test_status_paging_contract_is_forwarded_without_changing_legacy_calls(self):
        auth = self.login()
        target = self.path + 'git-status?limit=25&offset=50&section=untracked&untrackedPath=bulk%2F&collapseUntracked=true&version=' + 'a' * 64
        self.assertEqual(self.request('GET', target, headers=auth)[0], 200)
        self.assertEqual(self.calls[-1][2], {'limit':25, 'offset':50, 'section':'untracked',
            'untracked_path':'bulk/', 'collapse_untracked':True, 'version':'a' * 64})
        self.assertEqual(self.request('POST', self.path+'git-action', {'action':'stage-all','version':'fixture','limit':25}, auth)[0], 200)
        self.assertEqual(self.calls[-1][2]['limit'], 25)

    def test_mutations_require_csrf_and_explicit_action(self):
        target = self.path + 'git-action'
        auth = self.login()
        self.assertEqual(self.request('GET', target, headers=auth)[0], 405)
        self.assertEqual(self.request('POST', target, {'action':'commit','version':'fixture'}, {'Cookie':auth['Cookie']})[0], 403)
        self.assertEqual(self.request('POST', target, {'action':'commit','version':'fixture'}, {**auth,'Origin':'https://evil.example'})[0], 403)
        self.assertEqual(self.calls, [])
        self.assertEqual(self.request('POST', target, {'action':'stage','version':'fixture','path':'a.txt'}, auth)[0], 200)
        self.assertEqual(self.calls[-1][1], 'git-action')
        self.assertEqual(self.request('POST', target, {'action':'stage','version':'fixture','root':'/outside'}, auth)[0], 400)
