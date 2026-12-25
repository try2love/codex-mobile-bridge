"""WebSocket framing for the gateway's fixed upgrade routes."""
import base64
import hashlib
import hmac
import struct

GUID = '258EAFA5-E914-47DA-95CA-C5AB0DC85B11'


def _read(stream, size):
    data = bytearray()
    while len(data) < size:
        part = stream.read(size - len(data))
        if not part:
            raise EOFError()
        data.extend(part)
    return bytes(data)


def read_frame(stream, max_frame=32768):
    head = _read(stream, 2)
    opcode = head[0] & 15
    if head[0] & 0x70 or not head[0] & 0x80 or not head[1] & 0x80:
        raise ValueError('Invalid WebSocket frame')
    size = head[1] & 127
    if size == 126:
        size = struct.unpack('!H', _read(stream, 2))[0]
        if size < 126:
            raise ValueError('Nonminimal WebSocket length')
    elif size == 127:
        size = struct.unpack('!Q', _read(stream, 8))[0]
        if size < 65536:
            raise ValueError('Nonminimal WebSocket length')
    if size > max_frame or opcode not in (1, 8, 9, 10) or (opcode >= 8 and size > 125):
        raise ValueError('Unsupported WebSocket frame')
    mask = _read(stream, 4)
    return opcode, bytes(byte ^ mask[index % 4] for index, byte in enumerate(_read(stream, size)))


def accept_key(headers, protocol, csrf):
    key = headers.get('Sec-WebSocket-Key', '')
    protocols = [item.strip() for item in headers.get('Sec-WebSocket-Protocol', '').split(',')]
    if (headers.get('Upgrade', '').lower() != 'websocket' or
            'upgrade' not in [item.strip().lower() for item in headers.get('Connection', '').split(',')] or
            headers.get('Sec-WebSocket-Version') != '13' or
            len(headers.get_all('Sec-WebSocket-Key', [])) != 1 or
            len(headers.get_all('Sec-WebSocket-Protocol', [])) != 1 or
            (len(protocols) != 2 and not (len(protocols) == 3 and protocols[2].startswith('cmbproof.v1.'))) or
            protocols[0] != protocol or
            not hmac.compare_digest(protocols[1].encode(), csrf.encode()) or
            headers.get('Content-Length') is not None or headers.get('Transfer-Encoding') is not None):
        raise PermissionError('WebSocket validation failed')
    try:
        if len(key) != 24 or len(base64.b64decode(key, validate=True)) != 16:
            raise ValueError()
    except ValueError:
        raise PermissionError('WebSocket validation failed') from None
    return base64.b64encode(hashlib.sha1((key + GUID).encode('ascii')).digest()).decode('ascii')


def upgrade(handler, accept, protocol):
    handler.close_connection = True
    handler.send_response(101, 'Switching Protocols')
    handler.send_header('Upgrade', 'websocket')
    handler.send_header('Connection', 'Upgrade')
    handler.send_header('Sec-WebSocket-Accept', accept)
    handler.send_header('Sec-WebSocket-Protocol', protocol)
    handler.end_headers()


def frame(opcode, payload):
    size = len(payload)
    if size > 1048576:
        raise ValueError('WebSocket output too large')
    length = (bytes((size,)) if size < 126 else
              b'\x7e' + struct.pack('!H', size) if size <= 65535 else
              b'\x7f' + struct.pack('!Q', size))
    return bytes((0x80 | opcode,)) + length + payload
