"""Synthetic P-256 client for isolated gateway tests."""
import base64
import secrets

from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec, utils


def encoded(raw):
    return base64.urlsafe_b64encode(raw).decode('ascii').rstrip('=')


class DeviceSigner:
    def __init__(self):
        self.key = ec.generate_private_key(ec.SECP256R1())
        self.public = encoded(self.key.public_key().public_bytes(
            serialization.Encoding.X962, serialization.PublicFormat.UncompressedPoint))

    def sign(self, server, origin, method, path, *, clock=None):
        nonce = secrets.token_urlsafe(16)
        stamp = str(clock if clock is not None else server.proofs.now())
        data = '\n'.join(('cmb-device-v1', server.instance_id, origin, method, path, stamp, nonce))
        r, s = utils.decode_dss_signature(self.key.sign(data.encode(), ec.ECDSA(hashes.SHA256())))
        return '.'.join(('v1', self.public, stamp, nonce, encoded(r.to_bytes(32, 'big') + s.to_bytes(32, 'big'))))
