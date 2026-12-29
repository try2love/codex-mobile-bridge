import unittest
from unittest.mock import patch

from bridge.features.sessions.recent import RecentWindows
from bridge.features.sessions.sync import parse_query


class RecentWindowTests(unittest.TestCase):
    def test_warm_retention_has_no_content_and_cannot_cross_a_login_or_scope(self):
        pool = RecentWindows()
        with patch('bridge.features.sessions.recent.time.monotonic', return_value=1) as now:
            for index in range(4):
                page = {'index': [{'key': 'id', 'version': 'v', 'turnStatus': 'active' if index == 0 else 'completed'}],
                        'rows': [{'text': 'private'}], 'session': {'requests': ['private']}}
                pool.remember(('login', 'desktop', index), page, 'frame')
            self.assertNotIn('private', str(pool.views))
            self.assertEqual(len(pool.views), 3)
            scope = ('login', 'desktop', 0)
            self.assertEqual(pool.restore(scope, 'frame', {}), {'id': 'v'})
            self.assertIsNone(pool.restore(('login', 'desktop', 1), 'frame', {}))
            self.assertIsNone(pool.restore(('login', 'cli', 0), 'frame', {}))
            self.assertIsNone(pool.restore(('other', 'desktop', 0), 'frame', {}))
            self.assertIsNone(pool.restore(scope, 'stale', {}))
            self.assertIsNone(pool.restore(scope, 'frame', {'id': 'stale'}))
            now.return_value += 300
            self.assertIsNone(pool.restore(scope, 'frame', {}))

    def test_resume_is_strictly_for_explicit_foreground_recent_reads(self):
        params = dict(follow=['f' * 24], frame=['0' * 24], resume=['1'])
        self.assertTrue(parse_query(params)[1]['resume'])
        for invalid in (dict(params, mode=['older']), dict(params, indexOnly=['1']),
                        dict(params, frame=['wrong']), dict(params, resume=['0']), {'resume': ['1']}):
            with self.assertRaises(ValueError):
                parse_query(invalid)


class ReplyFrameTests(unittest.TestCase):
    def test_structural_edits_large_events_and_changed_control_are_never_spliced(self):
        from bridge.features.sessions import sync
        from bridge.features.sessions.recent import ReplyFrame
        from test_session_sync import IncrementalBodyTests
        live = IncrementalBodyTests.live
        previous = sync.read(live('text'), 'recent')
        initial = sync.pack_recent(previous, None, {})
        base = ReplyFrame.capture(previous, 'stream.1', initial['frame'], {})
        def edit(text='text!'):
            return sync.read(live(text), 'recent', known=base.known, prefix=base.prefixes)
        self.assertEqual(base.change(edit(), 'stream.2')[1]['edit']['text'], '!')
        for key, value in (('requests', [{'id': 'approval'}]), ('draftAccountIdentity', 'changed'),
                           ('access', {'canApprove': True}), ('status', 'idle'), ('notificationRead', {'revision': 2})):
            page = edit()
            page['meta'][key] = value
            self.assertIsNone(base.change(page, 'stream.2'), key)
        for key, value in (('files', [{'path': 'file'}]), ('version', None), ('sourceVersion', None)):
            self.assertIsNone(base.change(dict(edit(), **{key: value}), 'stream.2'), key)
        page = edit()
        page['turns'][0]['status'] = 'completed'
        self.assertIsNone(base.change(page, 'stream.2'))
        self.assertIsNone(base.change(edit('text' + '🙂' * 1000), 'stream.2'))
