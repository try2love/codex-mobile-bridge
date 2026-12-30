"""Exercise the native WSL reader using only the in-memory daemon fixture."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import tempfile
import threading
import unittest
import uuid
from unittest.mock import Mock, patch

from tests import test_wsl_entries as fixtures


def prompt(name):
    return {'id': 'user-' + name, 'type': 'userMessage', 'content': [{'type': 'text', 'text': name}]}


def answer(text):
    return {'id': 'reply', 'type': 'agentMessage', 'phase': 'final_answer', 'text': text}


def turn(name, status='inProgress', *items):
    value = {'id': name, 'status': status, 'startedAt': 1700000000, 'items': list(items)}
    if status == 'completed':
        value['completedAt'] = 1700000022
    return value


class WslLiveSyncTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1] / '.tmp')
        self.addCleanup(self.temp.cleanup)
        self.identifier = str(uuid.uuid4())
        self.row = {'id': fixtures.entry_id('Ubuntu', 'fixture', '/home/fixture/.codex'),
                    'distribution': 'Ubuntu', 'user': 'fixture', 'home': '/home/fixture/.codex', 'label': 'Fixture'}
        # Drive the existing maintenance pass explicitly, without a real timer or distro.
        with patch.object(fixtures.WslEntry, '_maintain'):
            self.entry = fixtures.WslSessionTests.make_entry(self)
            self.entry.worker.join(2)
        self.addCleanup(self.entry.close)
        self.entry._management_identity = Mock(return_value='')
        self.entry.store.history_revision = Mock(return_value='saved')
        self.entry.store.history = Mock(return_value={'id': self.identifier, 'turns': []})
        self.entry.read = Mock(side_effect=AssertionError('unexpected WSL process'))
        self.runtime = self.entry.server
        self.session = self.entry.session(self.identifier, attach=False)

    def subscribe(self):
        self.entry._subscribe(self.identifier, self.runtime, self.runtime.thread)
        self.runtime.calls.clear()

    def event(self, method, **params):
        message = {'method': method, 'params': {'threadId': self.identifier, **params}}
        if method.endswith('requestApproval'):
            message['id'] = 'pending'
        self.entry._event(message, self.entry.generation)

    def read(self, mode='recent'):
        return self.entry.timeline_read(self.identifier, 'sync', sync_mode=mode)

    def overlap(self, race):
        original = self.runtime.request

        def request(method, params):
            result = original(method, params)
            if method == 'thread/turns/list':
                race()
            return result

        with patch.object(self.runtime, 'request', side_effect=request):
            self.entry._refresh(self.session)

    def test_first_page_cannot_replace_completion_next_turn_and_approval(self):
        self.subscribe()
        self.runtime.thread['status'] = {'type': 'active'}
        self.runtime.turns = [turn('A', 'inProgress', prompt('A'))]

        def advance():
            self.event('item/completed', turnId='A', item=answer('done-A'))
            self.event('turn/completed', turn=turn('A', 'completed', prompt('A')))
            self.event('turn/started', turn=turn('B', 'inProgress', prompt('B')))
            self.event('item/agentMessage/delta', turnId='B', itemId='reply', delta='new-B')
            self.event('item/commandExecution/requestApproval', turnId='B', command='pwd')

        self.overlap(advance)
        page = self.read()
        self.assertEqual([row['text'] for row in page['rows']], ['A', 'done-A', 'B', 'new-B'])
        self.assertEqual([t['status'] for t in page['turns']], ['completed', 'inProgress'])
        self.assertEqual([r['id'] for r in self.session.state['requests']], ['pending'])
        self.assertFalse(self.session.loading)
        self.assertEqual([p['limit'] for m, p in self.runtime.calls if m == 'thread/turns/list'], [20])

    def test_streams_keep_turn_identity_while_delayed_history_and_thin_items_arrive(self):
        self.subscribe()
        self.runtime.thread['status'] = {'type': 'active'}
        self.runtime.turns = [turn('B', 'inProgress', prompt('B'), answer('part-')),
                              turn('A', 'completed', prompt('A'), answer('done-A'))]
        self.entry._refresh(self.session)
        self.overlap(lambda: self.event('item/agentMessage/delta', turnId='B', itemId='reply', delta='B'))
        self.event('item/completed', turnId='B', item=answer(''))
        self.event('turn/completed', turn=turn('B', 'completed', prompt('B')))
        self.assertEqual([row['text'] for row in self.read()['rows']], ['A', 'done-A', 'B', 'part-B'])
        self.assertEqual(self.session.view()['status'], 'idle')
        self.assertEqual(self.session.view()['turns'][-1]['completedAt'], 1700000022000)

    def test_tool_timing_and_output_survive_a_replacement_without_its_envelope(self):
        self.subscribe()
        command = {'id': 'step', 'type': 'commandExecution', 'command': 'sleep 120', 'status': 'inProgress'}
        self.runtime.thread['status'] = {'type': 'active'}
        self.runtime.turns = [turn('A', 'inProgress', prompt('A'))]
        self.entry._refresh(self.session)
        self.event('item/started', turnId='A', item=dict(command), startedAtMs=1700000004000)
        self.runtime.turns[0]['items'].append(command)
        self.entry._refresh(self.session)
        sleep = self.session.view()['turns'][-1]['messages'][-1]['sleep']
        self.assertEqual((sleep['startedAt'], sleep['durationMs'], sleep['running']), (1700000004000, 120000, True))
        self.event('item/commandExecution/outputDelta', turnId='A', itemId='step', delta='finished')
        self.event('item/completed', turnId='A', item=dict(command, status='completed'), completedAtMs=1700000125000)
        tool = self.session.view()['turns'][-1]['messages'][-1]
        self.assertEqual(tool['output'], 'finished')
        self.assertEqual(tool['sleep']['elapsedMs'], 121000)

    def test_release_during_a_read_invalidates_the_page_and_late_output(self):
        self.subscribe()
        self.runtime.turns = [turn('old', 'completed', answer('stale'))]
        self.overlap(lambda: self.event('thread/closed'))
        self.event('item/agentMessage/delta', turnId='old', itemId='reply', delta='ignored')
        self.assertFalse(self.session.connected)
        self.assertEqual(self.session.state['turns'], [])
        self.assertFalse(self.entry.subscriptions)

    def test_reconnection_cannot_overlay_an_answer_from_a_previous_subscription(self):
        self.subscribe()
        self.runtime.turns = [turn('A', 'completed', prompt('A'), answer('first'))]
        self.entry._refresh(self.session)
        self.event('turn/completed', turn=turn('A', 'completed', prompt('A')))
        self.assertEqual(self.read()['rows'][-1]['text'], 'first')
        self.event('thread/closed')
        self.runtime.turns = [turn('A', 'completed', prompt('A'))]
        self.subscribe()
        self.entry._refresh(self.session)
        self.assertEqual([row['text'] for row in self.read()['rows']], ['A'])

    def test_delta_during_the_first_reconnected_page_has_no_previous_owner_prefix(self):
        self.subscribe()
        self.runtime.thread['status'] = {'type': 'active'}
        self.runtime.turns = [turn('A', 'inProgress', prompt('A'), answer('previous'))]
        self.entry._refresh(self.session)
        self.event('thread/closed')
        self.subscribe()
        self.runtime.turns = [turn('A', 'inProgress', prompt('A'))]
        self.overlap(lambda: self.event('item/agentMessage/delta', turnId='A', itemId='reply', delta='fresh'))
        self.assertEqual([r['text'] for r in self.read()['rows']], ['A', 'fresh'])

    def test_legacy_delta_needs_a_matching_active_item_and_events_cannot_expand_history(self):
        self.subscribe()
        self.session.history_limit = 2
        self.entry._refresh(self.session)
        for name in ('A', 'B', 'C'):
            self.event('turn/started', turn=turn(name, 'inProgress', prompt(name), answer(name)))
            self.event('item/agentMessage/delta', itemId='reply', delta='!')
            if name != 'C':
                self.event('turn/completed', turn=turn(name, 'completed'))
        self.event('item/agentMessage/delta', itemId='unrelated', delta='ignored')
        self.assertEqual([t['items'][-1]['text'] for t in self.session.state['turns']], ['B!', 'C!'])
        self.assertFalse(self.session.view()['historyComplete'])
        self.assertEqual([p['limit'] for m, p in self.runtime.calls if m == 'thread/turns/list'], [2])

    def test_slow_saved_read_cannot_erase_a_new_approval(self):
        self.subscribe()

        def read(identifier, **kwargs):
            self.event('item/commandExecution/requestApproval', turnId='A', command='pwd')
            return {'id': identifier, 'turns': []}

        self.entry.store.history.side_effect = read
        self.entry._sync_saved_history(self.session, refresh=True)
        self.assertEqual([r['id'] for r in self.session.state.get('requests', [])], ['pending'])
        self.assertIsNone(self.session.sync_source_revision)

    def test_compaction_event_stops_without_ending_the_task(self):
        self.subscribe()
        self.runtime.thread['status'] = {'type': 'active'}
        self.runtime.turns = [turn('A', 'inProgress', prompt('A'))]
        self.entry._refresh(self.session)
        item = {'type': 'contextCompaction', 'id': 'compact'}
        self.event('item/started', turnId='A', item=item)
        self.assertTrue(self.session.view().get('contextCompacting'))
        self.runtime.turns = [turn('A', 'inProgress', prompt('A'), item)]
        self.entry._refresh(self.session)
        self.assertTrue(self.session.view().get('contextCompacting'))
        self.event('item/completed', turnId='A', item=item)
        self.assertFalse(self.session.view().get('contextCompacting'))
        self.assertEqual(self.session.view()['status'], 'active')

    def test_late_end_preserves_native_status_when_the_next_approval_arrived_first(self):
        self.subscribe()
        self.entry._refresh(self.session)
        current = {'type': 'active', 'activeFlags': ['waitingOnApproval']}
        self.event('turn/started', turn=turn('A'))
        self.event('thread/status/changed', status=current)
        self.event('item/commandExecution/requestApproval', turnId='B', command='pwd')
        self.event('turn/completed', turn=turn('A', 'completed'))
        self.assertEqual(self.session.state['threadRuntimeStatus'], current)
        self.assertEqual([r['id'] for r in self.session.state['requests']], ['pending'])

    def test_subscribed_wakes_are_local_and_existing_maintenance_repairs_missing_end(self):
        self.subscribe()
        self.runtime.thread['status'] = {'type': 'active'}
        self.runtime.turns = [turn('A', 'inProgress', prompt('A'), answer('part'))]
        self.entry._refresh(self.session)
        self.runtime.calls.clear()
        probe, wait, interval = self.entry.sync_watch_source(self.identifier)
        self.session.touched = 0
        before = probe()
        self.event('item/agentMessage/delta', turnId='A', itemId='reply', delta='ial')
        wait(before, 0)
        self.assertNotEqual(before, probe())
        self.assertGreater(self.session.touched, 0)
        with patch.object(self.entry, '_refresh_background') as background:
            self.read('watch')
            background.assert_not_called()
        self.entry.store.history_revision.assert_not_called()
        self.assertEqual(self.runtime.calls, [])
        self.runtime.thread['status'] = {'type': 'idle'}
        self.runtime.turns = [turn('A', 'completed', prompt('A'), answer('complete'))]
        with patch.object(self.entry.closed, 'wait', side_effect=[False, True]) as guard:
            self.entry._maintain()
        self.assertEqual(guard.call_args.args[0], interval)
        self.assertEqual(self.read()['rows'][-1]['text'], 'complete')
        self.assertEqual(self.session.view()['status'], 'idle')
        self.assertEqual([m for m, _ in self.runtime.calls], ['thread/read', 'thread/turns/list'])

    def test_pending_snapshot_of_old_generation_cannot_restore_its_session_or_requests(self):
        self.subscribe()
        self.runtime.turns = [turn('old', 'completed', answer('stale'))]
        old = self.entry.generation

        def reconnect():
            self.entry.server = fixtures.Runtime(self.identifier)
            self.entry.generation = 'new'
            self.entry.subscriptions[self.identifier] = 'new'
            with self.session.condition:
                self.session.state.update(turns=[turn('new', 'inProgress', answer('fresh'))], requests=[])
                self.session.connected = True
                self.session.changed()
            self.event('item/commandExecution/requestApproval', turnId='new', command='pwd')

        self.overlap(reconnect)
        self.entry._event({'method': 'bridge/disconnected'}, old)
        self.assertTrue(self.session.connected)
        self.assertEqual(self.session.state['turns'][0]['id'], 'new')
        self.assertEqual(self.session.state['requests'][0]['_generation'], 'new')
        self.entry.store.history.assert_not_called()
        self.assertFalse(self.entry.server.calls)

    def test_passive_reader_neither_renews_subscription_nor_launches_a_daemon(self):
        self.runtime.closed = True
        probe, _, _ = self.entry.sync_watch_source(self.identifier)
        self.session.touched = 0
        with patch.object(self.entry, 'runtime', side_effect=AssertionError('unexpected runtime')):
            probe()
            self.assertEqual(self.session.touched, 0)
            self.read()
            self.read('watch')
        self.assertTrue(self.entry.store.history_revision.called)
        self.assertFalse(self.entry.subscriptions)
        self.assertFalse(self.entry.receipts_path.exists())
        self.assertFalse(self.runtime.calls)

    def test_slow_history_read_does_not_hold_the_stop_gate(self):
        self.subscribe()
        self.runtime.thread['status'] = {'type': 'active'}
        self.runtime.turns = [turn('A')]
        original = self.runtime.request
        sampled, resume, stopped = (threading.Event() for _ in range(3))

        def request(method, params):
            result = original(method, params)
            if method == 'thread/turns/list' and params.get('itemsView') == 'full':
                sampled.set()
                resume.wait(3)
            if method == 'turn/interrupt':
                stopped.set()
            return result

        with patch.object(self.runtime, 'request', side_effect=request):
            with ThreadPoolExecutor(max_workers=2) as pool:
                read = pool.submit(self.entry._refresh, self.session)
                try:
                    self.assertTrue(sampled.wait(2))
                    stop = pool.submit(self.entry.interrupt, self.identifier)
                    self.assertTrue(stopped.wait(1))
                finally:
                    resume.set()
                read.result(timeout=2)
                stop.result(timeout=2)
        self.assertEqual([p['turnId'] for m, p in self.runtime.calls if m == 'turn/interrupt'], ['A'])
