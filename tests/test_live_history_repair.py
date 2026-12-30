"""Fault injection at the boundary between a live owner and persisted history."""
import threading
import time
import unittest
from unittest.mock import patch

import test_hosted_desktop
import test_remote_desktop
import test_side_chat
from bridge.clients.codex.app_server import AppServerUnavailable


def prompt(turn):
    return {'type': 'userMessage', 'id': 'q-' + turn,
            'content': [{'type': 'inputText', 'text': 'ask-' + turn}]}


def reply(turn):
    return {'type': 'agentMessage', 'id': 'r-' + turn, 'phase': 'final_answer', 'text': 'answer-' + turn}


def header(turn, status='completed'):
    return {'id': turn, 'status': status, 'items': []}


def arrived(state):
    return [i['text'] for t in state['turns'] for i in t['items'] if i.get('type') == 'agentMessage']


class OwnerRepairTests(unittest.TestCase):
    def setUp(self):
        self.host = h = test_hosted_desktop.HostedSessionTests()
        self.addCleanup(h.doCleanups)
        h.setUp()
        self.prior = [header(str(i)) for i in range(120)]
        h.thread['status'] = {'type': 'active'}
        h.turns = self.prior + [header('A', 'inProgress')]
        h.items = [{'turnId': 'A', 'item': prompt('A')}]

    def event(self, method, **params):
        self.host.router.from_native({'method': method, 'params': {'threadId': 't', **params}})

    def complete_a(self):
        self.host.turns[-1] = header('A')
        self.host.items.append({'turnId': 'A', 'item': reply('A')})
        self.event('item/completed', turnId='A', item=reply('A'))
        self.event('turn/completed', turn=header('A'))

    def start_b(self):
        self.host.turns.append(header('B', 'inProgress'))
        self.host.items.append({'turnId': 'B', 'item': prompt('B')})
        self.event('turn/started', turn=header('B', 'inProgress'))
        self.event('item/completed', turnId='B', item=prompt('B'))

    def finish_b(self):
        self.host.turns[-1] = header('B')
        self.host.items.append({'turnId': 'B', 'item': reply('B')})
        self.host.thread['status'] = {'type': 'idle'}
        self.event('item/completed', turnId='B', item=reply('B'))
        self.event('turn/completed', turn=header('B'))
        self.event('thread/status/changed', status={'type': 'idle'})

    def reads(self):
        return [w['params']['turnId'] for w in self.host.writes if w.get('method') == 'thread/items/list']

    def test_initial_read_overlapping_a_completion_and_b_start(self):
        h = self.host
        original = h.sessions.client.request
        release = threading.Event()
        reader = threading.current_thread()

        def read(method, params, *args, **kwargs):
            initial = method == 'thread/read' and params.get('includeTurns')
            if initial and threading.current_thread() is not reader:
                self.assertTrue(release.wait(4))
            result = original(method, params, *args, **kwargs)
            if initial and threading.current_thread() is reader:
                # Response already sampled A; both events arrive before publishing it.
                self.complete_a()
            return result

        with patch.object(h.sessions.client, 'request', side_effect=read):
            try:
                h.sessions.retain('t', 'one')
                self.start_b()
            finally:
                release.set()
            end = time.monotonic() + 4
            while h.sessions.refreshing and time.monotonic() < end:
                time.sleep(.01)
            self.assertFalse(h.sessions.refreshing)
            self.finish_b()
        self.assertEqual(arrived(h.sessions.states['t']), ['answer-A', 'answer-B'])
        self.assertEqual(set(self.reads()), {'A', 'B'})
        self.assertLessEqual(len(self.reads()), 4)
        self.assertFalse(any(m.get('method') in ('turn/start', 'thread/resume') for m in h.writes))

    def test_missed_completion_is_repaired_once_while_another_observer_remains(self):
        h = self.host
        h.sessions.retain('t', 'other')
        h.turns[-1] = header('A')
        h.items.append({'turnId': 'A', 'item': reply('A')})
        h.turns.append(header('B'))
        h.items.extend({'turnId': 'B', 'item': i} for i in [prompt('B'), reply('B')])
        h.thread['status'] = {'type': 'idle'}
        self.event('thread/status/changed', status=h.thread['status'])
        for _ in range(2):
            state = h.sessions.retain('t', 'one')
            self.assertEqual(arrived(state), ['answer-A', 'answer-B'])
            h.sessions.release('t', 'one')
        self.assertEqual(self.reads().count('A'), 2)

    def test_thin_completed_event_is_paged_once_even_if_read_while_running(self):
        h = self.host
        h.sessions.retain('t', 'one')
        h.turns[-1] = header('A')
        h.items.append({'turnId': 'A', 'item': reply('A')})
        self.event('turn/completed', turn=header('A'))
        self.start_b()
        for _ in range(2):
            self.assertEqual(arrived(h.sessions.refresh('t')), ['answer-A'])
        self.assertEqual(self.reads().count('A'), 2)

    def test_partial_reply_before_a_thin_completion_is_checked_once(self):
        h = self.host
        h.sessions.retain('t', 'one')
        h.turns[-1] = header('A')
        h.items.append({'turnId': 'A', 'item': reply('A')})
        self.event('item/completed', turnId='A', item={**reply('A'), 'text': 'ans'})
        self.event('turn/completed', turn=header('A'))
        self.start_b()
        for _ in range(2):
            self.assertEqual(arrived(h.sessions.refresh('t')), ['answer-A'])
        self.assertEqual(self.reads(), ['A', 'B', 'A', 'B'])

    def test_complete_reply_in_the_native_event_needs_no_later_page(self):
        h = self.host
        h.sessions.retain('t', 'one')
        h.turns[-1] = header('A')
        self.event('turn/completed', turn={**header('A'), 'items': [prompt('A'), reply('A')]})
        self.start_b()
        self.assertEqual(arrived(h.sessions.refresh('t')), ['answer-A'])
        self.assertEqual(self.reads(), ['A', 'B'])

    def test_burst_of_thin_completions_does_not_replay_a_whole_window(self):
        h = self.host
        h.sessions.retain('t', 'one')
        current = 'A'
        expected = []
        for i in range(39):
            h.turns[-1] = header(current)
            h.items.append({'turnId': current, 'item': reply(current)})
            expected.append(reply(current)['text'])
            item = reply(current)
            if i in (0, 14, 38):
                item['text'] = 'ans'
            self.event('item/completed', turnId=current, item=item)
            self.event('turn/completed', turn=header(current))
            current = 'next-' + str(i)
            h.turns.append(header(current, 'inProgress'))
            self.event('turn/started', turn=header(current, 'inProgress'))
        visible = arrived(h.sessions.refresh('t'))
        self.assertEqual(len(visible), 39)
        self.assertEqual(visible[0], expected[0])
        checks = len(self.reads())
        self.assertLessEqual(checks, 6)  # Initial, latest, at most four unconfirmed.
        for _ in range(10):
            visible = arrived(h.sessions.refresh('t'))
            self.assertLessEqual(len(self.reads()) - checks, 5)
            checks = len(self.reads())
        self.assertEqual(visible, expected)
        h.sessions.refresh('t')
        self.assertEqual(len(self.reads()), checks + 1)

    def test_remote_paged_owner_rechecks_only_the_unconfirmed_reply(self):
        remote = test_remote_desktop.RemoteDesktopTests()
        remote.setUp()
        self.addCleanup(remote.tearDown)
        sid = test_remote_desktop.SID
        remote.client.thread.update(turns=[{**header('A', 'inProgress'), 'items': [prompt('A')]}],
                                    turnsPagination={'hasLoadedOldest': True})
        self.assertTrue(remote.ipc.activate(sid))
        sessions = remote.ipc.native
        sessions._event({'method': 'item/agentMessage/delta',
                         'params': {'threadId': sid, 'turnId': 'A', 'itemId': 'r-A', 'delta': 'ans'}})
        sessions._event({'method': 'turn/completed', 'params': {'threadId': sid, 'turn': header('A')}})
        remote.client.thread.update(turns=[header('B')], _historyHeaders=[header('B'), header('A')])
        pages = []
        original = remote.client.request

        def read(method, params, *args, **kwargs):
            if method == 'thread/items/list':
                pages.append(params['turnId'])
                return {'data': [{'turnId': 'A', 'item': reply('A')}, {'turnId': 'A', 'item': prompt('A')}]}
            return original(method, params, **kwargs)

        with patch.object(remote.client, 'request', side_effect=read):
            for _ in range(2):
                self.assertEqual(arrived(sessions.refresh(sid)), ['answer-A'])
        self.assertEqual(pages, ['A'])

    def test_contradictory_input_cannot_inherit_an_observed_reply(self):
        h = self.host
        h.sessions.retain('t', 'one')
        for changed in ({**prompt('A'), 'id': 'different'}, {**prompt('A'), 'content': prompt('edited')['content']}):
            self.event('turn/started', turn={**header('A', 'inProgress'), 'items': [prompt('A')]})
            self.event('item/completed', turnId='A', item=reply('A'))
            self.event('turn/completed', turn={**header('A'), 'items': [changed]})
            self.assertEqual(arrived(h.sessions.states['t']), [])

    def test_late_completion_and_optional_reads_respect_another_turns_approval(self):
        h = self.host
        h.sessions.retain('t', 'one')
        self.start_b()
        h.turns[-2] = header('A')
        h.items.append({'turnId': 'A', 'item': reply('A')})
        request = {'id': 'approval', 'method': 'item/commandExecution/requestApproval',
                   'params': {'threadId': 't', 'turnId': 'B'}}
        h.sessions._server_request(request, publish=False)
        self.event('turn/completed', turn=header('A'))
        self.assertEqual(h.sessions.states['t']['threadRuntimeStatus']['type'], 'active')
        self.assertEqual(h.sessions.refresh('t')['requests'], [request])
        self.assertEqual(self.reads(), ['A', 'B'])
        self.event('serverRequest/resolved', requestId='approval')
        self.assertEqual(arrived(h.sessions.refresh('t')), ['answer-A'])

    def test_invalidated_identity_cannot_fetch_a_supplemental_page(self):
        h = self.host
        h.sessions.retain('t', 'one')
        h.turns[-1] = header('A')
        self.start_b()
        h.thread['modelProvider'] = 'another'
        with self.assertRaises(AppServerUnavailable):
            h.sessions.refresh('t')
        self.assertEqual(self.reads().count('A'), 1)

    def test_approval_arriving_during_a_recheck_wins_over_the_supplement(self):
        h = self.host
        h.sessions.retain('t', 'one')
        h.turns[-1] = header('A')
        h.items.append({'turnId': 'A', 'item': reply('A')})
        self.start_b()
        original = h.sessions.client.request
        request = {'id': 9, 'method': 'item/commandExecution/requestApproval',
                   'params': {'threadId': 't', 'turnId': 'B'}}

        def read(method, params, *args, **kwargs):
            value = original(method, params, *args, **kwargs)
            if method == 'thread/items/list' and params['turnId'] == 'A':
                h.sessions._server_request(request, publish=False)
            return value

        with patch.object(h.sessions.client, 'request', side_effect=read):
            state = h.sessions.refresh('t')
        self.assertEqual(state['requests'], [request])
        self.assertEqual(arrived(state), [])
        self.event('serverRequest/resolved', requestId=9)
        self.assertEqual(arrived(h.sessions.refresh('t')), ['answer-A'])

    def test_gap_between_observed_turns_reads_only_the_missing_turn(self):
        h = self.host
        h.turns[-1] = header('A')
        h.items.append({'turnId': 'A', 'item': reply('A')})
        h.sessions.retain('t', 'one')
        h.turns.extend([header('B'), header('C')])
        h.items.extend({'turnId': t, 'item': reply(t)} for t in ('B', 'C'))
        h.thread['status'] = {'type': 'idle'}
        self.assertEqual(arrived(h.sessions.refresh('t')), ['answer-A', 'answer-B', 'answer-C'])
        self.assertEqual(self.reads(), ['A', 'C', 'B'])

    def test_empty_terminal_page_is_confirmed_once_and_rollback_drops_it(self):
        h = self.host
        h.sessions.retain('t', 'one')
        h.turns[-1] = header('A')
        self.start_b()
        for _ in range(2):
            self.assertEqual(arrived(h.sessions.refresh('t')), [])
        self.assertEqual(self.reads().count('A'), 2)
        h.turns.pop(-2)
        self.assertEqual([t['turnId'] for t in h.sessions.refresh('t')['turns']], ['B'])

    def test_failed_optional_page_does_not_detach_or_import_another_turn(self):
        h = self.host
        h.sessions.retain('t', 'one')
        h.turns[-1] = header('A')
        h.items.append({'turnId': 'A', 'item': reply('A')})
        self.start_b()
        original = h.sessions.client.request

        def read(method, params, *args, **kwargs):
            if method == 'thread/items/list' and params['turnId'] == 'A':
                return {'data': [{'turnId': 'foreign', 'item': reply('foreign')}]}
            return original(method, params, *args, **kwargs)

        with patch.object(h.sessions.client, 'request', side_effect=read):
            state = h.sessions.refresh('t')
        self.assertEqual(arrived(state), [])
        self.assertEqual(state['turns'][-1]['turnId'], 'B')
        self.assertEqual(arrived(h.sessions.refresh('t')), ['answer-A'])

    def test_read_finishing_after_release_cannot_replace_a_new_subscription(self):
        h = self.host
        h.sessions.retain('t', 'one')
        original = h.sessions.client.request

        def read(method, params, *args, **kwargs):
            result = original(method, params, *args, **kwargs)
            if method == 'thread/read' and params.get('includeTurns'):
                h.sessions.release('t', 'one')
                h.turns[-1] = header('Z')
                h.items = [{'turnId': 'Z', 'item': reply('Z')}]
                with patch.object(h.sessions.client, 'request', side_effect=original):
                    h.sessions.retain('t', 'two')
            return result

        with patch.object(h.sessions.client, 'request', side_effect=read):
            with self.assertRaises(AppServerUnavailable):
                h.sessions.refresh('t')
        self.assertEqual(arrived(h.sessions.states['t']), ['answer-Z'])

    def test_completion_with_only_input_does_not_discard_observed_final(self):
        h = self.host
        h.sessions.retain('t', 'one')
        self.event('item/completed', turnId='A', item=reply('A'))
        self.event('turn/completed', turn={**header('A'), 'items': [prompt('A')]})
        self.assertEqual(arrived(h.sessions.states['t']), ['answer-A'])

    def test_temporary_chat_keeps_observed_final_across_thin_completion(self):
        fixture = test_side_chat.SideChatTests()
        self.addCleanup(fixture.doCleanups)
        fixture.setUp()
        chat = fixture.chat
        emit = chat.runtime.emit
        emit('turn/started', turn=header('A', 'inProgress'))
        for item in (prompt('A'), reply('A')):
            emit('item/completed', turnId='A', item=item)
        emit('turn/completed', turn={**header('A'), 'items': [prompt('A')]})
        self.assertEqual(arrived(chat.state), ['answer-A'])
        emit('turn/started', turn=header('B', 'inProgress'))
        emit('turn/completed', turn={**header('A'), 'items': [prompt('changed')]})
        self.assertEqual(arrived(chat.state), [])
        self.assertEqual(chat.state['threadRuntimeStatus']['type'], 'active')
