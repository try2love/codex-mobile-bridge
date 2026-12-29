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
