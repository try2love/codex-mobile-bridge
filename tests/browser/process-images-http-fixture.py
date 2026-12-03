"""Process images from synthetic saved history, through the production gateway."""
import argparse
import base64
import importlib.util
import json
from pathlib import Path

spec = importlib.util.spec_from_file_location(
    'transfer_fixture', Path(__file__).with_name('session-transfer-http-fixture.py'))
fixture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture)
make_history = fixture.make_history
PNG = 'iVBORw0KGgoAAAANSUhEUgAAAHgAAABICAIAAACyfKYoAAAAuklEQVR4nO3QQQ3CUBQAwfqpCwyhCwEY4tKkd+6YaNif10lWwGa2z/nVH9ryg5sEGvSsQIOeFWjQswK9APT+fK/Z8XqsGWjQoEGDBg0aNGjQoEHnoKBBgwYNGnRdDgoaNGjQoEHX5aCgQYMGDRp0XQ4KGjRo0KBB1+WgoEGDBg0adF0OCho0aNCgQdfloKBBgwYNGnRdDgoaNGjQoEHX5aCgQYMGDfo20Low0KBnBRr0rECDnhVo0LP6AfyDXiydCbqfAAAAAElFTkSuQmCC'


def image_history(home, steps):
    make_history(home, steps)
    native, uploaded = home / 'native-preview.png', home / 'user-upload.png'
    for image in (native, uploaded):
        image.write_bytes(base64.b64decode(PNG))
    rollout = home / 'sessions' / 'rollout.jsonl'
    records = [json.loads(line) for line in rollout.read_text().splitlines()]
    for record in records:
        payload = record.get('payload', {})
        if payload.get('role') == 'user' and payload.get('content', [{}])[0].get('text') == 'Question 89':
            payload['content'].append({'type': 'localImage', 'path': str(uploaded)})
    position = next(index for index, record in enumerate(records)
                    if record.get('payload', {}).get('role') == 'assistant'
                    and record['payload'].get('content', [{}])[0].get('text') == 'Answer 89')
    records[position:position] = [
        {'type': 'event_msg', 'payload': {'type': 'item_completed', 'thread_id': fixture.SESSION,
            'turn_id': 'turn-89', 'item': {'id': 'native-preview', 'type': 'ImageView', 'path': native.as_uri()}}},
        {'type': 'response_item', 'payload': {'type': 'function_call', 'name': 'fixture_screenshot',
            'call_id': 'tool-preview', 'arguments': '{}'}},
        {'type': 'response_item', 'payload': {'type': 'function_call_output', 'call_id': 'tool-preview',
            'output': {'content': [{'type': 'image', 'mimeType': 'image/png', 'data': PNG}]}}},
    ]
    rollout.write_text(''.join(json.dumps(record) + '\n' for record in records), encoding='utf-8')
    fixture.add_watch_source(home)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--legacy', action='store_true')
    args = parser.parse_args()
    fixture.make_history = image_history
    fixture.serve('codex', args.legacy, 1, False)
