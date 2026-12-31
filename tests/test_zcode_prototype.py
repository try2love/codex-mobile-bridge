import json
import tempfile
import threading
import unittest
import uuid
from pathlib import Path
from unittest.mock import Mock, patch

from bridge.clients.errors import BridgeUnavailable
from bridge.clients.manager import DesktopSessions
from bridge.clients.zcode.adapter import ZCodePrototype, project_files, project_snapshot
from bridge.platforms.macos.loopback import listener_identity

ROOT = Path(__file__).resolve().parents[1]


class ZCodePrototypeTests(unittest.TestCase):
    def test_native_product_turn_clocks_survive_projection_without_guessing_from_messages(self):
        start = 1700000000000
        snapshot = {'sessionId': 'sess_test', 'revision': 1, 'seq': 1, 'logEpoch': 'epoch',
                    'control': {'activeWorks': []}, 'pendingInteractions': [], 'queue': {'items': []},
                    'rows': {'totalCount': 3, 'window': [
                        {'rowId': 1, 'kind': 'turnHeader', 'turnId': 'legacy', 'productTurnId': 'product',
                         'state': 'completedSuccess', 'startedAt': start, 'endedAt': start + 125000, 'activeMs': 60000},
                        {'rowId': 2, 'kind': 'assistantText', 'turnId': 'legacy-followup', 'productTurnId': 'product',
                         'visibility': 'visible', 'text': 'answer', 'createdAt': start + 1000},
                        {'rowId': 3, 'kind': 'assistantText', 'turnId': 'partial',
                         'visibility': 'visible', 'text': 'partial history', 'createdAt': start + 200000},
                    ]}}
        rows = project_snapshot(snapshot, str(self.project))['messages']
        self.assertEqual(rows[0]['turnId'], 'product')
        self.assertEqual(rows[0]['turnStatus'], 'completed')
        self.assertEqual(rows[0]['turnStartedAt'], start)
        self.assertEqual(rows[0]['turnCompletedAt'], start + 125000)
        self.assertEqual(rows[1]['turnId'], 'partial')
        self.assertNotIn('turnStartedAt', rows[1])
        self.assertNotIn('turnCompletedAt', rows[1])
        self.assertNotIn('turnStatus', rows[1])

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.project = self.root / 'project'; self.project.mkdir()
        self.config = {'workspace': str(self.project), 'sessionId': 'sess_test', 'binding': {'owner': 'one'}}

    def manager(self, transport):
        manager = DesktopSessions(self.root / 'state')
        self.addCleanup(manager.close)
        manager.adapters['zcode'] = ZCodePrototype(self.root, self.config, transport=transport)
        manager.config['enabled'] = {'zcode': True}
        manager.locks['zcode'] = threading.RLock()
        for mapping in (manager.read_epochs, manager.read_changes, manager.binding_epochs, manager.binding_changes):
            mapping['zcode'] = 0
        return manager

    def test_full_access_without_checkbox_is_blocked_before_native_dispatch(self):
        transport = Mock(side_effect=AssertionError("native dispatch must not occur"))
        manager = self.manager(transport)
        body = {'id': str(uuid.uuid4()), 'mode': 'yolo', 'confirmed': False}
        receipt = manager.call('zcode', 'access', 'sess_test', body)
        self.assertEqual(receipt['status'], 'blocked')
        self.assertEqual(manager.call('zcode', 'access', 'sess_test', body), receipt)
        transport.assert_not_called()

    def test_shared_receipts_survive_reconnect_and_never_replay_unknown_send(self):
        transport = Mock(side_effect=TimeoutError('accepted but receipt lost'))
        first = self.manager(transport)
        body = {'id': str(uuid.uuid4()), 'text': 'one message'}
        result = first.call('zcode', 'send', 'sess_test', body)
        self.assertEqual(result['status'], 'unknown')
        recovered_transport = Mock()
        recovered = self.manager(recovered_transport)
        self.assertEqual(recovered.call('zcode', 'send', 'sess_test', body), result)
        recovered_transport.assert_not_called()
        self.assertEqual(transport.call_count, 1)
        with self.assertRaisesRegex(ValueError, '相同请求 ID'):
            recovered.call('zcode', 'send', 'sess_test', {**body, 'text': 'different'})

    def test_project_reference_revalidates_shared_boundary(self):
        (self.project / 'file.md').write_text('content')
        outside = self.root / 'outside.md'; outside.write_text('private')
        (self.project / 'escape.md').symlink_to(outside)
        self.assertEqual(project_files(self.project, ['file.md'])[0]['name'], 'file.md')
        for path in ['../outside.md', 'escape.md', str(outside)]:
            with self.assertRaises((ValueError, PermissionError, OSError)):
                project_files(self.project, [path])
        with self.assertRaises(ValueError):
            project_files(self.project, ['file.md', 'file.md'])

    def test_host_attachment_requires_explicit_consent_and_preserves_native_file_order(self):
        sent = []
        def native(request):
            if request['action'] == 'list':
                return {'sessions': [{'id': 'sess_test', 'cwd': str(self.project)}]}
            self.assertEqual(request['action'], 'send')
            sent.append(request['body'])
            return {'status': 'accepted', 'result': {'delivery': 'startNow'}}
        manager = self.manager(native)
        host = self.root / '外部.txt'
        local = self.project / 'project.md'
        host.write_bytes(b'host')
        local.write_bytes(b'project')
        def attachment(path):
            return {'scope': 'host', 'path': path.as_posix(), 'absolutePath': path.as_posix(), 'asAttachment': True}
        def send(*refs):
            return manager.call('zcode', 'send', 'sess_test',
                                {'id': str(uuid.uuid4()), 'text': 'review', 'references': list(refs)})
        for item in ({k: v for k, v in attachment(host).items() if k != 'asAttachment'},
                     dict(attachment(host), asAttachment=1), dict(attachment(host), absolutePath=local.as_posix()),
                     attachment(self.root), dict(attachment(host), scope='project')):
            with self.assertRaises((ValueError, PermissionError)):
                send(item)
        self.assertEqual(sent, [])
        # A project reference cannot silently become a host attachment if
        # the native binding changed to another working directory.
        with self.assertRaises(ValueError):
            project_files(self.project, [], references=[{'path': str(host), 'kind': 'file', 'size': 4}])
        with self.assertRaises(ValueError):
            project_files(self.project, [], references=[{'path': host.as_posix(), 'asAttachment': True, 'size': 5}])
        self.assertEqual(send(attachment(host), {'path': local.name, 'absolutePath': str(local)})['status'], 'accepted')
        self.assertEqual([(x['name'], x['data']) for x in sent[0]['files']],
                         [(host.name, 'aG9zdA=='), (local.name, 'cHJvamVjdA==')])
        self.assertNotIn(str(self.root), json.dumps(sent[0]))
        self.assertNotIn(self.root.as_posix(), json.dumps(sent[0]))
        with self.assertRaises(ValueError):
            send(attachment(host), attachment(host))
        host.unlink()
        host.symlink_to(local)
        with self.assertRaises((ValueError, OSError)):
            send(attachment(host))
        self.assertEqual(len(sent), 1)

    def test_removed_project_does_not_block_plain_text_or_advertise_project_references(self):
        transport = Mock(return_value={'status': 'accepted', 'result': {'delivery': 'startNow'}})
        manager = self.manager(transport)
        self.project.rmdir()
        body = {'id': str(uuid.uuid4()), 'text': 'continue without local project files'}
        result = manager.call('zcode', 'send', 'sess_test', body)
        self.assertEqual(result['status'], 'accepted')
        transport.assert_called_once()
        self.assertEqual(transport.call_args.args[0]['body']['files'], [])

        snapshot = {'sessionId': 'sess_test', 'revision': 1, 'seq': 1, 'logEpoch': 'epoch',
                    'control': {'canStop': False, 'activeWorks': []}, 'rows': {'totalCount': 0, 'window': []},
                    'pendingInteractions': [], 'queue': {'items': []}, 'inputRouting': {'mode': 'startNow'}}
        capabilities = project_snapshot(snapshot, str(self.project))['capabilities']
        self.assertTrue(capabilities['send'])
        self.assertFalse(capabilities['projectReferences'])
        self.assertTrue(capabilities['attachments'])
        self.assertIsNot(capabilities.get('terminal'), False)
        detail = project_snapshot(snapshot, str(self.project))
        self.assertEqual(detail['notice'], '原项目目录已不可用；文字会话仍可继续，项目文件和 Git 暂不可用。')
        with self.assertRaisesRegex(ValueError, '原项目目录不可用'):
            project_files(self.project, ['missing.md'])

        upload = self.root/'upload.bin'; upload.write_bytes(b'uploaded outside the old project')
        uploaded = manager.call('zcode', 'send', 'sess_test', {
            'id': str(uuid.uuid4()), 'text': 'include upload',
            'resolvedFiles': [{'id': 'fixture-upload', 'path': str(upload), 'name': upload.name}]})
        self.assertEqual(uploaded['status'], 'accepted')
        self.assertEqual(transport.call_count, 2)
        self.assertEqual(transport.call_args.args[0]['body']['files'][0]['name'], upload.name)

    def test_removed_zcode_project_has_explicit_workspace_unavailable_state(self):
        manager = self.manager(Mock())
        adapter = Mock()
        manager.adapters['zcode'] = adapter
        adapter.call.return_value = {'sessions': [{'id': 'sess_test', 'cwd': str(self.project)}]}
        self.project.rmdir()
        from bridge.clients.errors import BridgeUnavailable
        with self.assertRaisesRegex(BridgeUnavailable, '项目目录'):
            manager.workspace_bridge('zcode', 'sess_test')

        history = self.root/'native-history'; history.mkdir()
        (history/'tasks-index.sqlite').touch()
        adapter.record_path.return_value = str(history/'tasks-index.sqlite')
        bridge = manager.workspace_bridge('zcode', 'sess_test', host_files=True)
        self.assertIsNone(bridge.root)
        self.assertEqual(bridge.history_path, str(history/'tasks-index.sqlite'))
        self.assertEqual(bridge.workspace('sess_test', 'list', {'scope': 'host'})['path'], history.as_posix())

    def test_wrong_session_and_unbound_write_are_not_dispatched(self):
        transport = Mock()
        adapter = ZCodePrototype(self.root, self.config, transport)
        with self.assertRaises(ValueError): adapter.call('stop', 'another-session', {'id': str(uuid.uuid4())})
        adapter.bindings.clear()
        with self.assertRaisesRegex(Exception, '显式接入'): adapter.call('send', 'sess_test', {'id': str(uuid.uuid4()), 'text': 'hi'})
        transport.assert_not_called()

    def test_explicit_attach_does_not_require_the_stale_binding(self):
        transport = Mock(return_value={'binding': {'owner': 'new'}})
        adapter = ZCodePrototype(self.root, self.config, transport)
        adapter.call('attach', 'sess_test')
        self.assertIsNone(transport.call_args[0][0]['binding'])
        self.assertEqual(adapter.config['binding'], {'owner': 'one'})

    def test_only_explicit_resume_may_switch_from_locked_window_to_debug_connection(self):
        from bridge.clients.errors import BridgeUnavailable, ResumePreflightBlocked
        binding = {'runtime': {'workspaceKey': str(self.project), 'identity': 'runtime'},
                   'clientId': 'client', 'connectionId': 'owner'}
        def native(req):
            if req['action'] == 'target':
                return {'workspace': str(self.project)}
            if req['action'] == 'attach':
                return {'binding': binding, 'subscriptionId': 'lease'}
            raise BridgeUnavailable('回执未知')
        transport = Mock(side_effect=native)
        adapter = ZCodePrototype(self.root, {**self.config, 'dataDirectory': self.root/'v2'}, transport)
        rid = str(uuid.uuid4())
        with patch.object(adapter, '_window_app', return_value='original'), \
                patch.object(adapter, '_live_process', return_value={'pid': 70}), \
                patch.object(adapter, '_resume_window', return_value={'id': rid, 'status': 'ready'}) as window, \
                patch.object(adapter, '_send_window', side_effect=BridgeUnavailable('回执未知')) as send:
            adapter.call('resume', 'sess_test', {'id': rid})
            with self.assertRaisesRegex(BridgeUnavailable, '回执未知'):
                adapter.call('send', 'sess_test', {'id': rid, 'text': 'only once'})
            transport.assert_not_called()
            # Lock only prevents the GUI's explicit resume. An authorized debugger
            # reconnects the same session without unlocking or retrying that input.
            window.side_effect = ResumePreflightBlocked('屏幕已锁定')
            self.assertEqual(adapter.call('resume', 'sess_test', {'id': rid})['status'], 'ready')
            with self.assertRaisesRegex(BridgeUnavailable, '回执未知'):
                adapter.call('send', 'sess_test', {'id': rid, 'text': 'new input'})
            self.assertEqual([c.args[0]['action'] for c in transport.call_args_list], ['target','attach','send'])
            send.assert_called_once()

    def test_only_matching_operation_generation_may_finish_a_pending_restore(self):
        from bridge.clients.errors import ResumePreflightBlocked
        transport = Mock()
        adapter = ZCodePrototype(self.root, {**self.config, 'dataDirectory': str(self.root/'native')}, transport=transport)
        rid = str(uuid.uuid4())
        binding = {'connectionId': 'original', 'clientId': 'client',
                   'runtime': {'workspaceKey': str(self.project), 'identity': 'owner'}}
        transport.side_effect = [{'workspace': str(self.project)}, {'status': 'pending', 'stage': 'restoring', 'progress': 4},
                                 {'binding': binding, 'subscriptionId': 'sub'}]
        with patch.object(adapter, '_live_process', return_value={'pid': 7, 'birth': 'one'}) as owner:
            reply, ticket = adapter.resume_step('sess_test', rid)
            self.assertEqual(reply, {'id': rid, 'status': 'pending', 'stage': 'restoring', 'progress': 4})
            self.assertNotIn('sess_test', adapter.debug_sessions)
            for session, operation in [('sess_other', rid), ('sess_test', str(uuid.uuid4()))]:
                with self.assertRaises(ResumePreflightBlocked):
                    adapter.resume_step(session, operation, ticket)
            owner.return_value = {'pid': 7, 'birth': 'other'}
            with self.assertRaises(ResumePreflightBlocked):
                adapter.resume_step('sess_test', rid, ticket)
            owner.return_value = {'pid': 7, 'birth': 'one'}
            self.assertEqual(adapter.resume_step('sess_test', rid, ticket), ({'status': 'ready', 'id': rid}, None))
        calls = [c.args[0] for c in transport.call_args_list]
        self.assertEqual([q['action'] for q in calls], ['target', 'attach', 'attach'])
        self.assertFalse(calls[1]['body']['observe']); self.assertTrue(calls[2]['body']['observe'])
        self.assertEqual(adapter.binding, binding)

    def test_project_root_replacement_is_rejected(self):
        self.project.rename(self.root / 'original')
        outside = self.root / 'replacement'; outside.mkdir()
        (outside / 'file.md').write_text('different project')
        self.project.symlink_to(outside, target_is_directory=True)
        with self.assertRaisesRegex(ValueError, '项目目录已变化'):
            project_files(str(self.project), ['file.md'])

    @patch('bridge.clients.zcode.adapter.Workspace')
    def test_attachment_total_is_bounded_before_native_transfer(self, workspace):
        workspace.return_value.root = self.project
        workspace.return_value.read.return_value = {'name': 'file', 'size': 12 * 1024 * 1024, 'data': ''}
        with self.assertRaisesRegex(ValueError, '总量'):
            project_files(self.project, ['one', 'two'])

    def test_projection_keeps_stable_ids_native_attachments_and_partial_history(self):
        snapshot = {'sessionId': 'sess_test', 'revision': 1, 'seq': 2, 'logEpoch': 'epoch',
            'control': {'canStop': False, 'activeWorks': []}, 'pendingInteractions': [],
            'rows': {'totalCount': 3, 'window': [
                {'rowId': 1, 'kind': 'userInput', 'visibility': 'visible', 'text': 'file',
                 'attachments': [{'fileName': 'file.md', 'mime': 'text/markdown', 'bytes': 2, 'ref': 'native'}]},
                {'rowId': 2, 'kind': 'assistantText', 'visibility': 'hidden', 'text': 'hidden'}]}}
        first = project_snapshot(snapshot, str(self.project))
        snapshot['seq'] = 3
        self.assertEqual(first['messages'], project_snapshot(snapshot, str(self.project))['messages'])
        self.assertEqual(first['messages'][0]['attachments'], [{'name': 'file.md', 'mime': 'text/markdown', 'size': 2}])
        self.assertTrue(first['history']['hasMore'])

    def test_context_usage_uses_current_native_window_not_cumulative_tokens(self):
        snapshot = {'sessionId': 'sess_test', 'revision': 1, 'seq': 2, 'logEpoch': 'epoch',
                    'control': {}, 'pendingInteractions': [], 'rows': {'totalCount': 0, 'window': []},
                    'config': {'model': 'Flash'}, 'usage': {'contextWindow': {
                        'usedTokens': 28522, 'maxTokens': 1000000}, 'cumulative': {'inputTokens': 9000000}}}
        session = project_snapshot(snapshot, str(self.project))['session']
        self.assertEqual(session['contextUsage'], {'usedTokens': 28522, 'contextWindow': 1000000,
                                                 'measurement': 'native', 'model': 'Flash'})
        self.assertEqual(session['contextUsageStatus'], 'available')
        snapshot['usage']['contextWindow'].update(cache={'cacheReadTokens': 150, 'private': 'secret',
                                                          'inputTokens': True}, autoCompactThresholdTokens=900000)
        reading = project_snapshot(snapshot, str(self.project))['session']['contextUsage']
        self.assertEqual(reading['cache'], {'cacheReadTokens': 150})
        self.assertEqual(reading['autoCompactThresholdTokens'], 900000)
        snapshot['usage']['contextWindow'] = None
        session = project_snapshot(snapshot, str(self.project))['session']
        self.assertIsNone(session['contextUsage'])
        self.assertEqual(session['contextUsageStatus'], 'unavailable')
        snapshot['usage']['contextWindow'] = {'usedTokens': 0, 'maxTokens': 1000000}
        self.assertEqual(project_snapshot(snapshot, str(self.project))['session']['contextUsage']['usedTokens'], 0)

    def test_new_project_binding_and_file_reads_do_not_use_the_anchor_directory(self):
        new = self.root / 'new-project'; new.mkdir(); (new / 'test.md').write_text('new project')
        (self.project / 'test.md').write_text('old project')
        transport = Mock(return_value={'status': 'accepted', 'result': {'id': 'sess_new'},
                                      'workspace': str(new), 'binding': {'owner': 'new-project'}})
        adapter = ZCodePrototype(self.root, self.config, transport)
        result = adapter.call('create', body={'id': str(uuid.uuid4()), 'projectKey': 'registered',
                              'firstMessage': 'test', 'directoryProject': {'cwd': str(new)}})
        self.assertNotIn('binding', result)
        transport.return_value = {'status': 'accepted'}
        adapter.call('send', 'sess_new', {'id': str(uuid.uuid4()), 'text': 'read', 'projectFiles': ['test.md']})
        request = transport.call_args[0][0]
        self.assertEqual(request['workspace'], str(new))
        self.assertEqual(request['binding'], {'owner': 'new-project'})
        import base64
        self.assertEqual(base64.b64decode(request['body']['files'][0]['data']), b'new project')
        self.assertEqual(adapter.config['binding'], {'owner': 'one'})

    def test_created_sessions_keep_their_verified_scope_beside_an_existing_anchor(self):
        owner = {'pid': 7, 'birth': 'one'}
        (self.root/'tasks-index.sqlite').touch()
        for same_project in (True, False):
            with self.subTest(same_project=same_project):
                project = self.project if same_project else self.root
                binding = {'clientId': 'native', 'connectionId': 'connection',
                           'runtime': {'identity': 'runtime', 'workspaceKey': str(project)}}
                snapshot = {'sessionId': 'sess_new', 'revision': 1, 'seq': 2, 'logEpoch': 'epoch',
                            'control': {'canStop': False, 'activeWorks': []},
                            'rows': {'totalCount': 0, 'window': []}, 'pendingInteractions': [],
                            'queue': {'items': []}, 'inputRouting': {'mode': 'startNow'}}
                transport = Mock(side_effect=lambda request: {
                    'status': 'accepted', 'result': {'id': 'sess_new'},
                    'workspace': str(project), 'binding': binding} if request['action'] == 'create'
                    else {'snapshot': snapshot})
                adapter = ZCodePrototype(self.root, {**self.config, 'dataDirectory': str(self.root)},
                                         transport, pipe=Mock())
                adapter.application_create = True
                adapter.process = adapter.application_owner = owner
                adapter.debug_sessions.add('sess_test')
                result = adapter.call('create', body={'id': str(uuid.uuid4()),
                    'projectKey': str(project), 'firstMessage': 'new chat'})
                self.assertEqual(result['status'], 'accepted')
                self.assertEqual(adapter.sid, 'sess_test')
                self.assertEqual(adapter.workspace, str(self.project))
                self.assertEqual(adapter.application_owner, owner)
                with patch.object(adapter, '_live_process', return_value=owner), \
                        patch('bridge.clients.zcode.reply_metadata.native_reply_models', return_value={}):
                    self.assertFalse(adapter.inventory_status()['connected'])
                    detail = adapter.call('detail', 'sess_new')
                    self.assertTrue(detail['session']['runtimeKnown'])
                    self.assertTrue(detail['capabilities']['send'])
                    self.assertEqual(detail['session'].get('controlScope'), 'session')
                    self.assertEqual(detail['session']['connectionState'], 'ready')
                    self.assertEqual(transport.call_args.args[0]['binding'], binding)

                    snapshot['queue'] = None
                    unknown = adapter.call('detail', 'sess_new')
                    self.assertFalse(unknown['session']['runtimeKnown'])
                    self.assertFalse(unknown['capabilities']['send'])
                    self.assertFalse(any(unknown['capabilities']['sendModes'].values()))

    def test_created_session_without_binding_does_not_claim_a_live_session(self):
        transport = Mock(return_value={'status': 'accepted', 'result': {'id': 'sess_new'},
                                      'workspace': str(self.root)})
        adapter = ZCodePrototype(self.root, self.config, transport, pipe=Mock())
        adapter.application_create = True
        adapter.call('create', body={'id': str(uuid.uuid4()), 'projectKey': str(self.root),
                                     'firstMessage': 'new chat'})
        self.assertNotIn('sess_new', adapter.debug_sessions)
        transport.reset_mock()
        with self.assertRaisesRegex(BridgeUnavailable, '显式接入'):
            adapter.call('send', 'sess_new', {'id': str(uuid.uuid4()), 'text': 'do not dispatch'})
        transport.assert_not_called()

    def test_created_session_registration_is_retired_with_its_original_process(self):
        owner = {'pid': 7, 'birth': 'one'}
        transport = Mock(return_value={'status': 'accepted', 'result': {'id': 'sess_new'},
                                      'workspace': str(self.root), 'binding': {'owner': 'one'}})
        adapter = ZCodePrototype(self.root, self.config, transport, pipe=Mock())
        adapter.application_create = True
        adapter.process = adapter.application_owner = owner
        adapter.call('create', body={'id': str(uuid.uuid4()), 'projectKey': str(self.root),
                                     'firstMessage': 'new chat'})
        self.assertIn('sess_new', adapter.debug_sessions)
        replacement = {'pid': 7, 'birth': 'other'}
        adapter._adopt_process(replacement)
        self.assertFalse(adapter.debug_sessions)
        self.assertFalse(adapter.bindings)
        self.assertFalse(adapter.application_create)
        transport.reset_mock()
        with patch.object(adapter, '_live_process', return_value=replacement), \
                self.assertRaisesRegex(BridgeUnavailable, '连接原会话'):
            adapter.call('send', 'sess_new', {'id': str(uuid.uuid4()), 'text': 'do not dispatch'})
        transport.assert_not_called()

    def test_new_project_requires_explicit_binding_after_adapter_restart(self):
        new = str(self.root / 'new-project')
        transport = Mock(return_value={'sessions': [{'id': 'sess_new', 'cwd': new}]})
        adapter = ZCodePrototype(self.root, self.config, transport)
        adapter.call('list')
        transport.reset_mock()
        with self.assertRaisesRegex(Exception, '显式接入'):
            adapter.call('send', 'sess_new', {'id': str(uuid.uuid4()), 'text': 'test'})
        transport.assert_not_called()

    def test_delivery_feedback_uses_native_admission_instead_of_requested_mode(self):
        ack = {'status': 'accepted', 'result': {'type': 'inputAccepted', 'delivery': 'queue'}}
        transport = Mock(return_value=ack)
        adapter = ZCodePrototype(self.root, self.config, transport)
        body = {'id': str(uuid.uuid4()), 'text': 'guide', 'mode': 'steer'}
        self.assertEqual(adapter.call('send', 'sess_test', body)['status'], 'queued')
        self.assertEqual(transport.call_args[0][0]['body']['mode'], 'steer')
        ack['result']['delivery'] = 'startNow'
        self.assertEqual(adapter.call('send', 'sess_test', {**body, 'mode': 'queue'})['status'], 'accepted')

    def test_mac_compatibility_preflight_only_accepts_explicitly_absent_listener(self):
        from bridge.platforms.macos.loopback import listener_identity
        with patch('bridge.platforms.macos.loopback.subprocess.run') as run:
            run.return_value = Mock(returncode=1, stdout='', stderr='')
            self.assertIsNone(listener_identity(17742, '/Applications/ZCode.app/Contents/MacOS/ZCode', required=False))
            run.return_value.stderr = 'lsof failed'
            with self.assertRaises(ValueError):
                listener_identity(17742, '/Applications/ZCode.app/Contents/MacOS/ZCode', required=False)

    @patch('bridge.platforms.macos.loopback.Native')
    @patch('bridge.platforms.macos.loopback.subprocess.run')
    @patch('os.getuid', return_value=501, create=True)
    def test_endpoint_rejects_non_loopback_or_wrong_process(self, _uid, run, native):
        run.return_value = Mock(returncode=0, stdout='p123\nn*:17742\n')
        with self.assertRaises(ValueError): listener_identity(17742, '/Applications/ZCode.app/Contents/MacOS/ZCode')
        native.assert_not_called()
        run.return_value.stdout = 'p123\nn127.0.0.1:17742\n'
        native.return_value.identity.return_value = {'uid': -1, 'zombie': False, 'image': '/wrong'}
        with self.assertRaises(ValueError): listener_identity(17742, '/Applications/ZCode.app/Contents/MacOS/ZCode')
        native.return_value.terminate.assert_not_called()


if __name__ == '__main__':
    unittest.main()
