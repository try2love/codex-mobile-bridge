"""One-use request proofs shared by a gateway's TLS listeners and HTTPS tunnels."""
import base64
import re
import threading
import time
from collections import OrderedDict


PROOF = re.compile(r'v1\.([A-Za-z0-9_-]{87})\.([0-9]{10})\.([A-Za-z0-9_-]{22})\.([A-Za-z0-9_-]{86})')
LOOPBACK = ('127.0.0.1', '::1')


def _decode(value):
    raw = base64.urlsafe_b64decode(value + '==')
    if base64.urlsafe_b64encode(raw).rstrip(b'=') != value.encode():
        raise ValueError('Invalid device proof')
    return raw


def proof_header(headers):
    values = headers.get_all('X-CMB-Device', [])
    if headers.get('Upgrade', '').lower() == 'websocket':
        protocols = [part.strip() for part in headers.get('Sec-WebSocket-Protocol', '').split(',')]
        if len(protocols) == 3 and protocols[2].startswith('cmbproof.'):
            values.append(protocols[2][9:])
    return values[0] if len(values) == 1 else ''


class DeviceProofs:
    """The process epoch invalidates all outstanding proofs after a restart.

    TLS authenticates the server and protects the body. The signature binds
    possession of the device key to one request at one exact origin.
    """
    WINDOW = 60
    CAPACITY = 65536

    def __init__(self, instance):
        self.instance = instance
        self.lock = threading.Lock()
        self.seen = OrderedDict()
        self.started = time.time() - time.monotonic()

    def now(self):
        return int(self.started + time.monotonic())

    def challenge(self):
        return {'version': 1, 'instance': self.instance, 'clock': self.now()}

    def verify(self, value, origin, method, path, expected=None):
        match = PROOF.fullmatch(value)
        if not match:
            return None
        public, stamp, nonce, raw = match.groups()
        if (expected and public != expected) or abs(self.now() - int(stamp)) > self.WINDOW:
            return None
        message = '\n'.join(('cmb-device-v1', self.instance, origin, method, path, stamp, nonce))
        try:
            from cryptography.exceptions import InvalidSignature
            from cryptography.hazmat.primitives import hashes
            from cryptography.hazmat.primitives.asymmetric import ec, utils
        except ImportError:
            raise PermissionError('网关需要安装加密组件才能启用远程连接') from None
        try:
            point = _decode(public)
            if point[0] != 4:
                return None
            key = ec.EllipticCurvePublicKey.from_encoded_point(ec.SECP256R1(), point)
            signature = _decode(raw)
            der = utils.encode_dss_signature(int.from_bytes(signature[:32], 'big'), int.from_bytes(signature[32:], 'big'))
            key.verify(der, message.encode('ascii'), ec.ECDSA(hashes.SHA256()))
        except (InvalidSignature, ValueError):
            return None
        with self.lock:
            now = self.now()
            while self.seen and next(iter(self.seen.values())) < now:
                self.seen.popitem(last=False)
            identity = (public, nonce)
            if (abs(now - int(stamp)) > self.WINDOW or identity in self.seen
                    or len(self.seen) >= self.CAPACITY):
                return None
            self.seen[identity] = now + 2 * self.WINDOW
        return public
