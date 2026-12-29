import json
import sqlite3
import unittest
import uuid
from contextlib import closing
from unittest import mock

import test_bridge
import test_antigravity_fork
from test_antigravity_fork import CID, _write_transcript
from bridge.clients.antigravity.model import gateway_id, revert_message_id
from bridge.clients.errors import BridgeUnavailable
from bridge.clients.manager import DesktopSessions


class AntigravityRevertTests(unittest.TestCase):
    setUpClass = classmethod(test_bridge.HttpTests.setUpClass.__func__)
    request = test_bridge.HttpTests.request
    login = test_bridge.HttpTests.login

    def setUp(self):
        test_antigravity_fork.AntigravityForkTests.setUp(self)
        test_bridge.HttpTests.setUp(self)
        self.addCleanup(test_bridge.HttpTests.tearDown, self)
        settings = self.directory / 'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        self.manager = self.server.desktop_sessions = DesktopSessions(self.directory)
        self.addCleanup(self.manager.close)
        self.adapter = self.manager.adapters['antigravity']
        self.sid = gateway_id('app', CID)
        self.calls = []
        self.failure = False
        def rpc(method, payload=None, *, surface='app', expected_identity=None):
            if method == 'GetAllCascadeTrajectories':
                return {'trajectorySummaries': {CID: {'status': 'CASCADE_RUN_STATUS_IDLE'}}}
            if method == 'RevertToCascadeStep':
                self.assertEqual(expected_identity, 'native-owner')
                self.calls.append(payload)
                if self.failure:
                    raise BridgeUnavailable('unconfirmed')
                return {'metadata': {'revertedUris': []}}
            return {}
        for name, kwargs in [('available', {'return_value': True}), ('source_identity', {'return_value': 'native-owner'}),
                             ('call_ls_rpc', {'side_effect': rpc})]:
            patcher = mock.patch.object(self.adapter.cli, name, **kwargs)
            patcher.start()
            self.addCleanup(patcher.stop)

    def payload(self, **changes):
        return {'id': str(uuid.uuid4()), 'stepIndex': 5, 'messageId': revert_message_id(self.steps[5]), **changes}

    def test_http_auth_csrf_manager_receipt_native_default_and_duplicate(self):
        path = '/api/desktop-sessions/antigravity/revert'
        payload = {**self.payload(), 'sessionId': self.sid}
        self.assertEqual(self.request('POST', path, payload)[0], 401)
        headers = self.login()
        self.assertEqual(self.request('POST', path, payload, {'Cookie': headers['Cookie']})[0], 403)
        status, _, result = self.request('POST', path, payload, headers)
        self.assertEqual(status, 200, result)
        self.assertEqual(result['status'], 'accepted')
        self.assertEqual(self.calls, [{'cascadeId': CID, 'stepIndex': 5, 'conversationOnly': True}])
        self.assertEqual(self.request('POST', path, payload, headers)[2]['status'], 'accepted')
        self.assertEqual(len(self.calls), 1)
        detail = self.adapter.call('detail', self.sid)
        message = next(m for m in detail['messages'] if m.get('revertStepIndex') == 5)
        self.assertEqual(message['revertMessageId'], payload['messageId'])

    def test_explicit_file_revert_and_unknown_outcome_never_replayed(self):
        self.failure = True
        payload = self.payload(conversationOnly=False)
        first = self.manager.call('antigravity', 'revert', self.sid, payload)
        self.assertEqual(first['status'], 'unknown')
        self.assertFalse(self.calls[0]['conversationOnly'])
        self.assertEqual(self.manager.call('antigravity', 'revert', self.sid, payload)['status'], 'unknown')
        with self.assertRaisesRegex(ValueError, '待确认'):
            self.manager.call('antigravity', 'revert', self.sid, self.payload())
        self.assertEqual(len(self.calls), 1)

    def test_http_native_read_lock_allows_fresh_request_after_unlock(self):
        headers = self.login()
        original_busy = self.adapter.store.is_native_busy

        def check_while_locked(root, cid):
            locker = sqlite3.connect(self.root / 'conversation_summaries.db')
            try:
                locker.execute('BEGIN EXCLUSIVE')
                return original_busy(root, cid)
            finally:
                locker.close()

        with mock.patch.object(self.adapter.cli, 'send_user_message') as send, \
                mock.patch.object(self.adapter.cli, 'fork_conversation', return_value=test_antigravity_fork.CHILD_CID) as fork, \
                mock.patch.object(self.adapter.cli, 'revert_to_step', return_value={}) as revert:
            for action, content, native, expected in (
                    ('send', {'text': 'draft'}, send, 'accepted'),
                    ('fork', {'messageId': '4'}, fork, 'ready'),
                    ('revert', self.payload(), revert, 'accepted')):
                with self.subTest(action=action):
                    path = '/api/desktop-sessions/antigravity/' + action
                    body = {**content, 'sessionId': self.sid, 'id': str(uuid.uuid4())}
                    with mock.patch.object(self.adapter.store, 'is_native_busy', side_effect=check_while_locked):
                        # Include the real bounded SQLite retries on loaded runners.
                        status, _, blocked = self.request('POST', path, body, headers, timeout=10)
                    self.assertEqual(status, 200)
                    self.assertEqual((blocked['id'], blocked['status']), (body['id'], 'blocked'))
                    self.assertIn('暂时不可读', blocked['message'])
                    self.assertEqual(self.request('POST', path, body, headers)[2], blocked)
                    native.assert_not_called()
                    body['id'] = str(uuid.uuid4())
                    result = self.request('POST', path, body, headers)[2]
                    self.assertEqual(result['status'], expected, result)
                    self.assertEqual(self.request('POST', path, body, headers)[2], result)
                    native.assert_called_once()

    def test_http_send_native_rpc_failure_keeps_unknown_receipt(self):
        headers = self.login()
        path = '/api/desktop-sessions/antigravity/send'
        body = {'sessionId': self.sid, 'id': str(uuid.uuid4()), 'text': 'draft'}
        with mock.patch.object(self.adapter.cli, 'send_user_message', side_effect=BridgeUnavailable('timeout')) as send:
            self.assertEqual(self.request('POST', path, body, headers)[2]['status'], 'unknown')
            self.assertEqual(self.request('POST', path, body, headers)[2]['status'], 'unknown')
            send.assert_called_once()

    def test_changed_or_wrong_step_busy_and_queue_never_reach_write(self):
        for changes in ({'stepIndex': 1}, {'stepIndex': 99}, {'messageId': '0' * 64}):
            result = self.manager.call('antigravity', 'revert', self.sid, self.payload(**changes))
            self.assertEqual(result['status'], 'blocked')
        with mock.patch.object(self.adapter.store, 'is_native_busy', return_value=True):
            self.assertEqual(self.manager.call('antigravity', 'revert', self.sid, self.payload())['status'], 'blocked')
        payload = self.payload()
        self.steps[5]['content'] = 'replacement prompt'
        _write_transcript(self.root, CID, self.steps)
        self.assertEqual(self.manager.call('antigravity', 'revert', self.sid, payload)['status'], 'blocked')
        with mock.patch.object(self.adapter, '_session', return_value={}), \
                mock.patch.object(self.adapter, 'hooks') as hooks:
            hooks.has_pending_approvals.return_value = False
            hooks.get_queued_items.return_value = [{'id': 'queued'}]
            self.assertEqual(self.manager.call('antigravity', 'revert', self.sid, self.payload())['status'], 'blocked')
        self.assertFalse(self.calls)

    def test_manager_rejects_unknown_fields_and_non_agy_provider(self):
        for changes in ({'stepIndex': True}, {'conversationOnly': 'false'}, {'revision': 'fake'}, {'extra': True}):
            with self.assertRaises(ValueError):
                self.manager.call('antigravity', 'revert', self.sid, self.payload(**changes))
        self.assertFalse(self.calls)

    def test_preview_is_read_only_and_revision_binds_later_messages_and_owner(self):
        args = self.payload()
        path = (f'/api/desktop-sessions/antigravity/revert-preview?sessionId={self.sid}'
                f'&stepIndex=5&messageId={args["messageId"]}')
        self.assertEqual(self.request('GET', path)[0], 401)
        headers = self.login()
        self.assertNotEqual(self.request('GET', path + '&stepIndex=1', headers=headers)[0], 200)
        status, _, preview = self.request('GET', path, headers=headers)
        self.assertEqual(status, 200, preview)
        self.assertEqual(preview['messageId'], args['messageId'])
        self.assertFalse(preview['complete'])
        self.assertFalse(self.calls)
        self.assertNotIn('Turn 2 answer', json.dumps(preview))
        with mock.patch.object(self.adapter.cli, 'source_identity', return_value='other'):
            blocked = self.manager.call('antigravity', 'revert', self.sid, self.payload(revision=preview['revision']))
            self.assertEqual(blocked['status'], 'blocked')
        self.steps[-1]['content'] = 'different answer at the same step'
        _write_transcript(self.root, CID, self.steps)
        blocked = self.manager.call('antigravity', 'revert', self.sid, {**args, 'revision': preview['revision']})
        self.assertEqual(blocked['status'], 'blocked')
        self.assertIn('重新查看', blocked['message'])
        self.assertFalse(self.calls)

    def test_undo_readback_is_bound_to_original_prompt_and_cannot_replay(self):
        before = {'type': 'CORTEX_STEP_TYPE_USER_INPUT', 'metadata': {'createdAt': '2026-11-19T10:01:00.128Z'},
                  'userInput': {'userResponse': 'Turn 2'}}
        original = self.adapter.cli.call_ls_rpc.side_effect
        def rpc(method, payload=None, **options):
            if method == 'GetCascadeTrajectorySteps':
                self.assertEqual(options['expected_identity'], 'native-owner')
                return {'steps': [before] if self.calls else [before, {'type': 'CORTEX_STEP_TYPE_PLANNER_RESPONSE'},
                                                                   {'type': 'CORTEX_STEP_TYPE_CHECKPOINT'}]}
            return original(method, payload, **options)
        self.adapter.cli.call_ls_rpc.side_effect = rpc
        args = self.payload()
        preview = self.manager.call('antigravity', 'revert-preview', self.sid,
                                    {k: args[k] for k in ('messageId', 'stepIndex')})
        self.assertTrue(preview['complete'])
        args['revision'] = preview['revision']
        first = self.manager.call('antigravity', 'revert', self.sid, args)
        self.assertTrue(first['verified'])
        self.assertEqual(self.manager.call('antigravity', 'revert', self.sid, args), first)
        self.assertEqual(len(self.calls), 1)

    def test_user_facing_document_is_scoped_and_requested_separately_from_history(self):
        folder = self.root / 'brain' / CID
        plan = folder / 'implementation_plan.md'
        plan.write_text('# Reader only')
        (folder / 'implementation_plan.md.metadata.json').write_text('{"userFacing":true,"requestFeedback":true}')
        cli = self.adapter.cli
        with mock.patch.object(cli, 'current_model_quota', return_value={}), \
                mock.patch.object(cli, 'context_window_metadata', return_value={}), \
                mock.patch.object(self.adapter, 'account_scope', return_value='test'):
            recent = self.manager.history_sync('antigravity', self.sid, 'recent', {})
            self.assertTrue(recent['capabilities']['artifacts'])
            doc = recent['session']['artifacts'][0]
            self.assertNotIn('Reader only', json.dumps(recent))
            self.assertNotIn('artifacts', self.adapter.call('detail', self.sid, {'background': True})['session'])
            self.assertNotIn('artifacts', self.adapter.call('detail', self.sid, {'historyBefore': '5'})['session'])
        path = (f'/api/desktop-sessions/antigravity/artifact?sessionId={self.sid}'
                f'&id=plan&version={doc["version"]}')
        self.assertEqual(self.request('GET', path)[0], 401)
        headers = self.login()
        status, _, payload = self.request('GET', path, headers=headers)
        self.assertEqual(status, 200)
        self.assertEqual(payload['text'], '# Reader only')
        for other in (path + '&id=tasks', path.replace('plan', 'unknown'), path.replace('antigravity', 'zcode'),
                      path.replace(self.sid, str(uuid.uuid4())), path.replace('id=plan', 'id=..%2Fa')):
            self.assertNotEqual(self.request('GET', other, headers=headers)[0], 200)
        plan.write_text('Replaced')
        self.assertNotEqual(self.request('GET', path, headers=headers)[0], 200)
        self.assertFalse(self.calls)

    def test_generic_edit_from_native_steps_reaches_recent_and_file_body_once(self):
        from test_antigravity_review import edit, STAMP
        path = self.workspace / 'file.txt'
        self.steps[1]['tool_calls'] = [{'name': 'edit_file', 'args': {'Path': str(path)}}]
        self.steps[2].update(status='DONE', created_at=STAMP, content='')
        _write_transcript(self.root, CID, self.steps)
        cli = self.adapter.cli
        native = []
        original = cli.call_ls_rpc.side_effect

        def rpc(method, payload=None, **options):
            if method == 'GetCascadeTrajectorySteps':
                native.append(payload)
                return {'steps': [edit(path), {}, {}, {}, {}, {}]}
            return original(method, payload, **options)
        cli.call_ls_rpc.side_effect = rpc
        with mock.patch.object(cli, 'current_model_quota', return_value={}), \
                mock.patch.object(cli, 'context_window_metadata', return_value={}), \
                mock.patch.object(self.adapter, 'account_scope', return_value='test'):
            for opts in ({'historyBefore': '4'}, {'background': True}):
                self.assertNotIn('_editCandidates', json.dumps(self.adapter.call('detail', self.sid, opts)))
            self.assertFalse(native)
            recent = self.manager.history_sync('antigravity', self.sid, 'recent', {})
            self.assertNotIn('_editCandidates', json.dumps(recent))
            row = next(row for row in recent['rows'] if row.get('fileSummary'))
            self.assertEqual(row['fileSummary']['count'], 1)
            self.assertEqual(row['fileSummary']['added'], 1)
            result = self.manager.history_sync('antigravity', self.sid, 'body', {
                'key': row['detailCursor'], 'version': row['version'], 'fileIndex': 0})
            self.assertIn('-before\n+after', result['text'])
            self.assertEqual(native, [{'cascadeId': CID, 'stepOffset': 2}])

            # The summary can remain on screen long after both caches expire.
            self.manager.history_views.clear()
            cli._edit_cache.clear()
            again = self.manager.history_sync('antigravity', self.sid, 'body', {
                'key': row['detailCursor'], 'version': row['version'], 'fileIndex': 0})
            self.assertEqual(again['text'], result['text'])
            self.assertEqual(len(native), 2)
            self.assertFalse(self.calls)

    def test_stop_hook_refreshes_only_this_surface_before_trajectory_cache_expires(self):
        from bridge.clients.antigravity.hook_ipc import HookIPCServer

        cli = self.adapter.cli
        with closing(HookIPCServer(self.directory/'test-hooks', session_resolver=lambda p: p['sid'],
                                   session_events=self.adapter.session_events)) as hooks:
            self.adapter.hooks = hooks
            probe, wait, _ = self.manager.sync_watch_source('antigravity', self.sid)
            self.addCleanup(wait.close)
            before = probe()
            # Last content was already written. Only the callback changes.
            from time import monotonic
            cli._trajectories_cache.update(app=(monotonic(), {}, {CID}), ide=(monotonic(), {}, {'other'}))
            self.assertEqual(self.adapter.watch_activity(self.sid)['status'], 'active')
            hooks.dispatch_hook_event('stop', {'sid': 'other', 'fullyIdle': True})
            self.assertEqual(before, probe())
            hooks.dispatch_hook_event('stop', {'sid': self.sid, 'fullyIdle': True, 'terminationReason': 'MODEL_STOP'})
            self.assertNotEqual(before, probe())
            self.assertEqual(self.adapter.watch_activity(self.sid)['status'], 'idle')
            self.assertIn('ide', cli._trajectories_cache)
            self.assertFalse(self.calls)
            self.adapter.hooks = None

    def test_live_detail_settles_after_cached_trajectory_without_reading_history_again(self):
        live = {CID}
        probe, wait, _ = self.manager.sync_watch_source('antigravity', self.sid)
        self.addCleanup(wait.close)
        with mock.patch.object(self.adapter, '_waiting_state', side_effect=lambda *args, **kw: ({}, set(live))), \
                mock.patch.object(self.adapter.cli, 'current_model_quota', return_value={}), \
                mock.patch.object(self.adapter.cli, 'context_window_metadata', return_value={}), \
                mock.patch.object(self.adapter, 'account_scope', return_value='test'), \
                mock.patch('bridge.clients.manager.time.monotonic', return_value=100) as clock:
            initial = self.manager.history_sync('antigravity', self.sid, 'recent', {})
            self.assertEqual(initial['session']['status'], 'active')
            before = probe()
            live.clear()
            with mock.patch.object(self.adapter.store, 'read_transcript_page') as read:
                clock.return_value += 3
                after = probe()
                read.assert_not_called()
                self.assertNotEqual(before, after)
            result = self.manager.history_sync('antigravity', self.sid, 'recent', {})
            self.assertEqual(result['session']['status'], 'idle')
            self.assertEqual(result['turns'][-1]['status'], 'completed')
            clock.return_value += 15
            self.assertEqual(probe(), after)

    def test_native_watch_ignores_writes_to_other_conversations_and_catches_rewind(self):
        db = sqlite3.connect(self.root / 'conversation_summaries.db')
        self.addCleanup(db.close)
        db.execute('PRAGMA journal_mode=WAL').fetchone()
        db.execute('INSERT INTO conversation_summaries (conversation_id, step_count) VALUES (?,1)', ('other',))
        db.commit()
        probe, wait, _ = self.manager.sync_watch_source('antigravity', self.sid)
        self.addCleanup(wait.close)
        store = self.adapter.store
        with mock.patch.object(store, 'summary_cursor', wraps=store.summary_cursor) as read:
            before = probe()
            self.assertEqual(before, probe())
            self.assertEqual(read.call_count, 1)
            db.execute("UPDATE conversation_summaries SET step_count=2 WHERE conversation_id='other'")
            db.commit()
            self.assertEqual(before, probe())
            self.assertEqual(read.call_count, 2)
            db.execute('UPDATE conversation_summaries SET step_count=6 WHERE conversation_id=?', (CID,))
            db.commit()
            self.assertNotEqual(before, probe())

    def test_idle_cursor_excludes_unchanged_log_tail_from_detail_sync_and_writes(self):
        cli = self.adapter.cli
        with mock.patch.object(cli, 'current_model_quota', return_value={}), \
                mock.patch.object(cli, 'context_window_metadata', return_value={}), \
                mock.patch.object(self.adapter, 'account_scope', return_value='test'):
            initial = self.manager.history_sync('antigravity', self.sid, 'recent', {})
            self.assertIn('Turn 2 answer', json.dumps(initial))
            with closing(sqlite3.connect(self.root / 'conversation_summaries.db')) as db, db:
                db.execute('ALTER TABLE conversation_summaries ADD COLUMN last_user_input_time TEXT')
                db.execute('ALTER TABLE conversation_summaries ADD COLUMN last_user_input_step_index INTEGER')
                stamp = '2026-11-19T10:01:00.654321Z'
                db.execute('UPDATE conversation_summaries SET step_count=6,last_user_input_step_index=5,'
                           'last_user_input_time=?, last_modified_time=?', (stamp, stamp))
            recent = self.manager.history_sync('antigravity', self.sid, 'recent', {})
            self.assertNotIn('Turn 2 answer', json.dumps(recent))
            self.assertIn('Turn 2', json.dumps(recent))
            for options in ({}, {'background': True}, {'historyBefore': '9'}):
                detail = self.adapter.call('detail', self.sid, options)
                self.assertEqual(detail['messages'][-1]['text'], 'Turn 2')
                self.assertNotIn('revertStepIndex', detail['messages'][-1])
            self.assertEqual(self.manager.call('antigravity', 'revert', self.sid, self.payload())['status'], 'blocked')
            self.assertFalse(self.calls)
            with mock.patch.object(cli, 'fork_conversation') as fork:
                result = self.manager.call('antigravity', 'fork', self.sid, {'messageId': '6', 'id': str(uuid.uuid4())})
                self.assertEqual(result['status'], 'blocked')
                fork.assert_not_called()
            with closing(sqlite3.connect(self.root / 'conversation_summaries.db')) as db, db:
                db.execute('UPDATE conversation_summaries SET last_modified_time=?', ('2026-11-19T10:01:04Z',))
            self.assertIn('Turn 2 answer', json.dumps(self.adapter.call('detail', self.sid)))
