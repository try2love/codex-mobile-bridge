"""A fresh gateway reconciles an old host window with native saved replies."""
import copy
from contextlib import closing
import json
import os
import sqlite3
import subprocess
import sys
import threading
import time
import unittest
import uuid
from unittest.mock import patch

from bridge.app.service import Bridge
from bridge.features.sessions.model import async_requests
from bridge.clients.codex.remote import RemoteStore
import test_bridge as support

THREAD = support.THREAD


class SavedAsyncQuestionTests(unittest.TestCase):
    setUp = support.IntegrationTests.setUp
    tearDown = support.IntegrationTests.tearDown

    def question(self):
        self.fixture.state['turns'] = [
            {'turnId': 'question', 'status': 'completed', 'items': [
                {'type': 'agentMessage', 'id': 'call-question', 'text': '',
                 'questions': [{'title': 'Quit the test App?', 'options': ['Done']},
                               {'title': 'Another question', 'options': ['Yes']}]}]},
            {'turnId': 'reply', 'status': 'completed', '_itemsComplete': False,
             'items': [{'type': 'agentMessage', 'id': 'final', 'text': 'Finished.'}]}]
        questions = async_requests(self.fixture.state)[0]['params']['questions']
        self.reply = '<send_user_message_question_reply>\n' + json.dumps([
            {'questionItemId': questions[0]['id'], 'question': questions[0]['question'], 'answer': 'Done'}
        ]) + '\n</send_user_message_question_reply>'
        return questions

    def save(self, text=None):
        records = [
            {'type': 'session_meta', 'payload': {'id': THREAD}},
            {'type': 'event_msg', 'payload': {'type': 'task_started', 'turn_id': 'reply'}},
            {'type': 'response_item', 'payload': {'type': 'message', 'role': 'user',
                'content': [{'type': 'input_text', 'text': self.reply if text is None else text}]}},
            *[{'type': 'response_item', 'payload': {'type': 'message', 'role': 'assistant',
                'content': [{'type': 'output_text', 'text': 'Output ' + str(i)}]}} for i in range(165)]]
        path = self.root / 'sessions/fixture.jsonl'
        path.write_text(''.join(json.dumps(row) + '\n' for row in records), encoding='utf-8')
        return path

    def test_fresh_gateway_removes_only_answered_question_from_old_host(self):
        first, second = self.question()
        self.save()
        original = copy.deepcopy(self.fixture.state)
        view = self.bridge.view(THREAD)
        self.assertEqual(view['requests'][0]['params']['questions'], [second])
        self.assertEqual(self.bridge.session(THREAD).pending_requests()[0]['params']['questions'], [second])
        self.assertEqual(self.fixture.state, original)
        self.bridge.close()
        self.bridge = Bridge(self.root, self.root / 'data', ipc_path=self.fixture.path,
                             codex_bin=self.root / 'fixture-codex-not-installed')
        self.assertEqual(self.bridge.view(THREAD)['requests'][0]['params']['questions'], [second])
        self.opened_desktop.assert_not_called()
        self.assertFalse(any(row.get('method', '').startswith('thread-follower-') for row in self.fixture.requests))

    def test_changed_saved_history_revokes_answer_evidence(self):
        questions = self.question()
        self.save()
        self.assertEqual(self.bridge.view(THREAD)['requests'][0]['params']['questions'], questions[1:])
        self.save('A normal supplemental message')
        self.assertEqual(self.bridge.view(THREAD)['requests'][0]['params']['questions'], questions)

    def test_tool_ack_assistant_quote_and_wrong_thread_do_not_answer(self):
        questions = self.question()
        path = self.save('A normal supplemental message')
        with path.open('a', encoding='utf-8') as stream:
            for row in [
                {'type': 'response_item', 'payload': {'type': 'function_call_output', 'call_id': 'call-question',
                    'output': '{"accepted":true}'}},
                {'type': 'response_item', 'payload': {'type': 'message', 'role': 'assistant',
                    'content': [{'type': 'output_text', 'text': self.reply}]}},
                {'type': 'event_msg', 'payload': {'type': 'task_started', 'thread_id': 'other', 'turn_id': 'reply'}},
                {'type': 'response_item', 'payload': {'type': 'message', 'role': 'user',
                    'content': [{'type': 'input_text', 'text': self.reply}]}}]:
                stream.write(json.dumps(row) + '\n')
        self.assertEqual(self.bridge.view(THREAD)['requests'][0]['params']['questions'], questions)

    def test_native_pending_approval_is_never_cleared_by_saved_reply(self):
        self.question()
        self.save()
        self.fixture.state['requests'] = [{'id': 'approval', 'method': 'item/commandExecution/requestApproval',
                                          'params': {'command': 'echo test', 'cwd': '/workspace'}}]
        self.assertEqual(self.bridge.view(THREAD)['requests'][0]['id'], 'approval')

    def publish(self, session):
        self.fixture.revision += 1
        self.fixture.snapshot()
        with session.condition:
            self.assertTrue(session.condition.wait_for(lambda: session.revision == self.fixture.revision, timeout=2))

    def test_live_question_survives_the_owner_item_window_and_can_be_answered(self):
        questions = self.question()
        self.fixture.state['threadRuntimeStatus'] = {'type': 'active'}
        turn = self.fixture.state['turns'][0]
        turn['status'] = 'inProgress'
        self.fixture.state['turns'] = [turn]
        session = self.bridge.session(THREAD)
        pending = session.pending_requests()[0]
        turn.update(_itemsComplete=False, items=[{'type': 'reasoning', 'id': str(i)} for i in range(100)])
        self.publish(session)
        self.assertEqual(session.state, self.fixture.state)
        self.assertEqual(self.bridge.timeline_read(THREAD, 'sync', sync_mode='recent')['meta']['requests'], [pending])
        self.bridge.respond(THREAD, pending['id'], {'action': 'skip', 'questionId': questions[0]['id']})
        self.bridge.respond(THREAD, pending['id'], {'answers': {questions[1]['id']: ['Yes']}})
        call = self.fixture.requests[-1]
        self.assertEqual(call['method'], 'thread-follower-steer-turn')
        reply = call['params']['input'][0]['text']
        self.assertEqual(json.loads(reply.splitlines()[1])[0]['questionItemId'], questions[1]['id'])
        turn['items'].append({'type': 'steeringUserMessage', 'id': 'r', 'status': 'accepted', 'input': reply})
        self.publish(session)
        self.assertEqual(session.pending_requests(), [])

        turn['items'].pop()
        self.publish(session)
        self.assertEqual(session.pending_requests(), [])

    def test_live_reply_window_obeys_acceptance_and_rollback(self):
        first, second = self.question()
        question, reply = self.fixture.state['turns']
        reply['items'] = [{'type': 'steeringUserMessage', 'id': 'r', 'status': 'pending', 'input': self.reply}]
        session = self.bridge.session(THREAD)
        self.assertEqual(session.pending_requests()[0]['params']['questions'], [first, second])
        reply['items'][0]['status'] = 'accepted'
        self.publish(session)
        question.update(itemsPagination={'hasLoadedOldest': False}, items=[])
        reply['items'] = []
        self.publish(session)
        self.assertEqual(session.pending_requests()[0]['params']['questions'], [second])
        self.fixture.state['turns'].pop()
        self.publish(session)
        self.assertEqual(session.pending_requests()[0]['params']['questions'], [first, second])
        self.bridge._invalidate(session, 'disconnected')
        self.assertFalse(self.bridge.view(THREAD)['requests'])

    def test_live_window_never_preserves_rpc_approval_or_reuses_invalidated_question(self):
        self.question()
        self.fixture.state['requests'] = [{'id': 'command', 'method': 'item/commandExecution/requestApproval',
                                            'params': {'command': 'echo test', 'cwd': '/workspace'}}]
        session = self.bridge.session(THREAD)
        turn = self.fixture.state['turns'][0]
        self.fixture.state['requests'] = []
        turn.update(_itemsComplete=False, items=[])
        self.publish(session)
        self.assertEqual([item['method'] for item in session.pending_requests()], ['bridge/requestUserInputAsync'])
        turn['_itemsComplete'] = True
        self.publish(session)
        self.assertEqual(session.pending_requests(), [])
        turn['_itemsComplete'] = False
        self.publish(session)
        self.assertEqual(session.pending_requests(), [])

    def test_pending_answer_no_longer_in_current_turns_does_not_hide_question(self):
        questions = self.question()
        self.save()
        self.assertEqual(self.bridge.view(THREAD)['requests'][0]['params']['questions'], questions[1:])
        self.fixture.state['turns'].pop()
        self.fixture.revision += 1
        self.fixture.snapshot()
        session = self.bridge.live[THREAD]
        with session.condition:
            self.assertTrue(session.condition.wait_for(lambda: session.revision == self.fixture.revision, timeout=2))
        self.assertEqual(self.bridge.view(THREAD)['requests'][0]['params']['questions'], questions)

    def test_same_size_rewrite_with_preserved_mtime_invalidates_cache(self):
        questions = self.question()
        path = self.save()
        original = path.read_bytes()
        stamp = path.stat()
        self.assertEqual(self.bridge.view(THREAD)['requests'][0]['params']['questions'], questions[1:])
        self.save('x' * len(self.reply))
        # JSON escaping can change byte length; pad outside the JSON records.
        changed = path.read_bytes()
        path.write_bytes(changed.rstrip(b'\n') + b' ' * (len(original) - len(changed)) + b'\n')
        self.assertEqual(path.stat().st_size, stamp.st_size)
        os.utime(path, ns=(stamp.st_atime_ns, stamp.st_mtime_ns))
        self.assertEqual(self.bridge.view(THREAD)['requests'][0]['params']['questions'], questions)

    def test_edit_boundary_excludes_answer_in_parent_segment(self):
        questions = self.question()
        old = self.save()
        parent = old.with_name('rollout-date-' + THREAD + '.jsonl')
        old.rename(parent)
        child = str(uuid.uuid4())
        path = parent.with_name('rollout-date-' + THREAD + '_' + child + '.jsonl')
        cut = len(parent.read_bytes().splitlines(keepends=True)[0])
        rows = [
            {'type': 'session_meta', 'payload': {'id': THREAD, 'history_base': {
                'thread_id': THREAD, 'end_byte_offset': cut, 'end_ordinal_exclusive': 1}}},
            {'type': 'event_msg', 'payload': {'type': 'task_started', 'turn_id': 'reply'}},
            {'type': 'response_item', 'payload': {'type': 'message', 'role': 'user',
                'content': [{'type': 'input_text', 'text': 'Replacement without a reply'}]}}]
        path.write_text(''.join(json.dumps(row) + '\n' for row in rows), encoding='utf-8')
        with closing(sqlite3.connect(self.root / 'state_5.sqlite')) as conn, conn:
            conn.execute('UPDATE threads SET rollout_path=? WHERE id=?', (str(path), THREAD))
        self.assertEqual(self.bridge.view(THREAD)['requests'][0]['params']['questions'], questions)

    def index(self, path):
        database = self.root / 'thread_history_1.sqlite'
        with closing(sqlite3.connect(database)) as conn, conn:
            conn.executescript('''
                CREATE TABLE thread_items(thread_id,turn_id,item_id,item_type,rollout_ordinal,updated_at_ordinal,item_json);
                CREATE TABLE thread_turns(thread_id,turn_id,status,error_json,started_at,first_user_item_id);
                CREATE TABLE thread_history_projection_state(thread_id,next_rollout_byte_offset);
            ''')
            conn.execute('INSERT INTO thread_history_projection_state VALUES(?,?)', (THREAD, path.stat().st_size))
            conn.execute('INSERT INTO thread_turns VALUES(?,?,?,?,?,?)', (THREAD, 'reply', 'completed', None, 1, 'accepted'))
            for i, status in enumerate(('accepted', 'rejected')):
                answer = json.loads(self.reply.split('\n')[1])
                answer[0]['questionItemId'] = json.dumps(['request_user_input_async', 'call-question', i], separators=(',', ':'))
                text = '<send_user_message_question_reply>\n' + json.dumps(answer) + '\n</send_user_message_question_reply>'
                item = {'id': status, 'type': 'steeringUserMessage', 'status': status, 'input': text}
                conn.execute('INSERT INTO thread_items VALUES(?,?,?,?,?,?,?)',
                             (THREAD, 'reply', status, 'steeringUserMessage', i, i, json.dumps(item)))
        return database

    def test_native_index_reads_only_reply_candidates_and_acceptance(self):
        questions = self.question()
        path = self.save()
        self.index(path)
        with patch.object(self.bridge.store, '_rollout_question_replies', side_effect=AssertionError('Must use current index')):
            self.assertEqual(self.bridge.view(THREAD)['requests'][0]['params']['questions'], questions[1:])

    def test_indexed_answers_are_scoped_to_current_turns_even_on_a_cache_hit(self):
        self.question()
        self.index(self.save())
        read = self.bridge.store.question_replies
        self.assertTrue(read(THREAD))
        self.assertEqual(read(THREAD, turn_ids=('question',)), [])
        self.assertEqual(read(THREAD, turn_ids=('reply',)), read(THREAD))

    def test_compacted_rollout_uses_read_only_retained_index(self):
        questions = self.question()
        path = self.save()
        self.index(path)
        path.unlink()
        self.assertEqual(self.bridge.view(THREAD)['requests'][0]['params']['questions'], questions[1:])

    def test_unreadable_retained_index_keeps_pending_card_without_failing_view(self):
        questions = self.question()
        self.save().unlink()
        sqlite3.connect(self.root / 'thread_history_1.sqlite').close()
        self.assertEqual(self.bridge.view(THREAD)['requests'][0]['params']['questions'], questions)

    def test_native_index_rewrite_without_rollout_append_invalidates_cache(self):
        questions = self.question()
        path = self.save()
        database = self.index(path)
        self.assertEqual(self.bridge.view(THREAD)['requests'][0]['params']['questions'], questions[1:])
        with closing(sqlite3.connect(database)) as conn, conn:
            conn.execute("UPDATE thread_items SET item_json=? WHERE item_id='accepted'", (json.dumps({
                'id': 'accepted', 'type': 'steeringUserMessage', 'status': 'rejected', 'input': self.reply}),))
        self.assertEqual(self.bridge.view(THREAD)['requests'][0]['params']['questions'], questions)

    def test_stale_index_uses_current_rollout(self):
        questions = self.question()
        path = self.save()
        self.index(path)
        self.save('No accepted answer')
        self.assertEqual(self.bridge.view(THREAD)['requests'][0]['params']['questions'], questions)

    def test_ssh_injected_store_reads_same_evidence_without_installed_package(self):
        self.question()
        self.save()
        def read(alias, source, timeout, *, control=None):
            self.assertIsNone(control)
            source = 'import os\nos.environ["CODEX_HOME"]=' + repr(str(self.root)) + '\n' + source
            result = subprocess.run([sys.executable, '-X', 'utf8', '-B', '-I', '-'], input=source,
                                    capture_output=True, text=True, encoding='utf-8', check=True)
            return json.loads(result.stdout)
        with patch('bridge.clients.codex.remote.ssh_read', side_effect=read):
            self.assertEqual(RemoteStore('fixture').question_replies(THREAD), self.bridge.store.question_replies(THREAD))

    def test_ssh_answer_verifies_saved_evidence_even_during_background_cooldown(self):
        self.question()
        self.save()
        session = self.bridge.session(THREAD)
        replies = self.bridge.store.question_replies(THREAD)
        remote = object.__new__(Bridge)
        remote.store = RemoteStore('fixture')
        session.recorded_question_answers = {}
        session.question_retry_at = float('inf')
        with patch.object(remote.store, 'question_replies', return_value=replies) as lookup:
            remote._refresh_question_answers(session, verify=True)
            lookup.assert_called_once_with(THREAD)
            self.assertEqual(len(session.pending_requests()[0]['params']['questions']), 1)
        with patch.object(remote.store, 'question_replies', side_effect=ValueError('unavailable')):
            with self.assertRaisesRegex(ValueError, '^暂时无法核对问题状态'):
                remote._refresh_question_answers(session, verify=True)

    def test_slow_ssh_reply_read_is_background_single_flight(self):
        self.question()
        self.save()
        session = self.bridge.session(THREAD)
        replies = self.bridge.store.question_replies(THREAD)
        session.recorded_question_answers = {}
        session.question_retry_at = 0
        remote_bridge = object.__new__(Bridge)
        remote_bridge.store = RemoteStore('fixture')
        started, release = threading.Event(), threading.Event()
        def read(thread_id):
            started.set()
            self.assertTrue(release.wait(3))
            return replies
        with patch.object(remote_bridge.store, 'question_replies', side_effect=read) as query:
            try:
                remote_bridge._refresh_question_answers(session)
                self.assertTrue(started.wait(2))
                remote_bridge._refresh_question_answers(session)
                self.assertEqual(query.call_count, 1)
                self.assertEqual(len(session.pending_requests()[0]['params']['questions']), 2)
            finally:
                release.set()
            with session.condition:
                self.assertTrue(session.condition.wait_for(lambda: bool(session.recorded_question_answers), timeout=2))
            remote_bridge._refresh_question_answers(session)
            self.assertEqual(query.call_count, 1)

    def test_local_question_scan_does_not_hold_the_store_cache_lock(self):
        self.question()
        self.save()
        store = self.bridge.store
        scan = store._rollout_question_replies
        def check(*args):
            self.assertTrue(store.question_lock.acquire(blocking=False))
            store.question_lock.release()
            return scan(*args)
        with patch.object(store, '_rollout_question_replies', side_effect=check):
            self.assertTrue(store.question_replies(THREAD))

    def test_progressive_read_holds_only_unverified_old_cards_not_pending_work(self):
        first, second = self.question()
        self.save()
        session = self.bridge.session(THREAD, attach=False, background=True)
        self.bridge._attach(session)
        self.assertTrue(session.timeline_view(True)['requests'])
        replies = self.bridge.store.question_replies(THREAD)
        started, release, done = threading.Event(), threading.Event(), threading.Event()
        def read(thread_id, *, turn_ids):
            started.set()
            release.wait(3)
            return replies
        def fetch():
            self.bridge.session(THREAD, attach=False, background=True)
            done.set()
        with patch.object(self.bridge.store, 'question_replies', side_effect=read) as query:
            worker = threading.Thread(target=fetch)
            worker.start()
            try:
                self.assertTrue(started.wait(2))
                self.assertTrue(done.wait(.5), 'a history read blocked the foreground')
                self.assertEqual(session.view()['requests'], [])
                self.assertEqual(session.timeline_view(True)['requests'], [])
                self.assertEqual(session.pending_requests()[0]['params']['questions'], [first, second])
                self.assertTrue(session.has_work())
                self.bridge.session(THREAD, attach=False, background=True)
                self.assertEqual(query.call_count, 1)
            finally:
                release.set()
                worker.join(2)
            with session.condition:
                self.assertTrue(session.condition.wait_for(lambda: bool(session.recorded_question_answers), timeout=2))
            self.assertEqual(session.view()['requests'][0]['params']['questions'], [second])

    def test_answer_timing_separates_native_acceptance_from_storage_and_publish(self):
        from bridge.features.sessions.request_timing import SessionTiming
        questions = self.question()
        self.fixture.state['threadRuntimeStatus'] = {'type': 'active'}
        self.fixture.state['turns'][-1]['status'] = 'inProgress'
        self.save('A normal supplemental message')
        card = self.bridge.session(THREAD).pending_requests()[-1]
        timing = SessionTiming('respond')
        try:
            result = self.bridge.respond(THREAD, card['id'], {'answers': {q['id']: ['Yes'] for q in questions}})
        finally:
            timing.finish(timing.started, time.monotonic())
        self.assertEqual(result['status'], 'accepted')
        self.assertEqual(result.get('answerState'), 'received')
        self.assertTrue({'question_check', 'submission', 'owner_reply', 'receipt', 'publish'} <= timing.totals.keys())
        self.assertNotIn(THREAD, timing.fields())
        self.assertNotIn('Yes', timing.fields())

    def test_receipt_only_resolves_exact_native_replies_already_observed(self):
        questions = self.question()
        self.fixture.state['threadRuntimeStatus'] = {'type': 'active'}
        turn = self.fixture.state['turns'][-1]
        turn['status'] = 'inProgress'
        self.save('A normal supplemental message')
        session = self.bridge.session(THREAD)
        card = session.pending_requests()[-1]
        def accept(target, method, params, **kwargs):
            self.assertEqual(method, 'thread-follower-steer-turn')
            turn['items'].append({'type': 'steeringUserMessage', 'id': 'reply-1',
                                  'status': 'accepted', 'input': params['input']})
            self.publish(session)
            return {}
        with patch.object(self.bridge, '_call', side_effect=accept):
            result = self.bridge.respond(THREAD, card['id'], {'answers': {q['id']: ['Yes'] for q in questions}})
        self.assertEqual(session.pending_requests(), [])
        self.assertEqual(result.get('answerState'), 'answered')

    def test_recheck_saved_answer_at_write_without_scanning_for_unrelated_controls(self):
        first, second = self.question()
        self.fixture.state['threadRuntimeStatus'] = {'type': 'active'}
        self.fixture.state['turns'][-1]['status'] = 'inProgress'
        self.fixture.state['requests'] = [{'id': 'approval', 'method': 'item/commandExecution/requestApproval',
                                            'params': {'command': 'echo test', 'cwd': '/workspace'}}]
        self.save('A normal supplemental message')
        session = self.bridge.session(THREAD)
        card = session.pending_requests()[-1]
        self.save()
        store = self.bridge.store
        with patch.object(store, 'question_replies', wraps=store.question_replies) as query:
            self.bridge.respond(THREAD, 'approval', {'decision': 'accept'})
            self.bridge.send(THREAD, 'extra', str(uuid.uuid4()), 'steer')
            query.assert_not_called()
            calls = len(self.fixture.requests)
            with self.assertRaises(ValueError):
                self.bridge.respond(THREAD, card['id'], {'answers': {q['id']: ['Yes'] for q in (first, second)}})
            self.assertEqual(len(self.fixture.requests), calls)
            query.assert_called_once_with(THREAD, turn_ids=('question', 'reply'))
            self.bridge.respond(THREAD, card['id'], {'answers': {second['id']: ['Yes']}})
            self.assertEqual(query.call_count, 2)
            self.assertEqual(self.fixture.requests[-1]['method'], 'thread-follower-steer-turn')

    def test_late_old_read_cannot_hide_a_fresh_card_or_replace_reconnected_evidence(self):
        questions = self.question()
        self.fixture.state['threadRuntimeStatus'] = {'type': 'active'}
        self.fixture.state['turns'] = [dict(self.fixture.state['turns'][0], status='inProgress', _itemsComplete=True)]
        self.save()
        session = self.bridge.session(THREAD, attach=False, background=True)
        self.bridge._attach(session)
        old = session.question_read_lock
        replies = self.bridge.store.question_replies(THREAD)
        replies[0]['turnId'] = 'question'
        started, release = threading.Event(), threading.Event()
        def read(thread_id, *, turn_ids):
            started.set()
            release.wait(3)
            return replies
        with patch.object(self.bridge.store, 'question_replies', side_effect=read):
            try:
                self.bridge.session(THREAD, attach=False, background=True)
                self.assertTrue(started.wait(2))
                self.assertEqual(session.view()['requests'][0]['params']['questions'], questions)
                self.bridge._invalidate(session, 'disconnected')
                self.bridge._attach(session)
                self.assertIsNot(session.question_read_lock, old)
            finally:
                release.set()
            with old:
                self.assertFalse(session.recorded_question_answers)
        self.assertEqual(session.view()['requests'][0]['params']['questions'], questions)

    def test_unstable_history_cannot_revive_an_answer_or_authorize_a_write(self):
        questions = self.question()
        self.save()
        session = self.bridge.session(THREAD)
        request = session.pending_requests()[0]
        with patch.object(self.bridge.store, 'question_replies', side_effect=ValueError('/private/rollout')):
            self.assertEqual(self.bridge.view(THREAD)['requests'][0]['params']['questions'], questions[1:])
            with self.assertRaisesRegex(ValueError, '^暂时无法核对问题状态，请刷新后再试$'):
                self.bridge.respond(THREAD, request['id'], {'answers': {questions[1]['id']: ['Yes']}})
        self.assertFalse(self.bridge.submissions)

    def test_reply_reader_preserves_split_markers_and_skips_oversized_tool_continuations(self):
        questions = self.question()
        path = self.save()
        meta, started, answer, _ = path.read_bytes().split(b'\n', 3)
        with path.open('wb') as stream:
            stream.write(meta + b'\n')
            for entry, marker in [(started, b'task_started'), (answer, b'send_user_message_question_reply')]:
                pad = 1024 * 1024 - entry.index(marker) - 3
                stream.write(b' ' * (pad - 1) + b'\n' + entry + b'\n')
            stream.write(b'x' * (2 * 1024 * 1024) + answer.replace(b',0]', b',1]') + b'\n')
        self.assertEqual(self.bridge.view(THREAD)['requests'][0]['params']['questions'], questions[1:])

    def test_legacy_partial_card_can_be_answered_before_first_gateway_view(self):
        first, second = self.question()
        self.save()
        card = async_requests(self.fixture.state)[0]
        self.bridge.respond(THREAD, card['id'], {'answers': {second['id']: ['Yes']}})
        self.assertEqual(self.fixture.requests[-1]['method'], 'thread-follower-start-turn')


if __name__ == '__main__':
    unittest.main()
