"""Incremental history JSON and private, seekable long text for all session sources."""
import codecs
import hashlib
import json
import re
import tempfile
import threading
from bisect import bisect_right


_STRING = re.compile(rb'["\\\x00-\x1f]')
_ESCAPED = re.compile(rb'(?:\\(?:u[0-9A-Fa-f]{4}|["\\/bfnrt])|[\x20-\x21\x23-\x5b\x5d-\x7e]+'
                      rb'|[\xc2-\xdf][\x80-\xbf]|[\xe0-\xef][\x80-\xbf]{2}|[\xf0-\xf4][\x80-\xbf]{3})+')
_NUMBER = re.compile(rb'-?(?:0|[1-9][0-9]*)(?:\.[0-9]+)?(?:[Ee][+-]?[0-9]+)?\Z')
_SPACE = b' \r\n\t'


class StoredString(str):
    """A private history leaf. The ordinary JSON representation is a preview."""

    def __new__(cls, preview, storage, offset, size, chars, digest, index):
        value = super().__new__(cls, preview)
        value.storage = storage
        value.offset = offset
        value.size = size
        value.chars = chars
        value.digest = digest
        value.index = index
        return value

    def __deepcopy__(self, memo):
        return self

    def __copy__(self):
        return self

    def read(self, limit):
        if self.size > limit:
            return None
        return self.slice(0, self.chars)

    def slice(self, start, end):
        result = []
        character, pos = self.index[bisect_right(self.index, (start, self.size)) - 1]
        decoder = codecs.getincrementaldecoder('utf-8')('surrogatepass')
        while pos < self.size and character < end:
            with self.storage.lock:
                self.storage.file.seek(self.offset + pos)
                raw = self.storage.file.read(min(64 * 1024, self.size - pos))
            pos += len(raw)
            data = decoder.decode(raw, final=pos == self.size)
            if character + len(data) > start:
                result.append(data[max(0, start - character):end - character])
            character += len(data)
        return ''.join(result)


class _Storage:
    def __init__(self):
        self.lock = threading.Lock()
        self.file = tempfile.TemporaryFile()
        self.end = 0

    def __del__(self):
        if hasattr(self, 'file'):
            self.file.close()


class JsonReader:
    """Decode one history object while spooling large presentation strings."""

    def __init__(self, sock, length=None, chunk=64 * 1024):
        self.sock, self.remaining, self.chunk = sock, length, chunk
        self.buffer, self.pos = b'', 0
        self.storage = None

    def history_leaf(self, path):
        # Never replace routing, file paths, identities or permission evidence
        # by a preview. Large text and binary leaves are for display only.
        if path and path[-1] in ('url', 'imageUrl', 'image_url'):
            return 'data-url'
        return bool(path) and path[-1] in {
            'text', 'content', 'output', 'input', 'stdout', 'stderr', 'result', 'body',
            'thinking', 'reasoning', 'summary', 'data', 'message', 'response',
            'old_string', 'new_string', 'arguments', 'description', 'code', 'value',
            'toolOutput', 'tool_output', 'reasoning_content', 'originalFile', 'payload', 'inputText', 'last_agent_message',
        }

    def child_path(self, path, key):
        return path + (key,)

    def object_value(self, path, value):
        return value

    def peek(self):
        if self.pos == len(self.buffer) and self.remaining != 0:
            limit = self.chunk if self.remaining is None else min(self.remaining, self.chunk)
            self.buffer = self.sock.recv(limit)
            if self.remaining is not None:
                if not self.buffer:
                    raise EOFError()
                self.remaining -= len(self.buffer)
            elif not self.buffer:
                self.remaining = 0
            self.pos = 0
        return self.buffer[self.pos:self.pos + 1]

    def take(self):
        byte = self.peek()
        self.pos += bool(byte)
        return byte

    def space(self):
        byte = self.peek()
        while byte and byte in _SPACE:
            self.pos += 1
            byte = self.peek()
        return byte

    def string(self, retain=False):
        parts = []
        offset, size, chars = None, 0, 0
        digest = None
        index = [(0, 0)]
        decoder = codecs.getincrementaldecoder('utf-8')()
        high_surrogate = None

        def consume(text):
            nonlocal offset, size, chars, digest
            if not text:
                return
            previous_chars = chars
            chars += len(text)
            if offset is None:
                parts.append(text)
                if not retain or chars <= 4096:
                    return
                if retain == 'data-url' and not ''.join(part[:5] for part in parts[:5]).startswith('data:'):
                    return
                if self.storage is None:
                    self.storage = _Storage()
                offset = self.storage.end
                digest = hashlib.sha256()
                text = ''.join(parts)
                parts[:] = [text[:1024]]
            if size - index[-1][1] >= 64 * 1024:
                index.append((previous_chars, size))
            chunk = text.encode('utf-8', errors='surrogatepass')
            with self.storage.lock:
                self.storage.file.seek(offset + size)
                self.storage.file.write(chunk)
                self.storage.end = offset + size + len(chunk)
            size += len(chunk)
            digest.update(chunk)

        def flush_high():
            nonlocal high_surrogate
            if high_surrogate is not None:
                consume(chr(high_surrogate))
                high_surrogate = None

        while self.peek():
            match = _STRING.search(self.buffer, self.pos)
            end = match.start() if match else len(self.buffer)
            if end != self.pos:
                flush_high()
                consume(decoder.decode(self.buffer[self.pos:end]))
            self.pos = end
            if not match:
                continue
            consume(decoder.decode(b'', final=True))
            # Batch ASCII-escaped Unicode and line breaks. Keep a possible
            # split surrogate pair for the incremental boundary path below.
            if match[0] == b'\\' and high_surrogate is None:
                group = _ESCAPED.match(self.buffer, self.pos)
                if group and group.end() - self.pos >= 128:
                    end = group.end()
                    if re.search(rb'\\u[dD][89aAbB][0-9a-fA-F]{2}\Z', self.buffer[end - 6:end]):
                        # Only an unescaped backslash starts a Unicode escape.
                        back = end - 6
                        while back > self.pos and self.buffer[back-1] == 92:
                            back -= 1
                        if (end - back) % 2 == 0:
                            end -= 6
                    consume(json.loads(b'"' + self.buffer[self.pos:end] + b'"'))
                    self.pos = end
                    continue
            marker = self.take()
            if marker == b'"':
                flush_high()
                if offset is None:
                    return ''.join(parts)
                return StoredString(parts[0], self.storage, offset, size, chars, digest.hexdigest(), index)
            if marker != b'\\':
                raise ValueError('Unescaped JSON control character')
            escape = self.take()
            if escape == b'u':
                digits = b''.join(self.take() for _ in range(4))
                if len(digits) != 4 or any(c not in b'0123456789abcdefABCDEF' for c in digits):
                    raise ValueError('Invalid JSON Unicode escape')
                code = int(digits, 16)
                if high_surrogate is not None and 0xdc00 <= code <= 0xdfff:
                    consume(chr(0x10000 + ((high_surrogate - 0xd800) << 10) + code - 0xdc00))
                    high_surrogate = None
                else:
                    flush_high()
                    if 0xd800 <= code <= 0xdbff:
                        high_surrogate = code
                    else:
                        consume(chr(code))
            elif escape and escape in b'"\\/bfnrt':
                flush_high()
                consume(json.loads(b'"' + marker + escape + b'"'))
            else:
                raise ValueError('Invalid JSON escape')
        raise ValueError('Unterminated JSON string')

    def retain_decoded(self, value, path=()):
        """Apply history-leaf storage to an already bounded decoded record."""
        if isinstance(value, dict):
            return {key: self.retain_decoded(part, (*path, key)) for key, part in value.items()}
        if isinstance(value, list):
            return [self.retain_decoded(part, (*path, index)) for index, part in enumerate(value)]
        if not isinstance(value, str) or len(value) <= 4096:
            return value
        retain = self.history_leaf(path)
        if not retain or retain == 'data-url' and not value.startswith('data:'):
            return value
        if self.storage is None:
            self.storage = _Storage()
        raw = value.encode('utf-8', errors='surrogatepass')
        with self.storage.lock:
            offset = self.storage.end
            self.storage.file.seek(offset)
            self.storage.file.write(raw)
            self.storage.end += len(raw)
        return StoredString(value[:1024], self.storage, offset, len(raw), len(value),
                            hashlib.sha256(raw).hexdigest(), [(0, 0)])

    def value(self, path=(), depth=0):
        if depth > 128:
            raise ValueError('JSON nesting exceeds decoder budget')
        marker = self.space()
        if marker == b'"':
            self.take()
            return self.string(self.history_leaf(path))
        if marker in (b'{', b'['):
            obj = marker == b'{'
            result = {} if obj else []
            self.take()
            close = b'}' if obj else b']'
            if self.space() == close:
                self.take()
                return result
            while True:
                if obj:
                    if self.space() != b'"':
                        raise ValueError('Expected a JSON property')
                    self.take()
                    key = self.string()
                    if self.space() != b':':
                        raise ValueError('Expected a JSON colon')
                    self.take()
                    result[key] = self.value(self.child_path(path, key), depth + 1)
                else:
                    result.append(self.value(path + (len(result),), depth + 1))
                self.space()
                separator = self.take()
                if separator == close:
                    return self.object_value(path, result) if obj else result
                if separator != b',':
                    raise ValueError('Expected a JSON separator')
        atom = bytearray()
        while marker and marker not in b',]}' + _SPACE and len(atom) <= 128:
            atom.extend(self.take())
            marker = self.peek()
        if atom not in (b'true', b'false', b'null') and not _NUMBER.fullmatch(atom):
            raise ValueError('Invalid JSON scalar')
        return json.loads(atom)

    def read(self, *, allow_eof=False):
        if allow_eof and not self.peek():
            return None
        message = self.value()
        if not isinstance(message, dict) or self.space():
            raise ValueError('Invalid JSON frame')
        return message


class JsonLine:
    """Expose exactly one JSONL record to the incremental reader."""

    def __init__(self, stream):
        self.stream = stream
        self.finished = False

    def recv(self, size):
        if self.finished:
            return b''
        data = self.stream.readline(size)
        self.finished = not data or data.endswith(b'\n')
        return data


class JsonStream:
    """Adapt a binary file or an HTTP body to the reader's bounded recv."""

    def __init__(self, stream):
        self.recv = stream.read


def read_record(stream, size, *, storage=None):
    """Read one indexed object, avoiding a line-sized buffer for long records."""
    if size > 128 * 1024:
        try:
            reader = JsonReader(JsonStream(stream), size)
            reader.storage = storage
            return reader.read()
        except EOFError as exc:
            raise ValueError('历史读取期间发生变化') from exc
    raw = stream.read(size)
    if len(raw) != size:
        raise ValueError('历史读取期间发生变化')
    return json.loads(raw)


def json_records(stream, *, include_invalid=False):
    """Yield offsets and objects. Indexed readers may need physical line numbers."""
    while True:
        offset = stream.tell()
        line = stream.readline(128 * 1024)
        if not line:
            return
        source = None
        try:
            if line.endswith(b'\n') or len(line) < 128 * 1024:
                record = json.loads(line)
            else:
                stream.seek(offset)
                source = JsonLine(stream)
                record = JsonReader(source).read()
        except ValueError:
            # An invalid line must not change the offset of the next row.
            while source and source.recv(64 * 1024):
                pass
            record = None
        if isinstance(record, dict):
            yield offset, record
        elif include_invalid:
            yield offset, None


def reverse_records(stream, end, budget):
    """Bound each scan by complete rows. Always stream at least the last row."""
    position = boundary = end
    storage = None
    floor = max(0, end - budget)
    while position:
        size = min(position, 64 * 1024)
        position -= size
        stream.seek(position)
        block = stream.read(size)
        if len(block) != size:
            raise ValueError('历史读取期间发生变化')
        stop = size - (1 if position + size == end else 0)
        while True:
            split = block.rfind(b'\n', 0, stop)
            if split == -1 and position:
                break
            start = position + split + 1
            if boundary < end and start < floor:
                return
            stream.seek(start)
            try:
                if boundary - start > 128 * 1024 and storage is None:
                    storage = _Storage()
                value = read_record(stream, boundary - start, storage=storage)
            except ValueError:
                value = None
            yield start, value
            boundary = start
            if start <= floor:
                return
            stop = split
        if position <= floor and boundary < end:
            return


def has_stored_text(value):
    if isinstance(value, StoredString):
        return True
    if isinstance(value, dict):
        return any(has_stored_text(part) for part in value.values())
    if isinstance(value, (list, tuple)):
        return any(has_stored_text(part) for part in value)
    return False


def iter_wire_json(value):
    """Serialize native frames without creating a frame-sized bytes object."""
    if isinstance(value, str):
        yield b'"'
        size = text_length(value)
        for offset in range(0, size, 64 * 1024):
            end = min(size, offset + 64 * 1024)
            part = value.slice(offset, end) if isinstance(value, StoredString) else value[offset:end]
            yield json.dumps(part, ensure_ascii=False)[1:-1].encode(errors='backslashreplace')
        yield b'"'
    elif isinstance(value, dict):
        yield b'{'
        for index, (key, part) in enumerate(value.items()):
            if index:
                yield b','
            yield from iter_wire_json(key)
            yield b':'
            yield from iter_wire_json(part)
        yield b'}'
    elif isinstance(value, (list, tuple)):
        yield b'['
        for index, part in enumerate(value):
            if index:
                yield b','
            yield from iter_wire_json(part)
        yield b']'
    else:
        yield json.dumps(value).encode()


def write_history_frames(value, send, frame_size):
    """Keep short replies compatible. NUL is never a complete JSON packet."""
    size = min(frame_size, 128 * 1024)
    if size < 1:
        raise ValueError('Invalid history frame size')
    pending = bytearray()
    multipart = False
    for chunk in iter_wire_json(value):
        pending.extend(chunk)
        while len(pending) >= size:
            if not multipart:
                send(b'\0')
                multipart = True
            send(bytes(pending[:size]))
            del pending[:size]
    if pending:
        send(bytes(pending))
    if multipart:
        send(b'\0')


def read_history_frames(receive):
    """Decode verified read replies only. Requests still use one bounded frame."""
    first = receive()
    if first != b'\0':
        return json.loads(first)

    class Frames:
        pending = b''
        done = False

        def recv(self, limit):
            if not self.pending and not self.done:
                part = receive()
                if not part:
                    raise EOFError('Incomplete history reply')
                if part == b'\0':
                    self.done = True
                else:
                    self.pending = part
            data, self.pending = self.pending[:limit], self.pending[limit:]
            return data

    return JsonReader(Frames()).read()


def json_body(value):
    """Keep exact projected JSON bodies retrievable by the bounded detail API."""
    if not has_stored_text(value):
        return json.dumps(value, ensure_ascii=False, indent=2)
    return _store_text(chunk.decode('utf-8') for chunk in iter_wire_json(value))


def as_text(value):
    return value if isinstance(value, str) else str(value)


def text_length(value):
    return value.chars if isinstance(value, StoredString) else len(value)


def keep_text(value):
    """Release large decoded SQLite/API leaves once they enter the history cache."""
    if not isinstance(value, str) or isinstance(value, StoredString) or len(value) <= 128 * 1024:
        return value
    return _store_text(value[start:start+64*1024] for start in range(0, len(value), 64*1024))


def join_text(parts, separator='\n'):
    """Join native text blocks without collapsing stored leaves into previews."""
    if len(parts) == 1:
        return parts[0]
    if not any(isinstance(part, StoredString) for part in parts):
        return separator.join(parts)

    def chunks():
        for index, part in enumerate(parts):
            if index:
                yield separator
            stored = isinstance(part, StoredString)
            size = text_length(part)
            for offset in range(0, size, 64 * 1024):
                end = min(size, offset + 64 * 1024)
                yield part.slice(offset, end) if stored else part[offset:end]

    return _store_text(chunks())


def _store_text(chunks):
    storage = _Storage()
    index, preview = [(0, 0)], ''
    digest = hashlib.sha256()
    chars = size = 0
    for text in chunks:
        chunk = text.encode('utf-8', errors='surrogatepass')
        if len(preview) < 1024:
            preview += text[:1024 - len(preview)]
        if size - index[-1][1] >= 64 * 1024:
            index.append((chars, size))
        storage.file.write(chunk)
        digest.update(chunk)
        chars += len(text)
        size += len(chunk)
    storage.end = size
    return StoredString(preview, storage, 0, size, chars, digest.hexdigest(), index)
