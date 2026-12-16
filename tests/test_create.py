import json
import os
import subprocess
import sys
import tempfile
import unittest
import uuid
from pathlib import Path
from unittest.mock import Mock, patch

from bridge.features.sessions.create import CreationUnavailable, create_empty, save_new_thread, rename_thread, open_in_desktop, CreationError
from bridge.features.sessions.create import project_directory, project_directory_listing
from bridge.clients.codex.remote import AppHosts
from bridge.app.service import Bridge

ROOT = Path(__file__).resolve().parents[1]


class CreationTests(unittest.TestCase):
    def test_local_creation_never_reads_unrelated_ssh_projects(self):
        self.bridge.hosts.hosts = lambda: {'ssh:offline': {'alias': 'fixture-offline'}}
        original = self.bridge.for_host
        def selected(host):
            self.assertEqual(host, 'local', 'Local creation must not access SSH')
            return original(host)
        with patch.object(self.bridge, 'for_host', side_effect=selected), \
             patch('bridge.app.service.create_empty', return_value=self.tid):
            self.bridge.create_chat('local|p', 'Local', str(uuid.uuid4()))

    def test_new_directory_can_create_cli_without_existing_cli_history(self):
        self.bridge.store.list = lambda **kwargs: []
        root = str(self.root.resolve())
        cli = self.bridge.register_project(root, kind='cli')
        desktop = self.bridge.register_project(root)
        self.assertNotEqual(cli['key'], desktop['key'])
        rows = self.bridge.projects()
        self.assertEqual({row['type'] for row in rows if row['cwd'] == root}, {'cli', 'desktop'})
        with patch.object(self.bridge.cli_sessions, 'create', return_value={
                'id': self.tid, 'modelProvider': 'fixture-provider', 'cwd': root}) as create, \
             patch('bridge.app.service.open_in_desktop') as opened:
            self.bridge.create_chat(cli['key'], 'New CLI', str(uuid.uuid4()), kind='cli')
            self.assertEqual(create.call_args.args, (root, 'New CLI'))
            opened.assert_not_called()

    def test_new_cli_directory_is_revalidated_before_runtime_dispatch(self):
        project = self.bridge.register_project(str(self.root.resolve()), kind='cli')
        self.bridge.directory_projects.rows[project['key']]['directoryIdentity']['inode'] += 1
        with patch.object(self.bridge.cli_sessions, 'create') as create:
            with self.assertRaisesRegex(ValueError, '已变化'):
                self.bridge.create_chat(project['key'], 'Changed CLI', str(uuid.uuid4()), kind='cli')
            create.assert_not_called()

    def test_project_environments_include_hosts_without_any_saved_project(self):
        self.bridge.hosts.state = lambda: {}
        self.bridge.hosts.hosts = lambda: {'ssh:empty': {'alias': 'fixture-ssh', 'displayName': 'Empty SSH'}}
        environments = self.bridge.project_environments()
        self.assertEqual({(row['type'], row['host']) for row in environments},
            {('desktop', 'local'), ('cli', 'local'), ('desktop', 'ssh:empty'), ('cli', 'ssh:empty')})

    def test_cli_directory_creation_refuses_cached_bridge_for_reassigned_ssh_alias(self):
        host = 'ssh:reassigned'
        configured = {host: {'alias': 'old-host', 'displayName': 'Selected SSH'}}
        self.bridge.hosts.hosts = lambda: configured
        self.bridge.hosts.projects = lambda: []
        self.bridge.store.list = lambda **kwargs: []
        cached = self.bridge.for_host(host)
        cached.store.list = lambda **kwargs: []
        self.assertEqual(cached.cli_sessions.alias, 'old-host')
        configured[host] = {'alias': 'new-host', 'displayName': 'Selected SSH'}
        identity = {'cwd': '/new-project', 'device': 7, 'inode': 11}
        with patch('bridge.app.service.ssh_read', return_value=identity):
            project = self.bridge.register_project('/new-project', host=host, kind='cli')
        request = str(uuid.uuid4())
        with patch('bridge.app.service.ssh_read') as preflight, \
             patch.object(cached.cli_sessions, 'create') as create:
            with self.assertRaisesRegex(ValueError, 'SSH 主机配置已变化'):
                self.bridge.create_chat(project['key'], 'New host project', request, kind='cli')
            preflight.assert_not_called()
            create.assert_not_called()
        self.assertNotIn(request, self.bridge.creations)
        # A stale owner may remain cached but must never be returned for the new alias.
        self.assertIs(self.bridge.remote_bridges[host], cached)
        with self.assertRaisesRegex(ValueError, 'SSH 主机配置已变化'):
            self.bridge.for_host(host)
        configured[host]['alias'] = 'old-host'
        self.assertIs(self.bridge.for_host(host), cached)

    def test_directory_browser_lists_only_folders_and_creates_inside_fresh_parent(self):
        root = self.root.resolve()
        (root/'folder').mkdir(); (root/'.hidden').mkdir(); (root/'file.txt').write_text('keep')
        listing = project_directory_listing(str(root))
        self.assertIn('folder', [r['name'] for r in listing['directories']])
        self.assertNotIn('file.txt', [r['name'] for r in listing['directories']])
        self.assertNotIn('.hidden', [r['name'] for r in listing['directories']])
        self.assertIn('.hidden', [r['name'] for r in project_directory_listing(str(root), True)['directories']])
        child = project_directory_listing(str(root), name='new folder', identity=listing['identity'])
        self.assertEqual(Path(child['path']), root/'new folder')
        self.assertEqual(child['parent'], str(root))
        with self.assertRaisesRegex(ValueError, '已存在'):
            project_directory_listing(str(root), name='folder', identity=listing['identity'])
        for name in ('../outside', 'bad/name', 'bad\\name', '..'):
            with self.assertRaises(ValueError): project_directory_listing(str(root), name=name, identity=listing['identity'])
        with self.assertRaisesRegex(ValueError, '已变化'):
            project_directory_listing(str(root), name='never-created', identity={})
        self.assertFalse((root/'never-created').exists())
        self.assertEqual((root/'file.txt').read_text(), 'keep')

    def test_explicit_directory_registration_and_chat_creation_survive_restart(self):
        path = self.root/'chosen-project'
        project = self.bridge.register_project(str(path.resolve()), True)
        self.assertTrue(path.is_dir())
        def registered(cwd):
            self.bridge.hosts.projects = lambda: [{'key': 'local|chosen', 'host': 'local',
                'name': 'chosen-project', 'cwd': cwd}]
        with patch('bridge.app.service.create_empty', return_value=self.tid) as create, \
             patch('bridge.app.service.open_in_desktop'), \
             patch('bridge.app.service.open_project_in_desktop', side_effect=registered) as opened_project:
            self.bridge.create_chat(project['key'], 'Chosen directory', str(uuid.uuid4()))
            self.assertEqual(Path(create.call_args.args[2]), path.resolve())
            opened_project.assert_called_once_with(str(path.resolve()))
        self.bridge.close()
        self.bridge = Bridge(self.root, self.root/'data')
        self.assertEqual(self.bridge.projects()[0]['cwd'], str(path.resolve()))

    def test_directory_validation_never_creates_without_explicit_option_or_overwrites_files(self):
        path = self.root/'new-project'
        with self.assertRaises(ValueError): project_directory(str(path.resolve()))
        self.assertFalse(path.exists())
        with self.assertRaises(ValueError): project_directory(str((path/'child').absolute()), True)
        self.assertFalse(path.exists())
        identity = project_directory(str(path.resolve()), True)
        file = path/'keep.txt'; file.write_text('preserved')
        self.assertEqual(project_directory(str(path.resolve()), True), identity)
        self.assertEqual(file.read_text(), 'preserved')
        for value in ('relative/path', 'x\x00y', str(file.resolve())):
            with self.assertRaises(ValueError): project_directory(value, True)
        with self.assertRaisesRegex(ValueError, '已变化'):
            project_directory(str(path.resolve()), expected={**identity, 'inode': identity['inode']+1})

    def test_changed_registered_directory_aborts_before_native_creation(self):
        project = self.bridge.register_project(str(self.root.resolve()))
        self.bridge.directory_projects.rows[project['key']]['directoryIdentity']['inode'] += 1
        with patch('bridge.app.service.create_empty') as create:
            with self.assertRaisesRegex(ValueError, '已变化'):
                self.bridge.create_chat(project['key'], 'Changed path', str(uuid.uuid4()))
            create.assert_not_called()

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=ROOT/'.tmp')
        self.root = Path(self.temp.name)
        self.bridge = Bridge(self.root, self.root/'data')
        self.bridge.hosts.state = lambda: {'local-projects': {'p': {'id': 'p', 'name': 'Test', 'rootPaths': [str(self.root)]}}}
        self.bridge.ipc.connect = lambda: None
        self.tid = str(uuid.uuid4())

    def test_rename_persists_name_updates_live_view_and_validates_input(self):
        from bridge.app.service import LiveSession
        session = LiveSession(self.tid)
        session.state = {'id': self.tid, 'title': 'Old'}
        self.bridge.live[self.tid] = session
        with patch.object(self.bridge.store, 'get', return_value={'id': self.tid}), patch('bridge.app.service.rename_thread') as rename:
            result = self.bridge.rename(self.tid, '  New title  ')
            self.assertEqual(result['title'], 'New title')
            self.assertEqual(session.view()['title'], 'New title')
            self.assertEqual(rename.call_args.args[2:], (self.tid, 'New title'))
            for value in ('', ' ', 'x'*121, 'x\ny', 'x\x7fy', 'x\x85y', 'x\u2028y', 'x\u2029y', None):
                with self.assertRaises(ValueError):
                    self.bridge.rename(self.tid, value)
            self.assertEqual(rename.call_count, 1)
            rename.side_effect = CreationError('failed')
            with self.assertRaises(CreationError):
                self.bridge.rename(self.tid, 'Rejected')
            self.assertEqual(session.view()['title'], 'New title')

    def test_remote_rename_uses_remote_runtime_and_clears_list_cache(self):
        from bridge.clients.codex.remote import RemoteStore
        self.bridge.store = RemoteStore('test-host')
        self.bridge.store.cache['old'] = 'cached'
        title = 'quoted " title $()'
        with patch.object(self.bridge.store, 'get', return_value={'id': self.tid}), patch('bridge.app.service.ssh_read', return_value={'ok': True}) as remote:
            self.bridge.rename(self.tid, title)
            self.assertEqual(remote.call_args.args[0], 'test-host')
            self.assertIn('rename_thread(runtime, home', remote.call_args.args[1])
            self.assertNotIn(title, remote.call_args.args[1])
            self.assertFalse(self.bridge.store.cache)

    def tearDown(self):
        self.bridge.close()
        self.temp.cleanup()

    def test_duplicate_creation_and_restart_reuse_original_thread(self):
        request = str(uuid.uuid4())
        with patch('bridge.app.service.create_empty', return_value=self.tid) as create, patch('bridge.app.service.open_in_desktop') as opened:
            first = self.bridge.create_chat('local|p', 'Phone test', request)
            second = self.bridge.create_chat('local|p', 'Phone test', request)
            self.assertEqual(first['id'], second['id'])
            self.assertEqual(create.call_count, 1)
            self.assertEqual(opened.call_args.args, (self.tid, 'local'))
            self.bridge.close()
            self.bridge = Bridge(self.root, self.root/'data')
            self.bridge.hosts.projects = lambda: [{'key':'local|p','host':'local','cwd':str(self.root)}]
            self.assertEqual(self.bridge.create_chat('local|p', 'Phone test', request)['id'], self.tid)
            self.assertEqual(create.call_count, 1)
            with self.assertRaises(ValueError):self.bridge.create_chat('local|p', 'Other', request)

    def test_creation_model_identity_and_choice_are_part_of_the_durable_request(self):
        selected = {'model': 'fixture-model', 'effort': 'low', 'modelCatalogIdentity': 'account-scope'}
        catalog = {'models': [{'id': 'fixture-model', 'efforts': ['low', 'high']}], 'cache': {'identity': 'account-scope'}}
        request = str(uuid.uuid4())
        with patch.object(self.bridge, 'creation_models', return_value=catalog), \
             patch.object(self.bridge, '_complete_creation_settings'), \
             patch('bridge.app.service.create_empty', return_value=self.tid) as create, patch('bridge.app.service.open_in_desktop'):
            self.bridge.create_chat('local|p', 'Model test', request, model_options=selected)
            self.bridge.create_chat('local|p', 'Model test', request, model_options={**selected, 'modelCatalogIdentity': 'new-precondition'})
            self.bridge.create_chat('local|p', 'Model test', request, model_options=selected)
            self.assertEqual(create.call_count, 1)
            self.assertEqual(create.call_args.kwargs['model'], 'fixture-model'); self.assertEqual(create.call_args.kwargs['effort'], 'low')
            with self.assertRaisesRegex(ValueError, '不同内容'):
                self.bridge.create_chat('local|p', 'Model test', request, model_options={**selected, 'effort': 'high'})
            with self.assertRaisesRegex(ValueError, '账号或运行环境'):
                self.bridge.create_chat('local|p', 'Changed account', str(uuid.uuid4()), model_options={**selected, 'modelCatalogIdentity': 'other'})
            self.assertEqual(create.call_count, 1)

    def test_independent_chat_needs_no_saved_project_and_is_idempotent(self):
        self.bridge.hosts.state = lambda: {}
        request = str(uuid.uuid4())
        with patch('bridge.app.service.create_empty', return_value=self.tid) as create, patch('bridge.app.service.open_in_desktop'):
            first = self.bridge.create_chat('local|independent', 'No project', request)
            second = self.bridge.create_chat('local|independent', 'No project', request)
            self.assertEqual(first['id'], second['id'])
            self.assertEqual(create.call_count, 1)
            directory = Path(create.call_args.args[2])
            self.assertTrue(directory.is_dir())
            self.assertEqual(directory, (self.root / 'data/independent-chats' / request).resolve())
        with patch('bridge.app.service.create_empty', side_effect=CreationError('unknown')) as create:
            request = str(uuid.uuid4())
            for _ in range(2):
                with self.assertRaises(CreationError): self.bridge.create_chat('local|independent', 'Unknown', request)
            self.assertEqual(create.call_count, 1)

    def test_independent_directory_failure_is_safe_to_retry(self):
        request = str(uuid.uuid4())
        with patch('bridge.features.sessions.create.Path.mkdir', side_effect=PermissionError('read only')):
            with self.assertRaises(CreationUnavailable): self.bridge.create_chat('local|independent', 'Retry', request)
        self.assertNotIn(request, self.bridge.creations)
        with patch('bridge.app.service.create_empty', return_value=self.tid) as create, patch('bridge.app.service.open_in_desktop'):
            self.bridge.create_chat('local|independent', 'Retry', request)
            self.assertEqual(create.call_count, 1)

    def test_unknown_result_is_not_replayed(self):
        request = str(uuid.uuid4())
        with patch('bridge.app.service.create_empty', side_effect=CreationError('timeout')) as create:
            with self.assertRaises(CreationError):self.bridge.create_chat('local|p', 'Test', request)
            with self.assertRaisesRegex(CreationError, '避免重复'):self.bridge.create_chat('local|p', 'Test', request)
            self.assertEqual(create.call_count, 1)
            self.assertNotIn('id', json.loads(self.bridge.creations_path.read_text())[request])

    def test_failed_desktop_open_keeps_created_id(self):
        with patch('bridge.app.service.create_empty', return_value=self.tid), patch('bridge.app.service.open_in_desktop', side_effect=OSError()):
            result = self.bridge.create_chat('local|p', 'Test', str(uuid.uuid4()))
            self.assertEqual(result['id'], self.tid)
            self.assertFalse(result['opened'])

    def test_blocked_desktop_open_reuses_created_id_after_retry_and_gateway_restart(self):
        request = str(uuid.uuid4())
        with patch('bridge.app.service.create_empty', return_value=self.tid) as create, \
             patch('bridge.app.service.open_in_desktop', side_effect=CreationError('桌面暂不可交互')) as opened:
            for _ in range(2):
                result = self.bridge.create_chat('local|p', 'Test', request)
                self.assertEqual(result['id'], self.tid)
                self.assertFalse(result['opened'])
            self.assertEqual(json.loads(self.bridge.creations_path.read_text())[request]['id'], self.tid)
            self.bridge.close()
            self.bridge = Bridge(self.root, self.root/'data')
            self.bridge.hosts.projects = lambda: [{'key': 'local|p', 'host': 'local', 'cwd': str(self.root)}]
            opened.side_effect = None
            result = self.bridge.create_chat('local|p', 'Test', request)
            self.assertEqual(result['id'], self.tid)
            self.assertTrue(result['opened'])
            create.assert_called_once()

    def test_unnamed_new_thread_retains_its_native_section(self):
        request = Mock(return_value={})
        save_new_thread(request, {'id': self.tid, 'sectionId': 'native-initial-section'}, '')
        request.assert_called_once_with('thread/section/move', {'threadId': self.tid, 'sectionId': 'native-initial-section'})

    def test_blank_chat_name_reaches_native_creation_without_a_placeholder(self):
        with patch('bridge.app.service.create_empty', return_value=self.tid) as create, \
             patch('bridge.app.service.open_in_desktop'):
            attempt = str(uuid.uuid4())
            first = self.bridge.create_chat('local|p', '  ', attempt)
            second = self.bridge.create_chat('local|p', '', attempt)
        self.assertEqual(first['id'], second['id'])
        self.assertEqual(create.call_count, 1)
        self.assertEqual(create.call_args.args[3], '')

    def test_only_saved_project_and_valid_title_are_accepted(self):
        with patch('bridge.app.service.create_empty') as create:
            for project,title,request in [('unknown','ok',str(uuid.uuid4())),('local|p',None,str(uuid.uuid4())),('local|p','a'*121,str(uuid.uuid4())),('local|p','ok',None)]:
                with self.assertRaises(ValueError):self.bridge.create_chat(project,title,request)
            create.assert_not_called()

    def test_cli_creation_uses_known_cli_directory_and_never_opens_desktop(self):
        cwd = str(self.root)
        self.bridge.store.list = lambda **kwargs: [{'origin': 'cli', 'cwd': cwd}]
        project = next(p for p in self.bridge.projects() if p['type'] == 'cli')
        with patch.object(self.bridge.cli_sessions, 'create', return_value={'id': self.tid, 'cwd': cwd,
                'modelProvider': 'openai', 'turns': [], 'requests': []}) as created, \
             patch('bridge.app.service.open_in_desktop') as opened:
            request = str(uuid.uuid4())
            first = self.bridge.create_chat(project['key'], 'CLI chat', request, kind='cli')
            second = self.bridge.create_chat(project['key'], 'CLI chat', request, kind='cli')
            self.assertEqual(first['id'], self.tid)
            self.assertEqual(second['id'], self.tid)
            self.assertFalse(first['opened'])
            self.assertEqual(created.call_args.args, (cwd, 'CLI chat'))
            self.assertIn('on_start', created.call_args.kwargs)
            self.assertIn('on_created', created.call_args.kwargs)
            opened.assert_not_called()
        with self.assertRaises(ValueError):
            self.bridge.create_chat(project['key'], 'CLI chat', request, kind='desktop')

    def test_cli_creation_does_not_replay_unknown_started_request(self):
        from bridge.clients.codex.app_server import AppServerUnavailable
        self.bridge.store.list = lambda **kwargs: [{'origin': 'cli', 'cwd': str(self.root)}]
        project = next(p for p in self.bridge.projects() if p['type'] == 'cli')
        request = str(uuid.uuid4())
        def uncertain(cwd, title, on_start, on_created):
            on_start()
            raise AppServerUnavailable('timeout after thread/start')
        with patch.object(self.bridge.cli_sessions, 'create', side_effect=uncertain) as create:
            with self.assertRaises(AppServerUnavailable):
                self.bridge.create_chat(project['key'], 'CLI chat', request, kind='cli')
            with self.assertRaises(CreationError):
                self.bridge.create_chat(project['key'], 'CLI chat', request, kind='cli')
            self.assertEqual(create.call_count, 1)

    def test_remote_creation_keeps_host_and_literal_payload(self):
        host='remote-ssh-discovered:test'
        self.bridge.hosts.state=lambda:{'remote-projects':[{'id':'r','hostId':host,'remotePath':'/remote/project'}],
                                      'codex-managed-remote-connections':[{'hostId':host,'alias':'test'}]}
        with patch('bridge.clients.codex.remote.RemoteStore.list', return_value=[]), \
             patch('bridge.app.service.ssh_read', return_value={'id':self.tid}) as remote, \
             patch('bridge.app.service.open_in_desktop') as opened:
            result=self.bridge.create_chat(host+'|r', 'quoted " title $()', str(uuid.uuid4()))
            self.assertEqual(result['host'],host)
            self.assertEqual(remote.call_args.args[0],'test')
            self.assertNotIn('quoted " title $()',remote.call_args.args[1])
            self.assertIn('create_empty(runtime, home',remote.call_args.args[1])
            opened.assert_called_once_with(self.tid,host)

    def test_runtime_only_initializes_creates_names_and_materializes(self):
        script=self.root/'runtime.py'
        log=self.root/'calls.json'
        script.write_text('''import json,sys
from pathlib import Path
calls=[]
for line in sys.stdin:
 r=json.loads(line);calls.append(r)
 if 'id' not in r:continue
 result={'thread':{'id':''' + repr(self.tid) + '''}} if r['method']=='thread/start' else {}
 print(json.dumps({'id':r['id'],'result':result}),flush=True)
Path(''' + repr(str(log)) + ''').write_text(json.dumps(calls))
''',encoding='utf-8')
        real_popen=subprocess.Popen
        def spawn(argv,**kwargs):
            self.assertEqual(argv,['runtime','app-server','--listen','stdio://'])
            if os.name == 'nt':
                self.assertEqual(kwargs.get('creationflags'),subprocess.CREATE_NO_WINDOW)
            return real_popen([sys.executable,str(script)],**kwargs)
        with patch('bridge.features.sessions.create.subprocess.Popen',side_effect=spawn):
            self.assertEqual(create_empty('runtime',self.root,str(self.root),'test'),self.tid)
        calls=json.loads(log.read_text())
        self.assertEqual([c['method'] for c in calls],['initialize','initialized','thread/start','thread/name/set','thread/read'])
        self.assertEqual(calls[-1]['params'],{'threadId':self.tid,'includeTurns':True})
        self.assertEqual(calls[2]['params'],{'cwd':str(self.root),'ephemeral':False})
        with patch('bridge.features.sessions.create.subprocess.Popen',side_effect=spawn):
            self.assertEqual(create_empty('runtime',self.root,str(self.root),''),self.tid)
        calls=json.loads(log.read_text())
        self.assertEqual([c['method'] for c in calls],['initialize','initialized','thread/start','thread/section/move','thread/read'])
        self.assertEqual(calls[3]['params'],{'threadId':self.tid,'sectionId':None})
        with patch('bridge.features.sessions.create.subprocess.Popen',side_effect=spawn):
            rename_thread('runtime', self.root, self.tid, 'Renamed')
        calls=json.loads(log.read_text())
        self.assertEqual([c['method'] for c in calls], ['initialize','initialized','thread/name/set'])
        self.assertEqual(calls[-1]['params'], {'threadId': self.tid, 'name': 'Renamed'})

    def test_deep_link_encodes_host_and_never_invokes_shell(self):
        with patch('bridge.features.sessions.create.sys.platform','darwin'),patch('bridge.features.sessions.create.subprocess.run') as run:
            open_in_desktop(self.tid,'remote:test & other')
            self.assertEqual(run.call_args.args[0],['open','codex://threads/'+self.tid+'?hostId=remote%3Atest+%26+other'])
            self.assertNotIn('shell',run.call_args.kwargs)

    @unittest.skipUnless(os.name == 'nt', 'Windows desktop URL handler')
    def test_windows_deep_link_uses_registered_handler(self):
        with patch('bridge.features.sessions.create.os.startfile') as opened:
            open_in_desktop(self.tid,'remote:test & other')
            opened.assert_called_once_with('codex://threads/'+self.tid+'?hostId=remote%3Atest+%26+other')
