"""Real HTTP and target-side upload transactions, without native owner activation."""
import base64
import hashlib
import json
import contextlib
import io
import os
from pathlib import Path
import tempfile
import unittest
import uuid
import threading
from types import SimpleNamespace
from unittest.mock import patch
from urllib.parse import urlencode

import test_bridge as support
from bridge.features.workspace.workspace import Workspace, operate
from bridge.features.workspace.preferences import transfer_settings
from bridge.app.service import Bridge
from bridge.clients.codex.remote import RemoteStore
from bridge.features.endpoints.wsl import WslEntry

CHUNK = 1024 * 1024
OWNER = 'a' * 64


def advance(digest, data):
    return hashlib.sha256(bytes.fromhex(digest) + hashlib.sha256(data).digest()).hexdigest()


class ChunkTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=support.ROOT / '.tmp')
        self.root = Path(self.temp.name)
        self.work = Workspace(self.root)
        self.identifier = str(uuid.uuid4())

    def tearDown(self):
        self.temp.cleanup()

    def call(self, action, data=b'', **changes):
        params = dict(path='target', encoded=base64.b64encode(data).decode(),
                      upload_id=self.identifier, action=action, offset=0, total=3,
                      digest=hashlib.sha256(data).hexdigest(), owner=OWNER, limit=60 * CHUNK)
        params.update(changes)
        return operate(str(self.root), 'upload', params)

    def test_only_explicit_complete_publishes_and_retry_never_overwrites(self):
        self.call('start')
        self.call('append', b'abc')
        self.assertFalse((self.root / 'target').exists())
        self.assertEqual(self.work.listing(hidden=True)['entries'], [])
        self.assertEqual(self.call('append', b'abc')['offset'], 3)
        with self.assertRaises(ValueError): self.call('append', b'xyz')
        digest = advance('0' * 64, b'abc')
        result = self.call('finish', offset=3, digest=digest)
        self.assertEqual(result['sha256'], hashlib.sha256(b'abc').hexdigest())
        self.assertEqual((self.root / 'target').read_bytes(), b'abc')
        self.identifier = str(uuid.uuid4())
        self.call('start'); self.call('append', b'abc')
        self.assertTrue(self.call('finish', offset=3, digest=digest)['existing'])
        self.identifier = str(uuid.uuid4())
        self.call('start'); self.call('append', b'xyz')
        with self.assertRaises(ValueError): self.call('finish', offset=3, digest=advance('0' * 64, b'xyz'))
        self.call('cancel')
        self.assertEqual((self.root / 'target').read_bytes(), b'abc')
        self.assertEqual(list(self.root.glob('.bridge-upload-*')), [])

    def test_cancel_disconnect_bad_hash_and_lowered_setting_never_publish(self):
        self.call('start')
        with self.assertRaises(ValueError): self.call('append', b'abc', digest='f' * 64)
        with self.assertRaises(ValueError): self.call('finish', offset=0, digest='0' * 64)
        with self.assertRaises(ValueError): self.call('append', b'abc', limit=2)
        self.assertFalse((self.root / 'target').exists())
        self.call('cancel', limit=1)
        self.assertEqual(list(self.root.iterdir()), [])
        self.identifier = str(uuid.uuid4())
        self.call('start', total=CHUNK + 3)
        self.call('append', b'x' * CHUNK, total=CHUNK + 3)
        self.assertFalse((self.root / 'target').exists())
        self.assertEqual(Workspace(self.root).listing(hidden=True)['entries'], [])
        self.call('cancel', total=CHUNK + 3, limit=1)
        self.assertEqual(list(self.root.iterdir()), [])

    def test_path_based_finish_compares_change_times_through_open_handles(self):
        # Windows Python can report creation time from lstat, but change time
        # from fstat. Keep the real upload/hash checks on the path-based branch.
        original_directory, original_lstat = Workspace.directory, Path.lstat

        @contextlib.contextmanager
        def path_directory(workspace, parts):
            with original_directory(workspace, parts) as (directory, _):
                yield directory, None

        def different_path_clock(path):
            info = original_lstat(path)
            if path.name != 'data':
                return info
            values = {name: getattr(info, name) for name in dir(info) if name.startswith('st_')}
            return SimpleNamespace(**{**values, 'st_ctime_ns': info.st_ctime_ns - 100000000})

        with patch.object(Workspace, 'directory', path_directory), patch.object(Path, 'lstat', different_path_clock):
            self.call('start'); self.call('append', b'abc')
            result = self.call('finish', offset=3, digest=advance('0' * 64, b'abc'))
        self.assertEqual(result['sha256'], hashlib.sha256(b'abc').hexdigest())
        self.assertEqual((self.root / 'target').read_bytes(), b'abc')

    def test_path_based_finish_rejects_content_changed_after_hashing(self):
        original_directory, original_open = Workspace.directory, Workspace.open_file

        @contextlib.contextmanager
        def path_directory(workspace, parts):
            with original_directory(workspace, parts) as (directory, _):
                yield directory, None

        def change_before_reopen(directory, fd, name, flags, mode=0o600):
            if name == 'data' and flags == os.O_RDONLY:
                target = directory / name
                before = target.stat()
                target.write_bytes(b'xyz')
                os.utime(target, ns=(before.st_atime_ns, before.st_mtime_ns + 1000000000))
            return original_open(directory, fd, name, flags, mode)

        with patch.object(Workspace, 'directory', path_directory):
            self.call('start'); self.call('append', b'abc')
            with patch.object(Workspace, 'open_file', staticmethod(change_before_reopen)):
                with self.assertRaisesRegex(ValueError, '完整性校验失败'):
                    self.call('finish', offset=3, digest=advance('0' * 64, b'abc'))
        self.assertFalse((self.root / 'target').exists())

    def test_stage_owner_parent_replacement_and_symlinks_are_rejected(self):
        self.call('start')
        with self.assertRaises(PermissionError): self.call('append', b'abc', owner='b' * 64)
        stage = self.root / ('.bridge-upload-' + self.identifier)
        original = self.root / 'original'; stage.rename(original)
        stage.symlink_to(original, target_is_directory=True)
        with self.assertRaises((PermissionError, ValueError)): self.call('append', b'abc')
        stage.unlink(); original.rename(stage)
        nested = self.root / 'nested'; nested.mkdir()
        stage.rename(nested / stage.name)
        with self.assertRaises(PermissionError): self.call('append', b'abc', path='nested/target')
        self.assertFalse((nested / 'target').exists())

    def test_untrusted_stage_permissions_and_oversize_chunks_are_rejected(self):
        self.call('start')
        if os.name != 'nt':
            stage = self.root / ('.bridge-upload-' + self.identifier)
            stage.chmod(0o777)
            with self.assertRaises(PermissionError): self.call('append', b'abc')
            stage.chmod(0o700)
        with self.assertRaises(ValueError): self.call('append', b'x' * (CHUNK + 1), total=2 * CHUNK)
        self.call('cancel')
        for path in ('../outside', '.git/config'):
            with self.assertRaises((ValueError, PermissionError)): self.call('start', path=path)

    def test_stage_hardlinks_cannot_redirect_append_into_an_existing_file(self):
        self.call('start')
        stage = self.root / ('.bridge-upload-' + self.identifier)
        victim = self.root / 'original'; victim.write_bytes(b'abc')
        victim.chmod(0o600)
        (stage / 'data').unlink(); os.link(victim, stage / 'data')
        with self.assertRaises(PermissionError): self.call('append', b'abc')
        self.assertEqual(victim.read_bytes(), b'abc')

    def test_ssh_and_wsl_execute_the_same_self_contained_transaction_at_the_target(self):
        def execute(source):
            output = io.StringIO()
            with contextlib.redirect_stdout(output): exec(compile(source, '<isolated-target>', 'exec'), {})
            return json.loads(output.getvalue())
        for kind in ('ssh', 'wsl'):
            target = self.root / kind; target.mkdir()
            store = RemoteStore('fixture'); store.get = lambda _: {'cwd': str(target)}
            if kind == 'ssh':
                bridge = SimpleNamespace(local=False, store=store)
                operation = lambda params: Bridge.workspace(bridge, support.THREAD, 'upload', params)
                transport = patch('bridge.app.service.ssh_read', side_effect=lambda alias, source, timeout: execute(source))
            else:
                bridge = SimpleNamespace(store=store, row={'distribution': 'fixture'}, write_lock=threading.RLock(),
                                         _require_open=lambda: None, read=lambda distro, source, timeout: execute(source))
                operation = lambda params: WslEntry.workspace(bridge, support.THREAD, 'upload', params)
                transport = contextlib.nullcontext()
            identifier = str(uuid.uuid4())
            params = dict(path='target', encoded='', limit=60 * CHUNK, upload_id=identifier, action='start',
                          offset=0, total=3, owner=OWNER, digest='0' * 64)
            with transport:
                operation(params)
                operation({**params, 'action': 'append', 'encoded': 'YWJj', 'digest': hashlib.sha256(b'abc').hexdigest()})
                self.assertFalse((target / 'target').exists())
                result = operation({**params, 'action': 'finish', 'offset': 3, 'digest': advance('0' * 64, b'abc')})
                self.assertEqual(result['sha256'], hashlib.sha256(b'abc').hexdigest())
            self.assertEqual((target / 'target').read_bytes(), b'abc')


class ChunkHttpTests(unittest.TestCase):
    setUpClass = classmethod(support.HttpTests.setUpClass.__func__)
    request = support.HttpTests.request
    login = support.HttpTests.login

    def setUp(self):
        support.HttpTests.setUp(self)
        self.temp = tempfile.TemporaryDirectory(dir=support.ROOT / '.tmp')
        self.root = Path(self.temp.name)
        self.server.bridge.workspace = lambda thread, action, params: operate(str(self.root), action, params)
        self.path = '/api/sessions/' + support.THREAD + '/workspace'

    def tearDown(self):
        support.HttpTests.tearDown(self)
        self.temp.cleanup()

    def raw(self, path, data, headers):
        import http.client
        connection = http.client.HTTPConnection('127.0.0.1', self.port, timeout=10)
        try:
            try: connection.request('POST', path, body=data, headers={'Origin': self.origin, **headers})
            except BrokenPipeError: pass  # A header-level rejection can arrive before the body is sent.
            response = connection.getresponse()
            return response.status, json.loads(response.read())
        finally: connection.close()

    def send(self, auth, identifier, action, data=b'', **extra):
        declared = extra.pop('declared_length', None)
        if declared is not None: auth = {**auth, 'Content-Length': str(declared)}
        query = dict(path='large.bin', uploadId=identifier, uploadAction=action, total=30 * CHUNK,
                     offset=0, digest=hashlib.sha256(data).hexdigest())
        query.update(extra)
        return self.raw(self.path + '/upload?' + urlencode(query), data, auth)

    def test_real_http_setting_60_upload_30_mib_hash_and_fresh_lower_limit(self):
        self.server.transfer_directory = self.root / 'policy'
        auth = self.login()
        self.assertEqual(self.request('POST', '/api/file-transfer', {'clickDownloadMiB': 60}, auth)[0], 200)
        identifier = str(uuid.uuid4())
        self.assertEqual(self.send(auth, identifier, 'start')[0], 200)
        block = bytes(range(256)) * 4096
        chain, expected = '0' * 64, hashlib.sha256()
        for index in range(30):
            status, result = self.send(auth, identifier, 'append', block, offset=index * CHUNK)
            self.assertEqual(status, 200, result)
            chain = advance(chain, block); expected.update(block)
        self.assertFalse((self.root / 'large.bin').exists())
        status, result = self.send(auth, identifier, 'finish', offset=30 * CHUNK, digest=chain)
        self.assertEqual(status, 200, result)
        self.assertEqual(result['sha256'], expected.hexdigest())
        with (self.root / 'large.bin').open('rb') as stream:
            actual = hashlib.sha256()
            for block in iter(lambda: stream.read(CHUNK), b''): actual.update(block)
            self.assertEqual(actual.hexdigest(), expected.hexdigest())
        identifier = str(uuid.uuid4())
        self.assertEqual(self.send(auth, identifier, 'start')[0], 200)
        for index in range(30):
            self.assertEqual(self.send(auth, identifier, 'append', block, offset=index * CHUNK)[0], 200)
        status, retry = self.send(auth, identifier, 'finish', offset=30 * CHUNK, digest=chain)
        self.assertEqual(status, 200, retry); self.assertTrue(retry['existing'])
        identifier = str(uuid.uuid4())
        self.assertEqual(self.send(auth, identifier, 'start')[0], 200)
        self.assertEqual(self.request('POST', '/api/file-transfer', {'clickDownloadMiB': 10}, auth)[0], 200)
        self.assertEqual(self.send(auth, identifier, 'append', block)[0], 400)
        self.assertEqual(self.send(auth, identifier, 'finish', offset=30 * CHUNK, digest=chain)[0], 400)
        self.assertEqual(self.send(auth, identifier, 'cancel')[0], 200)
        self.assertEqual(self.send(auth, str(uuid.uuid4()), 'start')[0], 400)

    def test_each_chunk_keeps_csrf_owner_and_body_bounds(self):
        self.server.transfer_directory = self.root / 'policy'
        transfer_settings(self.server.transfer_directory, {'clickDownloadMiB': 60})
        first, second = self.login(), self.login()
        identifier = str(uuid.uuid4())
        self.assertEqual(self.send(first, identifier, 'start')[0], 200)
        self.assertEqual(self.send({'Cookie': first['Cookie']}, identifier, 'append', b'a')[0], 403)
        self.assertEqual(self.send(second, identifier, 'append', b'a' * CHUNK)[0], 403)
        self.assertEqual(self.send(first, identifier, 'append', declared_length=CHUNK + 1)[0], 400)
        self.assertEqual(self.send(first, identifier, 'cancel')[0], 200)
        self.assertFalse((self.root / 'large.bin').exists())

    def test_changed_client_binding_cannot_continue_an_old_upload(self):
        self.server.transfer_directory = self.root / 'policy'
        transfer_settings(self.server.transfer_directory, {'clickDownloadMiB': 60})
        auth, identifier = self.login(), str(uuid.uuid4())
        self.server.bridge.epoch = 1
        self.assertEqual(self.send(auth, identifier, 'start')[0], 200)
        self.server.bridge.epoch = 2
        self.assertEqual(self.send(auth, identifier, 'append', b'a' * CHUNK)[0], 403)
        self.assertFalse((self.root / 'large.bin').exists())

    def test_real_disconnected_partial_http_body_never_reaches_the_destination(self):
        import http.client
        import socket
        self.server.transfer_directory = self.root / 'policy'
        transfer_settings(self.server.transfer_directory, {'clickDownloadMiB': 60})
        auth, identifier = self.login(), str(uuid.uuid4())
        self.assertEqual(self.send(auth, identifier, 'start')[0], 200)
        query = urlencode(dict(path='large.bin', uploadId=identifier, uploadAction='append',
                               total=30 * CHUNK, offset=0, digest=hashlib.sha256(b'x' * CHUNK).hexdigest()))
        connection = http.client.HTTPConnection('127.0.0.1', self.port, timeout=5)
        try:
            connection.putrequest('POST', self.path + '/upload?' + query)
            for key, value in {'Origin': self.origin, 'Content-Length': str(CHUNK), **auth}.items():
                connection.putheader(key, value)
            connection.endheaders(); connection.send(b'x' * 32768)
            connection.sock.shutdown(socket.SHUT_WR)
            response = connection.getresponse()
            self.assertEqual(response.status, 400); response.read()
        finally: connection.close()
        self.assertFalse((self.root / 'large.bin').exists())
        self.assertEqual((self.root / ('.bridge-upload-' + identifier) / 'data').stat().st_size, 0)
        self.assertEqual(self.send(auth, identifier, 'cancel')[0], 200)
        self.assertEqual(list(self.root.glob('.bridge-upload-*')), [])
