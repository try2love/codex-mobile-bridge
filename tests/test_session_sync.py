import json
import hashlib
import copy
import threading
import time
from collections import OrderedDict
import unittest
from types import SimpleNamespace
from unittest.mock import Mock, patch

import test_bridge
from bridge.clients.errors import BridgeUnavailable, HistoryPageTooLarge
from bridge.clients.manager import DesktopSessions
from bridge.features.sessions import sync
from bridge.features.sessions.timeline import Timeline
from relay.protocol import validate


def example_turns():
    return [{
        'id': f'turn-{i}', 'status': 'completed', 'messages': [
            {'id': f'question-{i}', 'role': 'user', 'kind': 'userMessage', 'text': f'question-{i}'},
            {'id': f'tool-{i}', 'role': 'activity', 'kind': 'commandExecution', 'text': f'PRIVATE_OUTPUT-{i}'},
            {'id': f'answer-{i}', 'role': 'assistant', 'kind': 'agentMessage', 'text': f'answer-{i}'},
        ],
    } for i in range(65)]


def projection(turns, sequence=1, **meta):
    timeline = Timeline()
    timeline.update({'sequence': sequence, 'turns': turns, **meta}, conversation=True)
    return timeline


class IncrementalBodyTests(unittest.TestCase):
    @staticmethod
    def stamp(text):
        return hashlib.sha256(text.encode()).hexdigest()[:24]

    @staticmethod
    def live(text):
        return projection([{'id': 'turn', 'status': 'inProgress', 'messages': [
            {'id': 'input', 'role': 'user', 'text': 'q'},
            {'id': 'reply', 'role': 'assistant', 'kind': 'agentMessage', 'text': text}]}])

    def refresh(self, row, text, tail=False):
        key, preview = row['key'], row['text']
        base = f"{key}:{len(preview)}:{self.stamp(preview)}:{row['bodyChars']}:{row['bodyHash']}"
        mode, options = sync.parse_query({'known': [key + ':' + row['version']], 'prefix': [base + (':1' if tail else '')]})
        return sync.read(self.live(text), mode, **options)['rows'][-1]

    def test_only_a_verified_prefix_can_survive_an_append(self):
        from bridge.features.sessions.stream_json import keep_text
        text = '界😀x' * 112345
        row = sync.read(self.live(keep_text(text)), 'recent')['rows'][-1]
        self.assertEqual((row['bodyChars'], row['bodyHash']), (len(text), self.stamp(text)))
        longer = self.refresh(row, keep_text(text + '好'))
        self.assertEqual((longer['text'], longer['textOffset']), ('', len(row['text'])))
        self.assertEqual(longer['bodyBase'], row['version'])
        self.assertNotEqual(longer['version'], row['version'])
        replaced = self.refresh(row, keep_text(text[:-5] + 'edit!'))
        self.assertEqual(replaced['text'], '')
        self.assertNotIn('bodyBase', replaced)
        self.assertEqual(self.refresh(row, 'changed')['text'], 'changed')
        short = sync.read(self.live('问答😀'), 'recent')['rows'][-1]
        self.assertEqual(self.refresh(short, '问答😀xyz')['text'], 'xyz')

    def test_a_small_append_uses_the_same_read_and_resolves_links_across_the_join(self):
        from bridge.features.sessions.stream_json import keep_text
        text = '界😃' * 160000 + '[new](/path'
        row = sync.read(self.live(keep_text(text)), 'recent')['rows'][-1]
        tail = '/report.md)好'
        self.assertNotIn('bodyTail', self.refresh(row, keep_text(text + tail)))
        changed = self.refresh(row, keep_text(text + tail), tail=True)
        self.assertEqual(changed['bodyTail'], tail)
        source = self.live(keep_text(text + tail))
        resolved = sync.reference_rows(source, {'index': [changed], 'rows': [changed]})
        self.assertIn('[new](/path/report.md)', resolved[-1]['text'])
        self.assertLess(len(resolved[-1]['text']), 22000)
        self.assertNotIn('bodyTail', self.refresh(row, keep_text(text[:-1] + 'y' + tail), tail=True))
        self.assertNotIn('bodyTail', self.refresh(row, keep_text(text + 'x' * 16000), tail=True))
        self.assertNotIn('bodyTail', self.refresh(row, keep_text(text[:5000]), tail=True))

    def test_verified_blocks_are_omitted_only_after_whole_text_file_resolution(self):
        prefix = 'a😀' * 8000
        text = prefix + 'b' * 16000 + '尾部新增'
        timeline = self.live(text)
        row = sync.read(timeline, 'recent')['rows'][-1]
        query = {'mode': ['body'], 'key': [row['key']], 'version': [row['version']], 'blocks': ['4'],
                 'reuse': ['0:16000:' + self.stamp(prefix), '1:16000:' + self.stamp('x' * 16000),
                           '2:2:' + self.stamp('尾部')]}
        mode, options = sync.parse_query(query)
        detail = sync.read(timeline, mode, **options)
        self.assertEqual(detail['text'], text)
        packed = sync.pack_body({**detail, 'files': [{'id': 'fresh'}]}, options)
        self.assertEqual((packed['text'], packed['kept'], packed['next']), ('b' * 16000 + '新增', [16000, 0, 2], None))
        self.assertEqual(packed['files'], [{'id': 'fresh'}])
        self.assertEqual(packed['reusedBytes'], len((prefix + '尾部').encode()))
        old = sync.read(timeline, mode, key=row['key'], version=row['version'])
        self.assertEqual((old['text'], old['next']), (prefix, 16000))
        with self.assertRaises(sync.SyncCursorChanged):
            sync.read(self.live('new'), mode, **options)

    def test_page_delta_reuses_only_the_exact_index_and_keeps_current_authorization_data(self):
        initial = sync.read(self.live('first'), 'recent')
        frame = sync.pack_recent(initial, None, {})['frame']
        known = {row['key']: row['version'] for row in initial['rows']}
        new = sync.read(self.live('first!'), 'recent', known=known)
        new.update(files=[{'id': 'rechecked'}], meta={'requests': [{'id': 'new'}]})
        delta = sync.pack_recent(new, frame, known)
        self.assertEqual(delta['baseFrame'], frame)
        self.assertNotIn('index', delta)
        self.assertNotIn('turns', delta)
        self.assertEqual([row['text'] for row in delta['rows']], ['first!'])
        self.assertEqual((delta['files'], delta['meta']), (new['files'], new['meta']))
        self.assertNotIn('baseFrame', sync.pack_recent(new, frame, {}))
        for field, value in [('order', 5), ('turnStatus', 'completed'), ('editable', True), ('model', 'new')]:
            with self.subTest(field=field):
                changed = dict(new, index=[*new['index'][:-1], {**new['index'][-1], field: value}])
                self.assertNotIn('baseFrame', sync.pack_recent(changed, frame, known))
        with self.assertRaises(ValueError):
            sync.parse_query({'frame': ['bad']})

    def test_invalid_hints_never_change_the_read_or_patch_protocol(self):
        key, v = '0' * 24 + '-0', '1' * 24
        query = {'mode': ['body'], 'key': [key], 'version': [v], 'blocks': ['2']}
        for bad in ({'blocks': ['0']}, {'blocks': ['17']}, {'offset': ['3']}, {'version': []},
                    {'fileIndex': ['0']}, {'ifVersion': [v]}, {'reuse': ['2:1:' + v]},
                    {'reuse': ['0:1:' + v] * 2}, {'reuse': ['0:16001:' + v]}, {'reuse': ['1:2:bad']}):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                sync.parse_query({**query, **bad})
        with self.assertRaises(ValueError):
            sync.parse_query({'prefix': [f'{key}:5:{v}:15:{v}']})


class TimelineSyncTests(unittest.TestCase):
    def test_live_comment_can_travel_with_the_authorized_head_without_old_bodies(self):
        def view(count, **meta):
            return projection([{'id': 'active', 'status': 'inProgress', 'messages': [
                {'role': 'user', 'id': 'q', 'kind': 'userMessage', 'text': 'prompt'},
                *({'role': 'assistant', 'phase': 'commentary', 'kind': 'agentMessage',
                   'id': str(i), 'text': f'update-{i}.'} for i in range(count))]}], **meta)
        for count in (1, 19, 20, 100):
            previous = sync.read(view(count), 'recent', adaptive=True)
            last = previous['index'][-1]
            key, base = last['key'], last['version']
            mode, options = sync.parse_query({'adaptive': ['1'], 'tip': [key + ':' + base]})
            now = view(count + 1)
            current = sync.read(now, mode, **options)
            result = current.pop('processTip')
            self.assertEqual(current, sync.read(now, 'recent', adaptive=True))
            self.assertEqual((result['key'], result['base'], result['version']), (key, base, current['index'][-1]['version']))
            known = {r['key']: r['version'] for r in now.process_groups[key][-20:-1]}
            expected = sync.read(now, 'process', key=key, after='latest', known=known)
            self.assertEqual(result['page'], expected)
            self.assertEqual([r['text'] for r in expected['rows']], [f'update-{count}.'])
            self.assertNotIn(f'update-{count-1}.', json.dumps(result))
            self.assertTrue(sync.pack_recent({**current, 'processTip': result}, None, {})['processTip'])
            with_tip = sync.reference_rows(now, {**current, 'processTip': result})
            self.assertIn(f'update-{count}.', [r['text'] for r in with_tip])
            for source in (view(count), view(count - 1), view(count + 2),
                           view(count + 1, requests=[{'id': 'approval'}]),
                           view(count + 1, syncControl={'requests': [{'id': 'approval'}]})):
                self.assertNotIn('processTip', sync.read(source, mode, **options))

    @staticmethod
    def _running_comments(count, **meta):
        return projection([{'id': 'current', 'status': 'inProgress', 'model': 'model', 'effort': 'high',
                            'startedAt': 1712345678000, 'messages': [
            {'role': 'user', 'id': 'q', 'kind': 'userMessage', 'text': 'prompt'},
            *({'role': 'assistant', 'phase': 'commentary', 'kind': 'agentMessage', 'timestamp': 1712345678000 + i,
               'id': str(i), 'text': f'comment-{i}.'} for i in range(count))]}], **meta)

    def test_ordered_tip_sends_only_the_new_rows_on_the_latest_page_and_keeps_the_gap_cursor(self):
        for previous, added in ((1, 2), (251, 1), (251, 2), (251, 19), (251, 20), (251, 93)):
            with self.subTest(previous=previous, added=added):
                old = self._running_comments(previous)
                group = old.conversation_rows[-1]
                key, base = group['key'], group['version']
                order = sync.read(old, 'process', key=key, after='latest')['index'][-1]['order']
                self.assertEqual(order, previous - 1)
                now = self._running_comments(previous + added)
                legacy = sync.read(now, 'recent', adaptive=True, tip=(key, base))
                self.assertEqual('processTip' in legacy, added == 1)
                mode, options = sync.parse_query({'adaptive': ['1'], 'tip': [f'{key}:{base}:{order}']})
                reply = sync.read(now, mode, **options)
                bundled = reply.pop('processTip')
                self.assertEqual(reply, sync.read(now, 'recent', adaptive=True))
                rows = now.process_groups[key]
                held = {row['key']: row['version'] for row in rows[max(0, len(rows)-20):previous]}
                expected = sync.read(now, 'process', key=key, after='latest', known=held)
                self.assertEqual(bundled, {'key': key, 'base': base, 'version': reply['index'][-1]['version'],
                                           'page': expected})
                self.assertEqual(len(expected['index']), min(20, len(rows)))
                self.assertEqual([row['text'] for row in expected['rows']],
                                 [f'comment-{i}.' for i in range(max(previous, len(rows)-20), len(rows))])
                self.assertNotIn(f'comment-{previous-1}.', json.dumps(bundled))
                if added == 93:
                    self.assertGreater(len(sync.encoded(expected)), 16 * 1024)
                    self.assertEqual(expected['previous'], rows[-20]['key'])
                    earlier = sync.read(now, 'process', key=key, before=expected['previous'], limit=80)
                    self.assertEqual([r['order'] for r in earlier['rows'][-73:]], list(range(previous, previous+73)))

    def test_ordered_tip_accepts_only_canonical_safe_relative_orders(self):
        group = self._running_comments(1).conversation_rows[-1]
        prefix = group['key'] + ':' + group['version']
        query = {'adaptive': ['1'], 'tip': [prefix + ':0']}
        for order in (0, 42, 2 ** 53 - 1):
            _, options = sync.parse_query({**query, 'tip': [f'{prefix}:{order}']})
            self.assertEqual(options['tip'], (group['key'], group['version'], order))
        for order in ('', '00', '01', '-1', '+1', '１', '1.0', ' 1', '0:1', str(2 ** 53), '1' * 50):
            with self.subTest(order=order), self.assertRaises(ValueError):
                sync.parse_query({**query, 'tip': [prefix + ':' + order]})
        for invalid in ({'tip': query['tip']}, {**query, 'mode': ['watch']}, {**query, 'tip': query['tip'] * 2}):
            with self.assertRaises(ValueError):
                sync.parse_query(invalid)

    def test_ordered_tip_validates_the_entire_base_once_and_rejects_reordered_and_stale_pages(self):
        group = self._running_comments(30).conversation_rows[-1]
        key, base = group['key'], group['version']
        opts = {'adaptive': True, 'tip': (key, base, 29)}
        now = self._running_comments(123)
        rows = now.process_groups[key]
        with patch.object(sync, 'process_version', wraps=sync.process_version) as check:
            self.assertIn('processTip', sync.read(now, 'recent', **opts))
            check.assert_called_once()
        for order in (28, 30, 122, 2 ** 53 - 1):
            self.assertNotIn('processTip', sync.read(now, 'recent', adaptive=True, tip=(key, base, order)))
        for i, edit in ((0, {'version': '0' * 24}), (29, {'order': 0}), (110, {'order': 1}),
                        (111, {'turnId': 'another'}), (112, {'turnStatus': 'completed'})):
            with self.subTest(position=i), patch.dict(rows[i], edit):
                self.assertNotIn('processTip', sync.read(now, 'recent', **opts))
        for override in ({'indexOnly': True}, {'omitTurn': ['current']}, {'turnLimit': 1}, {'adaptive': False},
                         {'known': {key: '0' * 24}}, {'ifVersion': sync.read(now, 'recent', adaptive=True)['version']}):
            self.assertNotIn('processTip', sync.read(now, 'recent', **{**opts, **override}))
        for current in (self._running_comments(29), self._running_comments(30),
                        self._running_comments(32, requests=[{'id': 'approval'}]),
                        self._running_comments(32, syncControl={'requests': [{'id': 'approval'}]})):
            self.assertNotIn('processTip', sync.read(current, 'recent', **opts))
        # The old two-part hint never depended on a relative order.
        single = self._running_comments(31)
        single.process_groups[key][-1]['order'] += 1
        self.assertIn('processTip', sync.read(single, 'recent', adaptive=True, tip=(key, base)))
        self.assertNotIn('processTip', sync.read(single, 'recent', **opts))

    def test_ordered_tip_falls_back_for_non_text_steps_and_over_budget_pages(self):
        group = self._running_comments(2).conversation_rows[-1]
        key, base = group['key'], group['version']
        opts = {'adaptive': True, 'tip': (key, base, 1)}
        now = self._running_comments(22)
        row = now.process_groups[key][6]
        for change in ({'role': 'activity'}, {'kind': 'commandExecution'}, {'phase': 'final_answer'},
                       {'truncated': True}, {'text': ''}, {'text': '好' * 401}, {'interaction': 'response'},
                       {'toolName': 'tool'}, {'requestId': 'request'}, {'agentEvent': {'event': 'updated'}},
                       {'attachments': [{'type': 'file'}]}, {'activityInputLength': 0}, {'commandActions': []}):
            with self.subTest(fields=tuple(change)), patch.dict(row, change):
                self.assertNotIn('processTip', sync.read(now, 'recent', **opts))
        for bucket in (now.image_views, now.source_attachments):
            with patch.dict(bucket, {row['key']: ['hidden']}):
                self.assertNotIn('processTip', sync.read(now, 'recent', **opts))
        for step in now.process_groups[key][2:]:
            step['text'] = now.details[step['key']] = '好' * 400
        self.assertGreater(len(sync.encoded(sync.read(now, 'process', key=key, after='latest'))), 32 * 1024)
        self.assertNotIn('processTip', sync.read(now, 'recent', **opts))

    def test_live_process_hint_does_not_select_history_or_unverified_changes(self):
        def turn(size, **extra):
            return {'id': 't', 'status': 'inProgress', 'messages': [
                {'role': 'user', 'id': 'u', 'kind': 'userMessage', 'text': 'q'},
                *({'role': 'assistant', 'phase': 'commentary', 'kind': 'agentMessage',
                   'id': str(i), 'text': 'x', **(extra if i == size-1 else {})} for i in range(size))]}
        group = sync.read(projection([turn(1)]), 'recent')['index'][-1]
        key, base = group['key'], group['version']
        hint = {'adaptive': ['1'], 'tip': [key + ':' + base]}
        mode, options = sync.parse_query(hint)
        source = projection([turn(2)])
        for query in ({'tip': hint['tip']}, {**hint, 'tip': ['bad']}, {**hint, 'mode': ['watch']},
                      {**hint, 'tip': hint['tip'] * 2}):
            with self.assertRaises(ValueError):
                sync.parse_query(query)
        for opts in ({'indexOnly': True}, {'omitTurn': ['t']}, {'turnLimit': 1},
                     {'known': {key: source.conversation_rows[-1]['version']}},
                     {'tip': (key, '0' * 24)}, {'tip': ('process-' + '0' * 24, base)}):
            self.assertNotIn('processTip', sync.read(source, mode, **{**options, **opts}))
        edited = turn(2)
        edited['messages'][1]['text'] = 'replaced'
        for turns in ([edited], [turn(2), {**turn(1), 'id': 'later'}], [{**turn(2), 'status': 'completed'}],
                      [turn(2, attachments=[{'path': '/private', 'type': 'file'}])],
                      [turn(2, text='字' * 401)], [turn(2, phase='final_answer')], [turn(2, role='activity')]):
            self.assertNotIn('processTip', sync.read(projection(turns), mode, **options))

    def test_sync_only_projection_keeps_row_versions_without_legacy_diffs(self):
        legacy, current = Timeline(), Timeline(track_changes=False)
        turns = example_turns()[-3:]
        for n in range(1, 4):
            turns[-1]['messages'][-1]['text'] += ' more'
            view = {'sequence': n, 'turns': turns}
            for timeline in (legacy, current):
                timeline.update(view, conversation=True)
            before, after = (sync.read(t, 'recent') for t in (legacy, current))
            self.assertEqual(before, after)
            self.assertTrue(sync.read(current, 'watch', ifVersion=before['sourceVersion'])['notModified'])
        self.assertFalse(current.versions)
        self.assertEqual(len(legacy.versions), 3)
        self.assertEqual(len(legacy.changes(2, legacy.epoch, None)['rows']), 1)
        self.assertTrue(current.changes(2, current.epoch, None, paged=True)['reset'])

    def test_narrower_windows_require_a_client_that_updates_controls_across_gaps(self):
        turns = example_turns()[-2:]
        turns[0]['messages'][1:1] = [
            {'role': 'activity', 'kind': 'commandExecution', 'text': 'step', 'id': str(i)} for i in range(150)]
        timeline = projection(turns)
        legacy = sync.read(timeline, 'recent')
        self.assertEqual(len(legacy['turns']), 2)
        self.assertFalse(legacy['hasMore'])
        mode, options = sync.parse_query({'mode': ['recent'], 'adaptive': ['1']})
        recent = sync.read(timeline, mode, **options)
        self.assertEqual([t['id'] for t in recent['turns']], ['turn-64'])
        self.assertTrue(recent['hasMore'])
        self.assertTrue(sync.read(timeline, 'watch', adaptive=True, ifVersion=recent['sourceVersion'])['notModified'])
        for query in ({'adaptive': ['0']}, {'mode': ['older'], 'adaptive': ['1']}, {'adaptive': ['1', '1']}):
            with self.assertRaises(ValueError):
                sync.parse_query(query)

    def test_adaptive_history_counts_work_before_the_cursor_and_keeps_the_question(self):
        turns = example_turns()[-5:]
        for turn in (turns[-3], turns[-1]):
            turn['messages'][1:1] = [
                {'role': 'activity', 'kind': 'commandExecution', 'text': 'step', 'id': str(i)} for i in range(150)]
        timeline = projection(turns)
        recent = sync.read(timeline, 'recent', adaptive=True)
        def previous(page):
            mode, options = sync.parse_query({'mode': ['older'], 'adaptive': ['1'],
                                              'before': [page['before']], 'limit': ['100']})
            return sync.read(timeline, mode, **options)
        short = previous(recent)
        dense = previous(short)
        first = previous(dense)
        self.assertEqual([[t['id'] for t in page['turns']] for page in (first, dense, short, recent)],
                         [['turn-60', 'turn-61'], ['turn-62'], ['turn-63'], ['turn-64']])
        self.assertTrue(dense['rows'][0]['originalQuestion'])
        self.assertFalse(first['hasMore'])

    def test_adaptive_cut_turn_keeps_its_input_and_every_gap_is_pageable(self):
        turns = example_turns()[:2]
        turns[0]['messages'][2:2] = [
            {'id': f'extra-{i}', 'role': 'user', 'kind': 'steeringUserMessage', 'text': str(i) * 3000}
            for i in range(48)]
        timeline = projection(turns)
        start = next(r['key'] for r in timeline.conversation_rows if r['turnId'] == 'turn-1')
        expected = {r['key'] for r in timeline.conversation_rows if r['turnId'] == 'turn-0'}
        for limit in (6, 100):
            with self.subTest(limit=limit):
                seen, before = set(), start
                while before:
                    page = sync.read(timeline, 'older', before=before, adaptive=True, limit=limit)
                    self.assertTrue(page['rows'][0].get('originalQuestion'))
                    self.assertEqual(page['rows'][0]['text'], 'question-0')
                    keys = {r['key'] for r in page['rows']}
                    self.assertTrue(keys - seen)
                    seen.update(keys)
                    before = page['before']
                self.assertEqual(seen, expected)

    def test_only_aligned_native_turns_can_supply_the_recent_window(self):
        orphan = {'role': 'user', 'id': 'orphan', 'text': 'a supplement'}
        start = {'_turnBoundary': 'start', 'turnId': 't', 'time': 123}
        question = {'role': 'user', 'id': 'q', 'text': 'first'}
        progress = {'role': 'assistant', 'id': 'progress', 'text': 'checking'}
        end = {'_turnBoundary': 'end', 'turnId': 't', 'turnStatus': 'completed', 'time': 456}
        events = [orphan, start, question, progress]
        active = sync.join_turn_events(events, more=True)
        self.assertEqual([row['id'] for row in active], ['q', 'progress'])
        self.assertEqual(active[0]['turnStatus'], 'inProgress')
        self.assertEqual(active[1]['phase'], 'commentary')
        self.assertEqual(sync.join_turn_events([orphan], more=False), [orphan])
        for other in (dict(end, turnId='other'), dict(end, turnStatus='failed'), dict(end, turnStatus='unknown')):
            self.assertEqual(sync.join_turn_events([*events, other], more=True)[-1]['phase'], 'commentary')
        finished = sync.join_turn_events([*events, end], more=True)
        self.assertEqual(finished[-1]['phase'], 'final_answer')
        self.assertEqual(finished[-1]['turnCompletedAt'], 456)
        self.assertEqual(active[-1]['phase'], 'commentary')
        self.assertNotIn('turnId', question)
        self.assertNotIn('turnStatus', progress)

    def test_prefetch_selects_two_turns_instead_of_two_messages(self):
        turns = example_turns()
        turns[-1]['messages'].extend([
            {'id': 'followup', 'role': 'user', 'kind': 'userMessage', 'text': 'followup'},
            {'id': 'final', 'role': 'assistant', 'kind': 'agentMessage', 'text': 'final'},
        ])
        mode, options = sync.parse_query({'mode': ['recent'], 'turnLimit': ['2']})
        page = sync.page(projection(turns), mode, **options)
        self.assertEqual({row['turnId'] for row in page['rows']}, {'turn-63', 'turn-64'})
        self.assertEqual([row['text'] for row in page['rows'] if row.get('originalQuestion')], ['question-63', 'question-64'])
        self.assertTrue(page['hasMore'])
        self.assertEqual(page['before'], page['rows'][0]['key'])
        self.assertEqual(len({row['turnId'] for row in sync.page(projection(turns), 'recent')['rows']}), 9)
        for query in ({'turnLimit': ['0']}, {'turnLimit': ['26']}, {'mode': ['older'], 'turnLimit': ['2']}):
            with self.assertRaises(ValueError):
                sync.parse_query(query)

    @staticmethod
    def rollout_input_fixture():
        return [
            {'type': 'event_msg', 'payload': {'type': 'task_started', 'turn_id': 't'}},
            {'type': 'response_item', 'payload': {'type': 'message', 'id': 'msg-model-input', 'role': 'user',
                'content': [{'type': 'input_text', 'text': 'original'}]}},
            {'type': 'event_msg', 'payload': {'type': 'item_completed', 'thread_id': 'chat', 'turn_id': 't',
                'item': {'type': 'UserMessage', 'id': 'native-input', 'client_id': 'accepted-request',
                         'content': [{'type': 'text', 'text': 'original', 'text_elements': []}]}}},
            {'type': 'response_item', 'payload': {'type': 'function_call', 'call_id': 'rollout-tool',
                'name': 'exec_command', 'arguments': 'older private command'}},
            {'type': 'response_item', 'payload': {'type': 'message', 'id': 'msg-old-answer', 'role': 'assistant',
                'content': [{'type': 'output_text', 'text': 'obsolete saved answer'}]}},
            {'type': 'event_msg', 'payload': {'type': 'task_complete', 'turn_id': 't'}},
        ]

    @staticmethod
    def rollout_input_session(records):
        from bridge.app.service import LiveSession
        from bridge.features.sessions.store import SessionStore

        session = LiveSession('chat')
        with session.condition:
            session.set_history(SessionStore._decode_history('chat', {'cwd': '/fixture'}, records, True))
            session.state = {'id': 'chat', 'turns': [{'turnId': 't', 'status': 'completed', '_itemsComplete': False,
                'items': [{'type': 'commandExecution', 'id': 'native-tool', 'command': 'current command'},
                          {'type': 'agentMessage', 'id': 'native-answer', 'text': 'current answer'}]}]}
            session.connected = True
            session.changed()
        return session

    def test_rollout_native_input_survives_different_process_identity_without_duplicate_on_full_page(self):
        session = self.rollout_input_session(self.rollout_input_fixture())
        native_before = copy.deepcopy(session.state)
        view = session.timeline_view(True, sync_history=True)
        data = sync.page(projection(view['turns']), 'recent')
        self.assertEqual([r['text'] for r in data['rows'] if sync.primary(r)], ['original', 'current answer'])
        original = next(r for r in data['rows'] if r['role'] == 'user')
        self.assertTrue(original['originalQuestion'])
        self.assertTrue(original['editable'])
        self.assertFalse(view['turns'][0]['itemsComplete'])
        self.assertEqual(session.state, native_before)
        self.assertEqual([m['id'] for m in view['turns'][0]['messages']], ['native-input', 'native-tool', 'native-answer'])
        session.state['turns'][0]['items'].insert(0, {'type': 'userMessage', 'id': 'native-input',
            'content': [{'type': 'text', 'text': 'original'}]})
        session.state['turns'][0].pop('_itemsComplete')
        with session.condition:
            session.changed()
        full = sync.page(projection(session.timeline_view(True, sync_history=True)['turns']), 'recent')
        self.assertEqual([(r['key'], r['text']) for r in full['rows'] if r['role'] == 'user'],
                         [(original['key'], 'original')])

    def test_rollout_input_requires_same_turn_unambiguous_native_content_evidence(self):
        for reason in ('missing', 'other-thread', 'other-turn', 'different-text', 'different-attachment',
                       'no-id', 'ambiguous', 'approval-answer'):
            with self.subTest(reason=reason):
                records = self.rollout_input_fixture()
                event = records[2]['payload']
                if reason == 'missing':
                    records.pop(2)
                elif reason == 'other-thread':
                    event['thread_id'] = 'another-chat'
                elif reason == 'other-turn':
                    event['turn_id'] = 'another-turn'
                elif reason == 'different-text':
                    event['item']['content'][0]['text'] = 'edited input'
                elif reason == 'different-attachment':
                    event['item']['content'].append({'type': 'localImage', 'path': '/different.png'})
                elif reason == 'no-id':
                    event['item'].pop('id')
                elif reason == 'ambiguous':
                    duplicate = copy.deepcopy(records[2])
                    duplicate['payload']['item']['id'] = 'another-native-input'
                    records.insert(3, duplicate)
                else:
                    text = '<send_user_message_question_reply>' + json.dumps([
                        {'questionItemId': 'card', 'question': 'Confirm?', 'answer': 'Done'}
                    ]) + '</send_user_message_question_reply>'
                    records[1]['payload']['content'][0]['text'] = event['item']['content'][0]['text'] = text
                session = self.rollout_input_session(records)
                view = session.timeline_view(True, sync_history=True)
                self.assertFalse(any(m['role'] == 'user' for m in view['turns'][0]['messages']))
                self.assertFalse(view['turns'][0]['itemsComplete'])

    def test_rollout_input_never_replaces_visible_native_input_or_authoritative_empty_turn(self):
        for partial in (False, True):
            for input_text in ('original', 'edited and resent'):
                with self.subTest(partial=partial, input_text=input_text):
                    session = self.rollout_input_session(self.rollout_input_fixture())
                    turn = session.state['turns'][0]
                    turn['_itemsComplete'] = not partial
                    turn['items'].insert(0, {'type': 'userMessage', 'id': 'current-input',
                        'content': [{'type': 'text', 'text': input_text}]})
                    with session.condition:
                        session.changed()
                    view = session.timeline_view(True, sync_history=True)
                    self.assertEqual([(m['id'], m['text']) for m in view['turns'][0]['messages'] if m['role'] == 'user'],
                                     [('current-input', input_text)])
        session = self.rollout_input_session(self.rollout_input_fixture())
        session.state['turns'][0]['_itemsComplete'] = True
        with session.condition:
            session.changed()
        self.assertFalse(any(m['role'] == 'user' for m in session.timeline_view(True, sync_history=True)['turns'][0]['messages']))
        session = self.rollout_input_session(self.rollout_input_fixture())
        session.state['turns'][0]['turnId'] = 'edited-turn'
        with session.condition:
            session.changed()
        self.assertFalse(any(m['role'] == 'user' for m in session.timeline_view(True, sync_history=True)['turns'][0]['messages']))

    def test_rollout_original_precedes_partial_steering_without_changing_native_message_identity(self):
        session = self.rollout_input_session(self.rollout_input_fixture())
        steering = {'type': 'steeringUserMessage', 'id': 'supplement', 'status': 'accepted',
                    'input': [{'type': 'text', 'text': 'one more constraint'}]}
        session.state['turns'][0]['items'].insert(0, steering)
        with session.condition:
            session.changed()
        view = session.timeline_view(True, sync_history=True)
        users = [m for m in view['turns'][0]['messages'] if m['role'] == 'user']
        self.assertEqual([(m['id'], m['_firstUser']) for m in users], [('native-input', True), ('supplement', False)])
        self.assertFalse(view['turns'][0]['itemsComplete'])
        self.assertEqual(session.state['turns'][0]['items'][0], steering)

    def test_changed_process_cursors_are_recoverable_without_replaying_a_write(self):
        timeline = projection(example_turns()[:1])
        key = next(iter(timeline.process_groups))
        for options in ({'key': 'process-missing'}, {'key': key, 'after': 'removed'},
                        {'key': key, 'before': 'removed'}):
            with self.assertRaises(sync.SyncCursorChanged) as error:
                sync.process(timeline, **options)
            self.assertEqual(error.exception.code, 'sync_cursor_changed')
        self.assertTrue(sync.process(timeline, key=key)['rows'])

    def test_exact_range_does_not_delete_cached_children_hidden_by_process_groups(self):
        timeline = projection(example_turns()[:2], syncSourceComplete=True)
        recent = sync.read(timeline, 'recent')
        group = next(iter(timeline.process_groups))
        process = sync.process(timeline, key=group)
        child = process['index'][0]
        ranged = sync.read(timeline, 'range', start=recent['range']['start'], end=recent['range']['end'],
                           known={child['key']: child['version']})
        self.assertTrue(ranged['range']['complete'])
        self.assertNotIn(child['key'], {row['key'] for row in ranged['index']})
        self.assertEqual(ranged['deleted'], [])

    def test_failed_turn_exposes_its_recorded_reason_on_cached_reopen(self):
        turn = {'id': 'failed', 'status': 'failed', 'error': {'message': 'Tool permission denied'},
                'messages': [{'id': 'tool', 'role': 'activity', 'kind': 'commandExecution', 'text': 'private output'}]}
        timeline = projection([turn])
        first = sync.read(timeline, 'recent')
        warm = sync.read(timeline, 'recent', ifVersion=first['version'])
        self.assertFalse(warm['rows'])
        self.assertEqual((warm['turns'][0]['status'], warm['turns'][0]['error']), ('failed', 'Tool permission denied'))

    def test_reply_metadata_refreshes_page_and_watch_without_resending_body(self):
        messages = [
            {'id': 'first', 'turnId': 'one', 'role': 'assistant', 'text': 'first body'},
            {'id': 'note', 'turnId': 'one', 'role': 'assistant', 'phase': 'commentary', 'text': 'note body'},
            {'id': 'next', 'turnId': 'two', 'role': 'assistant', 'text': 'another body'},
        ]
        session = {'status': 'idle', 'model': 'current-setting', 'effort': 'high'}
        old = projection(DesktopSessions._history_turns(messages, session))
        old_page = sync.page(old, 'recent')
        old_group, = old.process_groups
        old_process = sync.process(old, key=old_group)
        messages[0].update(model='recorded-first', effort='max')
        messages[1].update(model='recorded-note', effort='low', timestamp=1700000000000)
        messages[2].update(model='recorded-next', effort='off')
        current = projection(DesktopSessions._history_turns(messages, session))
        known = {row['key']: row['version'] for row in old_page['index']}
        page = sync.page(current, 'recent', known=known, ifVersion=old_page['version'])
        self.assertTrue(all(row.get('kind') == 'processPage' for row in page['rows']))
        self.assertFalse(page['notModified'])
        self.assertEqual([(row['model'], row['effort']) for row in page['index'] if row['role'] == 'assistant'],
                         [('recorded-first', 'max'), ('recorded-next', None)])
        known_process = {row['key']: row['version'] for row in old_process['index']}
        process = sync.process(current, key=old_group, known=known_process)
        self.assertEqual(process['rows'], [])
        self.assertEqual([(row['model'], row['effort']) for row in process['index']], [('recorded-note', 'low')])
        self.assertEqual(process['index'][0]['timestamp'], 1700000000000)
        self.assertNotEqual(current.conversation_rows[1]['version'], old.conversation_rows[1]['version'])
        self.assertNotEqual(sync.watch(current)['version'], sync.watch(old)['version'])
        self.assertEqual(sync.body(current, key=page['index'][0]['key'], ifVersion=page['index'][0]['version'])['notModified'], True)
        messages[1]['timestamp'] += 1000
        clock_update = projection(DesktopSessions._history_turns(messages, session))
        self.assertNotEqual(sync.watch(clock_update)['version'], sync.watch(current)['version'])
        self.assertNotEqual(clock_update.conversation_rows[1]['version'], current.conversation_rows[1]['version'])
        updated_process = sync.process(clock_update, key=old_group, known={row['key']: row['version'] for row in process['index']})
        self.assertEqual(updated_process['rows'], [])
        self.assertEqual(updated_process['index'][0]['timestamp'], 1700000001000)

    def test_recent_counts_primary_and_adds_initial_input_through_long_process(self):
        turn = {'id': 'long', 'status': 'inProgress', 'messages': [
            {'id': 'initial', 'kind': 'userMessage', 'role': 'user', 'text': 'initial'},
            *({'id': f'tool-{i}', 'kind': 'commandExecution', 'role': 'activity', 'text': 'private'} for i in range(1005)),
            *({'id': f'supplement-{i}', 'kind': 'steeringUserMessage', 'role': 'user', 'text': f'supplement-{i}'} for i in range(23)),
            {'id': 'final', 'kind': 'agentMessage', 'role': 'assistant', 'text': 'final'},
        ]}
        timeline = projection([turn])
        response = sync.read(timeline, 'recent')
        texts = [row['text'] for row in response['rows'] if sync.primary(row)]
        self.assertEqual(texts, ['initial', *(f'supplement-{i}' for i in range(4, 23)), 'final'])
        self.assertEqual(len(response['turns'][0]['processes']), 1)
        group = response['turns'][0]['processes'][0]['key']
        self.assertNotIn('private', json.dumps(response))
        latest = sync.read(timeline, 'process', key=group)
        self.assertTrue(latest['hasEarlier'])
        self.assertFalse(latest['hasMore'])
        index_only = sync.read(timeline, 'process', key=group, indexOnly=True)
        self.assertEqual(index_only['index'], latest['index'])
        self.assertEqual(index_only['previous'], latest['previous'])
        self.assertEqual(index_only['rows'], [])
        self.assertEqual(latest['rows'][0]['key'], timeline.process_groups[group][-20]['key'])
        previous = sync.read(timeline, 'process', key=group, before=latest['previous'])
        self.assertTrue(previous['hasMore'])
        self.assertTrue(set(row['key'] for row in latest['rows']).isdisjoint(row['key'] for row in previous['rows']))
        turn['status'] = 'completed'
        restarted = projection([turn], sequence=57)
        first = sync.read(restarted, 'process', key=group)
        self.assertFalse(first['hasEarlier'])
        self.assertTrue(first['hasMore'])
        self.assertEqual(first['rows'][0]['key'], timeline.process_groups[group][0]['key'])
        forward = sync.read(restarted, 'process', key=group, after=first['next'])
        self.assertEqual(forward['rows'][0]['key'], timeline.process_groups[group][20]['key'])

    def test_exact_range_deletion_and_omission_never_overread(self):
        turns = example_turns()[:4]
        timeline = projection(turns, syncSourceComplete=True)
        recent = sync.read(timeline, 'recent')
        options = {'start': recent['range']['start'], 'end': recent['range']['end'],
                   'known': {item['key']: item['version'] for item in recent['index']}}
        edited = example_turns()[:4]
        edited[1]['messages'][0]['text'] = 'changed input'
        removed_key = next(row['key'] for row in recent['rows'] if row['text'] == 'answer-2')
        edited[2]['messages'].pop()
        refreshed = projection(edited, syncSourceComplete=True)
        ranged = sync.read(refreshed, 'range', **options)
        self.assertTrue(ranged['range']['complete'])
        self.assertEqual(ranged['deleted'], [removed_key])
        self.assertEqual([row['text'] for row in ranged['rows']], ['changed input'])
        self.assertEqual(sync.read(refreshed, 'recent', known=options['known'])['deleted'], [])
        omitted = sync.read(refreshed, 'recent', omitTurn={'turn-1'})
        self.assertTrue(all(row['turnId'] != 'turn-1' for row in omitted['rows']))
        self.assertTrue(all(row['id'] != 'turn-1' for row in omitted['turns']))
        directory = sync.read(refreshed, 'recent', indexOnly=True)
        self.assertEqual(directory['rows'], [])
        self.assertTrue(directory['indexOnly'])
        self.assertIn('turn-1', {row['turnId'] for row in directory['index']})
        missing = projection(edited[1:], syncSourceComplete=False)
        self.assertTrue(sync.read(missing, 'range', **options)['reset'])
        self.assertEqual(sync.read(missing, 'range', **options)['deleted'], [])
        complete = projection(edited[1:], syncSourceComplete=True)
        self.assertIn(options['start'], sync.read(complete, 'range', **options)['deleted'])
        self.assertEqual(sync.read(refreshed, 'watch', ifVersion=omitted['sourceVersion'])['notModified'], True)

    def test_authorized_page_can_reuse_identical_legacy_text_without_reusing_metadata(self):
        timeline = projection(example_turns()[:1])
        fingerprint = hashlib.sha256(b'question-0').hexdigest()[:24]
        _, options = sync.parse_query({'heldText': [fingerprint]})
        page = sync.read(timeline, 'recent', **options)
        row = next(item for item in page['rows'] if item['role'] == 'user')
        self.assertEqual(row['textRef'], fingerprint)
        self.assertNotIn('text', row)
        self.assertEqual(next(item for item in page['rows'] if item['role'] == 'assistant')['text'], 'answer-0')
        with self.assertRaises(ValueError):
            sync.parse_query({'mode': ['range'], 'heldText': [fingerprint]})

    def test_process_read_includes_plain_text_and_a_bounded_log_preview(self):
        timeline = projection([{'id': 'turn', 'status': 'completed', 'messages': [
            {'id': 'plain', 'kind': 'step', 'role': 'activity', 'text': 'short step result'},
            {'id': 'log', 'kind': 'commandExecution', 'role': 'activity', 'text': 'output ' * 1000},
        ]}])
        group = sync.read(timeline, 'recent')['turns'][0]['processes'][0]['key']
        page = sync.read(timeline, 'process', key=group)
        self.assertEqual([(row['order'], row['truncated']) for row in page['rows']], [(0, False), (1, True)])
        self.assertEqual(page['rows'][0]['text'], 'short step result')
        self.assertLessEqual(len(page['rows'][1]['text'].encode()), 180)
        self.assertEqual(sync.read(timeline, 'body', key=page['rows'][1]['key'])['text'], 'output ' * 1000)

    def test_saved_tool_previews_are_bounded_stable_inputs_not_results(self):
        from bridge.features.sessions.model import normalize_state
        from bridge.features.sessions.stream_json import keep_text
        script = 'const 进度 = "🚀";\n' + '细节' * 70000
        items = [
            {'type': 'custom_tool_call', 'call_id': 'script', 'name': 'exec', 'input': keep_text(script)},
            {'type': 'custom_tool_call_output', 'call_id': 'script', 'output': 'private output'},
            {'type': 'function_call', 'call_id': 'call', 'name': 'other', 'arguments': 'short input'},
            {'type': 'function_call_output', 'call_id': 'call', 'output': 'private output'},
            {'type': 'custom_tool_call', 'call_id': 'empty', 'name': 'empty', 'input': ''},
            {'type': 'custom_tool_call_output', 'call_id': 'empty', 'output': 'private output'},
        ]
        state = {'turns': [{'turnId': 't', 'status': 'completed', 'items': items}]}
        for lazy in (True, False):
            with self.subTest(lazy=lazy):
                timeline = projection(normalize_state(state, process_bodies=not lazy)['turns'])
                recent = sync.read(timeline, 'recent')
                self.assertNotIn('short input', json.dumps(recent))
                group = recent['turns'][0]['processes'][0]['key']
                rows = sync.read(timeline, 'process', key=group)['rows']
                self.assertEqual([r['text'] for r in rows],
                                 [script.encode()[:180].decode(errors='ignore'), 'short input', ''])
                self.assertTrue(all(r['truncated'] for r in rows))
                self.assertNotIn('private output', json.dumps(rows))
                self.assertEqual([r['activityInputLength'] for r in rows], [len(script), 11, 0])
                self.assertNotIn('short input', json.dumps(sync.read(timeline, 'process', key=group, indexOnly=True)))
                for row, original in zip(rows, [script, 'short input', '']):
                    detail = sync.read(timeline, 'body', key=row['key'], version=row['version'])
                    self.assertEqual(detail['text'], (original + '\n\nprivate output')[:16000])
                    self.assertEqual(detail['activityInputLength'], len(original))
                self.assertEqual(sync.read(timeline, 'process', key=group)['rows'], rows)

    def test_small_unpaired_input_is_complete_and_a_structured_result_stays_private(self):
        from bridge.features.sessions.model import normalize_state
        state = {'turns': [{'turnId': 't', 'items': [
            {'type': 'custom_tool_call', 'call_id': 'running', 'name': 'exec', 'input': 'start()'},
            {'type': 'custom_tool_call', 'call_id': 'done', 'name': 'exec', 'input': 'next()'},
            {'type': 'custom_tool_call_output', 'call_id': 'done', 'output': [{'type': 'output_text', 'text': 'private'}]},
        ]}]}
        timeline = projection(normalize_state(state, process_bodies=False)['turns'])
        group = next(iter(timeline.process_groups))
        rows = sync.read(timeline, 'process', key=group)['rows']
        self.assertEqual([(r['text'], r['truncated']) for r in rows], [('start()', False), ('next()', True)])
        self.assertIn('private', sync.read(timeline, 'body', key=rows[-1]['key'])['text'])
        self.assertEqual(sync.read(timeline, 'process', key=group)['rows'], rows)

    def test_step_hints_never_resolve_ambiguous_or_missing_native_items(self):
        from bridge.features.sessions.model import normalize_state
        item = {'type': 'custom_tool_call', 'name': 'exec', 'input': 'a()', 'call_id': 'same'}
        turn = {'turnId': 't', 'items': [item]}
        view = normalize_state({'turns': [turn]}, process_bodies=False)
        timeline = projection(view['turns'])
        row, = sync.read(timeline, 'process', key=next(iter(timeline.process_groups)))['rows']
        key = row['key']
        for turns in ([], view['turns'] * 2,
                      [dict(view['turns'][0], messages=view['turns'][0]['messages'] * 2)],
                      [dict(view['turns'][0], messages=[dict(view['turns'][0]['messages'][0], _timelineOrdinal=1)])]):
            current = dict(view, sequence=2, turns=turns)
            found, _ = sync.projection_for_read(timeline, current, 'body', {'key': key})
            self.assertIs(found, timeline)
        current = dict(view, sequence=2)
        found, window = sync.projection_for_read(timeline, current, 'body', {'key': key})
        self.assertIsNot(found, timeline)
        found.update(window, conversation=True)
        self.assertEqual(sync.read(found, 'body', key=key)['text'], 'a()')
        found, _ = sync.projection_for_read(timeline, current, 'body', {'key': key, 'fileIndex': 0})
        self.assertIs(found, timeline)

    def test_lazy_body_version_survives_restart_and_revalidates_chunks(self):
        messages = [{'id': 'tool', 'kind': 'commandExecution', 'role': 'activity', 'text': '',
                     '_detailSource': [{'type': 'commandExecution', 'id': 'tool', 'command': 'echo',
                                        'aggregatedOutput': 'q' * 50500}]}]
        turns = [{'id': 'run', 'status': 'completed', 'messages': messages}]
        left, right = projection(turns, 1), projection(turns, 87)
        key = left.rows[0]['key']
        first = sync.read(left, 'body', key=key)
        self.assertEqual(first['offset'], 0)
        self.assertEqual(first['next'], 16000)
        self.assertEqual(sync.read(right, 'body', key=key, ifVersion=first['version']),
                         {'key': key, 'version': first['version'], 'notModified': True, 'files': [],
                          'reusedBytes': len(first['text'].encode('utf-8'))})
        second = sync.read(right, 'body', key=key, offset=first['next'], version=first['version'])
        self.assertEqual(second['offset'], 16000)
        messages[0]['_detailSource'][0]['aggregatedOutput'] += 'new'
        edited = sync.read(projection(turns), 'body', key=key, offset=16000, version=first['version'])
        self.assertEqual(edited['offset'], 0)
        self.assertNotEqual(edited['version'], first['version'])


class DesktopProviderSyncTests(unittest.TestCase):
    def manager(self, provider, messages, *, revision=None):
        def detail(family, action, sid, options):
            self.assertEqual((family, action, sid), (provider, 'detail', 'chat'))
            limit = options['historyLimit']
            self.assertLessEqual(limit, 100)
            end = int(options.get('historyBefore', len(messages)))
            start = max(0, end - limit)
            return {'connected': True, 'session': {'id': 'chat', 'status': 'idle'}, 'messages': copy.deepcopy(messages[start:end]),
                    'history': {'before': str(start) if start else None, 'hasMore': start > 0, 'revision': revision}}
        return SimpleNamespace(read_lock=threading.Lock(), binding_epochs={provider: 1}, history_scans=OrderedDict(),
                               call=Mock(side_effect=detail), require_enabled=Mock())

    def resume(self, manager, provider, mode, **options):
        result = DesktopSessions.history_sync(manager, provider, 'chat', mode, options)
        while result.get('scan'):
            before = manager.call.call_count
            result = DesktopSessions.history_sync(manager, provider, 'chat', mode, {**options, 'scan': result['scan']})
            self.assertLessEqual(manager.call.call_count - before, 6)
        return result

    def test_desktop_patch_text_is_never_scanned_for_workspace_links(self):
        for provider in ('claude', 'deepseek', 'zcode', 'antigravity'):
            with self.subTest(provider=provider):
                content = '@@ -0,0 +1 @@\n+[example](/workspace/example.md)\n'
                messages = [{'id': 'a', 'role': 'assistant', 'turnId': 'edit', 'turnStatus': 'completed',
                             'text': 'Done', '_turnFileChanges': [
                                 {'path': 'notes.md', 'added': 1, 'removed': 0, 'diff': content}]}]
                manager = self.manager(provider, messages)
                recent = self.resume(manager, provider, 'recent')
                footer = next(row for row in recent['rows'] if row.get('fileSummary'))
                with patch('bridge.features.workspace.files.workspace_references') as scan:
                    page = self.resume(manager, provider, 'body', key=footer['detailCursor'],
                                       version=footer['version'], fileIndex=0)
                self.assertEqual(page['text'], content)
                scan.assert_not_called()
                self.assertEqual(page['files'], [])

    def test_partial_first_turn_must_not_serve_another_files_patch_at_the_same_index(self):
        def edit(name):
            return {'id': name, 'role': 'activity', 'turnId': 'large', 'turnStatus': 'completed',
                    'text': 'step', '_turnFileChanges': [{'path': name, 'added': 1, 'removed': 0, 'diff': '+' + name}]}
        messages = [{'id': 'input', 'role': 'user', 'text': 'edit', 'turnId': 'large'}, edit('first')] + [
            dict(id=f'm{i}', turnId='large', role='activity', text='step') for i in range(80)
        ] + [edit('second'), {'id': 'done', 'role': 'assistant', 'text': 'done', 'turnId': 'large'}]
        for provider in ('claude', 'deepseek', 'zcode', 'antigravity'):
            with self.subTest(provider=provider):
                recent = self.resume(self.manager(provider, messages), provider, 'recent')
                row, = [r for r in recent['rows'] if r.get('fileSummary')]
                self.assertEqual(row['fileSummary']['count'], 2)
                for index, expected in enumerate(('+first', '+second')):
                    cold = self.manager(provider, messages)
                    part = self.resume(cold, provider, 'body', key=row['detailCursor'], version=row['version'], fileIndex=index)
                    self.assertEqual((part['text'], part['version']), (expected, row['version']))
                    self.assertEqual(cold.call.call_count, 2)

    def test_older_desktop_patch_can_require_multiple_scan_requests(self):
        edit = {'id': 'done', 'role': 'assistant', 'turnId': 'edit', 'turnStatus': 'completed',
                'text': 'Done', '_turnFileChanges': [
                    {'path': 'old.py', 'added': 1, 'removed': 0, 'diff': '+history'}]}
        recent = self.resume(self.manager('antigravity', [edit]), 'antigravity', 'recent')
        footer = next(row for row in recent['rows'] if row.get('fileSummary'))
        messages = [edit] + [dict(id=f'm{i}', turnId=f't{i}', role='assistant', text='Later',
                                 turnStatus='completed') for i in range(805)]
        manager = self.manager('antigravity', messages)
        query = dict(key=footer['detailCursor'], version=footer['version'], fileIndex=0, offset=0)
        first = DesktopSessions.history_sync(manager, 'antigravity', 'chat', 'body', query)
        self.assertTrue(first['pending'])
        patch_page = self.resume(manager, 'antigravity', 'body', scan=first['scan'], **query)
        self.assertEqual({key: patch_page[key] for key in query}, query)
        self.assertEqual(patch_page['text'], '+history')

    def test_recent_and_older_conditional_transfer_across_provider_instances(self):
        turns = example_turns()
        messages = [dict(row, turnId=turn['id'], turnStatus=turn['status'])
                    for turn in turns for row in turn['messages']]
        for provider in ('claude', 'deepseek', 'zcode', 'antigravity'):
            with self.subTest(provider=provider):
                manager = self.manager(provider, messages)
                read = lambda mode, **options: DesktopSessions.history_sync(manager, provider, 'chat', mode, options)
                recent = read('recent')
                self.assertEqual(sum(sync.primary(row) for row in recent['rows']), 20)
                self.assertTrue(recent['connected'])
                self.assertNotIn('PRIVATE_OUTPUT', json.dumps(recent))
                older = read('older', before=recent['before'], limit=100)
                self.assertEqual(sum(sync.primary(row) for row in older['rows']), 100)
                self.assertLess(max(row['order'] for row in older['rows']), min(row['order'] for row in recent['rows']))
                self.assertIsNotNone(older['before'])
                self.assertTrue(set(row['key'] for row in older['rows']).isdisjoint(row['key'] for row in recent['rows']))
                manager = self.manager(provider, messages)
                repeated = read('older', before=recent['before'], limit=100, ifVersion=older['version'])
                self.assertTrue(repeated['notModified'])
                self.assertEqual(repeated['rows'], [])
                known = {item['key']: item['version'] for item in recent['index']}
                self.assertEqual(read('recent', known=known)['rows'], [])
                self.assertTrue(read('watch', ifVersion=recent['sourceVersion'])['notModified'])
                key = recent['turns'][-1]['processes'][0]['key']
                process = read('process', key=key)
                self.assertEqual(len(process['rows']), 1)
                self.assertTrue(read('body', key=process['rows'][0]['detailCursor'])['text'].startswith('PRIVATE_OUTPUT-'))
                manager.require_enabled.assert_called()

    def test_adaptive_older_keeps_scanning_an_unresolved_turn_stream(self):
        fragment = {'id': 'tool', 'role': 'activity', 'text': 'pending'}
        timeline = DesktopSessions._project_history([[fragment]], {'_turnStream': True}, True, False)
        timeline.meta['syncScanBytes'] = sync.RECENT_SCAN_BYTES
        self.assertEqual(timeline.conversation_rows, [])
        self.assertTrue(sync.needs_older(timeline, 'older', {'adaptive': True, 'before': 'earlier'}))

    def test_adaptive_recent_counts_desktop_rows_relative_to_the_last_message(self):
        messages = [row for turn in example_turns()[:5] for row in turn['messages']]
        messages[1:1] = [{'id': f'step-{i}', 'role': 'activity', 'text': 'step'}
                         for i in range(sync.RECENT_SCAN_ROWS)]
        timeline = DesktopSessions._project_history([messages], {}, False, True)
        recent = sync.read(timeline, 'recent', adaptive=True)
        self.assertEqual([r['text'] for r in recent['rows'] if r.get('originalQuestion')],
                         [f'question-{i}' for i in range(1, 5)])

    def test_large_recent_page_keeps_only_stable_turns_and_older_is_lossless(self):
        messages = [{'id': 'q0', 'role': 'user', 'text': 'first'},
                    *({'id': f'tool-{i}', 'role': 'activity', 'text': str(i)} for i in range(110)),
                    {'id': 'a0', 'role': 'assistant', 'text': 'previous'},
                    {'id': 'q1', 'role': 'user', 'text': 'latest'},
                    {'id': 'log', 'role': 'activity', 'text': 'x' * 4096},
                    {'id': 'a1', 'role': 'assistant', 'text': 'last'}]
        for provider in ('claude', 'deepseek', 'zcode', 'antigravity'):
            with self.subTest(provider=provider), patch.object(sync, 'RECENT_SCAN_BYTES', 4000):
                manager = self.manager(provider, messages)
                recent = self.resume(manager, provider, 'recent')
                self.assertEqual(manager.call.call_count, 1)
                self.assertEqual([r['text'] for r in recent['rows'] if sync.primary(r)], ['latest', 'last'])
                self.assertEqual({r['turnId'] for r in recent['rows']}, {'user:q1'})
                self.assertEqual(recent['before'], recent['rows'][0]['key'])
                self.assertTrue(recent['hasMore'])
                self.assertEqual(recent['deleted'], [])
                self.assertTrue(self.resume(manager, provider, 'watch', ifVersion=recent['sourceVersion'])['notModified'])
                group = recent['turns'][0]['processes'][0]['key']
                log = self.resume(manager, provider, 'process', key=group)['rows'][0]
                self.assertEqual(self.resume(manager, provider, 'body', key=log['detailCursor'])['text'], 'x' * 4096)
                # Rebuild the original, unversioned turn on a cold read.
                manager = self.manager(provider, messages)
                older = self.resume(manager, provider, 'older', before=recent['before'])
                self.assertFalse(older['hasMore'])
                self.assertEqual([r['text'] for r in older['rows'] if sync.primary(r)], ['first', 'previous'])
                self.assertEqual({r['turnId'] for r in older['rows']}, {'user:q0'})
                self.assertLess(older['rows'][-1]['order'], recent['rows'][0]['order'])
                fresh = self.manager(provider, messages)
                joined = self.resume(fresh, provider, 'range', start=older['rows'][0]['key'], end=recent['rows'][-1]['key'])
                self.assertTrue(joined['range']['complete'])
                self.assertEqual(joined['index'], older['index'] + recent['index'])
                prefetch = self.resume(self.manager(provider, messages), provider, 'recent', turnLimit=2)
                self.assertEqual(len(prefetch['turns']), 2)
                self.assertFalse(prefetch['hasMore'])

    def test_many_short_steps_can_page_without_scanning_to_twenty_answers(self):
        messages = [{'id': 'q0', 'role': 'user', 'text': 'first'},
                    *({'id': f'tool-{i}', 'role': 'activity', 'text': 'line'} for i in range(500)),
                    {'id': 'a0', 'role': 'assistant', 'text': 'previous'},
                    {'id': 'q1', 'role': 'user', 'text': 'latest'},
                    {'id': 'a1', 'role': 'assistant', 'text': 'last'}]
        for provider in ('claude', 'deepseek', 'zcode', 'antigravity'):
            with self.subTest(provider=provider):
                manager = self.manager(provider, messages, revision='same')
                recent = self.resume(manager, provider, 'recent', adaptive=True)
                self.assertTrue(recent['hasMore'])
                self.assertEqual([r['text'] for r in recent['rows'] if sync.primary(r)], ['latest', 'last'])
                self.assertEqual(recent['before'], recent['rows'][0]['key'])
                older = self.resume(manager, provider, 'older', before=recent['before'])
                self.assertEqual([r['text'] for r in older['rows'] if sync.primary(r)], ['first', 'previous'])
                self.assertFalse(older['hasMore'])
                before = manager.call.call_count
                again = self.resume(manager, provider, 'recent', adaptive=True, ifVersion=recent['version'])
                self.assertEqual(manager.call.call_count - before, 1)
                self.assertTrue(again['notModified'])
                self.assertEqual(again['rows'], [])
                self.assertEqual(again['before'], recent['before'])
                self.assertTrue(self.resume(manager, provider, 'watch', adaptive=True, ifVersion=again['sourceVersion'])['notModified'])

    def test_native_events_join_before_assigning_supplements_or_publishing_a_large_tail(self):
        import io
        import tempfile
        from pathlib import Path
        from bridge.clients.deepseek.adapter import DeepSeek, messages

        def event(seq, kind, **data):
            return {'event': {'seq': seq, 'type': kind, 'time': 1700000000000 + seq * 1000, 'data': data}}

        records = [event(1, 'turn/start', turn=3),
                   event(2, 'user/message', content='original'),
                   event(3, 'assistant/message', turn=3, content='progress'),
                   *(event(i, 'tool/call', name='Read') for i in range(4, 1060)),
                   *(event(i, 'user/message', content=f'added-{i}') for i in range(1060, 1081)),
                   event(1081, 'assistant/message', turn=3, content='answer'),
                   event(1082, 'turn/end', turn=3, reason={'kind': 'completed'})]
        expected = self.resume(self.manager('deepseek', messages(records)), 'deepseek', 'recent')
        manager = self.manager('deepseek', records)
        native = manager.call.side_effect

        def fetch(request, timeout):
            packet = json.loads(request.data)
            self.assertNotIn('historySync', packet['body'])
            page = native('deepseek', packet['action'], packet['sid'], packet['body'])
            page['records'] = page.pop('messages')
            return io.BytesIO(json.dumps(page).encode())

        with tempfile.TemporaryDirectory() as root, patch.object(sync, 'RECENT_SCAN_BYTES', 1024), \
                patch('bridge.clients.deepseek.adapter.urllib.request.build_opener') as opener:
            opener.return_value.open.side_effect = fetch
            adapter = DeepSeek(Path(root), Path(root) / 'home')
            adapter.manual = True
            (adapter.directory / 'endpoint.json').write_text('{"port":32123}')
            (adapter.directory / 'connection.json').write_text('{"token":"fixture"}')
            manager.call.side_effect = lambda family, action, sid, body: adapter.call(action, sid, body)
            recent = self.resume(manager, 'deepseek', 'recent')
            self.assertEqual([r['text'] for r in recent['rows'] if r.get('originalQuestion')], ['original'])
            self.assertEqual(recent['index'], expected['index'])
            self.assertEqual(recent['turns'], expected['turns'])
            self.assertEqual(recent['rows'][-1]['turnStartedAt'], 1700000001000)
            self.assertEqual(recent['rows'][-1]['phase'], 'final_answer')
            self.assertNotIn('_turnBoundary', json.dumps(recent))
            self.assertTrue(self.resume(manager, 'deepseek', 'watch', ifVersion=recent['sourceVersion'])['notModified'])
            records[-2]['event']['data']['content'] = 'revised'
            self.assertFalse(self.resume(manager, 'deepseek', 'watch', ifVersion=recent['sourceVersion'])['notModified'])
            detail = adapter.call('detail', 'chat', {'historyLimit': 40})
            self.assertNotIn('_turnBoundary', json.dumps(detail))

    def test_initial_input_is_recovered_from_paged_native_long_turn(self):
        records = [{'id': 'initial', 'role': 'user', 'text': 'first'},
                   *({'id': f'activity-{i}', 'role': 'activity', 'text': 'operation'} for i in range(1050)),
                   *({'id': f'supplement-{i}', 'role': 'user', 'text': str(i)} for i in range(21)),
                   {'id': 'answer', 'role': 'assistant', 'text': 'last'}]
        messages = [dict(row, turnId='long', turnStatus='completed') for row in records]
        for provider in ('claude', 'deepseek', 'zcode', 'antigravity'):
            with self.subTest(provider=provider), patch.object(sync, 'RECENT_SCAN_BYTES', 1024):
                manager = self.manager(provider, messages)
                initial = DesktopSessions.history_sync(manager, provider, 'chat', 'recent', {})
                self.assertTrue(initial['pending'])
                self.assertNotIn('deleted', initial)
                restarted = self.manager(provider, messages)
                self.assertEqual(DesktopSessions.history_sync(restarted, provider, 'chat', 'recent', {'scan': initial['scan']}),
                                 {'pending': True, 'scanReset': True})
                result = self.resume(restarted, provider, 'recent')
                recovered = self.resume(manager, provider, 'recent', scan=initial['scan'])
                self.assertEqual(recovered['index'], result['index'])
                self.assertEqual(recovered['sourceVersion'], result['sourceVersion'])
                self.assertEqual([row['text'] for row in result['rows'] if sync.primary(row)],
                                 ['first', *(str(i) for i in range(2, 21)), 'last'])
                self.assertGreater(manager.call.call_count, 1)
                manager.call.reset_mock()
                watch = DesktopSessions.history_sync(manager, provider, 'chat', 'watch', {'ifVersion': result['sourceVersion']})
                self.assertTrue(watch['notModified'])
                manager.call.assert_called_once()
                self.assertNotIn('operation', json.dumps(result))

    def test_body_locator_beyond_previous_source_ceiling_is_bounded_and_survives_restart(self):
        messages = [{'id': str(i), 'turnId': f'native-{i}', 'turnStatus': 'completed',
                     'role': 'user' if i % 2 == 0 else 'assistant', 'text': f'entry-{i}'} for i in range(3350)]
        source = projection(DesktopSessions._history_turns(messages, {'status': 'idle'}))
        key, version = source.rows[0]['key'], source.rows[0]['version']
        manager = self.manager('claude', messages)
        result = self.resume(manager, 'claude', 'body', key=key)
        self.assertGreater(manager.call.call_count, 32)
        self.assertEqual((result['key'], result['version'], result['text']), (key, version, 'entry-0'))
        restarted = self.manager('claude', messages)
        repeated = self.resume(restarted, 'claude', 'body', key=key, ifVersion=version)
        self.assertTrue(repeated['notModified'])
        self.assertNotIn('text', repeated)

    def test_scan_token_scope_and_source_drift_never_produce_deletion(self):
        messages = [{'id': str(i), 'turnId': f'turn-{i}', 'role': 'user', 'text': str(i)} for i in range(650)]
        manager = self.manager('claude', messages)
        options = {'key': projection(DesktopSessions._history_turns(messages, {})).rows[0]['key']}
        initial = DesktopSessions.history_sync(manager, 'claude', 'chat', 'body', options)
        self.assertTrue(initial['pending'])
        wrong = DesktopSessions.history_sync(manager, 'claude', 'other', 'body', {**options, 'scan': initial['scan']})
        self.assertEqual(wrong, {'pending': True, 'scanReset': True})
        messages[-1]['text'] = 'native change during scan'
        changed = DesktopSessions.history_sync(manager, 'claude', 'chat', 'body', {**options, 'scan': initial['scan']})
        self.assertEqual(changed, {'pending': True, 'scanReset': True})
        self.assertFalse(manager.history_scans)

    def test_large_native_replies_shrink_without_skipping_a_record_or_losing_the_cursor(self):
        messages = [{'id': 'q', 'role': 'user', 'text': 'first'},
                    *({'id': f'log-{i}', 'role': 'activity', 'text': str(i)} for i in range(16)),
                    {'id': 'a', 'role': 'assistant', 'text': 'last'}]
        for provider in ('claude', 'deepseek'):
            with self.subTest(provider=provider):
                manager = self.manager(provider, messages)
                native = manager.call.side_effect

                def limited(family, action, sid, options):
                    if options['historyLimit'] > 6:
                        raise HistoryPageTooLarge('too large')
                    return native(family, action, sid, options)

                manager.call.side_effect = limited
                page = DesktopSessions.history_sync(manager, provider, 'chat', 'recent', {})
                self.assertLessEqual(manager.call.call_count, 6)
                self.assertTrue(page.get('scan'))
                recovered = self.resume(manager, provider, 'recent', scan=page['scan'])
                expected = self.resume(self.manager(provider, messages), provider, 'recent')
                self.assertEqual(recovered['index'], expected['index'])
                self.assertFalse(recovered['hasMore'])
                key = recovered['turns'][0]['processes'][0]['key']
                manager.call.reset_mock()
                steps = self.resume(manager, provider, 'process', key=key)
                self.assertEqual([r['text'] for r in steps['rows']], [str(i) for i in range(16)])
                self.assertTrue(self.resume(manager, provider, 'watch', ifVersion=recovered['sourceVersion'])['notModified'])
                self.assertTrue(all(call.args[3]['historyLimit'] <= 6 for call in manager.call.call_args_list))

    def test_size_hints_are_scoped_to_a_verified_view_and_its_exact_native_cursor(self):
        for provider in ('claude', 'deepseek'):
            with self.subTest(provider=provider):
                messages = [{'id': f'{i}', 'role': 'user' if i % 2 == 0 else 'assistant', 'text': str(i)}
                            for i in range(128)]
                manager = self.manager(provider, messages)
                native = manager.call.side_effect
                calls = []

                def limited(family, action, sid, options):
                    before, limit = options.get('historyBefore'), options['historyLimit']
                    calls.append((before, limit))
                    if (before is None and limit > 10) or (before == '118' and limit > 25):
                        raise HistoryPageTooLarge('too large')
                    return native(family, action, sid, options)

                manager.call.side_effect = limited
                recent = self.resume(manager, provider, 'recent')
                self.assertEqual(calls, [(None, 40), (None, 10), ('118', 100), ('118', 25)])
                calls.clear()
                self.assertTrue(self.resume(manager, provider, 'watch', ifVersion=recent['sourceVersion'])['notModified'])
                self.assertEqual(calls, [(None, 10)])
                calls.clear()
                repeated = self.resume(manager, provider, 'recent', ifVersion=recent['version'])
                self.assertTrue(repeated['notModified'])
                self.assertEqual(calls, [(None, 10), ('118', 25)])
                # A different prefix on an unversioned source still needs a read.
                messages[110]['text'] = 'edited'
                changed = self.resume(manager, provider, 'recent', ifVersion=recent['version'])
                self.assertIn('edited', [row['text'] for row in changed['rows']])
                calls.clear()
                messages.append({'id': '128', 'role': 'user', 'text': 'new question'})
                self.assertEqual(self.resume(manager, provider, 'recent')['rows'][-1]['text'], 'new question')
                self.assertEqual(calls, [(None, 10), ('119', 100)])
                calls.clear()
                self.resume(manager, provider, 'recent')
                self.assertEqual(calls[0], (None, 40))
                calls.clear()
                manager.binding_epochs[provider] += 1
                self.resume(manager, provider, 'recent')
                self.assertEqual(calls[0], (None, 40))

    def test_only_page_size_retries_and_failed_native_reads_are_not_replayed(self):
        for error, calls in ((BridgeUnavailable('not authorized'), 1), (HistoryPageTooLarge('too large'), 4)):
            manager = self.manager('claude', [])
            manager.call.side_effect = error
            with self.assertRaises(type(error)):
                self.resume(manager, 'claude', 'recent')
            self.assertEqual(manager.call.call_count, calls)
            if calls > 1:
                self.assertEqual(manager.call.call_args.args[3]['historyLimit'], 1)
            self.assertFalse(manager.history_views)

        manager = self.manager('deepseek', [])
        def unbound(*args):
            manager.binding_epochs['deepseek'] += 1
            raise HistoryPageTooLarge('too large')
        manager.call.side_effect = unbound
        with self.assertRaisesRegex(BridgeUnavailable, '状态已变化'):
            self.resume(manager, 'deepseek', 'recent')
        manager.call.assert_called_once()

        manager = self.manager('claude', [])
        def oversized_prefix(provider, action, sid, options):
            if not options.get('historyBefore'):
                return {'messages': [], 'history': {'hasMore': True, 'before': 'first'}}
            if options['historyBefore'] == 'first':
                return {'messages': [], 'history': {'hasMore': True, 'before': 'second'}}
            if options['historyBefore'] == 'second':
                return {'messages': [], 'history': {'hasMore': True, 'before': 'third'}}
            raise HistoryPageTooLarge('single record')
        manager.call.side_effect = oversized_prefix
        with self.assertRaisesRegex(HistoryPageTooLarge, 'single record'):
            self.resume(manager, 'claude', 'recent')
        self.assertEqual(manager.call.call_args.args[3], {'historyLimit': 1, 'historyBefore': 'third'})

    def test_sparse_pages_must_advance_and_never_publish_a_false_empty_history(self):
        for provider in ('claude', 'deepseek', 'zcode', 'antigravity'):
            with self.subTest(provider=provider):
                def empty(cursor):
                    return {'messages': [], 'history': {'hasMore': True, 'before': cursor}}

                first = {'messages': [{'id': 'q', 'role': 'user', 'text': 'old'}],
                         'history': {'hasMore': False}}
                manager = self.manager(provider, [])
                manager.call.side_effect = [empty('3'), empty('2'), empty('1'), first]
                self.assertEqual(self.resume(manager, provider, 'recent')['rows'][0]['text'], 'old')
                for pages in ([empty(None)], [empty('3'), empty('2'), empty('3')]):
                    manager = self.manager(provider, [])
                    manager.call.side_effect = pages
                    with self.assertRaisesRegex(ValueError, '游标未前进'):
                        self.resume(manager, provider, 'recent')
                    self.assertFalse(manager.history_views)

    def test_no_older_claim_when_native_window_cannot_supply_one(self):
        turns = example_turns()[:3]
        messages = [dict(row, turnId=turn['id'], turnStatus=turn['status'])
                    for turn in turns for row in turn['messages']]
        manager = self.manager('zcode', messages)
        manager.call.side_effect = None
        manager.call.return_value = {'messages': messages, 'history': {'hasMore': False, 'complete': False}}
        response = DesktopSessions.history_sync(manager, 'zcode', 'chat', 'recent', {})
        self.assertFalse(response['hasMore'])
        self.assertIsNone(response['before'])
        self.assertEqual(response['deleted'], [])


def raw_example():
    return [{'turnId': turn['id'], 'status': 'completed', 'items': [
        {'id': user['id'], 'type': 'userMessage', 'content': [{'type': 'text', 'text': user['text']}]},
        {'id': tool['id'], 'type': 'commandExecution', 'command': 'echo', 'aggregatedOutput': tool['text']},
        {'id': assistant['id'], 'type': 'agentMessage', 'text': assistant['text']},
    ]} for turn in example_turns() for user, tool, assistant in [turn['messages']]]


def check_net_review(case, session, endpoint, read):
    from test_turn_context import example, version
    from bridge.features.sessions.file_changes import text_change
    old, new = example()
    raw = (f'diff --git a/a.py b/a.py\nindex {version(old)}..{version(new)}\n'
           '--- a/a.py\n+++ b/a.py\n' + text_change('a.py', old, new, 1)['diff'] + '\n')
    session.connected = True
    session.state = {'id': session.id, 'turns': [{'turnId': 'review', 'status': 'completed', 'diff': raw,
                                                'items': [{'type': 'agentMessage', 'id': 'answer', 'text': 'done'}]}]}
    def load(identifier, action, params):
        case.assertFalse(session.condition._is_owned())
        case.assertEqual((identifier, action, params), (session.id, 'review-snapshot',
                         {'path': 'a.py', 'before': version(old), 'after': version(new)}))
        return new
    with patch.object(endpoint, 'workspace', side_effect=load) as loader:
        recent = read('recent')
        loader.assert_not_called()
        footer = next(row for row in recent['rows'] if row.get('fileSummary'))
        cursor = {'key': footer['detailCursor'], 'version': footer['version'], 'fileIndex': 0}
        first = read('body', **cursor)
        case.assertEqual(first.get('context'), {'gaps': [22, 27, 37], 'complete': True})
        case.assertNotIn('line 1 ', json.dumps(first))
        page = read('body', **cursor, fileContext=1)
        case.assertEqual(page['text'].splitlines(), old.splitlines()[:20])
        case.assertEqual(page['files'], [])
        case.assertEqual(loader.call_count, 1)


class WslProviderSyncTests(unittest.TestCase):
    def test_native_review_uses_the_wsl_workspace_outside_the_session_lock(self):
        from bridge.features.endpoints.wsl import Session, WslEntry
        session = Session(test_bridge.THREAD)
        endpoint = SimpleNamespace(session=Mock(return_value=session), workspace=Mock(),
                                   _snapshot=lambda sid, **opts: session.view(process_bodies=opts['process_bodies']))
        read = lambda mode, **opts: WslEntry.timeline_read(endpoint, test_bridge.THREAD, 'sync', sync_mode=mode, **opts)
        check_net_review(self, session, endpoint, read)
        endpoint.session.assert_called_with(test_bridge.THREAD, attach=False)

    def test_wsl_passive_follow_and_remote_revision_do_not_activate_a_writer(self):
        from bridge.features.endpoints.wsl import Session, WslEntry
        session = Session(test_bridge.THREAD)
        read_store = Mock()
        read_store.history_revision.return_value = [7, 8, 9]
        read_store.history.return_value = {'id': test_bridge.THREAD, 'turns': raw_example()}
        endpoint = SimpleNamespace(generation=None, closed=threading.Event(),
                                   store=read_store, session=Mock(return_value=session),
                                   _snapshot=lambda sid, **opts: session.view(process_bodies=opts['process_bodies']),
                                   _refresh=Mock())
        endpoint._sync_saved_history = lambda current, **opts: WslEntry._sync_saved_history(endpoint, current, **opts)
        read = lambda mode, **opts: WslEntry.timeline_read(endpoint, test_bridge.THREAD, 'sync', sync_mode=mode, **opts)
        recent = read('recent')
        older = read('older', before=recent['before'], limit=100)
        self.assertEqual(sum(sync.primary(row) for row in recent['rows']), 20)
        self.assertEqual(sum(sync.primary(row) for row in older['rows']), 100)
        self.assertTrue(read('older', before=recent['before'], limit=100, ifVersion=older['version'])['notModified'])
        self.assertTrue(read('watch', ifVersion=recent['sourceVersion'])['notModified'])
        self.assertEqual(read_store.history.call_count, 1)
        endpoint._refresh.assert_not_called()
        endpoint.session.assert_called_with(test_bridge.THREAD, attach=False)

    def test_cached_wsl_detail_after_gateway_restart_reaches_older_than_eight_windows(self):
        from bridge.features.endpoints.wsl import Session, WslEntry
        session = Session(test_bridge.THREAD)
        turns = [{'turnId': f't-{i}', 'status': 'completed', 'items': [
            {'id': f'a-{i}', 'type': 'agentMessage', 'text': f'answer {i}'}]} for i in range(901)]
        store = Mock()
        store.history_revision.return_value = [1, 2, 3]
        store.history.side_effect = lambda sid, turn_limit: {
            'id': sid, 'turns': turns[-turn_limit:],
            'turnsPagination': {'hasLoadedOldest': turn_limit >= len(turns)}}
        endpoint = SimpleNamespace(generation=None, closed=threading.Event(),
                                   store=store, session=Mock(return_value=session),
                                   _snapshot=lambda sid, **opts: session.view(process_bodies=opts['process_bodies']),
                                   _refresh=Mock())
        endpoint._sync_saved_history = lambda current, **opts: WslEntry._sync_saved_history(endpoint, current, **opts)
        key = projection([{'id': 't-0', 'messages': [
            {'id': 'a-0', 'role': 'assistant', 'kind': 'agentMessage', 'text': 'answer 0'}]}]).rows[0]['key']
        result = WslEntry.timeline_read(endpoint, test_bridge.THREAD, 'sync', sync_mode='body', key=key)
        self.assertEqual(result['text'], 'answer 0')
        self.assertLess(store.history.call_count, 9)
        endpoint._refresh.assert_not_called()


class CodexProviderSyncTests(unittest.TestCase):
    setUp = test_bridge.IntegrationTests.setUp
    tearDown = test_bridge.IntegrationTests.tearDown

    def test_removed_steps_do_not_scan_unrelated_turns_or_block_the_live_head(self):
        from bridge.app.service import LiveSession
        session = LiveSession(test_bridge.THREAD)
        turns = raw_example()[-3:]
        with session.condition:
            session.set_history({'id': session.id, 'turns': turns})
        session.sync_history_revision = self.bridge.store.history_revision(session.id)
        def read(mode, **options):
            return self.bridge.timeline_read(session.id, 'sync', sync_mode=mode, **options)
        with patch.object(self.bridge, 'session', return_value=session), patch.object(
                self.bridge.store, 'history', side_effect=AssertionError('older turns cannot contain this key')):
            group = read('recent')['turns'][-1]['processes'][0]['key']
            step = read('process', key=group)['index'][0]['key']
            revised = dict(turns[-1], items=turns[-1]['items'][::2])
            with session.condition:
                session.set_history({'id': session.id, 'turns': [revised], 'turnsPagination': {'hasLoadedOldest': False}})
            for mode, args in [('process', dict(key=group, after='latest')), ('body', dict(key=step))]:
                with self.assertRaises(sync.SyncCursorChanged):
                    read(mode, **args)

    def test_missing_cursor_still_backfills_incomplete_or_evicted_turns(self):
        from bridge.app.service import LiveSession
        session = LiveSession(test_bridge.THREAD)
        turns = raw_example()[-3:]
        saved = {'id': session.id, 'turns': turns}
        with session.condition:
            session.set_history(saved)
        session.sync_history_revision = self.bridge.store.history_revision(session.id)
        def read(mode, **options):
            return self.bridge.timeline_read(session.id, 'sync', sync_mode=mode, **options)
        with patch.object(self.bridge, 'session', return_value=session), patch.object(
                self.bridge.store, 'history', return_value=saved) as history:
            group = read('recent')['turns'][0]['processes'][0]['key']
            partial = dict(turns[0], items=turns[0]['items'][-1:], _itemsComplete=False)
            for window in ([partial, *turns[1:]], turns[1:]):
                with session.condition:
                    session.set_history({'id': session.id, 'turns': window, 'turnsPagination': {'hasLoadedOldest': False}})
                self.assertEqual(len(read('process', key=group)['rows']), 1)
            self.assertEqual(history.call_count, 2)

    def test_single_step_checks_current_source_without_widening_the_live_window(self):
        from bridge.app.service import LiveSession
        session = LiveSession(test_bridge.THREAD)
        old, active = raw_example()[-2:]
        old['items'][1:1] = [{'type': 'commandExecution', 'id': f'item-{i}',
                              'command': 'echo', 'aggregatedOutput': f'value {i}'} for i in range(300)]
        active['status'] = 'inProgress'
        session.state = {'id': session.id, 'turns': [old, active]}
        session.connected = True
        def read(mode, **kw):
            return self.bridge.timeline_read(session.id, 'sync', sync_mode=mode, **kw)
        with patch.object(self.bridge, 'session', return_value=session), \
                patch.object(self.bridge, '_attach', side_effect=AssertionError('passive read')):
            group = read('recent')['turns'][0]['processes'][0]
            first = read('process', key=group['key'])['rows'][0]
            key, version = first['key'], first['version']
            with session.condition:
                active['items'][-1]['text'] += ' still streaming'
                session.changed()
            read('recent', adaptive=True)
            window = session.sync_timeline.rows
            self.assertLess(len(window), 300)
            self.assertIn('value 0', read('body', key=key, version=version)['text'])
            self.assertTrue(session.sync_timeline.rows is window, 'reading one step replaced the live window')
            with session.condition:
                old['items'][1]['aggregatedOutput'] = 'corrected'
                session.changed()
            changed = read('body', key=key, version=version, offset=3)
            self.assertIn('corrected', changed['text'])
            self.assertEqual(changed['offset'], 0)
            self.assertNotEqual(changed['version'], version)
            with session.condition:
                del old['items'][1]
                session.changed()
            with self.assertRaises(sync.SyncCursorChanged):
                read('body', key=key, version=version)

    def test_native_review_reuses_verified_lines_outside_the_session_lock(self):
        from bridge.app.service import LiveSession
        session = LiveSession(test_bridge.THREAD)
        read = lambda mode, **opts: self.bridge.timeline_read(session.id, 'sync', sync_mode=mode, **opts)
        with patch.object(self.bridge, 'session', return_value=session), \
                patch.object(self.bridge, '_attach', side_effect=AssertionError('passive read')):
            check_net_review(self, session, self.bridge, read)

    def test_turn_review_retains_private_patches_across_live_and_saved_sync(self):
        from bridge.app.service import LiveSession
        from bridge.features.sessions.timeline import DETAIL_CHARS

        long_patch = '@@ -1 +1 @@\n-old\n+private-' + '新🚀' * DETAIL_CHARS + '\n'
        for connected in (True, False):
            session = LiveSession(test_bridge.THREAD)
            first = 'diff --git a/a.py b/a.py\n--- a/a.py\n+++ b/a.py\n' + long_patch
            second = 'diff --git a/b.py b/b.py\n--- a/b.py\n+++ /dev/null\n@@ -1 +0,0 @@\n-private-deleted\n'
            turn = {'turnId': 'edited', 'status': 'completed', 'items': [
                {'type': 'agentMessage', 'id': 'answer', 'text': 'Done'}]}
            if connected:
                turn['diff'] = first + second
                session.state = {'id': session.id, 'turns': [turn]}
                session.connected = True
            else:
                turn['items'].insert(0, {'type': 'FileChange', 'id': 'action', 'changes': {
                    'a.py': {'type': 'update', 'unified_diff': long_patch},
                    'b.py': {'type': 'delete', 'content': 'private-deleted'}}})
            def read(mode, **options):
                return self.bridge.timeline_read(session.id, 'sync', sync_mode=mode, **options)
            with self.subTest(connected=connected), patch.object(self.bridge, 'session', return_value=session), \
                    patch.object(self.bridge.store, 'history', return_value={'id': session.id, 'turns': [turn]}), \
                    patch.object(self.bridge, '_attach', side_effect=AssertionError('review must stay passive')):
                recent = read('recent')
                footer = next(row for row in recent['rows'] if row.get('fileSummary'))
                self.assertEqual([f['path'] for f in footer['fileSummary']['files']], ['a.py', 'b.py'])
                self.assertNotIn('private-', json.dumps(recent))
                public_view = session.view(process_bodies=False, sync_history=True)
                public = public_view['turns'][0]
                self.assertNotIn('diff', public)
                self.assertNotIn('diff', session.timeline_view(True, sync_history=True)['turns'][0])
                self.assertEqual(public['fileChanges'], footer['fileSummary']['files'])
                # Older gateways built the cached row from the public summary.
                previous = sync.page(projection(public_view['turns']), 'recent')
                known = {item['key']: item['version'] for item in previous['index']}
                refreshed = read('recent', known=known, ifVersion=previous['version'])
                self.assertNotEqual(known[footer['key']], footer['version'])
                self.assertIn(footer, refreshed['rows'])
                cursor = {'key': footer['detailCursor'], 'version': footer['version']}
                self.assertEqual(read('body', **cursor)['text'], '')
                deleted = read('body', **cursor, fileIndex=1)
                self.assertTrue(deleted['available'])
                self.assertEqual(deleted['text'], second if connected else '-private-deleted')
                parts, offset = [], 0
                while offset is not None:
                    part = read('body', **cursor, fileIndex=0, offset=offset)
                    self.assertEqual((part['fileIndex'], part['offset'], part['files']), (0, offset, []))
                    self.assertLessEqual(len(part['text']), DETAIL_CHARS)
                    parts.append(part['text'])
                    offset = part['next']
                self.assertEqual(''.join(parts), first if connected else long_patch)
                if connected:
                    with session.condition:
                        turn['diff'] = first.replace('private-', 'changed-') + second
                        session.changed()
                    revised = read('body', **cursor, fileIndex=0, offset=DETAIL_CHARS)
                    self.assertNotEqual(revised['version'], footer['version'])
                    self.assertEqual(revised['offset'], 0)
                    self.assertIn('+changed-', revised['text'])

    def test_ssh_recent_reads_revision_and_window_together_without_an_owner(self):
        from bridge.app.service import LiveSession
        from bridge.clients.codex.remote import RemoteStore
        session = LiveSession(test_bridge.THREAD)
        remote = RemoteStore('fixture')
        saved = {'id': session.id, 'cwd': '/workspace', 'turns': raw_example()}
        def request(method, args):
            self.assertEqual(method, 'history_if_changed')
            return ['v1'], None if args['known_revision'] == ['v1'] else saved
        with patch.object(self.bridge, 'session', return_value=session), patch.object(self.bridge, 'store', remote), \
                patch.object(remote, 'call', side_effect=request) as transport, patch.object(self.bridge, '_attach') as attach:
            first = self.bridge.timeline_read(session.id, 'sync', sync_mode='recent')
            second = self.bridge.timeline_read(session.id, 'sync', sync_mode='recent')
            self.assertEqual(sum(sync.primary(row) for row in first['rows']), 20)
            self.assertEqual(first['rows'], second['rows'])
            self.assertEqual([call.args[1]['known_revision'] for call in transport.call_args_list], [None, ['v1']])
            self.assertIsNone(transport.call_args.args[1]['recent_bytes'])
            self.bridge.timeline_read(session.id, 'sync', sync_mode='recent', adaptive=True)
            self.assertEqual(transport.call_count, 3)
            self.assertEqual(transport.call_args.args[1]['recent_bytes'], sync.RECENT_SCAN_BYTES)
            attach.assert_not_called()

    def test_connected_recent_reads_latest_recorded_usage_without_loading_history(self):
        from bridge.app.service import LiveSession

        thread = test_bridge.THREAD
        session = LiveSession(thread)
        session.state = {'id': thread, 'turns': []}
        session.connected = True
        rollout = self.root / 'sessions/fixture.jsonl'

        def record(amount):
            with rollout.open('a') as stream:
                stream.write(json.dumps({'type': 'event_msg', 'payload': {'type': 'token_count', 'info': {
                    'last_token_usage': {'total_tokens': amount}, 'model_context_window': 100}}}) + '\n')

        def read(mode, **options):
            return self.bridge.timeline_read(thread, 'sync', sync_mode=mode, **options)

        with patch.object(self.bridge, 'session', return_value=session), patch.object(self.bridge, '_refresh_async'), \
                patch.object(self.bridge.store, 'history', side_effect=AssertionError('complete live history')):
            record(20)
            recent = read('recent')
            self.assertEqual(recent['meta']['contextUsage'], {'usedTokens': 20, 'contextWindow': 100, 'cached': True})
            self.assertTrue(read('watch', ifVersion=recent['sourceVersion'])['notModified'])
            with patch('bridge.features.sessions.store._rollout_metadata_tail', side_effect=AssertionError('unchanged rollout')):
                self.assertEqual(read('recent')['meta']['contextUsage']['usedTokens'], 20)
            with session.condition:
                session.state.update(latestTokenUsageInfo={'last': {'totalTokens': 20}, 'modelContextWindow': 100},
                                     tokenUsageFromHistory=True)
                session.changed()
            record(35)
            self.assertFalse(read('watch', ifVersion=recent['sourceVersion'])['notModified'])
            self.assertEqual(read('recent')['meta']['contextUsage']['usedTokens'], 35)
            with session.condition:
                session.state['latestTokenUsageInfo'] = {'last': {'totalTokens': 12}, 'modelContextWindow': 100}
                session.state.pop('tokenUsageFromHistory')
                session.changed()
            record(41)
            self.assertEqual(read('recent')['meta']['contextUsage'], {'usedTokens': 12, 'contextWindow': 100, 'cached': False})

    def test_prefetch_stops_after_two_complete_turns(self):
        turns = raw_example()[-2:]
        saved = {'id': test_bridge.THREAD, 'turns': turns, 'turnsPagination': {'hasLoadedOldest': False}}
        with patch.object(self.bridge.store, 'history', return_value=saved) as history:
            result = self.bridge.timeline_read(test_bridge.THREAD, 'sync', sync_mode='recent', turnLimit=2)
        self.assertEqual(len(result['turns']), 2)
        self.assertTrue(result['hasMore'])
        self.assertEqual(history.call_count, 1)

    def test_large_codex_recent_page_stops_before_expanding_unrelated_turns(self):
        turns = raw_example()
        turns[-1]['items'][1]['aggregatedOutput'] = 'x' * 4096
        saved = {'id': test_bridge.THREAD, 'turns': turns[-2:], 'turnsPagination': {'hasLoadedOldest': False}}
        def read(mode, **opts):
            return self.bridge.timeline_read(test_bridge.THREAD, 'sync', sync_mode=mode, **opts)
        with patch.object(sync, 'RECENT_SCAN_BYTES', 4000), patch.object(
                self.bridge.store, 'history', side_effect=[saved, {'id': test_bridge.THREAD, 'turns': turns}]) as history:
            recent = read('recent')
            self.assertEqual(history.call_count, 1)
            self.assertEqual([r['text'] for r in recent['rows'] if sync.primary(r)],
                             ['question-63', 'answer-63', 'question-64', 'answer-64'])
            self.assertEqual(recent['before'], recent['rows'][0]['key'])
            older = read('older', before=recent['before'], limit=100)
            self.assertEqual(history.call_count, 2)
            self.assertEqual(sum(sync.primary(r) for r in older['rows']), 100)
            self.assertEqual(older['rows'][-1]['text'], 'answer-62')

    def test_adaptive_history_stops_after_the_first_complete_dense_turn(self):
        turns = raw_example()
        turns[-2]['items'][1:1] = [
            {'id': f'tool-step-{i}', 'type': 'commandExecution', 'command': 'echo'} for i in range(300)]
        partial = {**turns[-2], '_itemsComplete': False, 'items': turns[-2]['items'][1:]}
        saved = {'id': test_bridge.THREAD, 'turnsPagination': {'hasLoadedOldest': False},
                 'historyReadSource': 'native-index'}
        with patch.object(self.bridge.store, 'history', side_effect=[
                {**saved, 'turns': [partial, turns[-1]]}, {**saved, 'turns': turns[-2:]}]) as history:
            def read(mode, **options):
                return self.bridge.timeline_read(test_bridge.THREAD, 'sync', sync_mode=mode, adaptive=True, **options)
            recent = read('recent')
            older = read('older', before=recent['before'], limit=100)
            self.assertEqual(history.call_count, 2)
            self.assertEqual([row['text'] for row in older['rows'] if sync.primary(row)], ['question-63', 'answer-63'])
            self.assertTrue(older['hasMore'])
            self.assertEqual(older['before'], older['rows'][0]['key'])

    def test_dense_activity_uses_complete_recent_input_and_preserves_an_explicit_history_page(self):
        turns = raw_example()
        turns[-2]['items'][1:1] = [
            {'id': f'tool-step-{i}', 'type': 'commandExecution', 'command': 'echo'} for i in range(300)]
        previous = {**turns[-2], '_itemsComplete': False, 'items': turns[-2]['items'][1:]}
        saved = {'id': test_bridge.THREAD, 'turns': [previous, turns[-1]],
                 'turnsPagination': {'hasLoadedOldest': False}, 'historyReadSource': 'native-index'}
        def read(mode, **options):
            return self.bridge.timeline_read(test_bridge.THREAD, 'sync', sync_mode=mode, **options)
        with patch.object(self.bridge.store, 'history', side_effect=[saved, {'id': test_bridge.THREAD, 'turns': turns}]) as history:
            recent = read('recent', adaptive=True)
            self.assertEqual(history.call_count, 1)
            self.assertTrue(recent['hasMore'])
            self.assertEqual([r['text'] for r in recent['rows'] if sync.primary(r)], ['question-64', 'answer-64'])
            self.assertEqual(recent['before'], recent['rows'][0]['key'])
            older = read('older', before=recent['before'], limit=100)
            self.assertEqual(history.call_count, 2)
            self.assertEqual(sum(sync.primary(r) for r in older['rows']), 100)
            self.assertEqual(older['rows'][-1]['text'], 'answer-63')

    def test_large_rollout_fallback_starts_with_one_complete_turn_after_paging(self):
        from bridge.app.service import LiveSession
        session = LiveSession(test_bridge.THREAD)
        turns = raw_example()[-3:]
        turns[-1]['items'][1:1] = [
            {'id': f'step-{i}', 'type': 'commandExecution', 'command': 'echo'} for i in range(160)]
        revision = [1, 2, sync.RECENT_SCAN_BYTES + 1, 3, 4]
        reads = []
        def history(thread, *, turn_limit, item_limit):
            reads.append((turn_limit, item_limit))
            return {'id': thread, 'turns': copy.deepcopy(turns[-turn_limit:]),
                    'turnsPagination': {'hasLoadedOldest': turn_limit >= len(turns)}}
        def recent(**kwargs):
            return self.bridge.timeline_read(session.id, 'sync', sync_mode='recent', adaptive=True, **kwargs)
        with patch.object(self.bridge, 'session', return_value=session), \
                patch.object(self.bridge, '_refresh_async'), \
                patch.object(self.bridge.store, 'history_revision', side_effect=lambda *_: revision[:]), \
                patch.object(self.bridge.store, 'history', side_effect=history):
            first = recent()
            self.assertTrue(first['hasMore'])
            self.assertEqual(reads, [(1, 40)])
            old = self.bridge.timeline_read(session.id, 'sync', sync_mode='older', before=first['before'])
            self.assertEqual(old['rows'][-1]['text'], 'answer-63')
            projected = session.sync_timeline.rows
            self.assertTrue(any(r['text'] == 'answer-63' for r in projected))
            self.assertTrue(recent(ifVersion=first['version'])['notModified'])
            self.assertIs(session.sync_timeline.rows, projected)
            self.assertEqual(recent()['index'], first['index'])
            watch = self.bridge.timeline_read(session.id, 'sync', sync_mode='watch', adaptive=True,
                                              ifVersion=first['sourceVersion'])
            self.assertTrue(watch['notModified'])
            self.assertIs(session.sync_timeline.rows, projected)
            self.assertEqual(len(reads), 2)
            session.sync_history_item_limit = 8960
            revision[2] += 1
            turns[-1]['items'][-1]['text'] = 'more'
            latest = recent(known={row['key']: row['version'] for row in first['index']})
            self.assertIsNot(session.sync_timeline.rows, projected)
            self.assertFalse(any(r['text'] == 'answer-63' for r in session.sync_timeline.rows))
            self.assertEqual([row['text'] for row in latest['rows']], ['more'])
            self.assertEqual(reads[-1], (1, 40))
            self.assertEqual(len(recent(turnLimit=2)['turns']), 2)

    def test_moving_reply_does_not_keep_an_unreachable_prefix_locked(self):
        from bridge.app.service import LiveSession
        from bridge.features.sessions.request_timing import SessionTiming
        for source in ('native-index', ''):
            calls = []
            def history(thread, *, turn_limit, item_limit):
                calls.append((turn_limit, item_limit))
                self.assertLess(len(calls), 4, 'a newer tail cannot extend the history prefix')
                turn = raw_example()[-1]
                turn['items'][-1]['text'] = 'answer-' + str(len(calls))
                return {'id': thread, 'turns': [turn], 'historyReadSource': source,
                        'turnsPagination': {'hasLoadedOldest': False}}
            session = LiveSession(test_bridge.THREAD)
            with self.subTest(source=source), patch.object(self.bridge, 'session', return_value=session), \
                    patch.object(self.bridge.store, 'history', side_effect=history):
                timing = SessionTiming('sync')
                try:
                    page = self.bridge.timeline_read(session.id, 'sync', sync_mode='recent')
                finally:
                    timing.finish(timing.started, time.monotonic())
                self.assertIn(f'history_reads=2 index_reads={2 if source else 0} history_stalled=1', timing.fields())
                self.assertNotIn('answer-', timing.fields())
                self.assertEqual(len(calls), 2)
                self.assertEqual(page['rows'][-1]['text'], 'answer-2')
                self.assertTrue(page['hasMore'])
                self.assertEqual((session.sync_history_turn_limit, session.sync_history_item_limit), calls[0])
                retry = self.bridge.timeline_read(session.id, 'sync', sync_mode='recent')
                self.assertEqual(retry['rows'][-1]['text'], 'answer-3')
                self.assertEqual(calls[-1], calls[1])
                self.assertEqual((session.sync_history_turn_limit, session.sync_history_item_limit), calls[0])

    def test_growing_item_index_never_multiplies_rollout_turn_budget(self):
        calls = []
        def history(thread, *, turn_limit, item_limit):
            calls.append((turn_limit, item_limit))
            if len(calls) > 2:
                return {'id': thread, 'turns': raw_example()}
            return {'id': thread, 'turns': raw_example()[-len(calls):], 'historyReadSource': 'native-index',
                    'turnsPagination': {'hasLoadedOldest': False}}
        with patch.object(self.bridge.store, 'history', side_effect=history):
            result = self.bridge.timeline_read(test_bridge.THREAD, 'sync', sync_mode='recent')
        self.assertEqual(sum(sync.primary(row) for row in result['rows']), 20)
        self.assertEqual([n for n, _ in calls], [2, 2, 2])
        self.assertGreater(calls[2][1], calls[1][1])

    def test_saved_prefix_is_reused_only_until_history_is_replaced(self):
        from bridge.app.service import LiveSession, normalize_state
        session = LiveSession(test_bridge.THREAD)
        turns = raw_example()[-2:]
        previous = {'id': session.id, 'turns': turns}
        with session.condition:
            session.set_history(previous)
            session.state = {'id': session.id, 'turns': [copy.deepcopy(turns[-1])],
                             'turnsPagination': {'hasLoadedOldest': False}}
            session.connected = True
            with patch('bridge.app.service.normalize_state', wraps=normalize_state) as normalize:
                for suffix in ['1', '2', '3']:
                    session.state['turns'][0]['items'][-1]['text'] = suffix
                    session.changed()
                    view = session.timeline_view(True, sync_history=True)
                    self.assertEqual([t['messages'][-1]['text'] for t in view['turns']], ['answer-63', suffix])
                self.assertEqual(sum(call.args[0] is previous for call in normalize.call_args_list), 1)
            revised = copy.deepcopy(previous)
            revised['turns'][0]['items'][-1]['text'] = 'edited'
            session.set_history(revised)
            view = session.timeline_view(True, sync_history=True)
            self.assertEqual([t['messages'][-1]['text'] for t in view['turns']], ['edited', '3'])

    def test_paging_back_through_a_tool_loop_does_not_widen_future_live_reads(self):
        from bridge.app.service import LiveSession
        session = LiveSession(test_bridge.THREAD)
        turns = raw_example()[-5:]
        turns[-2]['items'][1:1] = [
            {'id': f'old-{i}', 'type': 'commandExecution', 'command': 'echo'} for i in range(1800)]
        turns[-1]['status'] = 'inProgress'
        saved = {'id': session.id, 'turns': turns, 'turnsPagination': {'hasLoadedOldest': True}}
        partial = {**turns[-2], '_itemsComplete': False, 'items': turns[-2]['items'][-160:]}
        with session.condition:
            session.set_history({**saved, 'turns': [partial, turns[-1]], 'turnsPagination': {'hasLoadedOldest': False}})
            session.state = {**saved, 'turns': [copy.deepcopy(turns[-1])], 'turnsPagination': {'hasLoadedOldest': False}}
            session.connected = True
            session.changed()
        def read(mode, **kw):
            if mode in ('recent', 'watch'):
                kw['adaptive'] = True
            return self.bridge.timeline_read(session.id, 'sync', sync_mode=mode, **kw)
        with patch.object(self.bridge, 'session', return_value=session), patch.object(self.bridge, '_refresh_async'), \
                patch.object(self.bridge.store, 'history', return_value=saved) as source:
            initial = read('recent')
            known = {r['key']: r['version'] for r in initial['index']}
            older = read('older', before=initial['before'])
            self.assertEqual(older['rows'][-1]['text'], 'answer-63')
            self.assertEqual(source.call_count, 1)
            self.assertTrue(read('recent', ifVersion=initial['version'])['notModified'])
            with session.condition:
                session.state['turns'][-1]['items'][-1]['text'] += ' more'
                session.changed()
            update = read('recent', known=known)
            self.assertEqual([r['text'] for r in update['rows']], ['answer-64 more'])
            self.assertEqual(update['before'], initial['before'])
            self.assertEqual(update['deleted'], [])
            self.assertTrue(read('watch', ifVersion=update['sourceVersion'])['notModified'])
            self.assertLess(len(session.sync_timeline.rows), 1800)
            previous = older['turns'][-1]['processes'][0]
            self.assertEqual(len(read('process', key=previous['key'], limit=5)['rows']), 5)
            self.assertEqual(read('body', key=older['rows'][-1]['detailCursor'])['text'], 'answer-63')
            self.assertTrue(read('recent', ifVersion=update['version'])['notModified'])
            prefetch = read('recent', turnLimit=2)
            self.assertEqual(len(prefetch['turns']), 2)
            self.assertTrue(read('watch', ifVersion=prefetch['sourceVersion'])['notModified'])
            self.assertEqual(source.call_count, 1)

    def test_complete_saved_turn_with_unmatched_native_tool_does_not_scan_unrelated_turns(self):
        from bridge.app.service import LiveSession
        session = LiveSession(test_bridge.THREAD)
        session.connected = True
        session.state = {'id': session.id, 'turns': [{'turnId': 'active', 'status': 'inProgress',
                         'itemsPagination': {'hasLoadedOldest': False}, 'items': [
                             {'id': 'desktop', 'type': 'commandExecution', 'command': 'active'}]}]}
        saved = {'id': session.id, 'turnsPagination': {'hasLoadedOldest': False},
                 'turns': [{'turnId': 'active', 'items': [
                     {'id': 'other', 'type': 'commandExecution', 'command': 'old'}]}]}
        with patch.object(self.bridge, 'session', return_value=session), patch.object(
                self.bridge.store, 'history', return_value=saved) as history:
            self.bridge.timeline_read(session.id, 'sync', sync_mode='recent')
        self.assertEqual(history.call_count, 1)

    def test_live_approval_and_removal_do_not_wait_for_a_blocked_history_reader(self):
        from bridge.app.service import LiveSession
        session = LiveSession(test_bridge.THREAD)
        session.connected = True
        session.state = {'id': session.id, 'turns': raw_example()[-1:], 'turnsPagination': {'hasLoadedOldest': False},
                         'requests': [{'id': 'ask', 'method': 'item/commandExecution/requestApproval',
                                       'params': {'command': 'echo ok', 'cwd': '/workspace'}}]}
        def read():
            return self.bridge.timeline_read(session.id, 'sync', sync_mode='recent')['meta']['requests']
        with patch.object(self.bridge, 'session', return_value=session), patch.object(self.bridge.store, 'history',
                side_effect=AssertionError('owner requests cannot depend on history')):
            from concurrent.futures import ThreadPoolExecutor
            with ThreadPoolExecutor(1) as executor, session.sync_history_lock:
                self.assertEqual(executor.submit(read).result(1)[0]['id'], 'ask')
                with session.condition:
                    session.state['requests'] = []
                    session.changed()
                self.assertEqual(executor.submit(read).result(1), [])

    def test_published_saved_head_does_not_queue_behind_older_reads_or_hide_an_append(self):
        from bridge.app.service import LiveSession
        from concurrent.futures import ThreadPoolExecutor
        session = LiveSession(test_bridge.THREAD)
        values = {'id': session.id, 'turns': raw_example()[-2:]}
        latest = copy.deepcopy(values)
        latest['turns'][-1]['items'][-1]['text'] = 'updated'
        def read():
            return self.bridge.timeline_read(session.id, 'sync', sync_mode='recent', adaptive=True)
        with patch.object(self.bridge, 'session', return_value=session), patch.object(
                self.bridge.store, 'history_revision', return_value=[1]) as revision, patch.object(
                self.bridge.store, 'history', side_effect=[values, latest]), ThreadPoolExecutor(1) as pool:
            first = read()
            with session.sync_history_lock:
                self.assertEqual(pool.submit(read).result(1)['version'], first['version'])
                revision.return_value = [2]
                fresh = pool.submit(read)
            self.assertEqual(fresh.result(1)['rows'][-1]['text'], 'updated')

    def test_saved_codex_sync_has_large_pages_and_existing_owner_is_passive(self):
        read = lambda mode, **options: self.bridge.timeline_read(test_bridge.THREAD, 'sync', sync_mode=mode, **options)
        with patch.object(self.bridge, '_attach') as attach, patch.object(self.bridge.store, 'history',
                return_value={'id': test_bridge.THREAD, 'cwd': '/workspace', 'turns': raw_example()}):
            recent = read('recent')
            earlier = read('older', before=recent['before'], limit=100)
            self.assertEqual(sum(sync.primary(row) for row in recent['rows']), 20)
            self.assertEqual(sum(sync.primary(row) for row in earlier['rows']), 100)
            self.assertFalse(recent['meta']['connected'])
            self.assertEqual(read('older', before=recent['before'], limit=100, ifVersion=earlier['version'])['rows'], [])
            attach.assert_not_called()

    def test_native_index_reaches_question_beyond_twelve_windows_and_reuses_completed_pages(self):
        import sqlite3
        from contextlib import closing

        thread = test_bridge.THREAD
        total = 1601
        rollout = self.root / 'sessions/fixture.jsonl'
        rollout.write_text(json.dumps({'type': 'event_msg', 'payload': {'type': 'token_count', 'info': {
            'last_token_usage': {'total_tokens': 425}, 'model_context_window': 2000}}}) + '\n')
        with closing(sqlite3.connect(self.root / 'thread_history_1.sqlite')) as db, db:
            db.executescript("""
                CREATE TABLE thread_items(thread_id,turn_id,rollout_ordinal,item_json);
                CREATE TABLE thread_turns(thread_id,turn_id,status,error_json,started_at,first_user_item_id);
                CREATE TABLE thread_history_projection_state(thread_id,next_rollout_byte_offset);
            """)
            db.execute('INSERT INTO thread_history_projection_state VALUES(?,?)', (thread, rollout.stat().st_size))
            db.execute('INSERT INTO thread_turns VALUES(?,?,?,?,?,?)', (thread, 't', 'completed', None, 1, 'q'))
            items = [{'id': 'q', 'type': 'userMessage', 'content': [{'type': 'text', 'text': 'original'}]},
                     *({'id': str(i), 'type': 'commandExecution', 'command': str(i)} for i in range(total)),
                     {'id': 'a', 'type': 'agentMessage', 'text': 'answer'}]
            db.executemany('INSERT INTO thread_items VALUES(?,?,?,?)',
                           ((thread, 't', i, json.dumps(item)) for i, item in enumerate(items)))
        read = lambda mode, **kw: self.bridge.timeline_read(thread, 'sync', sync_mode=mode, **kw)
        recent = read('recent')
        self.assertEqual([r['text'] for r in recent['rows'] if sync.primary(r)], ['original', 'answer'])
        self.assertEqual(recent['meta']['contextUsage'], {'usedTokens': 425, 'contextWindow': 2000, 'cached': True})
        group = recent['turns'][0]['processes'][0]['key']
        orders = []
        page = {}
        with patch.object(self.bridge.store, 'history', side_effect=AssertionError('unnecessary source reread')):
            while not orders or page.get('next'):
                page = read('process', key=group, limit=100, **({'after': page['next']} if orders else {}))
                orders.extend(row['order'] for row in page['rows'])
        self.assertEqual(orders, list(range(total)))

    def test_partial_owner_turn_joins_saved_prefix_without_restoring_an_obsolete_answer(self):
        from bridge.app.service import LiveSession

        thread = test_bridge.THREAD
        session = LiveSession(thread)
        tool = {'id': 'tool', 'type': 'commandExecution', 'command': 'visible boundary'}
        saved = {'id': thread, 'turns': [{'turnId': 't', 'status': 'completed', 'items': [
            {'type': 'userMessage', 'id': 'q', 'content': [{'type': 'text', 'text': 'original'}]},
            tool, {'type': 'agentMessage', 'id': 'old', 'text': 'superseded'}]}]}
        native = {'turnId': 't', 'status': 'inProgress', 'itemsPagination': {'hasLoadedOldest': False},
                  'items': [tool, {'type': 'agentMessage', 'id': 'live', 'text': 'current'}]}
        with session.condition:
            session.state = {'id': thread, 'turns': [native]}
            session.connected = True
            session.changed()
        with patch.object(self.bridge, 'session', return_value=session), \
                patch.object(self.bridge.store, 'history', return_value=saved):
            data = self.bridge.timeline_read(thread, 'sync', sync_mode='recent')
        self.assertEqual([r['text'] for r in data['rows'] if sync.primary(r)], ['original', 'current'])
        self.assertEqual([r['id'] for r in native['items']], ['tool', 'live'])
        self.assertEqual(data['turns'][0]['status'], 'inProgress')

    def test_watch_updates_from_saved_revision_without_resending_upstream_bodies(self):
        read = lambda mode, **options: self.bridge.timeline_read(test_bridge.THREAD, 'sync', sync_mode=mode, **options)
        saved = {'id': test_bridge.THREAD, 'turns': raw_example()}
        with patch.object(self.bridge, '_refresh_async') as attach, patch.object(self.bridge.store, 'history', return_value=saved) as history, \
                patch.object(self.bridge.store, 'history_revision', return_value=[1, 2, 3]) as revision:
            recent = read('recent')
            history.assert_called_once()
            self.assertTrue(read('watch', ifVersion=recent['sourceVersion'])['notModified'])
            revision.return_value = [1, 2, 4]
            self.assertFalse(read('watch', ifVersion=recent['sourceVersion'])['notModified'])
            history.assert_called_once()
            read('recent')
            self.assertEqual(history.call_count, 2)
            self.assertEqual(attach.call_count, 2)


class HttpSyncAuthorizationTests(unittest.TestCase):
    setUpClass = classmethod(test_bridge.HttpTests.setUpClass.__func__)
    setUp = test_bridge.HttpTests.setUp
    tearDown = test_bridge.HttpTests.tearDown
    request = test_bridge.HttpTests.request
    login = test_bridge.HttpTests.login

    def test_process_tail_capability_and_session_tip_require_an_authenticated_login(self):
        public = self.request('GET', '/api/auth')[2]
        self.assertNotIn('processTipTail', public)
        self.assertNotIn('processTip', public)
        path = f'/api/sessions/{test_bridge.THREAD}/sync?adaptive=1&tip=process-{"a"*24}:{"b"*24}:0'
        service = self.server.bridge.timeline_read = Mock()
        self.assertEqual(self.request('GET', path)[0], 401)
        service.assert_not_called()
        authorized = self.request('GET', '/api/auth', headers=self.login())[2]
        self.assertEqual((authorized['processTip'], authorized['processTipTail']), (1, 1))

    def test_sync_requires_login_before_disclosing_a_version(self):
        path = f'/api/sessions/{test_bridge.THREAD}/sync?mode=watch&ifVersion={"0" * 24}'
        target = self.server.bridge.timeline_read = Mock(return_value={'version': 'secret'})
        self.assertEqual(self.request('GET', path)[0], 401)
        target.assert_not_called()
        response = self.request('GET', path, headers=self.login())
        self.assertEqual(response[0], 200)
        self.assertEqual(response[2], {'version': 'secret', 'waitSupported': True})
        target.assert_called_once_with(test_bridge.THREAD, 'sync', sync_mode='watch', ifVersion='0' * 24)

    def test_watch_wakes_on_source_change_and_does_not_reuse_revoked_auth(self):
        seen = threading.Event()
        condition = threading.Condition()
        marker = [0]

        def wait(previous, delay):
            with condition:
                condition.wait_for(lambda: marker[0] != previous, delay)

        def version(*args, **kwargs):
            seen.set()
            return {'version': str(marker[0]) * 24, 'notModified': marker[0] == 0}

        self.server.bridge.timeline_read = Mock(side_effect=version)
        self.server.bridge.sync_watch_source = Mock(return_value=(lambda: marker[0], wait, 2))
        path = f'/api/sessions/{test_bridge.THREAD}/sync?mode=watch&ifVersion={"0" * 24}&waitMs=4000'
        for revoked in (False, True):
            with self.subTest(revoked=revoked):
                marker[0] = 0
                seen.clear()
                headers = self.login()
                response = []
                poller = threading.Thread(target=lambda: response.append(self.request('GET', path, headers=headers)))
                poller.start()
                self.assertTrue(seen.wait(2))
                if revoked:
                    self.server.auth.logout(headers['Cookie'].split('=', 1)[1])
                start = time.monotonic()
                with condition:
                    marker[0] = 1
                    condition.notify_all()
                poller.join(2)
                self.assertFalse(poller.is_alive())
                self.assertLess(time.monotonic() - start, 1)
                self.assertEqual(response[0][0], 401 if revoked else 200)
                if revoked:
                    self.assertNotIn('version', response[0][2])
                else:
                    self.assertEqual(response[0][2], {'version': '1' * 24, 'notModified': False, 'waitSupported': True})

    def test_desktop_enabled_guard_precedes_version_only_reads(self):
        path = '/api/desktop-sessions/claude/sync?sessionId=chat&mode=watch'
        manager = self.server.desktop_sessions = Mock()
        manager.require_enabled.side_effect = ValueError('disabled')
        self.assertEqual(self.request('GET', path)[0], 401)
        manager.require_enabled.assert_not_called()
        response = self.request('GET', path, headers=self.login())
        self.assertEqual(response[0], 400)
        manager.require_enabled.assert_called_once_with('claude')
        manager.history_sync.assert_not_called()


class SyncAuthorizationTests(unittest.TestCase):
    def test_relay_only_allows_read_operations_for_supported_routes(self):
        urls = [f'/api/sessions/{test_bridge.THREAD}/sync',
                *(f'/api/desktop-sessions/{provider}/sync?sessionId=chat' for provider in ('claude', 'deepseek', 'zcode', 'antigravity'))]
        for url in urls:
            validate('GET', url)
            with self.assertRaises(PermissionError):
                validate('POST', url)
        with self.assertRaises(PermissionError):
            validate('GET', '/api/desktop-sessions/unknown/sync')

    def test_unchanged_watch_holds_a_bound_without_rebuilding_projection(self):
        marker = [1]
        initial = Mock(return_value={'version': '0' * 24, 'notModified': True})
        start = time.monotonic()
        value = sync.wait_for_watch(initial, 80, (lambda: marker[0], lambda old, seconds: time.sleep(seconds), .01))
        self.assertGreaterEqual(time.monotonic() - start, .075)
        self.assertLess(time.monotonic() - start, 1)
        self.assertEqual(initial.call_count, 1)
        self.assertEqual(value, {'version': '0' * 24, 'notModified': True, 'waitSupported': True})

    def test_watch_wait_parameter_is_bounded_and_watch_only(self):
        self.assertEqual(sync.parse_query({'mode': ['watch'], 'waitMs': ['8000']}),
                         ('watch', {'waitMs': 8000}))
        for query in ({'mode': ['watch'], 'waitMs': ['8001']}, {'mode': ['recent'], 'waitMs': ['1']},
                      {'mode': ['watch'], 'waitMs': ['-1']}):
            with self.subTest(query=query), self.assertRaises(ValueError):
                sync.parse_query(query)

    def test_parse_page_limits_and_reject_excessive_conditional_indexes(self):
        key, version = '0' * 24 + '-0', '1' * 24
        self.assertEqual(sync.parse_query({'known': [key + ':' + version], 'omitTurn': ['turna']}),
                         ('recent', {'known': {key: version}, 'omitTurn': frozenset({'turna'})}))
        for query in ({'limit': ['101']}, {'known': [key + ':' + version] * 101}, {'mode': ['process']},
                      {'omitTurn': ['turn'] * 101}, {'mode': ['recent', 'watch']}):
            with self.subTest(query=query), self.assertRaises(ValueError):
                sync.parse_query(query)


if __name__ == '__main__':
    unittest.main()
