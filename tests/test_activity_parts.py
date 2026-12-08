import unittest

from bridge.features.sessions.model import normalize_state
from bridge.features.sessions.timeline import Timeline


class ActivityPartsTests(unittest.TestCase):
    def test_native_command_boundaries_survive_lazy_and_paged_bodies(self):
        command = 'printf "你好 🧭"\n' + 'long command ' * 2000
        output = 'result\n\n🧭\n' * 4000
        for include_body in (True, False):
            with self.subTest(process_bodies=include_body):
                view = normalize_state({'turns': [{'id': 'turn', 'items': [
                    {'id': 'command', 'type': 'commandExecution', 'command': command,
                     'aggregatedOutput': output, 'status': 'completed'}]}]}, process_bodies=include_body)
                timeline = Timeline()
                timeline.update({**view, 'sequence': 1})
                row = timeline.rows[0]
                self.assertEqual(row['activityInputLength'], len(command))
                self.assertEqual(row['activityOutputOffset'], len(command) + 2)
                text, offset = '', 0
                while True:
                    detail = timeline.detail(timeline.cursor(row['key']), offset=offset, version=row['version'])
                    self.assertEqual(detail['activityOutputOffset'], len(command) + 2)
                    text += detail['text']
                    if detail['next'] is None:
                        break
                    offset = detail['next']
                self.assertEqual(text[:row['activityInputLength']], command)
                self.assertEqual(text[row['activityOutputOffset']:], output)

    def test_equal_combined_text_with_different_boundaries_changes_version(self):
        timeline = Timeline()
        def update(text, output, sequence):
            timeline.update({'sequence': sequence, 'turns': [{'id': 'turn', 'messages': [
                {'id': 'command', 'kind': 'commandExecution', 'role': 'activity', 'text': text, 'output': output}]}]})
            return timeline.rows[0]['version']
        first = update('a', 'b\n\nc', 1)
        self.assertNotEqual(first, update('a\n\nb', 'c', 2))
