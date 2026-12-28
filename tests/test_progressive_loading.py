"""Recent history reuse must stay independent of passive owner attachment."""
import unittest
from unittest.mock import patch

import test_bridge
from bridge.features.sessions.tool_images import timeline_turns
from test_bridge import THREAD


class ProgressiveLoadingTests(unittest.TestCase):
    setUp = test_bridge.IntegrationTests.setUp
    tearDown = test_bridge.IntegrationTests.tearDown

    def test_unchanged_pages_reuse_projection_and_patch_invalidates_it(self):
        # This measures unchanged projection reuse, not asynchronous label repair.
        self.fixture.state['turns'] = [{'turnId': 'turn', 'status': 'completed', 'model': 'fixture-model', 'items': [
            {'id': str(i), 'type': 'agentMessage', 'text': 'row ' + str(i), 'timestamp': 1700000000 + i} for i in range(10000)]}]
        session = self.bridge.session(THREAD)
        # A background metadata read may legitimately invalidate the projection.
        # Keep state unchanged while asserting reuse; the patch below still runs.
        with session.condition:
            self.assertTrue(session.condition.wait_for(lambda: session.connected and session.revision == 1, timeout=5))
            first = self.bridge.timeline_read(THREAD)
            self.assertEqual(len(first['rows']), 20)
            self.assertEqual(len(session.timeline.rows), 40)
            with patch.object(session, '_snapshot', wraps=session._snapshot) as normalize:
                again = self.bridge.timeline_read(THREAD)
                normalize.assert_not_called()
                older = self.bridge.timeline_read(THREAD, before=first['before'], limit=100)
                self.assertEqual(again['rows'], first['rows'])
                self.assertEqual(len(older['rows']), 100)
                # A newly requested window is normalized lazily; old bodies were
                # deliberately not converted during the initial read.
                normalize.assert_called_once_with(timeline_turns, item_limit=140, process_bodies=True, sync_history=False)
        self.fixture.publish({'type': 'patches', 'baseRevision': 1, 'revision': 2,
                              'patches': [{'op': 'replace', 'path': ['turns', 0, 'items', 9999, 'text'], 'value': 'updated'}]})
        with session.condition:
            self.assertTrue(session.condition.wait_for(lambda: session.revision == 2, timeout=3))
        changed = self.bridge.timeline_read(THREAD, 'changes', after=first['sequence'],
                                           epoch=first['epoch'], start=older['before'])
        self.assertEqual([row['text'] for row in changed['rows']], ['updated'])
        self.assertEqual(len(session.state['turns'][0]['items']), 10000)
        self.assertEqual([r['method'] for r in self.fixture.requests], ['initialize'])


if __name__ == '__main__':
    unittest.main()
