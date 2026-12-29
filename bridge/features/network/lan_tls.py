"""Private per-gateway trust anchor. Never install it in a system trust store."""
import base64
import hashlib
import hmac
import ipaddress
import re
import ssl
import tempfile
import threading
import time
from datetime import datetime, timedelta, timezone
from pathlib import Path

from bridge.features.auth.auth import replace_session_file, session_file_lock
from .discovery import route_digests


def _key_bytes(key):
    from cryptography.hazmat.primitives import serialization as encoding
    return key.private_bytes(encoding.Encoding.PEM, encoding.PrivateFormat.PKCS8, encoding.NoEncryption())


def _name(value):
    from cryptography import x509
    return x509.Name([x509.NameAttribute(x509.NameOID.COMMON_NAME, value)])


def _issue(subject, key, issuer, issuer_key, days):
    from cryptography import x509
    now = datetime.now(timezone.utc)
    return (x509.CertificateBuilder().subject_name(subject).issuer_name(issuer)
            .public_key(key.public_key()).serial_number(x509.random_serial_number())
            .not_valid_before(now - timedelta(days=1)).not_valid_after(now + timedelta(days=days))
            .add_extension(x509.SubjectKeyIdentifier.from_public_key(key.public_key()), False)
            .add_extension(x509.AuthorityKeyIdentifier.from_issuer_public_key(issuer_key.public_key()), False))


def _load_identity(path):
    from cryptography import x509
    from cryptography.hazmat.primitives import hashes, serialization
    from cryptography.hazmat.primitives.asymmetric import ec
    if path and path.exists():
        raw = path.read_bytes()
        return serialization.load_pem_private_key(raw, None), x509.load_pem_x509_certificate(raw)
    key = ec.generate_private_key(ec.SECP256R1())
    name = _name('Mobile Bridge LAN ' + format(x509.random_serial_number(), 'x'))
    root = (_issue(name, key, name, key, 7300)
            .add_extension(x509.BasicConstraints(ca=True, path_length=0), True)
            .add_extension(x509.KeyUsage(False, False, False, False, False, True, True, None, None), True)
            .sign(key, hashes.SHA256()))
    if path:
        replace_session_file(path, _key_bytes(key) + root.public_bytes(serialization.Encoding.PEM))
    return key, root


class LanIdentity:
    def __init__(self, directory):
        self.directory = Path(directory) if directory else None
        self.lock = threading.Lock()
        self.signer = None

    def listener(self, address):
        try:
            with self.lock:
                if self.signer is None:
                    if self.directory:
                        path = self.directory / 'lan-identity.pem'
                        with session_file_lock(path):
                            self.signer, self.root = _load_identity(path)
                    else:
                        self.signer, self.root = _load_identity(None)
                return self._context(address)
        except (ValueError, ImportError) as exc:
            raise OSError('无法启用局域网 HTTPS，请检查加密组件和网关证书') from exc

    def _context(self, address):
        from cryptography import x509
        from cryptography.hazmat.primitives import hashes, serialization
        from cryptography.hazmat.primitives.asymmetric import ec
        self.certificate = self.root.public_bytes(serialization.Encoding.DER)
        key = ec.generate_private_key(ec.SECP256R1())
        cert = (_issue(_name(address), key, self.root.subject, self.signer, 365)
                .add_extension(x509.BasicConstraints(ca=False, path_length=None), True)
                .add_extension(x509.SubjectAlternativeName([x509.IPAddress(ipaddress.ip_address(address))]), False)
                .add_extension(x509.ExtendedKeyUsage([x509.ExtendedKeyUsageOID.SERVER_AUTH]), False)
                .sign(self.signer, hashes.SHA256()))
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.minimum_version = ssl.TLSVersion.TLSv1_2
        with tempfile.TemporaryDirectory(dir=self.directory) as work:
            chain = Path(work) / 'listener.pem'
            replace_session_file(chain, _key_bytes(key) + cert.public_bytes(serialization.Encoding.PEM))
            context.load_cert_chain(str(chain))
        return context

    def bootstrap(self, pairing, origin, identifier, challenge):
        """Only public material crosses HTTP. A fresh MAC covers the precise
        HTTPS origin and root. No cookie, password or grant is sent on this hop.
        """
        if not all(re.fullmatch('[a-f0-9]{64}', v) for v in (identifier, challenge)):
            raise ValueError('无效的证书请求')
        def matches(candidate):
            return candidate and hmac.compare_digest(hashlib.sha256(candidate.encode()).hexdigest(), identifier)
        with pairing.lock:
            secret = next((g['digest'].hex() for g in pairing.grants.values()
                           if not g['used'] and g['origin'] == origin and g['expires'] > time.time()
                           and matches(g['digest'].hex())), None)
        if not secret:
            auth = pairing.auth
            with auth.lock:
                for key, session in auth.sessions.items():
                    if not auth.valid(session) or not session.get('trustedDevice'):
                        continue
                    secret = next((v for v in (key, *route_digests(session, origin)) if matches(v)), None)
                    if secret:
                        break
        if not secret:
            raise PermissionError('请在电脑上刷新配对码')
        digest = hashlib.sha256(self.certificate).hexdigest()
        message = '\n'.join(('cmb-lan-v1', origin, challenge, digest))
        return {'certificate': base64.b64encode(self.certificate).decode(),
                'proof': hmac.new(secret.encode(), message.encode(), hashlib.sha256).hexdigest()}


def local_probe(directory):
    """Verify the live listener using only this profile's trust anchor."""
    from cryptography import x509
    from cryptography.hazmat.primitives.serialization import Encoding
    certificate = x509.load_pem_x509_certificate((Path(directory) / 'lan-identity.pem').read_bytes())
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    context.load_verify_locations(cadata=certificate.public_bytes(Encoding.PEM).decode('ascii'))
    return context
