import tempfile
import threading
import unittest
import uuid
from pathlib import Path
from unittest.mock import AsyncMock, Mock, patch

from bridge.clients.claude.adapter import Claude
import bridge.clients.claude.model as claude_model
from bridge.clients.errors import BridgeUnavailable
from bridge.clients.manager import DesktopSessions
from bridge.clients.claude.mailbox import CONNECTOR_REVISION, FileDesktop, MAX_REQUEST

ROOT = Path(__file__).resolve().parents[1]


class ClaudeNativeModes(unittest.TestCase):
    def test_modes_use_observed_native_permission_and_keep_goal_unsupported(self):
        adapter = Claude.__new__(Claude)
        row = {'status': 'idle', 'requests': [], 'permissionMode': 'default'}
        def call(action, sid=None, body=None, **kwargs):
            if action == 'detail': return {'session': dict(row), 'capabilities': {'permissions': True}}
            row['permissionMode'] = body['mode']; return {'status': 'accepted'}
        adapter._call = Mock(side_effect=call)
        self.assertTrue(adapter.call('detail', 'session')['capabilities']['plan'])
        self.assertFalse(adapter.call('detail', 'session')['capabilities']['goal'])
        adapter.call('work-mode', 'session', {'mode': 'plan'})
        self.assertEqual(adapter.call('detail', 'session')['session']['collaborationMode'], 'plan')
        row['status'] = 'active'
        with self.assertRaises(ValueError): adapter.call('work-mode', 'session', {'mode': 'default'})
        row['status'] = 'idle'
        adapter.call('work-mode', 'session', {'mode': 'default'})
        self.assertEqual(row['permissionMode'], 'default')


class ClaudeContract(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=ROOT/'.tmp'); self.addCleanup(self.temp.cleanup)
        self.adapter = Claude(Path(self.temp.name)/'adapter')
        self.adapter.cli = Mock()
        self.adapter.cli.profile_resolver.return_value = None
        self.adapter.cli.listing.return_value = {'connected': False, 'sessions': []}
        self.adapter.cli.contains.return_value = False
        self.adapter.cli.status.return_value = {'cliAvailable': False, 'cliAuthReady': False}
        self.rows = {'code': {'sessionId': 'code-native', 'cwd': '/project', 'model': 'api/code', 'effort': 'high', 'permissionMode': 'default', 'isRunning': True},
                     'cowork': {'sessionId': 'cowork-native', 'cwd': '/vm/work', 'userSelectedFolders': ['/host/project'], 'model': 'api/cowork'}}
        self.calls = []
        self.adapter.desktop = Mock(connected=True, capabilities={kind: ['getAll', 'mobileList', 'mobileDetail', 'mobileHistory' if kind == 'code' else 'mobileTranscriptWindow', 'sendMessage', 'setModel', 'setEffort', 'setPermissionMode', 'getSupportedCommands', 'start'] for kind in self.rows})
        self.adapter.desktop.call = AsyncMock(side_effect=self.call)

    async def call(self, kind, method, *args, **kwargs):
        self.calls.append((kind, method, args))
        if method == 'mobileList': return {surface: [dict(row)] for surface, row in self.rows.items()}
        if method == 'getSession': return dict(self.rows[kind])
        if method == 'mobileDetail':
            return {'session': dict(self.rows[kind]), 'contextUsageStatus': 'unsupported', 'transcript': [
                {'type': 'assistant', 'message': {'role': 'assistant', 'model': 'actual-model', 'content': 'answer'}}]}
        if method == 'mobileCatalog': return {'models': [{'id': self.rows[kind]['model'], 'name': 'Model', 'efforts': ['low', 'high'], 'defaultEffort': 'high'}], 'capabilities': {'models': True, 'effort': True}, 'skills': []}
        if method == 'setEffort': self.rows[kind]['effort'] = args[1]
        if method == 'setModel': self.rows[kind]['model'] = args[1]
        if method == 'setPermissionMode': self.rows[kind]['permissionMode'] = args[1]; return True
        if method == 'start': return {'sessionId': 'new-native'}
        if method == 'mobileAccount': return {'provider': 'claude', 'readOnly': True, 'canManage': False, 'current': {'kind': 'api', 'label': 'Fixture'}}

    def sid(self, kind='code'): return claude_model.gateway_id(kind, self.rows[kind]['sessionId'])

    async def test_live_watch_reads_only_the_native_session_not_the_transcript(self):
        await self.adapter.listing()
        self.calls.clear()
        for kind in ('code', 'cowork'):
            self.rows[kind].update(isRunning=True, pendingToolPermissions=[{'requestId': 'approval', 'input': 'private'}])
            state = await self.adapter.dispatch('watch-activity', self.sid(kind), {})
            self.assertEqual(state, {'status': 'active', 'requests': True})
            self.rows[kind].update(isRunning=False, pendingToolPermissions=[])
            self.assertEqual(await self.adapter.dispatch('watch-activity', self.sid(kind), {}),
                             {'status': 'idle', 'requests': False})
        self.assertEqual([method for _, method, _ in self.calls], ['getSession'] * 4)

    async def test_desktop_skill_uses_session_command_and_rechecks_before_send(self):
        commands = [{'name': 'pkg:review', 'description': 'Review', 'content': 'PRIVATE'},
                    {'name': 'color'}, {'name': 'compact'}, {'name': 'remote-control'},
                    {'name': 'private', 'userInvocable': False}, {'name': 'blocked', 'enabled': False},
                    {'name': 'other', 'builtin': True}, {'name': 'invalid\nname'}]
        async def call(kind, method, *args, **kwargs):
            if method == 'getSupportedCommands':
                self.assertEqual(args, ({'sessionId': self.rows[kind]['sessionId']},))
                return commands
            return await self.call(kind, method, *args, **kwargs)
        self.adapter.desktop.call.side_effect = call
        for kind in ('code', 'cowork'):
            with self.subTest(kind=kind):
                self.calls.clear()
                commands[0]['userInvocable'] = True
                result = await self.adapter.dispatch('catalog', self.sid(kind), {'section': 'skills'})
                self.assertEqual([s['id'] for s in result['skills']], ['pkg:review'])
                self.assertNotIn('PRIVATE', str(result))
                self.assertFalse(any(method == 'mobileCatalog' for _, method, _ in self.calls))
                body = {'id': str(uuid.uuid4()), 'text': 'check\nlines', 'plugins': ['pkg:review']}
                await self.adapter.dispatch('send', self.sid(kind), body)
                self.assertEqual([args[1] for _, method, args in self.calls if method == 'sendMessage'],
                                 ['/pkg:review check\nlines'])
                self.assertEqual(body['text'], 'check\nlines')
                self.calls.clear()
                commands[0]['userInvocable'] = False
                for ids in (body['plugins'], ['color'], ['other'], ['private'], ['blocked'], ['compact'],
                            ['pkg:review', 'other'], [{}]):
                    with self.assertRaises(ValueError):
                        await self.adapter.dispatch('send', self.sid(kind), {**body, 'plugins': ids})
                self.assertFalse(any(method == 'sendMessage' for _, method, _ in self.calls))

    async def test_manual_model_and_effort_use_native_setters_and_readback_on_both_surfaces(self):
        original = self.call
        async def call(kind, method, *args, **kwargs):
            if method == 'mobileCatalog':
                return {'models': [], 'capabilities': {'models': False, 'effort': False}}
            return await original(kind, method, *args, **kwargs)
        self.adapter.desktop.call.side_effect = call
        for kind in ('code', 'cowork'):
            result = await self.adapter.dispatch('catalog', self.sid(kind), {'section': 'models'})
            self.assertTrue(result['capabilities']['models'])
            self.assertTrue(result['capabilities']['manualEffort'])
            await self.adapter.dispatch('settings', self.sid(kind), {'model': 'new-model', 'effort': 'high', 'manualEffort': True})
            self.assertEqual(self.rows[kind]['model'], 'new-model')
            self.assertEqual(self.rows[kind]['effort'], 'high')

    async def test_desktop_context_suffix_requires_a_unique_catalog_choice_and_readback(self):
        choices = ['api/large']
        async def call(kind, method, *args, **kwargs):
            if method == 'mobileCatalog':
                return {'models': [{'id': mid, 'efforts': ['high', 'low']} for mid in choices]}
            result = await self.call(kind, method, *args, **kwargs)
            if method == 'setModel':
                self.rows[kind]['model'] = args[1] + '[1m]'
            return result

        self.adapter.desktop.call.side_effect = call
        for kind in ('code', 'cowork'):
            sid = self.sid(kind)
            await self.adapter.dispatch('settings', sid, {'model': 'api/large', 'effort': 'high'})
            self.assertEqual(self.rows[kind]['model'], 'api/large[1m]')
            self.assertEqual(claude_model.session(kind, self.rows[kind])['modelCatalogAlias'],
                             {'source': 'api/large[1m]', 'id': 'api/large'})
            self.calls.clear()
            await self.adapter.dispatch('settings', sid, {'model': 'api/large', 'effort': 'high'})
            self.assertEqual([method for _, method, _ in self.calls], ['getSession', 'getSession'])
            await self.adapter.dispatch('settings', sid, {'model': 'api/large', 'effort': 'low'})
            self.assertEqual(self.rows[kind]['effort'], 'low')
            self.assertFalse(any(method == 'setModel' for _, method, _ in self.calls))
            with self.assertRaisesRegex(BridgeUnavailable, '未确认模型设置'):
                await self.adapter.dispatch('settings', sid, {'model': 'api/large', 'manualModel': True})
        choices.append('api/large[1m]')
        with self.assertRaisesRegex(BridgeUnavailable, '未确认模型设置'):
            await self.adapter.dispatch('settings', self.sid(), {'model': 'api/large'})
        for identifier in ('[1m]', 'api/a[1m][1m]', 'api/x[1M]', 'api/other'):
            self.assertNotIn('modelCatalogAlias', claude_model.session('code', {'sessionId': 'x', 'model': identifier}))

    async def test_settings_stop_after_an_explicit_refusal_and_check_the_readback_session(self):
        async def refuse(kind, method, *args, **kwargs):
            if method == 'setModel':
                return {'applied': False}
            return await self.call(kind, method, *args, **kwargs)
        self.adapter.desktop.call.side_effect = refuse
        with self.assertRaisesRegex(BridgeUnavailable, '未确认模型设置'):
            await self.adapter.dispatch('settings', self.sid(), {'model': 'other', 'effort': 'low'})
        self.assertFalse(any(method == 'setEffort' for _, method, _ in self.calls))

        for wrong in ({'sessionId': 'wrong', 'model': 'api/code', 'effort': 'low'}, None):
            reads = 0
            async def observe(kind, method, *args, **kwargs):
                nonlocal reads
                if method == 'getSession':
                    reads += 1
                    if reads == 2:
                        return wrong
                return await self.call(kind, method, *args, **kwargs)
            self.adapter.desktop.call.side_effect = observe
            with self.assertRaises(BridgeUnavailable):
                await self.adapter.dispatch('settings', self.sid(), {'model': 'api/code', 'effort': 'low'})

    async def test_catalog_failure_preserves_explicit_cached_selection_and_readback(self):
        original = self.call
        async def call(kind, method, *args, **kwargs):
            if method == 'mobileCatalog':
                raise BridgeUnavailable('catalog temporarily unavailable')
            return await original(kind, method, *args, **kwargs)
        self.adapter.desktop.call.side_effect = call
        for kind in ('code', 'cowork'):
            await self.adapter.dispatch('settings', self.sid(kind), {'model': 'exact/custom-model', 'effort': 'high'})
            self.assertEqual(self.rows[kind]['model'], 'exact/custom-model')
            self.assertEqual(self.rows[kind]['effort'], 'high')

    async def test_unconfirmed_manual_selection_never_claims_success(self):
        async def call(kind, method, *args, **kwargs):
            if method == 'setModel': return False
            return await self.call(kind, method, *args, **kwargs)
        self.adapter.desktop.call.side_effect = call
        with self.assertRaisesRegex(BridgeUnavailable, '未确认模型设置'):
            await self.adapter.dispatch('settings', self.sid(), {'model': 'unconfirmed-model'})

    async def test_effort_only_update_does_not_require_resubmitting_model(self):
        await self.adapter.dispatch('settings', self.sid(), {'effort': 'low'})
        self.assertEqual(self.rows['code']['effort'], 'low')
        self.assertFalse(any(method == 'setModel' for _, method, _ in self.calls))

    async def test_images_and_request_uuid_reach_correct_surface_positions(self):
        image = {'url': 'data:image/png;base64,aGVsbG8=', 'name': 'fixture.png'}
        identifier = '82e2abf7-2265-4d21-aea4-19fcc076b6e9'
        await self.adapter.dispatch('send', self.sid(), {'text': 'hi', 'id': identifier, 'mode': 'steer', 'resolvedImages': [image]})
        args = next(args for kind, method, args in self.calls if method == 'sendMessage')
        self.assertEqual(args[2], [{'mimeType': 'image/png', 'base64': 'aGVsbG8=', 'filename': 'fixture.png'}])
        self.assertEqual(args[5], 'now'); self.assertEqual(args[7], identifier)

    async def test_cowork_image_only_uuid_and_no_steering(self):
        body = {'text': '', 'id': str(uuid.uuid4()), 'resolvedImages': [{'url': 'data:image/jpeg;base64,aGVsbG8='}]}
        await self.adapter.dispatch('send', self.sid('cowork'), body)
        args = next(args for kind, method, args in self.calls if method == 'sendMessage')
        self.assertEqual(args, ('cowork-native', '', [{'mimeType': 'image/jpeg', 'base64': 'aGVsbG8='}], None, body['id']))
        self.calls.clear()
        with self.assertRaisesRegex(ValueError, 'Cowork'):
            await self.adapter.dispatch('send', self.sid('cowork'), {**body, 'mode': 'steer'})
        self.assertFalse(any(method == 'sendMessage' for _, method, _ in self.calls))

    async def test_project_references_use_native_mentions_without_upload_bytes(self):
        mount = Path(self.temp.name) / 'project'
        self.rows['cowork']['userSelectedFolders'] = [str(mount)]
        path = (mount / '中文 文件.md').as_posix()
        for kind in ('code', 'cowork'):
            self.calls.clear()
            body = {'text': '检查文件', 'id': str(uuid.uuid4()), 'resolvedReferences': [
                {'path': path, 'name': '中文 文件.md', 'kind': 'file'}]}
            await self.adapter.dispatch('send', self.sid(kind), body)
            args = next(args for _, method, args in self.calls if method == 'sendMessage')
            mention = f'@"{path}"' if kind == 'code' else '@' + path
            self.assertEqual(args[1], '检查文件\n\n' + mention)
            self.assertIsNone(args[2]); self.assertIsNone(args[4] if kind == 'code' else args[3])
            self.assertEqual(body['text'], '检查文件')

    async def test_cowork_rechecks_the_original_host_mount_before_dispatch(self):
        mount = Path(self.temp.name) / 'project'
        self.rows['cowork']['userSelectedFolders'] = [str(mount)]
        body = {'text': 'review', 'id': str(uuid.uuid4()), 'resolvedReferences': [
            {'path': (mount.parent / 'project-copy/file.md').as_posix(), 'name': 'file.md', 'kind': 'file'}]}
        with self.assertRaisesRegex(ValueError, 'Cowork'):
            await self.adapter.dispatch('send', self.sid('cowork'), body)
        self.assertFalse(any(method == 'sendMessage' for _, method, _ in self.calls))

    async def test_invalid_effort_cannot_partially_change_model(self):
        async def call(kind, method, *args, **kwargs):
            if method == 'mobileCatalog':
                return {'models': [{'id': 'another'}], 'capabilities': {'models': True}}
            return await self.call(kind, method, *args, **kwargs)
        self.adapter.desktop.call.side_effect = call
        with self.assertRaisesRegex(ValueError, '思考强度'):
            await self.adapter.dispatch('settings', self.sid('cowork'), {'model': 'another', 'effort': ''})
        self.assertFalse(any(method in ('setEffort', 'setModel') for _, method, _ in self.calls))

    async def test_known_native_efforts_are_checked_even_for_manual_input(self):
        for kind in ('code', 'cowork'):
            with self.subTest(kind=kind), self.assertRaisesRegex(ValueError, '不支持'):
                await self.adapter.dispatch('settings', self.sid(kind), {'model': self.rows[kind]['model'],
                    'effort': 'other', 'manualEffort': True})
        self.assertFalse(any(method in ('setEffort', 'setModel') for _, method, _ in self.calls))

    async def test_effort_reset_uses_native_surface_semantics(self):
        await self.adapter.dispatch('settings', self.sid(), {'effort': ''})
        self.assertIsNone(self.rows['code']['effort'])
        await self.adapter.dispatch('settings', self.sid('cowork'), {'effort': ''})
        self.assertEqual(self.rows['cowork']['effort'], 'high')

    async def test_create_requires_message_and_uses_cowork_folders(self):
        projects = await self.adapter.dispatch('projects', None, {})
        self.assertTrue(projects['createRequiresMessage'])
        project = next(p for p in projects['projects'] if p['surface'] == 'cowork')
        self.assertEqual(project['cwd'], '/host/project')
        with self.assertRaises(ValueError): await self.adapter.dispatch('create', None, {'projectKey': project['key']})
        await self.adapter.dispatch('create', None, {'projectKey': project['key'], 'title': 'Test', 'firstMessage': 'Hello'})
        args = next(args for kind, method, args in self.calls if method == 'start')[0]
        self.assertEqual(args['message'], 'Hello'); self.assertEqual(args['userSelectedFolders'], ['/host/project']); self.assertNotIn('cwd', args)
        self.adapter.cli.create.assert_not_called()
        self.adapter.cli.listing.assert_not_called()

    async def test_account_has_no_session_dependency(self):
        value = await self.adapter.dispatch('account', None, {})
        self.assertEqual(value['current']['label'], 'Fixture')
        self.assertEqual(self.calls, [('code', 'mobileAccount', ())])

    async def test_permissions_are_observed_after_change(self):
        value = await self.adapter.dispatch('access', self.sid(), {})
        self.assertEqual(value['mode'], 'default')
        self.assertTrue(any(o['value'] == 'plan' for o in value['options']))
        await self.adapter.dispatch('access', self.sid(), {'mode': 'plan'})
        self.assertEqual(self.rows['code']['permissionMode'], 'plan')

    async def test_permission_rejection_or_unobserved_change_is_not_accepted(self):
        for accepted in (False, True):
            async def call(kind, method, *args, **kwargs):
                if method == 'setPermissionMode': return accepted
                return await self.call(kind, method, *args, **kwargs)
            self.adapter.desktop.call.side_effect = call
            with self.assertRaisesRegex(BridgeUnavailable, '未确认权限设置'):
                await self.adapter.dispatch('access', self.sid(), {'mode': 'plan'})

    def test_null_cowork_folders_are_empty(self):
        self.assertEqual(claude_model.session('cowork', {'sessionId': 'id', 'userSelectedFolders': None})['folders'], [])

    def test_shutdown_state_requires_real_runtime_evidence(self):
        for raw, known in [({}, False), ({'isRunning': False}, True), ({'turnRunning': False}, True),
                           ({'isRunning': 'false'}, False), ({'lifecycleState': 'running'}, True)]:
            self.assertIs(claude_model.session('code', {'sessionId': 'id', **raw})['runtimeKnown'], known)
        self.assertEqual(claude_model.session('cowork', {'sessionId': 'id', 'turnRunning': False, 'isRunning': True})['status'], 'active')

    async def test_detail_distinguishes_mode_and_actual_message_model(self):
        value = await self.adapter.dispatch('detail', self.sid('cowork'), {})
        self.assertEqual(value['session']['mode'], 'cowork')
        self.assertFalse(value['capabilities']['steer'])
        self.assertEqual(value['messages'][0]['model'], 'actual-model')

    async def test_batched_list_and_detail_need_only_two_mailbox_round_trips(self):
        async def call(kind, method, *args, **kwargs):
            self.calls.append((kind, method, args))
            if method == 'mobileList': return {surface: [row] for surface, row in self.rows.items()}
            if method == 'mobileDetail': return {'session': self.rows[kind], 'transcript': [], 'contextUsageStatus': 'unsupported'}
            raise AssertionError('unnecessary unbatched read: '+method)
        self.adapter.desktop.call.side_effect = call
        listing = await self.adapter.dispatch('list', None, {})
        detail = await self.adapter.dispatch('detail', self.sid(), {})
        self.assertEqual([method for _, method, _ in self.calls], ['mobileList', 'mobileDetail'])
        self.assertTrue(listing['complete'])
        self.assertEqual(listing['coverage'], {'code': True, 'cowork': True, 'cli': False})
        self.assertEqual(detail['session']['id'], self.sid())

    async def test_missing_surface_never_claims_complete_activity_coverage(self):
        self.adapter.desktop.capabilities['cowork'] = []
        value = await self.adapter.dispatch('list', None, {})
        self.assertFalse(value['complete'])
        self.assertEqual(value['coverage'], {'code': True, 'cowork': False, 'cli': False})


class DesktopActionContract(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=ROOT/'.tmp'); self.addCleanup(self.temp.cleanup)
        self.manager = DesktopSessions(Path(self.temp.name)); self.addCleanup(self.manager.close)
        self.adapter = Mock()
        self.adapter.call.return_value = {'status': 'accepted'}
        self.manager.adapters['claude'] = self.adapter

    def test_account_and_permission_reads_do_not_claim_mutation_receipts(self):
        self.adapter.desktop.connected = True
        self.adapter.setup_cancel = threading.Event()
        self.adapter.connection_probe_failed = False
        store = Mock()
        store.lock = threading.RLock()
        store._current.return_value = ('official', 'fixture-login', None)
        store.models.return_value = {'models': [], 'groups': []}
        with patch.object(self.manager, '_account_model_identity', return_value='fixture-account'), \
                patch.object(self.manager, '_account_store', return_value=store), \
                patch.object(self.manager, '_account_model_live', return_value=True):
            self.manager.call('claude', 'account')
            self.manager.call('claude', 'access', 'session')
        self.assertEqual(self.manager.db.execute('SELECT COUNT(*) FROM requests').fetchone()[0], 0)
        self.assertEqual(self.adapter.call.call_count, 2)

    def test_permission_changes_are_at_most_once(self):
        body = {'id': str(uuid.uuid4()), 'mode': 'plan'}
        self.manager.call('claude', 'access', 'session', body)
        self.manager.call('claude', 'access', 'session', body)
        self.assertEqual(self.adapter.call.call_count, 1)
        with self.assertRaisesRegex(ValueError, '相同请求 ID'):
            self.manager.call('claude', 'access', 'session', {**body, 'mode': 'default'})

    def test_image_only_send_accepted_but_empty_send_never_dispatched(self):
        body = {'id': str(uuid.uuid4()), 'text': ''}
        for extra in ({}, {'resolvedImages': []}):
            with self.assertRaises(ValueError): self.manager.call('claude', 'send', 'session', {**body, **extra})
        self.adapter.call.assert_not_called()
        self.manager.call('claude', 'send', 'session', {**body, 'resolvedImages': [{'url': 'data:image/png;base64,aGVsbG8='}]})
        self.assertEqual(self.adapter.call.call_count, 1)

    async def test_oversize_request_keeps_last_readable_file(self):
        desktop = FileDesktop(Path(self.temp.name), 'test-token')
        path = Path(self.temp.name)/'request.json'
        original = path.read_bytes()
        request = {'type': 'request', 'args': ['文字' * 32]}
        exact_size = len(desktop.pack({**request, 'connectorRevision': CONNECTOR_REVISION}).encode('utf-8'))
        with patch('bridge.clients.claude.mailbox.MAX_REQUEST', exact_size - 1):
            with self.assertRaisesRegex(ValueError, '10 MiB'): desktop.write(request)
        self.assertEqual(path.read_bytes(), original)
        with patch('bridge.clients.claude.mailbox.MAX_REQUEST', exact_size): desktop.write(request)
        self.assertEqual(len(path.read_bytes()), exact_size)
        self.assertEqual(MAX_REQUEST, 10485760)

    def test_respond_guards_null_inputs_and_never_leaves_unknown_receipt(self):
        # 桌面端 pendingToolPermissions 携带 input: null 时应安全归一为空字典。
        null_input_row = claude_model.session('code', {
            'sessionId': 'native-null', 'pendingToolPermissions': [
                {'requestId': 'req-null', 'toolName': 'AskUserQuestion', 'input': None}]})
        self.assertEqual(null_input_row['requests'][0]['input'], {})

        # 绑定真实 Claude 适配器：非法 answers / decision 应在发出 IPC 前被拦截为 blocked，
        # 不应在 requests.sqlite 中残留 unknown 并阻塞后续归档。
        import asyncio
        loop = asyncio.new_event_loop()
        loop_thread = threading.Thread(target=loop.run_forever, daemon=True)
        loop_thread.start()
        adapter = Claude(Path(self.temp.name)/'real-claude', auto_connect=False)
        adapter.loop = loop
        adapter.thread = loop_thread
        sid = claude_model.gateway_id('code', 'native-1')
        adapter.index = {sid: {'backend': 'code', 'nativeId': 'native-1'}}
        adapter.status = lambda *args, **kwargs: {'connected': True, 'reason': ''}
        pending = {'sessionId': 'native-1', 'turnRunning': False, 'pendingToolPermissions': [
            {'requestId': 'req-1', 'toolName': 'AskUserQuestion',
             'input': {'questions': [{'id': 'q1', 'question': '请选择？'}]}}]}
        archived_state = False
        responses = []
        fail_response = False
        async def fake_call(kind, method, *args, **kwargs):
            nonlocal archived_state
            if method == 'getSession':
                return pending
            if method == 'respondToToolPermission':
                responses.append(args)
                if fail_response:
                    raise BridgeUnavailable('桌面写入回执丢失')
                return True
            if method == 'mobileArchiveState':
                return {'session': {'sessionId': 'native-1', 'turnRunning': False,
                                    'isArchived': archived_state, 'pendingToolPermissions': []},
                        'archiveFlags': {}, 'archiveSafe': True}
            if method == 'mobileArchive':
                archived_state = True
                return {'ok': True}
            raise AssertionError(f'不应触发写入 IPC: {method}')
        adapter.desktop = Mock(connected=True, unconfirmed_mutations=None,
                               capabilities={'code': ['mobileArchive']},
                               call=AsyncMock(side_effect=fake_call))
        self.manager.adapters['claude'] = adapter
        self.manager.config['enabled'] = {'claude': True}

        for body in (
            {'id': str(uuid.uuid4()), 'requestId': 'req-1', 'decision': 'accept', 'answers': None},
            {'id': str(uuid.uuid4()), 'requestId': 'req-1', 'decision': 'accept', 'answers': {'q1': None}},
            {'id': str(uuid.uuid4()), 'requestId': 'req-1', 'decision': 'invalid'},
            {'id': str(uuid.uuid4()), 'requestId': 'missing', 'decision': 'accept'},
        ):
            with self.subTest(body=body):
                receipt = self.manager.call('claude', 'respond', sid, body)
                self.assertEqual(receipt['status'], 'blocked')

        for invalid in (None, {}, {'questions': None}, {'questions': {}}, {'questions': []},
                        {'questions': [None]}, {'questions': [{}]}, {'questions': [{'question': 123}]},
                        {'questions': [{'question': '   '}]},
                        {'questions': [{'question': 'Valid?'}, None]}):
            with self.subTest(native_input=invalid):
                pending['pendingToolPermissions'][0]['input'] = invalid
                receipt = self.manager.call('claude', 'respond', sid, {'id': str(uuid.uuid4()),
                    'requestId': 'req-1', 'decision': 'accept', 'answers': {}})
                self.assertEqual(receipt['status'], 'blocked')
        self.assertEqual(responses, [])
        decline = self.manager.call('claude', 'respond', sid, {'id': str(uuid.uuid4()),
            'requestId': 'req-1', 'decision': 'decline'})
        self.assertEqual(decline['status'], 'accepted')
        self.assertEqual(responses[-1], ('req-1', 'deny'))
        pending['pendingToolPermissions'][0]['input'] = {'questions': [
            {'id': 'multi', 'question': 'Choose?', 'multiSelect': True},
            {'id': 'manual', 'question': 'Explain?'}]}
        answer_body = {'id': str(uuid.uuid4()), 'requestId': 'req-1', 'decision': 'accept',
            'answers': {'multi': {'answers': ['A', 'B']}, 'manual': {'answers': ['Custom text']}}}
        self.assertEqual(self.manager.call('claude', 'respond', sid, answer_body)['status'], 'accepted')
        self.assertEqual(responses[-1][2]['answers'], {'Choose?': 'A, B', 'Explain?': 'Custom text'})

        archive = self.manager._archive('claude', sid, {'id': str(uuid.uuid4()), 'archived': True})
        self.assertEqual(archive['status'], 'confirmed')
        fail_response = True
        ambiguous = {**answer_body, 'id': str(uuid.uuid4())}
        self.assertEqual(self.manager.call('claude', 'respond', sid, ambiguous)['status'], 'unknown')
        sent = len(responses)
        self.assertEqual(self.manager.call('claude', 'respond', sid, ambiguous)['status'], 'unknown')
        self.assertEqual(len(responses), sent)

        # 合法 answers 应正常映射并调用原生 respondToToolPermission。
        self.assertEqual(claude_model.respond_answers(
            {'questions': [{'id': 'q1', 'question': '请选择？'}]},
            {'q1': {'answers': ['方案一', '补充']}})['answers'], {'请选择？': '方案一, 补充'})
