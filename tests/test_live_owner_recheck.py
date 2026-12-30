"""An already-running owner may predate gateway-side history reconciliation."""
import json
from pathlib import Path
import tempfile
import threading
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

from bridge.app.service import Bridge, LiveSession
from bridge.features.sessions.store import SessionStore
from test_live_history_repair import prompt, reply


def turn(name, *, running=False, answer=True):
    items = [prompt(name)]
    if answer:
        items.append(reply(name))
    return {'turnId': name, 'status': 'inProgress' if running else 'completed', 'items': items}


class LiveOwnerRecheckTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(dir=Path(__file__).parents[1] / '.tmp')
        self.addCleanup(folder.cleanup)
        home = Path(folder.name)
        self.path = home / 'sessions' / 'fixture.jsonl'
        self.path.parent.mkdir()
        self.path.touch()
        self.store = SessionStore(home)
        self.meta = {'id': 't', 'cwd': str(home), 'model_provider': 'local', 'rollout_path': str(self.path)}
        self.store.get = lambda _: self.meta
        self.s = s = LiveSession('t')
        s.state = {'id': 't', 'cwd': str(home), 'modelProvider': 'local',
                   'threadRuntimeStatus': {'type': 'idle'}, 'requests': [],
                   'turnsPagination': {'hasLoadedOldest': True},
                   'turns': [turn('A', running=True, answer=False)]}
        s.connected = True
        s.owner = 'desktop-runtime:verified'
        self.b = b = Bridge.__new__(Bridge)
        b.host = 'local'
        b.entry_label = 'Test'
        b.lock = threading.RLock()
        b.live = {'t': s}
        b.session = lambda *a, **kw: s
        b.store = self.store
        b.closed = threading.Event()
        self.addCleanup(b.closed.set)
        b._attach = Mock(side_effect=AssertionError('no passive activation'))
        b.ipc = SimpleNamespace(hosted=True, legacy_owners=set(), socket=object(),
                                request=Mock(side_effect=self.cold_owner))
        b._access = lambda *args: {}
        b._overlay_native_goal = lambda s, tid, view: view
        b._submission_meta = b._annotate_upload_attachments = b._merge_submission_attachments = lambda *args: None
        b._fork_origin = b._draft_account_identity = lambda *args: None
        b._refresh_session_goal = lambda *args: False
        self.write('A')
        self.write('B')
        self.history = self.store.history = Mock(wraps=self.store.history)

    def publish(self, *turns, status='idle'):
        with self.s.condition:
            self.s.state = {**self.s.state, 'turns': list(turns), 'threadRuntimeStatus': {'type': status}}
            self.s.changed()

    def cold_owner(self, *args, **kwargs):
        # A previously installed component refreshes the last page only.
        self.publish(turn('A', answer=False), turn('B'))
        return {'result': {}}

    def write(self, name, *, complete=True, answer=True):
        def event(kind, **data):
            return {'type': 'event_msg', 'payload': {'thread_id': 't', 'type': kind, 'turn_id': name, **data}}
        def message(role, text, mid):
            return {'type': 'response_item', 'payload': {'type': 'message', 'role': role, 'id': mid,
                'phase': 'final_answer' if role == 'assistant' else None,
                'content': [{'type': 'input_text' if role == 'user' else 'output_text', 'text': text}]}}
        rows = [event('task_started'), message('user', 'ask-' + name, 'q-' + name)]
        if answer:
            rows.append(message('assistant', 'answer-' + name, 'r-' + name))
        if complete:
            rows.append(event('task_complete', last_agent_message='answer-' + name if answer else None))
        with self.path.open('a', encoding='utf-8') as stream:
            stream.writelines(json.dumps(row) + '\n' for row in rows)

    def recent(self, **options):
        return self.b.timeline_read('t', 'sync', sync_mode='recent', **options)

    @staticmethod
    def texts(rows):
        return [r['text'] for r in rows if r['role'] in ('assistant', 'user')]

    def check_visible(self, expected):
        self.recent()
        with self.s.condition:
            self.s.condition.wait_for(lambda: self.texts(
                [r for t in self.s.view()['turns'] for r in t['messages']]) == expected, timeout=1.5)
        page = self.recent()
        self.assertEqual(self.texts(page['rows']), expected)
        self.assertTrue(self.recent(ifVersion=page['version'])['notModified'])

    def test_older_partial_and_tool_only_turns_without_completion_text(self):
        for name in 'CDEFGH':
            self.write(name)
        rows = [json.loads(line) for line in self.path.read_text().splitlines()]
        for row in rows:
            row['payload'].pop('last_agent_message', None)
        self.path.write_text(''.join(json.dumps(row) + '\n' for row in rows))
        first = turn('A', answer=False)
        first['items'].append({'type': 'commandExecution', 'id': 'cmd', 'status': 'completed', 'command': 'pwd'})
        second = turn('B')
        second['items'][-1]['text'] = 'ans'
        self.publish(first, second, *(turn(k) for k in 'CDEFGH'))
        self.b.ipc.request.side_effect = lambda *a, **kw: None
        self.check_visible([msg for k in 'ABCDEFGH' for msg in ('ask-' + k, 'answer-' + k)])
        self.assertEqual(self.history.call_count, 1)
        self.assertEqual(self.s.state['turns'][:2], [first, second])

    def test_installed_paged_owner_repairs_two_turns_without_reconnecting_or_mutating_patch_base(self):
        self.check_visible(['ask-A', 'answer-A', 'ask-B', 'answer-B'])
        self.assertEqual(self.s.state['turns'][0], turn('A', answer=False))
        self.assertEqual(self.s.view()['status'], 'idle')
        self.b._attach.assert_not_called()
        self.b.ipc.request.assert_called_once()
        args, kw = self.b.ipc.request.call_args
        self.assertEqual(args, ('thread-follower-load-complete-history', {'conversationId': 't'}))
        self.assertEqual(kw['target'], self.s.owner)
        self.assertEqual(self.history.call_count, 1)
        self.assertLessEqual(self.history.call_args.kwargs['item_limit'], 100)

    def test_missing_entire_turn_even_when_live_state_looks_complete(self):
        self.publish(turn('A'))
        self.b.ipc.request.side_effect = lambda *a, **k: self.publish(turn('A'), turn('B'))
        self.check_visible(['ask-A', 'answer-A', 'ask-B', 'answer-B'])
        self.b.ipc.request.assert_called_once()
        self.history.assert_not_called()

    def test_middle_turn_hole_requires_a_native_read_not_a_saved_insertion(self):
        self.write('C')
        self.publish(turn('A'), turn('C'))
        self.b.ipc.request.side_effect = lambda *a, **k: self.publish(turn('A'), turn('B'), turn('C'))
        self.check_visible(['ask-A', 'answer-A', 'ask-B', 'answer-B', 'ask-C', 'answer-C'])
        self.b.ipc.request.assert_called_once()
        self.history.assert_not_called()

    def test_unverified_gap_is_reported_without_granting_control_or_appending_turns(self):
        self.write('C')
        self.publish(turn('A'), turn('C'))
        self.b.ipc.request.side_effect = lambda *a, **k: None
        self.wait_review()
        page = self.recent()
        self.assertEqual(page['meta']['unverifiedHistoryCount'], 1)
        self.assertTrue(page['meta']['connected'])
        self.assertEqual(self.texts(page['rows']), ['ask-A', 'answer-A', 'ask-C', 'answer-C'])
        self.b.ipc.request.assert_called_once()
        self.publish(turn('A'), turn('B'), turn('C'))
        self.wait_review()
        self.assertNotIn('unverifiedHistoryCount', self.recent()['meta'])

    def test_saved_item_from_another_thread_is_not_evidence(self):
        rows = [json.loads(line) for line in self.path.read_text().splitlines()]
        rows[2]['payload']['thread_id'] = 'another'
        self.path.write_text(''.join(json.dumps(row) + '\n' for row in rows))
        self.wait_review()
        self.assertNotIn('answer-A', self.texts(self.recent()['rows']))
        self.assertEqual(self.s.view()['unverifiedHistoryCount'], 1)

    def test_dense_index_and_cached_tail_cannot_hide_older_missing_reply(self):
        self.path.write_text('')
        keys = [str(i) for i in range(120)]
        for k in keys:
            self.write(k)
        saved = self.history('t', turn_limit=120)
        self.s.sync_history_revision = self.store.history_revision('t')
        with self.s.condition:
            self.s.set_history({**saved, 'turns': saved['turns'][-3:]})
        self.s.state['turnsPagination']['hasLoadedOldest'] = False
        self.publish(*(turn(k, answer=k != '80') for k in keys[-40:]))
        self.b.ipc.request.side_effect = lambda *a, **k: None
        indexed = {**saved, 'turns': saved['turns'][-20:], 'historyReadSource': 'native-index',
                   'turnsPagination': {'hasLoadedOldest': False}}
        self.history.reset_mock()
        with patch.object(self.store, '_indexed_history', return_value=indexed):
            self.wait_review()
        self.assertEqual(self.history.call_count, 2)
        self.assertEqual(self.history.call_args.kwargs['turn_limit'], 40)
        with self.s.condition:
            self.s.set_history(saved)
        self.assertIsNone(self.s.sync_saved_prefix)
        view = self.s.view(sync_history=True)
        self.assertEqual(self.texts([m for t in view['turns'] for m in t['messages']]),
                         [msg for k in keys for msg in ('ask-' + k, 'answer-' + k)])
        self.wait_review()
        self.b.ipc.request.assert_called_once()

    def test_large_old_prefix_missing_even_the_completion_hint(self):
        self.path.write_text(self.path.read_text().replace('answer-A', 'answer-A' + 'z' * 70000))
        first = turn('A')
        first['items'][-1]['text'] = 'ans'
        self.publish(first, turn('B'))
        self.b.ipc.request.side_effect = lambda *a, **k: None
        self.wait_review()
        self.assertIn('A', self.s.tail_check.replies)
        self.assertEqual(len(self.s.tail_check.replies['A'][1]['text']), 70008)
        self.wait_review()
        self.b.ipc.request.assert_called_once()
        self.history.assert_called_once()

    def test_delayed_persistence_does_not_republish_unchanged_bodies(self):
        self.publish(turn('A'), turn('B'))
        page = self.recent()
        for _ in range(10):
            self.assertTrue(self.recent(ifVersion=page['version'])['notModified'])
        self.history.assert_not_called()
        self.b.ipc.request.assert_not_called()
        self.publish(turn('A'), turn('B'), turn('C', running=True, answer=False), status='active')
        self.write('C', complete=False, answer=False)
        self.recent()
        self.b.ipc.request.assert_not_called()
        self.history.assert_not_called()

    def test_unobserved_terminal_write_wakes_active_cli_without_resuming_it(self):
        s = self.s
        s.runtime = s.origin = 'cli'
        s.owner = 'cli:t'
        self.publish(turn('A'), turn('B', running=True, answer=False), status='active')
        self.b.cli_sessions = Mock()
        self.b.cli_sessions.refresh.side_effect = lambda tid: self.publish(turn('A'), turn('B'))
        self.check_visible(['ask-A', 'answer-A', 'ask-B', 'answer-B'])
        self.b.cli_sessions.refresh.assert_called_once_with('t')
        self.b.cli_sessions.attach.assert_not_called()
        self.b.ipc.request.assert_not_called()
        self.history.assert_not_called()

    def test_matching_ids_never_import_control_or_cross_a_provider_change(self):
        saved = self.history('t', turn_limit=2, item_limit=40)
        self.history.reset_mock()
        saved['modelProvider'] = 'another'
        saved['requests'] = [{'id': 'bogus'}]
        self.history.return_value = saved
        self.check_visible(['ask-A', 'ask-B', 'answer-B'])
        self.assertEqual(self.s.view()['requests'], [])
        self.b.ipc.request.assert_called_once()

    def test_unchanged_rollout_and_actual_ipc_catch_up_without_a_second_join(self):
        from bridge.clients.codex.desktop_host import _Follower
        from bridge.clients.codex.ipc import DesktopIPC
        from bridge.clients.codex import desktop_runtime
        import test_hosted_desktop
        import socket

        h = test_hosted_desktop.HostedSessionTests()
        self.addCleanup(h.doCleanups)
        h.setUp()
        h.thread['cwd'] = self.meta['cwd']
        h.thread['modelProvider'] = self.meta['model_provider']
        h.thread['status'] = {'type': 'active'}
        h.turns = [{'id': 'A', 'status': 'inProgress', 'items': []}]
        h.items = [{'turnId': 'A', 'item': prompt('A')}]
        self.b.notification_dirty = set()
        self.b.notification_event = threading.Event()
        self.b.released_cli = SimpleNamespace(contains=lambda _: False)
        left, right = socket.socketpair()
        self.addCleanup(left.close)
        self.addCleanup(right.close)
        endpoint = {'path': '/fixture/endpoint', 'generation': 'verified', 'controlToken': 'a' * 64}
        follower = _Follower(right, self.s.owner, endpoint['controlToken'], 'verified', h.sessions)
        self.addCleanup(follower.close)
        h.sessions.on_state = follower.snapshot
        threading.Thread(target=follower.read, daemon=True).start()
        ipc = self.b.ipc = DesktopIPC('/fixture/old', self.b._event, codex_home=h.temp.name)
        self.addCleanup(ipc.close)
        with patch('bridge.clients.codex.ipc.connect_stream', return_value=left), \
             patch.object(desktop_runtime, 'hosted_endpoint', return_value=endpoint), \
             patch.object(desktop_runtime, 'verify_hosted_peer'):
            ipc.connect()
            ipc.follow('t', self.s.owner)
            self.assertTrue(self.b.notification_event.wait(2))
            self.assertEqual(self.s.state['threadRuntimeStatus']['type'], 'active')
            h.thread['status'] = {'type': 'idle'}
            h.turns = [{'id': tid, 'status': 'completed', 'items': []} for tid in ('A', 'B')]
            h.items = [{'turnId': tid, 'item': item} for tid in ('A', 'B') for item in (prompt(tid), reply(tid))]
            self.check_visible(['ask-A', 'answer-A', 'ask-B', 'answer-B'])
            self.assertEqual(self.s.view()['status'], 'idle')
            self.assertEqual([w['method'] for w in h.writes if w.get('method') == 'thread/loaded/list'],
                             ['thread/loaded/list'])
            self.assertFalse(any(w.get('method') in ('thread/resume', 'turn/start') for w in h.writes))

    def wait_review(self):
        self.recent()
        with self.s.condition:
            self.assertTrue(self.s.condition.wait_for(lambda: not self.s.tail_check.pending, 3))

    def test_large_completion_or_no_turn_id_still_verifies_without_a_body_scan(self):
        self.path.write_text('')
        self.write('A', complete=False, answer=False)
        with self.path.open('a') as stream:
            stream.write(json.dumps({'type': 'event_msg', 'payload': {
                'type': 'task_complete', 'turn_id': 'A', 'last_agent_message': '甲' * 800000}}) + '\n')
        self.publish(turn('A', running=True, answer=False), status='active')
        self.b.ipc.request.side_effect = lambda *a, **k: self.publish(turn('A'))
        self.check_visible(['ask-A', 'answer-A'])
        self.history.assert_not_called()

    def test_old_display_reply_is_dropped_when_saved_tail_is_replaced_or_rolled_back(self):
        self.check_visible(['ask-A', 'answer-A', 'ask-B', 'answer-B'])
        with self.path.open('a') as stream:
            stream.write(json.dumps({'type': 'event_msg', 'payload': {
                'type': 'thread_rolled_back', 'num_turns': 2}}) + '\n')
        self.wait_review()
        self.assertNotIn('answer-A', self.texts(self.recent()['rows']))
        self.path.write_text('')
        self.write('B')
        self.wait_review()
        self.assertNotIn('answer-A', self.texts(self.recent()['rows']))

    def test_reused_revision_does_not_mask_a_later_regression(self):
        self.check_visible(['ask-A', 'answer-A', 'ask-B', 'answer-B'])
        self.publish(turn('A', answer=False), turn('B', running=True, answer=False), status='active')
        self.check_visible(['ask-A', 'answer-A', 'ask-B', 'answer-B'])
        self.assertEqual(self.b.ipc.request.call_count, 2)

    def test_earlier_hint_extends_only_to_oldest_missing_turn(self):
        self.write('C')
        self.write('D')
        self.publish(turn('A', answer=False), turn('B'), turn('C'), turn('D'))
        self.b.ipc.request.side_effect = lambda *a, **k: None
        self.check_visible(['ask-A', 'answer-A', 'ask-B', 'answer-B', 'ask-C', 'answer-C', 'ask-D', 'answer-D'])
        self.assertEqual(self.history.call_args.kwargs['turn_limit'], 4)

    def test_last_revision_wins_when_a_source_change_races_the_read(self):
        entered, release = threading.Event(), threading.Event()
        def delay(*a, **kw):
            if not entered.is_set():
                entered.set()
                release.wait(3)
            else:
                self.publish(turn('A'), turn('B'), turn('C'))

        self.b.ipc.request.side_effect = delay
        try:
            self.recent()
            self.assertTrue(entered.wait(1))
            self.write('C')
            self.recent()
        finally:
            release.set()
        with self.s.condition:
            self.assertTrue(self.s.condition.wait_for(lambda: self.s.state['turns'][-1]['turnId'] == 'C', 2))
        self.assertEqual(self.b.ipc.request.call_count, 2)

    def test_temporary_read_error_can_recover_same_revision(self):
        self.history.side_effect = OSError('delayed write')
        self.wait_review()
        self.history.side_effect = None
        self.s.tail_check.retry_after = 0
        self.check_visible(['ask-A', 'answer-A', 'ask-B', 'answer-B'])

    def test_rollback_before_first_read_never_reimports_discarded_body(self):
        self.publish(turn('A', answer=False), turn('B'))
        with self.path.open('a') as stream:
            stream.write(json.dumps({'type': 'event_msg', 'payload': {
                'thread_id': 't', 'type': 'thread_rolled_back', 'num_turns': 2}}) + '\n')
        self.wait_review()
        self.assertNotIn('answer-A', self.texts(self.recent()['rows']))
        self.history.assert_not_called()

    def test_saved_input_with_a_different_native_id_cannot_anchor_a_reply(self):
        self.path.write_text(self.path.read_text().replace('q-A', 'other-message'))
        self.wait_review()
        self.assertNotIn('answer-A', self.texts(self.recent()['rows']))

    def test_source_change_during_saved_read_discards_old_body_before_publication(self):
        old = self.history('t', turn_limit=2, item_limit=40)

        def replace(*a, **kw):
            self.path.write_text('')
            self.write('B')
            return old

        self.history.side_effect = replace
        self.wait_review()
        self.assertNotIn('answer-A', self.texts([r for turn in self.s.view()['turns'] for r in turn['messages']]))

    def test_replaced_or_shorter_question_and_answer_do_not_restore_old_content(self):
        self.check_visible(['ask-A', 'answer-A', 'ask-B', 'answer-B'])
        edited = turn('A')
        edited['items'][-1]['text'] = 'edited'
        self.publish(edited, turn('B'))
        self.check_visible(['ask-A', 'edited', 'ask-B', 'answer-B'])
        self.publish(turn('B'))
        self.assertEqual([t['id'] for t in self.s.view()['turns']], ['B'])
        self.assertFalse(self.s.tail_check.replies)

    def test_verified_native_empty_and_interrupted_turns_remain_empty(self):
        empty = {**turn('A', answer=False), '_itemsComplete': True}
        aborted = {**turn('B', answer=False), 'status': 'interrupted'}
        self.publish(empty, aborted)
        self.b.ipc.request.side_effect = lambda *a, **k: None
        self.wait_review()
        self.assertEqual(self.texts(self.recent()['rows']), ['ask-A', 'ask-B'])
        self.history.assert_not_called()

    def test_legacy_view_recovers_without_a_manual_reconnect(self):
        self.b.catalog_reader = SimpleNamespace(model_identity=lambda *a: None)
        self.b._goal_activation_ids = lambda t: []
        self.b.goal_transport = None
        self.b._recent_revision = Mock(wraps=self.b._recent_revision)
        with patch('bridge.app.service.artifact_paths', return_value={}), \
             patch('bridge.app.service.host_file_links', return_value={}):
            self.b.view('t')
            with self.s.condition:
                self.assertTrue(self.s.condition.wait_for(lambda: self.s.state['turns'][-1]['turnId'] == 'B', 1))
            self.assertEqual(self.b._recent_revision.call_count, 1)
            self.b._attach.assert_not_called()

    def test_no_owner_refresh_when_its_identity_or_home_has_changed(self):
        self.b.ipc.hosted_generation = 'another'
        self.wait_review()
        self.b.ipc.request.assert_not_called()

    def test_repaired_answer_is_reused_during_later_stream_traffic(self):
        self.check_visible(['ask-A', 'answer-A', 'ask-B', 'answer-B'])
        self.write('C', complete=False, answer=False)
        self.b.ipc.request.side_effect = lambda *a, **kw: None
        for i in range(8):
            self.publish(turn('A', answer=False), turn('B'), turn('C', running=True), status='active')
            with self.path.open('a') as out:
                out.write(json.dumps({'type': 'event_msg', 'payload': {'type': 'token_count'}}) + '\n')
            self.wait_review()
        self.assertIn('answer-A', self.texts(self.recent()['rows']))
        self.b.ipc.request.assert_called_once()
        self.history.assert_called_once()

    def test_rewrite_with_more_bytes_cannot_retain_a_removed_saved_reply(self):
        self.check_visible(['ask-A', 'answer-A', 'ask-B', 'answer-B'])
        self.path.write_text('')
        for name in 'BCD':
            self.write(name)
        self.b.ipc.request.side_effect = lambda *a, **kw: None
        self.wait_review()
        self.assertNotIn('answer-A', self.texts(self.recent()['rows']))

    def test_entering_approval_never_preserves_an_unverified_saved_reply(self):
        self.check_visible(['ask-A', 'answer-A', 'ask-B', 'answer-B'])
        self.path.write_text('')
        with self.s.condition:
            self.s.state['threadRuntimeStatus'] = {'type': 'active', 'activeFlags': ['waitingOnApproval']}
            self.s.changed()
        self.assertNotIn('answer-A', self.texts(self.recent()['rows']))
        self.history.assert_called_once()

    def test_large_earlier_answer_outside_the_metadata_window_is_still_recovered(self):
        long_text = 'answer-' * 10000
        self.path.write_text(self.path.read_text().replace('answer-A', long_text))
        self.wait_review()
        page = self.recent()
        answer = next(row for row in page['rows'] if row['turnId'] == 'A' and row['role'] == 'assistant')
        self.assertFalse(answer['forkable'])
        self.assertTrue(answer['truncated'])
        text = ''
        while len(text) < answer['bodyChars']:
            body = self.b.timeline_read('t', 'sync', sync_mode='body', key=answer['key'],
                                        version=answer['version'], offset=len(text))
            self.assertTrue(body['text'])
            text += body['text']
        self.assertEqual(text, long_text)
        self.assertEqual(self.history.call_count, 1)

    def test_large_abandoned_reply_is_never_reused_after_rollback(self):
        self.path.write_text('')
        self.write('A')
        with self.path.open('a') as stream:
            stream.write(json.dumps({'type': 'event_msg', 'payload': {
                'thread_id': 't', 'type': 'thread_rolled_back', 'num_turns': 1}}) + '\n')
            stream.write(json.dumps({'type': 'response_item', 'payload': {
                'type': 'reasoning', 'summary': [{'text': 'z' * 90000}]}}) + '\n')
        self.write('B')
        self.wait_review()
        self.assertNotIn('answer-A', self.texts(self.recent()['rows']))

    def test_not_yet_persisted_idle_mismatch_only_refreshes_existing_owner(self):
        self.path.unlink()
        self.b.ipc.request.side_effect = lambda *a, **k: self.publish(turn('A'), turn('B'))
        self.check_visible(['ask-A', 'answer-A', 'ask-B', 'answer-B'])
        self.b.ipc.request.assert_called_once()
        self.history.assert_not_called()

    def test_pending_approval_and_unverified_owners_are_not_probed(self):
        self.s.state['threadRuntimeStatus'] = {'type': 'active', 'activeFlags': ['waitingOnApproval']}
        self.recent()
        self.s.state['threadRuntimeStatus'] = {'type': 'idle'}
        self.b.ipc.legacy_owners.add(self.s.owner)
        self.recent()
        self.b.ipc.legacy_owners.clear()
        self.s.owner = None
        self.recent()
        self.b.ipc.request.assert_not_called()
        self.history.assert_not_called()

    def test_repeated_reads_coalesce_and_stale_saved_read_cannot_survive_disconnect(self):
        entered, release, finished = threading.Event(), threading.Event(), threading.Event()
        saved = self.history('t', turn_limit=2, item_limit=40)
        self.history.reset_mock()

        def delay(*a, **kw):
            entered.set()
            release.wait(3)
            finished.set()
            return saved

        self.history.side_effect = delay
        try:
            self.recent()
            self.assertTrue(entered.wait(1))
            for _ in range(8):
                self.recent()
            with self.s.condition:
                self.s.connection_epoch += 1
                self.s.owner = 'desktop-runtime:second'
                self.publish(turn('B'))
        finally:
            release.set()
        self.assertTrue(finished.wait(1))
        self.assertEqual(self.history.call_count, 1)
        self.assertEqual([t['id'] for t in self.s.view()['turns']], ['B'])
        self.b.ipc.request.assert_called_once()
