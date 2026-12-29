import json
import sqlite3
import tempfile
import unittest
import uuid
from pathlib import Path
from unittest import mock

from bridge.clients.antigravity.adapter import Antigravity
from bridge.clients.antigravity.model import gateway_id
from bridge.clients.antigravity.store import AntigravityStore, read_annotation_pbtxt
from bridge.clients.errors import BridgeUnavailable, ResumePreflightBlocked
from bridge.clients.manager import DesktopSessions
from bridge.features.sessions.create import ArchiveNotSent

ROOT = Path(__file__).resolve().parents[1]
CID = '11111111-2222-4333-8444-555555555555'


def _create_db(surface_root, rows, *, fts_archived=()):
    surface_root.mkdir(parents=True, exist_ok=True)
    db = surface_root / 'conversation_summaries.db'
    conn = sqlite3.connect(db)
    try:
        conn.execute(
            'CREATE TABLE conversation_summaries ('
            'conversation_id TEXT PRIMARY KEY, title TEXT, preview TEXT, step_count INTEGER, '
            'last_modified_time TEXT, workspace_uris TEXT, status TEXT, source TEXT, '
            'project_id TEXT, parent_conversation_id TEXT, nesting_depth INTEGER, '
            'not_fully_idle INTEGER, killed INTEGER, agent_name TEXT)'
        )
        conn.executemany(
            'INSERT INTO conversation_summaries VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)',
            rows,
        )
        if fts_archived:
            conn.execute('CREATE TABLE conversations_fts (conversation_id TEXT, archived INTEGER)')
            conn.executemany(
                'INSERT INTO conversations_fts VALUES (?, ?)',
                [(cid, 1) for cid in fts_archived],
            )
        conn.commit()
    finally:
        conn.close()


class AntigravityAnnotationTests(unittest.TestCase):
    def setUp(self):
        (ROOT / '.tmp').mkdir(exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(self.temp.cleanup)
        self.home = Path(self.temp.name) / 'home'
        self.directory = Path(self.temp.name) / 'bridge'
        self.root = self.home / '.gemini' / 'antigravity'
        self.workspace = Path(self.temp.name) / 'project'
        self.workspace.mkdir(parents=True)
        self.row = (
            CID, 'Original Title', 'hello', 2, '2026-11-19T10:00:00Z',
            json.dumps([self.workspace.resolve().as_uri()]),
            'CASCADE_RUN_STATUS_IDLE', 'CORTEX_TRAJECTORY_SOURCE_CONVERSATION',
            '', '', 0, 0, 0, '',
        )
        _create_db(self.root, [self.row])

    def test_pbtxt_parser_handles_octal_utf8_escapes_nested_blocks_and_symlinks(self):
        ann_dir = self.root / 'annotations'
        ann_dir.mkdir(parents=True, exist_ok=True)
        # Octal-escaped UTF-8 for "中文" (\344\270\255\346\226\207) plus escaped quotes and nested block
        pbtxt = (
            'title: "\\344\\270\\255\\346\\226\\207 \\"Quote\\""\n'
            'archived: true\n'
            'last_user_view_time {\n'
            '  seconds: 1795000000\n'
            '  archived: false\n'
            '}\n'
        )
        (ann_dir / f'{CID}.pbtxt').write_text(pbtxt, encoding='utf-8')
        parsed = read_annotation_pbtxt(self.root, CID)
        self.assertEqual(parsed, {'title': '中文 "Quote"', 'archived': True})

        other = '22222222-3333-4444-8555-666666666666'
        target = Path(self.temp.name) / 'outside.pbtxt'
        target.write_text('title: "Leak"\narchived: true\n', encoding='utf-8')
        link = ann_dir / f'{other}.pbtxt'
        link.symlink_to(target)
        self.assertEqual(read_annotation_pbtxt(self.root, other), {})

    def test_store_reads_archived_from_pbtxt_and_fts_fallback(self):
        cid_fts = '22222222-3333-4444-8555-666666666666'
        cid_override = '33333333-4444-4555-8666-777777777777'
        (self.root / 'conversation_summaries.db').unlink()
        _create_db(
            self.root,
            [
                self.row,
                (cid_fts, 'FTS Archived', '', 1, '2026-11-19T09:00:00Z', '[]', 'CASCADE_RUN_STATUS_IDLE', '', '', '', 0, 0, 0, ''),
                (cid_override, 'Unarchived Override', '', 1, '2026-11-19T08:00:00Z', '[]', 'CASCADE_RUN_STATUS_IDLE', '', '', '', 0, 0, 0, ''),
            ],
            fts_archived=(cid_fts, cid_override),
        )
        ann_dir = self.root / 'annotations'
        ann_dir.mkdir(parents=True, exist_ok=True)
        (ann_dir / f'{CID}.pbtxt').write_text('title: "Annotated Name"\narchived: true\n', encoding='utf-8')
        (ann_dir / f'{cid_override}.pbtxt').write_text('archived: false\n', encoding='utf-8')

        store = AntigravityStore(self.directory / 'scratch', home=self.home)
        by_cid = {row['nativeId']: row for row in store.list_sessions()}
        self.assertEqual(by_cid[CID]['title'], 'Annotated Name')
        self.assertTrue(by_cid[CID]['archived'])
        self.assertTrue(by_cid[cid_fts]['archived'])
        self.assertFalse(by_cid[cid_override]['archived'])

    def test_offline_capabilities_disable_rename_and_archive_writes(self):
        adapter = Antigravity(self.directory, home=self.home)
        self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)
        with mock.patch.object(adapter.cli, 'available', return_value=False):
            listed = adapter.call('list')
            caps = listed['sessions'][0]['capabilities']
            self.assertFalse(caps['rename'])
            self.assertFalse(caps['archive'])
            self.assertFalse(caps['unarchive'])
            with self.assertRaises(ResumePreflightBlocked):
                adapter.call('rename', sid, {'title': 'New Name'})
            with self.assertRaises(ArchiveNotSent):
                adapter.call('archive', sid, {'archived': True})

    def permission_fixture(self, adapter=None):
        if adapter is None:
            adapter = Antigravity(self.directory, home=self.home)
            self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)
        identity = {'pid': 51}
        summary = {'trajectoryType': 'CORTEX_TRAJECTORY_TYPE_CASCADE', 'stepCount': 2,
                   'annotations': {'title': 'kept'}, 'status': 'CASCADE_RUN_STATUS_IDLE'}
        policy = {'permissionsV2': True, 'effectivePermissionPreset': 'AGENT_PERMISSION_PRESET_AUTO',
                  'effectiveGrants': ['private'], 'enterpriseConfig': {'enforceWorkspaceValidation': True}}
        writes = []

        def rpc(method, payload=None, *, surface='app', expected_identity=None):
            self.assertEqual(surface, 'app')
            if method == 'GetAllCascadeTrajectories':
                return {'trajectorySummaries': {CID: summary}}
            if method == 'GetCascadeTrajectoryGeneratorMetadata':
                self.assertEqual(payload['cascadeId'], CID)
                return {'generatorMetadata': [{'plannerConfig': {'toolConfig': {'permissionConfig': policy}}}]}
            self.assertEqual(method, 'UpdateConversationAnnotations')
            self.assertEqual(expected_identity, identity)
            self.assertEqual(payload['cascadeIds'], [CID])
            self.assertEqual(set(payload['annotations']), {'permissionPreset'})
            self.assertTrue(payload['mergeAnnotations'])
            preset = payload['annotations']['permissionPreset']
            writes.append(preset)
            if summary.get('ignoreWrites'):
                return {}
            if preset == 'AGENT_PERMISSION_PRESET_UNSPECIFIED':
                summary['annotations'].pop('permissionPreset', None)
            else:
                summary['annotations'].update(payload['annotations'])
            return {}

        adapter.cli.call_ls_rpc = rpc
        adapter.cli.source_identity = lambda surface='app': identity
        adapter.cli.available = lambda surface: True
        return adapter, sid, summary, policy, writes

    def test_permission_receipt_survives_duplicate_submission_and_later_restore(self):
        settings = self.directory / 'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        manager = DesktopSessions(self.directory)
        self.addCleanup(manager.close)
        _, sid, _, _, writes = self.permission_fixture(manager.adapters['antigravity'])

        def access(body=None):
            return manager.call('antigravity', 'access', sid, body)

        self.assertEqual(access()['mode'], 'native-auto')
        change = {'id': str(uuid.uuid4()), 'mode': 'native-request-review'}
        first = access(change)
        self.assertEqual(first['status'], 'accepted')
        self.assertEqual(access(change), first)
        self.assertFalse(access()['inherited'])
        restored = access({'id': str(uuid.uuid4()), 'mode': 'native-inherit', 'confirmed': True})
        self.assertTrue(restored['inherited'])
        self.assertEqual(access(change), first)
        self.assertEqual(access()['mode'], 'native-auto')
        self.assertEqual(writes, ['AGENT_PERMISSION_PRESET_REQUEST_REVIEW', 'AGENT_PERMISSION_PRESET_UNSPECIFIED'])

    def test_local_permissions_use_the_conversation_not_the_approval_destination(self):
        adapter, sid, summary, _, writes = self.permission_fixture()
        access = adapter.call('access', sid)
        self.assertEqual(access['mode'], 'native-auto')
        self.assertTrue(access['inherited'])
        self.assertEqual([o['label'] for o in access['options']], ['Request Review', 'Auto', 'Turbo'])
        self.assertNotIn('private', json.dumps(access))
        self.assertFalse(writes)
        changed = adapter.call('access', sid, {'mode': 'native-request-review'})
        self.assertEqual(changed['mode'], 'native-request-review')
        self.assertFalse(changed['inherited'])
        self.assertEqual(changed['options'][-1]['value'], 'native-inherit')
        for mode in ('native-auto', 'native-turbo', 'native-inherit'):
            with self.assertRaises(ResumePreflightBlocked):
                adapter.call('access', sid, {'mode': mode})
        self.assertEqual(writes, ['AGENT_PERMISSION_PRESET_REQUEST_REVIEW'])
        restored = adapter.call('access', sid, {'mode': 'native-inherit', 'confirmed': True})
        self.assertTrue(restored['inherited'])
        self.assertEqual(summary['annotations'], {'title': 'kept'})
        self.assertEqual(writes[-1], 'AGENT_PERMISSION_PRESET_UNSPECIFIED')

    def test_app_only_accepts_native_permissions_even_with_legacy_hook_settings(self):
        adapter, sid, _, _, writes = self.permission_fixture()
        hooks = mock.Mock()
        hooks.pending_approvals_for.return_value = []
        hooks.get_queued_items.return_value = []
        hooks.permission_mode.return_value = 'auto-allow'
        with mock.patch.object(adapter, 'hooks', hooks):
            access = adapter.call('access', sid)
            self.assertNotIn('approval', access)
            self.assertEqual(access['mode'], 'native-auto')
            for stale in ('desktop', 'mobile-ask', 'auto-allow'):
                with self.assertRaises(ResumePreflightBlocked):
                    adapter.call('access', sid, {'mode': stale, 'confirmed': True})
            hooks.set_permission_mode.assert_not_called()
            hooks.permission_mode.assert_not_called()
        self.assertFalse(writes)

    def test_permission_unknown_or_managed_never_raises_privileges(self):
        adapter, sid, summary, policy, writes = self.permission_fixture()
        for extra in ({'killed': True}, {'parentCascadeId': 'another'},
                      {'trajectoryMetadata': {'parentConversationId': 'another'}}):
            with mock.patch.dict(summary, extra):
                with self.assertRaises(ResumePreflightBlocked):
                    adapter.call('access', sid, {'mode': 'native-request-review'})
        for key, value in [('adminControlsApplied', True), ('permissionsV2', False),
                           ('effectivePermissionPreset', 'AGENT_PERMISSION_PRESET_FUTURE')]:
            with mock.patch.dict(policy, {key: value}):
                with self.assertRaises(ResumePreflightBlocked):
                    adapter.call('access', sid, {'mode': 'native-turbo', 'confirmed': True})
        with mock.patch.dict(summary['annotations'], {'permissionPreset': 'FUTURE'}):
            with self.assertRaises(ResumePreflightBlocked):
                adapter.call('access', sid, {'mode': 'native-auto', 'confirmed': True})
        self.assertFalse(writes)
        summary['ignoreWrites'] = True
        with self.assertRaises(BridgeUnavailable):
            adapter.call('access', sid, {'mode': 'native-request-review'})
        self.assertEqual(writes, ['AGENT_PERMISSION_PRESET_REQUEST_REVIEW'])

    def test_side_question_never_writes_its_own_or_parent_preset(self):
        adapter, sid, summary, _, writes = self.permission_fixture()
        summary['trajectoryType'] = 'CORTEX_TRAJECTORY_TYPE_SIDE_QUESTION'
        access = adapter.call('access', sid)
        self.assertTrue(all(item['disabled'] for item in access['options']))
        self.assertEqual(access['mode'], 'native-auto')
        with self.assertRaises(ResumePreflightBlocked):
            adapter.call('access', sid, {'mode': 'native-request-review'})
        self.assertFalse(writes)

    def test_permission_post_requires_bound_identity_and_a_fresh_read(self):
        adapter, sid, summary, _, writes = self.permission_fixture()
        cli = adapter.cli
        with self.assertRaises(ValueError):
            cli.update_annotations(CID, permission_preset='AGENT_PERMISSION_PRESET_TURBO')
        with mock.patch.object(cli, 'call_ls_rpc', side_effect=BridgeUnavailable('offline')):
            self.assertFalse(adapter.call('access', sid)['options'])
            with self.assertRaises(ResumePreflightBlocked):
                adapter.call('access', sid, {'mode': 'native-request-review'})
        self.assertFalse(writes)
        adapter.call('access', sid, {'mode': 'native-turbo', 'confirmed': True})
        self.assertEqual(summary['annotations']['permissionPreset'], 'AGENT_PERMISSION_PRESET_TURBO')
        self.assertEqual(writes, ['AGENT_PERMISSION_PRESET_TURBO'])

    def test_manager_rename_archive_unarchive_and_disconnect_flow(self):
        settings = self.directory / 'desktop-sessions' / 'settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        manager = DesktopSessions(self.directory)
        self.addCleanup(manager.close)
        adapter = manager.adapters['antigravity']
        sid = gateway_id('app', CID)

        state = {'title': 'Original Title', 'archived': False, 'status': 'CASCADE_RUN_STATUS_IDLE'}
        rpc_calls = []

        def fake_rpc(method, payload=None, *, surface='app'):
            rpc_calls.append((method, payload, surface))
            if method == 'GetAllCascadeTrajectories':
                return {
                    'trajectorySummaries': {
                        CID: {
                            'status': state['status'],
                            'annotations': {'title': state['title'], 'archived': state['archived']},
                        }
                    }
                }
            if method == 'UpdateConversationAnnotations':
                ann = (payload or {}).get('annotations') or {}
                if 'title' in ann:
                    state['title'] = ann['title']
                if 'archived' in ann:
                    state['archived'] = ann['archived']
                return {}
            if method in ('CancelCascadeInvocation', 'ForceStopCascadeTree'):
                state['status'] = 'CASCADE_RUN_STATUS_IDLE'
                return {}
            return {}

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=fake_rpc):
            # 1. Native rename through DesktopSessions / RenameCommands
            rename_id = str(uuid.uuid4())
            renamed = manager.call('antigravity', 'rename', sid, {'id': rename_id, 'title': 'Renamed Chat'})
            self.assertEqual(renamed['status'], 'confirmed')
            self.assertEqual(renamed['title'], 'Renamed Chat')
            self.assertEqual(state['title'], 'Renamed Chat')
            # Idempotent replay returns confirmed without re-calling RPC
            before_count = len(rpc_calls)
            replayed = manager.call('antigravity', 'rename', sid, {'id': rename_id, 'title': 'Renamed Chat'})
            self.assertEqual(replayed['status'], 'confirmed')
            self.assertFalse(any(m == 'UpdateConversationAnnotations' for m, _, _ in rpc_calls[before_count:]))

            # 2. Native archive through DesktopSessions / ArchiveCommands
            arch_id = str(uuid.uuid4())
            archived = manager.call('antigravity', 'archive', sid, {'id': arch_id, 'archived': True})
            self.assertEqual(archived['status'], 'confirmed')
            self.assertTrue(archived['archived'])
            self.assertTrue(state['archived'])

            # 3. Native unarchive preserves renamed title
            unarch_id = str(uuid.uuid4())
            unarchived = manager.call('antigravity', 'archive', sid, {'id': unarch_id, 'archived': False})
            self.assertEqual(unarchived['status'], 'confirmed')
            self.assertFalse(unarchived['archived'])
            self.assertEqual(state['title'], 'Renamed Chat')

            # 4. Active session rejects archive without disconnect, succeeds with disconnect=True (stops first)
            state['status'] = 'CASCADE_RUN_STATUS_RUNNING'
            with self.assertRaises(ValueError):
                manager.call('antigravity', 'archive', sid, {'id': str(uuid.uuid4()), 'archived': True})
            rpc_calls.clear()
            disc = manager.call('antigravity', 'archive', sid, {'id': str(uuid.uuid4()), 'archived': True, 'disconnect': True})
            self.assertEqual(disc['status'], 'confirmed')
            self.assertTrue(state['archived'])
            methods = [m for m, _, _ in rpc_calls]
            self.assertIn('ForceStopCascadeTree', methods)
            self.assertIn('UpdateConversationAnnotations', methods)
            self.assertLess(methods.index('ForceStopCascadeTree'), methods.index('UpdateConversationAnnotations'))

    def test_rename_readback_mismatch_raises_bridge_unavailable(self):
        adapter = Antigravity(self.directory, home=self.home)
        self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=lambda m, p=None, *, surface='app': (
                    {'trajectorySummaries': {CID: {'annotations': {'title': 'Still Old'}}}}
                    if m == 'GetAllCascadeTrajectories' else {}
                )):
            with self.assertRaises(BridgeUnavailable):
                adapter.call('rename', sid, {'title': 'Expected New'})

    def test_disconnect_rechecks_native_state_before_archiving(self):
        sid = gateway_id('app', CID)
        for pending in ('running', 'approval', 'queue', 'unknown'):
            with self.subTest(pending=pending):
                adapter = Antigravity(self.directory, home=self.home)
                hooks = mock.Mock()
                hooks.pending_approvals_for.return_value = []
                hooks.has_recent_heartbeat.return_value = False
                hooks.permission_mode.return_value = 'desktop'
                hooks.has_pending_approvals.side_effect = [False, pending == 'approval']
                hooks.get_queued_items.side_effect = [[], [{'id': 'queued'}] if pending == 'queue' else []]
                adapter.hooks = hooks
                later = ValueError('状态未知') if pending == 'unknown' else pending == 'running'
                with mock.patch.object(adapter.cli, 'available', return_value=True), \
                        mock.patch.object(adapter, '_waiting_state', return_value=({}, set())), \
                        mock.patch.object(adapter.store, 'is_native_busy', side_effect=[True, later]), \
                        mock.patch.object(adapter.cli, 'stop') as stop, \
                        mock.patch.object(adapter.cli, 'update_annotations') as update:
                    with self.assertRaises(ArchiveNotSent):
                        adapter.call('archive', sid, {'archived': True, 'disconnect': True})
                    stop.assert_called_once()
                    update.assert_not_called()
                adapter.hooks = None
                adapter.close()

    def test_create_reports_unconfirmed_title_without_repeating_create(self):
        adapter = Antigravity(self.directory, home=self.home)
        self.addCleanup(adapter.close)
        with mock.patch.object(adapter.cli, 'user_status', return_value={}), \
                mock.patch.object(adapter.cli, 'start_cascade', return_value=(CID, 'source')) as start, \
                mock.patch.object(adapter.cli, 'update_annotations', side_effect=BridgeUnavailable('unknown')), \
                mock.patch.object(adapter.cli, 'send_user_message') as send:
            result = adapter.call('create', body={
                'directoryProject': {'surface': 'app', 'cwd': str(self.workspace)},
                'firstMessage': 'hello', 'title': 'Title',
            })
        self.assertEqual(result['status'], 'accepted')
        self.assertEqual(result['titleStatus'], 'unconfirmed')
        self.assertTrue(result['notice'])
        start.assert_called_once()
        send.assert_called_once()
        self.assertEqual(send.call_args.kwargs['expected_identity'], 'source')

    def test_rename_falls_back_to_pbtxt_when_older_session_not_in_live_trajectories_map(self):
        adapter = Antigravity(self.directory, home=self.home)
        self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)
        ann_dir = self.root / 'annotations'
        ann_dir.mkdir(parents=True, exist_ok=True)

        def fake_rpc(method, payload=None, *, surface='app'):
            if method == 'UpdateConversationAnnotations':
                (ann_dir / f'{CID}.pbtxt').write_text('title: "Older Chat Renamed"\n', encoding='utf-8')
                return {}
            if method == 'GetAllCascadeTrajectories':
                return {'trajectorySummaries': {}}
            return {}

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=fake_rpc):
            result = adapter.call('rename', sid, {'title': 'Older Chat Renamed'})
        self.assertEqual(result, {'status': 'confirmed', 'result': {'id': sid, 'title': 'Older Chat Renamed'}})

    def test_create_supports_initial_title_and_exposes_create_title(self):
        adapter = Antigravity(self.directory, home=self.home)
        self.addCleanup(adapter.close)
        envs = adapter.project_environments()
        self.assertTrue(all(env['createTitle'] is True for env in envs))
        new_cid = '99999999-8888-4777-8666-555555555555'
        calls = []
        with mock.patch.object(adapter.cli, 'user_status', return_value={}), \
                mock.patch.object(adapter.cli, 'start_cascade', return_value=(new_cid, 'source')), \
                mock.patch.object(adapter.cli, 'update_annotations', side_effect=lambda *a, **kw: calls.append(('ann', a, kw))), \
                mock.patch.object(adapter.cli, 'send_user_message', side_effect=lambda *a, **kw: calls.append(('send', a, kw))):
            result = adapter.call('create', body={
                'directoryProject': {'surface': 'app', 'cwd': str(self.workspace)},
                'firstMessage': 'hello world',
                'title': '  Sprint Plan  ',
            })
        self.assertEqual(result['status'], 'accepted')
        self.assertEqual(calls[0][0], 'ann')
        self.assertEqual(calls[0][1], (new_cid,))
        self.assertEqual(calls[0][2], {'title': 'Sprint Plan', 'surface': 'app', 'expected_identity': 'source'})
        self.assertEqual(calls[1][0], 'send')

        with mock.patch.object(adapter.cli, 'start_cascade') as start_mock:
            with self.assertRaises(ValueError):
                adapter.call('create', body={
                    'directoryProject': {'surface': 'app', 'cwd': str(self.workspace)},
                    'firstMessage': 'hello world',
                    'title': 'bad\ntitle',
                })
            start_mock.assert_not_called()

    def test_pbtxt_parser_handles_single_line_nested_titles_escapes_and_proto3_unarchive(self):
        ann_dir = self.root / 'annotations'
        ann_dir.mkdir(parents=True, exist_ok=True)
        # Real Antigravity 2.37.0 single-line pbtxt format
        single_line = (
            'title:"\\344\\270\\255\\346\\226\\207 {braces} \\"Quote\\" \\\\slash"  '
            'last_user_view_time:{seconds:1795000000 nanos:123456000 title:"nested" archived:false} '
            'archived:true'
        )
        (ann_dir / f'{CID}.pbtxt').write_text(single_line, encoding='utf-8')
        self.assertEqual(
            read_annotation_pbtxt(self.root, CID),
            {'title': '中文 {braces} "Quote" \\slash', 'archived': True},
        )

        # Nested submessage before top-level title on single line
        cid2 = '44444444-5555-4666-8777-888888888888'
        (ann_dir / f'{cid2}.pbtxt').write_text(
            'last_user_view_time:{seconds:1 title:"ignore"} title:"Part 1 " \'Part 2\' archived:false',
            encoding='utf-8',
        )
        self.assertEqual(read_annotation_pbtxt(self.root, cid2), {'title': 'Part 1 Part 2', 'archived': False})

        # Proto3 default archived: false omitted in .pbtxt overrides stale FTS archived=1
        (self.root / 'conversation_summaries.db').unlink()
        _create_db(self.root, [self.row], fts_archived=(CID,))
        (ann_dir / f'{CID}.pbtxt').write_text(
            'title:"Unarchived Single Line"  last_user_view_time:{seconds:1795000000}',
            encoding='utf-8',
        )
        store = AntigravityStore(self.directory / 'scratch', home=self.home)
        listed = store.list_sessions()
        self.assertEqual(listed[0]['title'], 'Unarchived Single Line')
        self.assertFalse(listed[0]['archived'])

        # Live GetAllCascadeTrajectories omitting proto3 default archived: false inside annotations dict
        adapter = Antigravity(self.directory, home=self.home)
        self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)
        (ann_dir / f'{CID}.pbtxt').unlink()
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', return_value={
                    'trajectorySummaries': {CID: {'status': 'CASCADE_RUN_STATUS_IDLE', 'annotations': {'title': 'Live Title'}}},
                }):
            state = adapter.call('archive-state', sid)
            self.assertEqual(state['title'], 'Live Title')
            self.assertFalse(state['archived'])

    def test_archive_state_and_archive_catch_sqlite_database_errors(self):
        adapter = Antigravity(self.directory, home=self.home)
        self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)
        for err in (sqlite3.OperationalError('database is locked'), sqlite3.DatabaseError('corrupt')):
            with self.subTest(err=str(err)), \
                    mock.patch.object(adapter.cli, 'available', return_value=True), \
                    mock.patch.object(adapter, '_waiting_state', return_value=({}, set())), \
                    mock.patch.object(adapter.store, 'is_native_busy', side_effect=err):
                state = adapter.call('archive-state', sid)
                self.assertFalse(state['archiveSafe'])
                with self.assertRaises(ArchiveNotSent):
                    adapter.call('archive', sid, {'archived': True})
            with self.subTest(disconnect_err=str(err)), \
                    mock.patch.object(adapter.cli, 'available', return_value=True), \
                    mock.patch.object(adapter, '_waiting_state', return_value=({}, set())), \
                    mock.patch.object(adapter.store, 'is_native_busy', side_effect=[True, err]), \
                    mock.patch.object(adapter.cli, 'stop') as stop, \
                    mock.patch.object(adapter.cli, 'update_annotations') as update:
                with self.assertRaises(ArchiveNotSent):
                    adapter.call('archive', sid, {'archived': True, 'disconnect': True})
                stop.assert_called_once()
                update.assert_not_called()


if __name__ == '__main__':
    unittest.main()
