"""One very long native record must not become a transcript boundary."""
import io
import json
import unittest

from bridge.features.sessions.stream_json import (
    JsonReader, JsonStream, StoredString, iter_wire_json, json_records, reverse_records,
)


class StreamingHistoryTests(unittest.TestCase):
    def test_wire_roundtrip_includes_escaped_surrogates_and_unescaped_utf8(self):
        body = ('中😀\n"\\udaf1\n' * 14000) + '尾'
        for ascii_only in (True, False):
            raw = json.dumps({'text': body, 'id': 'a' * 15000}, ensure_ascii=ascii_only).encode()
            for size in (991, 65536):
                with self.subTest(ascii=ascii_only, chunk=size):
                    value = JsonReader(JsonStream(io.BytesIO(raw)), len(raw), size).read()
                    text = value['text']
                    self.assertIsInstance(text, StoredString)
                    self.assertEqual(text.chars, len(body))
                    self.assertEqual(text.slice(64800, 69000), body[64800:69000])
                    self.assertEqual(text.slice(len(body)-1, len(body)), '尾')
                    self.assertEqual(value['id'], 'a' * 15000)
                    self.assertEqual(json.loads(b''.join(iter_wire_json(value))), json.loads(raw))

    def test_large_hidden_and_invalid_lines_advance_to_the_next_complete_record(self):
        class Bounded(io.BytesIO):
            def read(self, size=-1):
                assert 0 <= size <= 128 * 1024
                return super().read(size)

        for ending in (b'', b'\n', b'\r\n'):
            rows = [b'{"id":"old"}\n', b'{"bad":!' + b'x' * 160000 + b'\n',
                    b'{"payload":"' + b'x' * 330000 + b'"}\r\n',
                    b'{"text":"' + b'z' * 160000 + b'END"}' + ending]
            stream = Bounded(b''.join(rows))
            offsets = [sum(map(len, rows[:i])) for i in range(len(rows))]
            self.assertEqual([at for at, _ in json_records(stream)], [offsets[0], *offsets[2:]])
            cursor = sum(map(len, rows))
            pages = []
            while cursor:
                page = list(reverse_records(stream, cursor, 4096))
                self.assertTrue(page)
                self.assertLess(page[-1][0], cursor)
                cursor = page[-1][0]
                pages += page
            self.assertEqual([at for at, _ in pages], offsets[::-1])
            self.assertEqual(pages[0][1]['text'].slice(160000, 160003), 'END')
            self.assertIsNone(pages[2][1])
            self.assertEqual(pages[-1][1]['id'], 'old')
