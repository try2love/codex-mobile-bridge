import copy
import http.client
import json
import os
import re
import socket
import sqlite3
import struct
import tempfile
import threading
import time
import unittest
import uuid
from contextlib import closing
from pathlib import Path, PureWindowsPath
from unittest.mock import patch

from device_signer import DeviceSigner
from bridge.features.auth.auth import Auth, password_record
from bridge.features.workspace.files import artifact_paths
from bridge.api.httpd import GatewayServer
from bridge.api.assets import asset_bytes, served_asset_bytes
from bridge.clients.codex.ipc import DesktopIPC, IPCError
from bridge.features.sessions.model import apply_patches, normalize_state, normalize_request
from bridge.app.service import Bridge, LiveSession, SubmissionRejected, validate_form
from bridge.clients.codex.catalog import Catalog

ROOT = Path(__file__).resolve().parents[1]
(ROOT / ".tmp").mkdir(exist_ok=True)
THREAD = str(uuid.uuid4())


def state():
    return {"id": THREAD, "title": "Desktop test", "modelProvider": "custom-api", "latestModel": "same-model", "cwd": "/workspace",
            "threadRuntimeStatus": {"type": "idle"}, "turns": [], "requests": []}


class DesktopFixture:
    def __init__(self, root):
        self.root = root
        (root / "ipc").mkdir()
        # macOS limits Unix socket paths; test data is still under project .tmp.
        if os.name == 'nt':
            from pipe_fixture import PipeListener
            self.path = r'\\.\pipe\codex-mobile-test-' + uuid.uuid4().hex
            self.listener = PipeListener(self.path)
        else:
            self.path = str((root / 'ipc/ipc.sock').relative_to(ROOT))
            self.listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            self.listener.bind(self.path)
            self.listener.listen()
            self.listener.settimeout(.2)
        self.state = state()
        self.revision = 1
        self.host = "local"
        self.requests = []
        self.client = None
        self.write_lock = threading.Lock()
        self.closed = threading.Event()
        self.worker = threading.Thread(target=self.serve, daemon=True)
        self.loaded = True
        self.worker.start()

    def send(self, message):
        data = json.dumps(message).encode()
        with self.write_lock:
            self.client.sendall(struct.pack('<I', len(data)) + data)

    def publish(self, change):
        self.send({"type": "broadcast", "sourceClientId": "owner", "method": "thread-stream-state-changed", "version": 11,
                   "params": {"hostId": self.host, "conversationId": THREAD, "change": change}})

    def snapshot(self):
        self.publish({"type": "snapshot", "revision": self.revision, "conversationState": self.state})

    def serve(self):
        while not self.closed.is_set():
            try:
                client, _ = self.listener.accept()
            except socket.timeout:
                continue
            except OSError:
                return
            self.client = client
            try:
                while not self.closed.is_set():
                    length = struct.unpack('<I', DesktopIPC._exact(client, 4))[0]
                    message = json.loads(DesktopIPC._exact(client, length))
                    method = message.get('method')
                    if message.get('type') == 'broadcast':
                        if method == 'thread-stream-following-changed' and message['params']['following'] and self.loaded:
                            self.snapshot()
                        continue
                    self.requests.append(message)
                    if method == 'thread-follower-update-thread-settings':
                        settings = message['params']['threadSettings']
                        if 'model' in settings: self.state['latestModel'] = settings['model']
                        if 'effort' in settings: self.state['latestReasoningEffort'] = settings['effort']
                        self.state['latestThreadSettings'] = {**self.state.get('latestThreadSettings', {}), **settings}
                        self.revision += 1
                        self.snapshot()
                    result = {"applied": True} if method == 'thread-follower-update-thread-settings' else {"clientId": "gateway"} if method == 'initialize' else {"ok": True}
                    self.send({"type": "response", "requestId": message['requestId'], "method": method,
                               "resultType": "success", "handledByClientId": "gateway" if method == 'initialize' else "owner", "result": result})
            except (OSError, EOFError):
                pass
            finally:
                client.close()

    def close(self):
        self.closed.set()
        self.listener.close()
        if self.client:
            try:
                self.client.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
        self.worker.join(timeout=2)


class IntegrationTests(unittest.TestCase):
    def setUp(self):
        # Reconnection may navigate even in approval tests; never invoke the
        # runner's registered codex:// handler from an isolated IPC fixture.
        navigation = patch('bridge.app.service.open_in_desktop')
        self.opened_desktop = navigation.start()
        self.addCleanup(navigation.stop)
        self.temp = tempfile.TemporaryDirectory(dir=str(ROOT / '.tmp'), prefix='t')
        self.root = Path(self.temp.name)
        # Path must fit macOS's 104-byte Unix socket limit; bind via relative path.
        self.original_path = self.root
        self.fixture = DesktopFixture(self.root)
        rollout = self.root / 'sessions/fixture.jsonl'
        rollout.parent.mkdir(parents=True)
        rollout.write_text('')
        db = sqlite3.connect(str(self.root / 'state_5.sqlite'))
        db.execute('CREATE TABLE threads(id TEXT PRIMARY KEY, title TEXT, cwd TEXT, updated_at INT, archived INT, originator TEXT, source TEXT, rollout_path TEXT)')
        db.execute('INSERT INTO threads VALUES(?,?,?,?,?,?,?,?)', (THREAD, 'Desktop test', '/workspace', 1, 0, 'Codex Desktop', 'vscode', str(rollout)))
        db.commit()
        db.close()
        db.close()
        # This fixture uses desktop IPC only, never the runner's installed Codex.
        self.bridge = Bridge(self.root, self.root / 'data', ipc_path=self.fixture.path,
                             codex_bin=self.root / 'fixture-codex-not-installed')

    def tearDown(self):
        self.bridge.close()
        self.fixture.close()
        self.temp.cleanup()

    def test_fixture_reconnect_keeps_its_explicit_ipc_endpoint(self):
        self.bridge.ipc.connect()
        self.bridge.ipc.close()
        self.bridge.ipc.connect()
        self.assertEqual(self.bridge.ipc.path, self.fixture.path)
        self.assertEqual(self.bridge.ipc.original_path, self.fixture.path)
        self.assertTrue(self.bridge.view(THREAD)['connected'])

    def test_live_read_send_same_thread_and_idempotence(self):
        view = self.bridge.view(THREAD)
        self.assertTrue(view['connected'])
        self.assertEqual(view['provider'], 'custom-api')
        message_id = str(uuid.uuid4())
        self.bridge.send(THREAD, 'hello', message_id)
        self.bridge.send(THREAD, 'hello', message_id)
        calls = [r for r in self.fixture.requests if r['method'] == 'thread-follower-start-turn']
        self.assertEqual(len(calls), 1)
        call = calls[0]
        self.assertEqual(call['targetClientId'], 'owner')
        self.assertEqual(call['params']['conversationId'], THREAD)
        request = call['params']['turnStart']['request']
        self.assertEqual(request['threadId'], THREAD)
        self.assertNotIn('model', request)
        self.assertNotIn('modelProvider', request)
        self.assertTrue(call['params']['turnStart']['context']['inheritThreadSettings'])

    def test_codex_offline_delivery_uses_original_owner_and_waits_for_turn_evidence(self):
        from bridge.features.sessions.offline_delivery import DeliveryBlocked
        account = 'a' * 64
        first, second, legacy = (str(uuid.uuid4()) for _ in range(3))
        body = {'text': 'offline text'}
        self.assertTrue(self.bridge.view(THREAD)['connected'])
        with patch.object(self.bridge, '_management_identity', return_value=account):
            ready = self.bridge.offline_delivery(THREAD, first, account)
            self.assertEqual((ready['ready'], ready['status']), (True, 'notFound'))
            self.assertEqual(self.bridge.offline_delivery(THREAD, first, account, body)['status'], 'accepted')
            self.assertEqual(self.bridge.offline_delivery(THREAD, first, account, body)['duplicate'], True)
            with self.assertRaises(ValueError) as changed:
                self.bridge.offline_delivery(THREAD, first, account, {'text': 'different'})
            self.assertNotIsInstance(changed.exception, DeliveryBlocked)
            with self.assertRaises(DeliveryBlocked) as busy:
                self.bridge.offline_delivery(THREAD, second, account, body)
            self.assertEqual(busy.exception.code, 'offline_delivery_wait')
            self.bridge.submissions[THREAD + ':' + legacy] = {'text': 'historic', 'mode': 'send', 'status': 'accepted'}
            self.assertEqual(self.bridge.offline_delivery(THREAD, legacy, account)['status'], 'unknown')
            self.assertEqual(self.bridge.offline_delivery(THREAD, legacy, account, body)['status'], 'unknown')
            session = self.bridge.session(THREAD)
            with session.condition:
                session.state['turns'].append({'id': 'new-turn', 'status': 'completed', 'items': []})
            self.assertEqual(self.bridge.offline_delivery(THREAD, second, account, body)['status'], 'accepted')
        calls = [row for row in self.fixture.requests if row['method'] == 'thread-follower-start-turn']
        self.assertEqual(len(calls), 2)
        self.assertEqual([row['params']['turnStart']['request']['clientUserMessageId'] for row in calls], [first, second])
        self.assertTrue(all(row['targetClientId'] == 'owner' for row in calls))

    def test_cold_offline_delivery_discovers_running_native_owner_without_opening_chat(self):
        account, request_id = 'a' * 64, str(uuid.uuid4())
        self.assertTrue(self.bridge.view(THREAD)['connected'])
        self.bridge.close()
        self.bridge = Bridge(self.root, self.root / 'data', ipc_path=self.fixture.path,
                             codex_bin=self.root / 'fixture-codex-not-installed')
        self.assertEqual(self.bridge.live, {})
        # This fixture's legacy database intentionally has no model_provider
        # column. The provider is discovered only from the existing IPC owner.
        with patch.object(self.bridge, '_draft_account_identity',
                          side_effect=lambda value: account if value.get('provider') == 'custom-api' else ''):
            proof = self.bridge.offline_delivery(THREAD, request_id, account)
            self.assertEqual((proof['account'], proof['ready']), ('', False))
            session = self.bridge.live[THREAD]
            with session.condition:
                self.assertTrue(session.condition.wait_for(lambda: session.connected, timeout=3))
            self.assertTrue(self.bridge.offline_delivery(THREAD, request_id, account)['ready'])
            result = self.bridge.offline_delivery(THREAD, request_id, account, {'text': 'offline text'})
            self.assertEqual(result['status'], 'accepted')
        self.opened_desktop.assert_not_called()
        self.assertEqual([r['targetClientId'] for r in self.fixture.requests if r['method'] == 'thread-follower-start-turn'], ['owner'])

    def test_offline_validation_rejections_are_durable_without_dispatch(self):
        from bridge.features.sessions.offline_delivery import DeliveryBlocked
        account = 'a' * 64
        self.assertTrue(self.bridge.view(THREAD)['connected'])
        bodies = [{'text': 'missing skill', 'skills': ['removed-skill']},
                  {'text': 'missing file', 'attachments': [str(uuid.uuid4())]}]
        ids = [str(uuid.uuid4()) for _ in bodies]
        with patch.object(self.bridge, '_management_identity', return_value=account), \
             patch.object(self.bridge.catalog_reader, 'validate_skills', return_value=[]):
            for rid, body in zip(ids, bodies):
                with self.subTest(body=body):
                    with self.assertRaises(DeliveryBlocked) as rejected:
                        self.bridge.offline_delivery(THREAD, rid, account, body)
                    self.assertEqual(rejected.exception.code, 'offline_delivery_rejected')
                    proof = self.bridge.offline_delivery(THREAD, rid, account)
                    self.assertEqual((proof['status'], proof['ready']), ('rejected', False))
            self.assertFalse([r for r in self.fixture.requests if r['method'] == 'thread-follower-start-turn'])
        # A lost rejection response can be recovered after a gateway restart.
        self.bridge.close()
        self.bridge = Bridge(self.root, self.root / 'data', ipc_path=self.fixture.path,
                             codex_bin=self.root / 'fixture-codex-not-installed')
        self.assertTrue(self.bridge.view(THREAD)['connected'])
        with patch.object(self.bridge, '_management_identity', return_value=account):
            for rid, body in zip(ids, bodies):
                self.assertEqual(self.bridge.offline_delivery(THREAD, rid, account)['status'], 'rejected')
                self.assertEqual(self.bridge.offline_delivery(THREAD, rid, account, body)['status'], 'rejected')
            self.assertTrue(self.bridge.offline_delivery(THREAD, str(uuid.uuid4()), account)['ready'])
        self.assertFalse([r for r in self.fixture.requests if r['method'] == 'thread-follower-start-turn'])

    def test_offline_mode_rejection_and_dispatch_error_keep_different_receipts(self):
        from bridge.features.sessions.offline_delivery import DeliveryBlocked
        account = 'a' * 64
        self.assertTrue(self.bridge.view(THREAD)['connected'])
        denied, unknown = str(uuid.uuid4()), str(uuid.uuid4())
        with patch.object(self.bridge, '_management_identity', return_value=account):
            access = self.bridge._access('desktop', self.bridge.session(THREAD))
            with patch.object(self.bridge, '_access', return_value={**access, 'canUseModes': False}):
                with self.assertRaises(DeliveryBlocked):
                    self.bridge.offline_delivery(THREAD, denied, account, {'text': 'plan', 'workMode': 'plan'})
            self.assertEqual(self.bridge.offline_delivery(THREAD, denied, account)['status'], 'rejected')
            with patch.object(self.bridge, '_dispatch', side_effect=ValueError('result unavailable')) as dispatch:
                with self.assertRaises(ValueError):
                    self.bridge.offline_delivery(THREAD, unknown, account, {'text': 'unknown'})
                self.assertEqual(self.bridge.offline_delivery(THREAD, unknown, account)['status'], 'unknown')
                self.assertEqual(self.bridge.offline_delivery(THREAD, unknown, account, {'text': 'unknown'})['status'], 'unknown')
                dispatch.assert_called_once()

    def test_offline_rejection_cannot_overwrite_a_concurrent_accepted_receipt(self):
        from concurrent.futures import ThreadPoolExecutor
        from bridge.features.sessions.offline_delivery import DeliveryBlocked
        account, rid = 'a' * 64, str(uuid.uuid4())
        self.assertTrue(self.bridge.view(THREAD)['connected'])
        validating, release = threading.Event(), threading.Event()
        body = {'text': 'once', 'skills': ['changing-skill']}
        send = self.bridge.send
        def delayed_rejection(*args, **kwargs):
            try:
                return send(*args, **kwargs)
            except DeliveryBlocked:
                # The send operation has released its account gate. Delay the
                # caller before it can commit the negative receipt.
                validating.set()
                if not release.wait(3):
                    raise TimeoutError('test validation did not resume')
                raise
        with patch.object(self.bridge, '_management_identity', return_value=account), \
             patch.object(self.bridge.catalog_reader, 'validate_skills', side_effect=[
                 [], [{'id': 'changing-skill', 'name': 'Skill', 'path': '/fixture/SKILL.md'}]]), \
             patch.object(self.bridge, 'send', side_effect=delayed_rejection), \
             ThreadPoolExecutor(max_workers=1) as pool:
            earlier = pool.submit(self.bridge.offline_delivery, THREAD, rid, account, body)
            try:
                self.assertTrue(validating.wait(3))
                self.assertEqual(self.bridge.offline_delivery(THREAD, rid, account, body)['status'], 'accepted')
            finally:
                release.set()
            self.assertEqual(earlier.result(timeout=3)['status'], 'accepted')
            self.assertEqual(self.bridge.offline_delivery(THREAD, rid, account)['status'], 'accepted')
        self.assertEqual(len([r for r in self.fixture.requests if r['method'] == 'thread-follower-start-turn']), 1)

    def test_offline_delivery_does_not_activate_a_read_only_cli(self):
        with closing(sqlite3.connect(self.root / 'state_5.sqlite')) as db, db:
            db.execute("UPDATE threads SET originator='codex_cli_rs',source='cli' WHERE id=?", (THREAD,))
        account, request_id = 'a' * 64, str(uuid.uuid4())
        from bridge.features.sessions.offline_delivery import DeliveryBlocked
        with patch.object(self.bridge, '_management_identity', return_value=account), \
             patch.object(self.bridge, '_refresh_async') as refresh:
            self.assertFalse(self.bridge.offline_delivery(THREAD, request_id, account)['ready'])
            with self.assertRaises(DeliveryBlocked):
                self.bridge.offline_delivery(THREAD, request_id, account, {'text': 'offline text'})
            refresh.assert_not_called()
        self.assertFalse(self.fixture.requests)
        self.assertFalse(self.bridge.submissions)

    def test_offline_delivery_ignores_other_account_but_preserves_ordinary_queue(self):
        self.assertTrue(self.bridge.view(THREAD)['connected'])
        account, prior_account = 'a' * 64, 'b' * 64
        with self.bridge.submit_lock:
            for status in ('unknown', 'queued'):
                self.bridge.submissions[THREAD + ':' + str(uuid.uuid4())] = {
                    'status': status, 'deliveryAccount': prior_account}
        new = str(uuid.uuid4())
        with patch.object(self.bridge, '_management_identity', return_value=account):
            self.assertTrue(self.bridge.offline_delivery(THREAD, new, account)['ready'])
            ordinary = THREAD + ':' + str(uuid.uuid4())
            with self.bridge.submit_lock:
                self.bridge.submissions[ordinary] = {'status': 'queued'}
            self.assertFalse(self.bridge.offline_delivery(THREAD, new, account)['ready'])

    def test_title_only_update_reaches_an_open_chat_without_an_ipc_title_patch(self):
        self.fixture.state['title'] = None
        with closing(sqlite3.connect(self.root / 'state_5.sqlite')) as db, db:
            db.execute('ALTER TABLE threads ADD COLUMN name TEXT')
            db.execute('UPDATE threads SET title = NULL')
        session = self.bridge.session(THREAD)
        self.assertTrue(session.connected)
        before = self.bridge.timeline_read(THREAD)
        self.assertEqual(before['meta']['title'], '未命名聊天')
        session.viewers = 1
        with closing(sqlite3.connect(self.root / 'state_5.sqlite')) as db, db:
            db.execute('UPDATE threads SET name = ? WHERE id = ?', ('原生自动标题', THREAD))
        self.bridge._maintain_session(session)
        after = self.bridge.timeline_read(THREAD, 'changes', after=before['sequence'], epoch=before['epoch'], start='')
        self.assertEqual(after['meta']['title'], '原生自动标题')
        self.assertGreater(after['sequence'], before['sequence'])
        self.assertEqual(after['rows'], [])
        self.assertIsNone(session.state['title'])

    def test_session_list_does_not_wait_for_a_busy_session_to_observe_its_title(self):
        from concurrent.futures import ThreadPoolExecutor
        session = self.bridge.live[THREAD] = LiveSession(THREAD)
        held, release, listed = threading.Event(), threading.Event(), threading.Event()
        def hold_session():
            with session.condition:
                held.set()
                release.wait(3)
        def read_list():
            rows = self.bridge.list(local_only=True)
            listed.set()
            return rows
        with ThreadPoolExecutor(2) as pool:
            holder = pool.submit(hold_session)
            self.assertTrue(held.wait(1))
            pending = pool.submit(read_list)
            try:
                self.assertTrue(listed.wait(.5), 'list waited for unrelated live-session work')
            finally:
                release.set()
            rows = pending.result(2)
            holder.result(2)
        self.assertEqual([row['id'] for row in rows], [THREAD])
        self.assertEqual(rows[0]['title'], 'Desktop test')
        self.bridge.list(local_only=True)
        self.assertEqual(session.saved_title, 'Desktop test')

    def test_desktop_router_restart_rediscovers_owner_without_restarting_gateway(self):
        session = self.bridge.session(THREAD)
        self.assertTrue(session.connected)
        original_socket = self.bridge.ipc.socket
        self.fixture.close()
        with session.condition:
            self.assertTrue(session.condition.wait_for(lambda: not session.connected, timeout=3))
        if os.name != 'nt':
            Path(self.fixture.path).unlink()
        (self.root / 'ipc').rmdir()

        class RestartedDesktop(DesktopFixture):
            def send(self, message):
                message = copy.deepcopy(message)
                if message.get('sourceClientId') == 'owner':
                    message['sourceClientId'] = 'new-owner'
                if message.get('handledByClientId') == 'owner':
                    message['handledByClientId'] = 'new-owner'
                if message.get('method') == 'initialize':
                    message['result']['clientId'] = 'new-gateway'
                super().send(message)

        self.fixture = RestartedDesktop(self.root)
        self.bridge.ipc.path = self.bridge.ipc.original_path = self.fixture.path
        self.fixture.state['title'] = 'After desktop restart'
        with patch('bridge.app.service.open_in_desktop') as activate:
            self.bridge._refresh_async(session)
            with session.condition:
                self.assertTrue(session.condition.wait_for(lambda: session.connected, timeout=5))
            activate.assert_not_called()
        self.assertIsNot(self.bridge.ipc.socket, original_socket)
        self.assertEqual(self.bridge.ipc.client_id, 'new-gateway')
        self.assertEqual(session.owner, 'new-owner')
        self.assertEqual(session.state['title'], 'After desktop restart')
        self.assertEqual(session.state['modelProvider'], 'custom-api')
        self.bridge.send(THREAD, 'after restart', str(uuid.uuid4()))
        sends = [r for r in self.fixture.requests if r['method'] == 'thread-follower-start-turn']
        self.assertEqual(len(sends), 1)
        self.assertEqual(sends[0]['targetClientId'], 'new-owner')
        self.assertEqual(sends[0]['params']['conversationId'], THREAD)

    def test_native_host_appearing_is_detected_without_closing_a_live_follower(self):
        self.bridge.session(THREAD)
        ipc = self.bridge.ipc
        original = ipc.socket
        ipc.codex_home = self.root
        with patch('bridge.clients.codex.desktop_runtime.hosted_endpoint', return_value={
                'path': 'new-native-endpoint', 'generation': 'new-generation'}):
            self.assertTrue(ipc.endpoint_changed())
        self.assertIs(ipc.socket, original)

    def test_verified_native_host_recovers_without_an_open_chat_or_old_socket(self):
        ipc = self.bridge.ipc
        ipc.codex_home = self.root
        endpoint = {'path': self.fixture.path, 'generation': 'replacement', 'controlToken': 'fixture'}
        with patch('bridge.clients.codex.desktop_runtime.hosted_endpoint', return_value=endpoint), \
                patch('bridge.clients.codex.desktop_runtime.verify_hosted_peer') as verify:
            self.assertFalse(self.bridge.desktop_connection_ready())
            self.bridge._recover_desktop_transport()
            self.assertTrue(self.bridge.desktop_connection_ready())
            self.bridge._recover_desktop_transport()
            verify.assert_called_once_with(ipc.socket, endpoint)
            self.assertFalse(self.bridge.live)
            self.opened_desktop.assert_not_called()

    def test_native_chat_unload_does_not_invalidate_another_chat_with_same_owner(self):
        session = self.bridge.session(THREAD)
        another = self.bridge.live['other'] = LiveSession('other')
        another.connected = True
        another.owner = session.owner
        self.bridge._event({'method': 'client-status-changed', 'params': {'status': 'disconnected',
            'clientId': session.owner, 'hostId': 'local', 'conversationId': 'other'}})
        self.assertTrue(session.connected)
        self.assertFalse(another.connected)

    def test_hosted_cold_chat_checks_owner_before_joining_shared_follower(self):
        session = self.bridge.session(THREAD)
        session.connected = False
        self.bridge.ipc.hosted = True
        with patch.object(self.bridge.ipc, 'owner', side_effect=IPCError('no-client-found')) as owner, \
                patch.object(self.bridge.ipc, 'follow') as follow:
            self.bridge._attach(session, timeout=0)
        owner.assert_called_once_with(THREAD, host='local', legacy_discovery=False)
        follow.assert_not_called()
        self.assertIsNotNone(self.bridge.ipc.socket)

    def test_passive_transport_recovery_defers_while_a_write_is_in_flight(self):
        from bridge.features.accounts.accounts import Accounts
        self.bridge.accounts = Accounts(self.bridge)
        entered, release = threading.Event(), threading.Event()
        def writing():
            with self.bridge.accounts.gate.host('local'):
                entered.set()
                release.wait(3)
        worker = threading.Thread(target=writing)
        worker.start()
        try:
            self.assertTrue(entered.wait(1))
            with patch.object(self.bridge.ipc, 'endpoint_changed', return_value=True), \
                    patch.object(self.bridge, '_rebuild_desktop_transport') as rebuild:
                self.bridge._recover_desktop_transport()
                rebuild.assert_not_called()
                release.set()
                worker.join(2)
                self.bridge._recover_desktop_transport()
                rebuild.assert_called_once()
        finally:
            release.set()
            worker.join(3)

    def test_external_provider_change_does_not_use_stale_managed_account_to_block_send(self):
        from bridge.features.accounts.accounts import Accounts
        manager = Accounts(self.bridge)
        self.bridge.accounts = manager
        config = self.root / 'config.toml'
        config.write_text('model_provider="bridge_api"\n')
        manager.index['accounts'] = [{'id': 'a' * 32, 'kind': 'api'}]
        manager.mark_active('a' * 32)
        config.write_text('model_provider="custom-api"\n')
        self.assertFalse(manager.active_matches())
        self.bridge.send(THREAD, 'hello from the existing provider', str(uuid.uuid4()))
        calls = [r for r in self.fixture.requests if r['method'] == 'thread-follower-start-turn']
        self.assertEqual(len(calls), 1)
        self.assertEqual(calls[0]['targetClientId'], 'owner')
        self.assertNotIn('modelProvider', calls[0]['params']['turnStart']['request'])
        self.assertEqual(self.bridge.view(THREAD)['provider'], 'custom-api')

    def test_local_database_failure_keeps_other_hosts_in_list(self):
        from types import SimpleNamespace
        from bridge.features.sessions.store import StoreUnavailable
        def unavailable(**kwargs):
            raise StoreUnavailable('Database temporarily unavailable')
        self.bridge.store.list = unavailable
        remote = SimpleNamespace(host='remote:test', lock=threading.RLock(), live={}, listed=set(), origins={}, _access=self.bridge._access,
                                 session_pins=SimpleNamespace(identifiers=lambda: ()),
                                 organization_commands=SimpleNamespace(native_memberships=lambda: set()),
                                 store=SimpleNamespace(list=lambda **kw: [{'id': THREAD, 'title': 'Remote chat', 'cwd': '/remote', 'updated_at': 1}]))
        self.bridge.hosts.hosts = lambda: {'remote:test': {'alias': 'test'}}
        self.bridge.for_host = lambda host: remote
        rows = self.bridge.list()
        self.assertEqual(rows[0]['host'], 'remote:test')
        self.assertEqual(self.bridge.host_errors, [{'host': 'local', 'label': '此电脑', 'error': 'Database temporarily unavailable'}])

    def test_host_scoped_list_never_reads_another_host(self):
        self.bridge.hosts.hosts = lambda: {'remote:slow': {'alias': 'slow'}}
        def unexpected(host):
            raise AssertionError('Passive local list reached remote host')
        self.bridge.for_host = unexpected
        rows, sources = self.bridge.list(include_sources=True, local_only=True)
        self.assertEqual([row['id'] for row in rows], [THREAD])
        self.assertEqual(sources, ['desktop'])

    def test_local_native_reconnect_completes_while_ssh_activation_is_blocked(self):
        from concurrent.futures import Future
        from unittest.mock import patch
        from bridge.clients.codex.remote import RemoteUnavailable
        entered, release = threading.Event(), threading.Event()
        self.bridge.hosts.hosts = lambda **kw: {'remote:offline': {'alias': 'fixture-offline'}}
        remote = self.bridge.for_host('remote:offline')
        result = Future()
        def offline(*args):
            entered.set(); release.wait(5)
            raise RemoteUnavailable('offline')
        def reconnect_remote():
            try:
                remote.activate(THREAD)
            except RemoteUnavailable:
                pass
        def reconnect_local():
            try:
                result.set_result(self.bridge.activate(THREAD).connected)
            except BaseException as exc:
                result.set_exception(exc)
        with patch.object(remote.store, 'get', side_effect=offline):
            worker = threading.Thread(target=reconnect_remote);worker.start()
            try:
                self.assertTrue(entered.wait(1))
                reader = threading.Thread(target=reconnect_local);reader.start()
                self.assertTrue(result.result(timeout=2))
                self.assertFalse(release.is_set())
                self.assertEqual(self.bridge.live[THREAD].owner, 'owner')
                self.assertFalse(any(row['method']=='thread-follower-start-turn' for row in self.fixture.requests))
            finally:
                release.set();worker.join(2)
                if 'reader' in locals():reader.join(2)

    def test_unified_codex_list_separates_wsl_category_from_cli_source(self):
        from types import SimpleNamespace
        from unittest.mock import Mock
        identifier = 'wsl:' + 'a' * 32
        cli_id = str(uuid.uuid4())
        with closing(sqlite3.connect(self.root / 'state_5.sqlite')) as db:
            db.execute('INSERT INTO threads VALUES(?,?,?,?,?,?,?,?)',
                       (cli_id, 'Native CLI', '/cli', 3, 0, 'codex-tui', 'cli', ''))
            db.commit()
        wsl_row = {'id': THREAD, 'host': identifier, 'title': 'WSL CLI', 'recency': 2000,
                   'access': {'source': 'cli', 'runtime': 'wsl'}}
        def wsl_list(**options):
            rows = [dict(wsl_row)] if options['source'] in ('all', 'cli', 'wsl') and not options['query'] else []
            return (rows, ['wsl']) if options.get('include_sources') else rows
        target = SimpleNamespace(host=identifier, list=Mock(side_effect=wsl_list))
        self.bridge.entries = SimpleNamespace(
            hosts=lambda: {identifier: {'label': 'WSL Ubuntu'}},
            get=lambda host: target, close=lambda: None)
        rows, available = self.bridge.list(include_sources=True)
        self.assertEqual([(row['host'], row['id']) for row in rows],
                         [('local', cli_id), (identifier, THREAD), ('local', THREAD)])
        self.assertEqual(available, ['cli', 'desktop', 'wsl'])
        self.assertEqual(rows[1]['access'], {'source': 'cli', 'runtime': 'wsl'})
        rows = self.bridge.list(limit=1, offset=1)
        self.assertEqual([(row['host'], row['id']) for row in rows], [(identifier, THREAD)])
        for source, expected in [('cli', [('local', cli_id)]), ('desktop', [('local', THREAD)]),
                                 ('wsl', [(identifier, THREAD)])]:
            with self.subTest(source=source):
                rows, available = self.bridge.list(source=source, include_sources=True)
                self.assertEqual([(row['host'], row['id']) for row in rows], expected)
                self.assertEqual(available, ['cli', 'desktop', 'wsl'])
        rows, available = self.bridge.list(query='no matches', offset=100, include_sources=True)
        self.assertEqual(rows, [])
        self.assertEqual(available, ['cli', 'desktop', 'wsl'])
        rows, available = self.bridge.list(entry='desktop', include_sources=True)
        self.assertEqual({row['host'] for row in rows}, {'local'})
        self.assertEqual(available, ['cli', 'desktop'])
        rows, available = self.bridge.list(entry=identifier, source='cli', include_sources=True)
        self.assertEqual(rows, [wsl_row])
        self.assertEqual(available, ['wsl'])
        target.list.reset_mock()
        self.bridge.list(local_only=True)
        target.list.assert_not_called()

    def test_unavailable_wsl_inventory_preserves_native_codex_list(self):
        from types import SimpleNamespace
        from bridge.clients.codex.remote import RemoteUnavailable
        identifier = 'wsl:' + 'b' * 32
        def unavailable(**options):
            raise RemoteUnavailable('WSL offline')
        target = SimpleNamespace(host=identifier, list=unavailable)
        self.bridge.entries = SimpleNamespace(
            hosts=lambda: {identifier: {'label': 'WSL Ubuntu'}},
            get=lambda host: target, close=lambda: None)
        rows, available = self.bridge.list(include_sources=True)
        self.assertEqual([row['id'] for row in rows], [THREAD])
        self.assertEqual(available, ['desktop'])
        self.assertEqual(self.bridge.host_errors,
                         [{'host': identifier, 'label': 'WSL Ubuntu', 'error': 'WSL offline'}])
        self.assertEqual(self.bridge.list(entry=identifier, include_sources=True), ([], []))
        self.assertEqual(self.bridge.host_errors[0]['host'], identifier)

    def test_progressive_read_preserves_metadata_and_pending_requests(self):
        self.fixture.state['turns'] = [{'turnId': 'turn', 'items': [
            {'id': str(i), 'type': 'agentMessage', 'text': 'row '+str(i)} for i in range(150)]}]
        self.fixture.state['requests'] = [{'id': 7, 'method': 'item/commandExecution/requestApproval', 'params': {'command': 'pwd'}}]
        self.bridge.session(THREAD)
        page = self.bridge.timeline_read(THREAD)
        self.assertEqual(len(page['rows']), 20)
        self.assertEqual(page['meta']['provider'], 'custom-api')
        self.assertEqual(page['meta']['requests'][0]['id'], 7)
        self.assertNotIn('turns', page['meta'])
        session = self.bridge.session(THREAD)
        with session.condition:
            sequence = session.sequence
            self.fixture.snapshot()
            self.assertTrue(session.condition.wait_for(lambda: session.sequence > sequence, timeout=2))
        older = self.bridge.timeline_read(THREAD, limit=80, before=page['before'])
        self.assertEqual(len(older['rows']), 80)
        detail = self.bridge.timeline_read(THREAD, 'detail', cursor=page['before'])
        self.assertEqual(detail['text'], 'row 130')
        # The older page acknowledges the expanded window, even if a snapshot
        # arrived while it was loading. Poll from that page's sequence.
        changes = self.bridge.timeline_read(THREAD, 'changes', after=older['sequence'], epoch=older['epoch'], start=older['before'])
        self.assertEqual(changes['rows'], [])

    def test_timeline_meta_refreshes_draft_identity_without_sequence_change(self):
        # Complete message metadata avoids unrelated saved-history backfill.
        self.fixture.state['turns'] = [{'turnId': 'turn', 'items': [
            {'id': str(i), 'type': 'agentMessage', 'text': 'row '+str(i),
             'timestamp': 1_700_000_000, 'model': 'same-model'} for i in range(150)]}]
        session = self.bridge.session(THREAD)
        account = ['']

        def draft_identity(view):
            self.assertFalse(session.condition._is_owned())
            return account[0]

        with patch.object(self.bridge, '_saved_history', wraps=self.bridge._saved_history) as saved_history, \
                patch.object(self.bridge, '_draft_account_identity', side_effect=draft_identity):
            page = self.bridge.timeline_read(THREAD)
            self.assertEqual(page['meta']['draftAccountIdentity'], '')
            account[0] = 'account-a'
            older = self.bridge.timeline_read(THREAD, limit=80, before=page['before'])
            self.assertEqual(older['meta']['draftAccountIdentity'], 'account-a')
            self.assertEqual(older['sequence'], page['sequence'])
            account[0] = 'account-b'
            changes = self.bridge.timeline_read(THREAD, 'changes', after=page['sequence'],
                                                epoch=page['epoch'], start=older['before'])
            self.assertEqual(changes['meta']['draftAccountIdentity'], 'account-b')
            self.assertEqual(changes['sequence'], page['sequence'])
            self.assertEqual(changes['rows'], [])
            saved_history.assert_not_called()
        self.assertFalse(any(request['method'] == 'thread-follower-start-turn'
                             for request in self.fixture.requests))

    def test_legacy_desktop_threads_visible_but_subagents_excluded(self):
        from bridge.features.sessions.store import SessionStore
        legacy, untagged, child, cli, mobile = (str(uuid.uuid4()) for _ in range(5))
        with closing(sqlite3.connect(str(self.root / 'state_5.sqlite'))) as db, db:
            for tid, origin, source in [(legacy, 'codex_work_desktop', 'vscode'),
                                        (untagged, None, 'vscode'),
                                        (child, 'codex_work_desktop', '{"subagent":{}}'),
                                        (cli, 'codex_cli_rs', 'cli'),
                                        (mobile, 'codex_mobile_bridge', 'vscode')]:
                db.execute('INSERT INTO threads VALUES(?,?,?,?,?,?,?,?)',
                           (tid, 'Saved chat', '/workspace', 2, 0, origin, source, 'unused'))
        store = SessionStore(self.root)
        self.assertEqual({r['id'] for r in store.list()}, {THREAD, legacy, untagged, cli, mobile})
        self.assertEqual(store.get(legacy)['id'], legacy)
        self.assertEqual(store.get(untagged)['id'], untagged)
        self.assertEqual(store.get(mobile)['id'], mobile)
        self.assertEqual(store.get(cli)['origin'], 'cli')
        for tid in (child,):
            with self.assertRaises(KeyError):
                store.get(tid)

    def test_codex_list_filters_original_cli_source_before_merged_pagination(self):
        cli = str(uuid.uuid4())
        with closing(sqlite3.connect(str(self.root / 'state_5.sqlite'))) as db, db:
            db.executemany('INSERT INTO threads VALUES(?,?,?,?,?,?,?,?)',
                           [(str(uuid.uuid4()), 'App', '/workspace', 200 + i, 0, 'Codex Desktop', 'vscode', 'unused') for i in range(120)])
            db.execute('INSERT INTO threads VALUES(?,?,?,?,?,?,?,?)',
                       (cli, 'CLI', '/workspace', 2, 0, 'codex_cli_rs', 'cli', 'unused'))
        rows, sources = self.bridge.list(source='cli', include_sources=True)
        self.assertEqual([row['id'] for row in rows], [cli])
        self.assertEqual(rows[0]['access']['source'], 'cli')
        self.assertEqual(sources, ['cli', 'desktop'])

    def test_native_free_text_question_null_options_can_be_answered(self):
        self.fixture.state['turns'] = [{'turnId': 'last', 'status': 'completed', 'items': [
            {'id': 'question', 'type': 'agentMessage', 'text': 'Your preference?',
             'questions': [{'title': 'Your preference?', 'options': None}]}]}]
        request = self.bridge.view(THREAD)['requests'][0]
        question = request['params']['questions'][0]
        self.assertEqual(question['options'], [])
        self.bridge.respond(THREAD, request['id'], {'answers': {question['id']: ['Free text']}})
        self.assertEqual(self.fixture.requests[-1]['method'], 'thread-follower-start-turn')

    def test_background_read_shows_history_without_waiting_for_owner(self):
        from concurrent.futures import Future
        entered, release = threading.Event(), threading.Event()
        attempts = []
        def slow_attach(*args):
            attempts.append(args)
            entered.set()
            release.wait()
        self.bridge._attach = slow_attach
        history = {**state(), 'title': 'Saved history'}
        self.bridge.store.history = lambda tid, **kwargs: history
        result = Future()
        def read_history():
            try:
                self.bridge.view(THREAD, background=True)
                session = self.bridge.live[THREAD]
                with session.condition:
                    self.assertTrue(session.condition.wait_for(lambda: session.saved_view is not None, timeout=5))
                result.set_result(self.bridge.view(THREAD, background=True))
            except BaseException as exc:
                result.set_exception(exc)
        reader = threading.Thread(target=read_history, daemon=True)
        try:
            reader.start()
            self.assertTrue(entered.wait(5))
            # Prove history is returned while the owner is still blocked. The
            # deadline only bounds a deadlock, not the runner's response time.
            view = result.result(timeout=5)
            self.assertFalse(release.is_set())
            self.assertEqual(view['title'], 'Saved history')
            self.assertTrue(view['connecting'])
            self.assertFalse(view['connected'])
            self.assertEqual(len(attempts), 1)
        finally:
            release.set()
            reader.join(timeout=5)
            session = self.bridge.live.get(THREAD)
            if session:
                with session.condition:
                    session.condition.wait_for(lambda: not session.connecting, timeout=3)

    def test_fast_owner_snapshot_does_not_skip_saved_history(self):
        from unittest.mock import patch, Mock
        session = LiveSession(THREAD)
        saved = {**state(), 'turns': [{'turnId':'old','status':'completed','items':[]}]}
        class InlineThread:
            def __init__(self, target, args=(), **kwargs):self.target,self.args=target,args
            def start(self):self.target(*self.args)
            def join(self):pass
        def attach(target):
            target.state = {**state(), 'turnsPagination': {'hasLoadedOldest':False}}
            target.connected = True
        with patch('bridge.app.service.threading.Thread', InlineThread), patch.object(self.bridge, '_attach', side_effect=attach), patch.object(self.bridge.store, 'history', return_value=saved) as read:
            self.bridge._refresh_async(session)
        read.assert_called_once_with(THREAD, turn_limit=2, item_limit=40)
        self.assertEqual(session.view()['turns'][0]['id'], 'old')
        self.assertTrue(session.connected)

    def test_cold_read_never_opens_desktop_and_late_snapshot_can_connect(self):
        from unittest.mock import patch
        self.fixture.loaded = False
        self.bridge.store.history = lambda tid, **kwargs: {**state(), 'title': 'Saved history'}
        with patch('bridge.app.service.open_in_desktop') as opened:
            session = self.bridge.session(THREAD, background=True)
            with session.condition:
                self.assertTrue(session.condition.wait_for(lambda: not session.connecting, timeout=3))
            self.assertEqual(session.view()['title'], 'Saved history')
            self.assertFalse(session.connected)
            self.assertIsNone(session.error)
            opened.assert_not_called()
            self.fixture.snapshot()
            with session.condition:
                self.assertTrue(session.condition.wait_for(lambda: session.connected, timeout=2))

    def test_explicit_activation_recovers_cold_chat_without_a_model_request(self):
        self.fixture.loaded = False
        self.bridge.store.history = lambda tid, **kwargs: state()
        self.opened_desktop.side_effect = lambda *args: setattr(self.fixture, 'loaded', True)
        session = self.bridge.activate(THREAD)
        self.assertTrue(session.connected)
        self.opened_desktop.assert_called_once_with(THREAD, 'local')
        self.bridge.activate(THREAD)
        self.assertEqual(self.opened_desktop.call_count, 1)
        self.assertFalse(any(r['method'].startswith('thread-follower-') for r in self.fixture.requests))

    def test_existing_owner_needs_no_desktop_navigation(self):
        from unittest.mock import patch
        with patch('bridge.app.service.open_in_desktop') as opened:
            self.assertTrue(self.bridge.activate(THREAD).connected)
            opened.assert_not_called()

    def test_cold_send_inherits_original_provider_after_activation(self):
        from unittest.mock import patch
        self.fixture.loaded = False
        self.bridge.host = self.fixture.host = 'remote:test'
        self.bridge.store.history = lambda tid, **kwargs: state()
        with patch('bridge.app.service.open_in_desktop', side_effect=lambda *args: setattr(self.fixture, 'loaded', True)) as opened:
            self.bridge.send(THREAD, 'hello', str(uuid.uuid4()))
            opened.assert_called_once_with(THREAD, 'remote:test')
        call = next(r for r in self.fixture.requests if r['method'] == 'thread-follower-start-turn')
        self.assertEqual(call['hostId'], 'remote:test')
        self.assertEqual(call['targetClientId'], 'owner')
        self.assertTrue(call['params']['turnStart']['context']['inheritThreadSettings'])
        self.assertNotIn('model', call['params']['turnStart']['request'])

    def test_failed_activation_never_sends_or_marks_message_submitted(self):
        from unittest.mock import patch
        self.fixture.loaded = False
        self.bridge.store.history = lambda tid, **kwargs: state()
        with patch('bridge.app.service.open_in_desktop', side_effect=OSError('handler unavailable')):
            with self.assertRaisesRegex(IPCError, '未发送'):
                self.bridge.send(THREAD, 'hello', str(uuid.uuid4()))
        self.assertFalse(self.bridge.submissions)
        self.assertFalse(any(r['method'] == 'thread-follower-start-turn' for r in self.fixture.requests))

    def test_read_timeout_does_not_claim_a_write_was_submitted(self):
        from concurrent.futures import TimeoutError
        from unittest.mock import patch
        ipc = DesktopIPC('unused')
        with patch.object(ipc, '_send'), patch('bridge.clients.codex.ipc.Future.result', side_effect=TimeoutError):
            with self.assertRaisesRegex(IPCError, '桌面读取超时'):
                ipc.request('thread-owner-discovery', {}, timeout=0)
            with self.assertRaisesRegex(IPCError, '操作可能已提交'):
                ipc.request('thread-follower-start-turn', {}, timeout=0)
        self.assertFalse(ipc.pending)

    def test_patch_and_revision_mismatch_resnapshot(self):
        session = self.bridge.session(THREAD)
        self.fixture.publish({"type": "patches", "baseRevision": 1, "revision": 2,
                              "patches": [{"op": "replace", "path": ["title"], "value": "updated"}]})
        with session.condition:
            self.assertTrue(session.condition.wait_for(lambda: session.revision == 2, timeout=2))
        self.assertEqual(session.view()['title'], 'updated')
        self.fixture.publish({"type": "patches", "baseRevision": 999, "revision": 1000, "patches": []})
        with session.condition:
            self.assertTrue(session.condition.wait_for(lambda: not session.connected, timeout=2))
        self.assertTrue(self.bridge.view(THREAD)['connected'])
        self.assertEqual(session.revision, 1)

    def test_computer_use_persistence_is_validated_and_forwarded(self):
        params = {'serverName':'codex_apps','mode':'form','message':'Use fixture app',
                  'requestedSchema':{'type':'object','properties':{}},
                  '_meta':{'codex_approval_kind':'mcp_tool_call','connector_id':'computer-use',
                           'tool_params':{'app':'Fixture App'},'persist':['session','always'], 'private':'omit'}}
        self.fixture.state['requests'] = [{'id':'computer','method':'mcpServer/elicitation/request','params':params}]
        view = self.bridge.view(THREAD)
        self.assertEqual(view['requests'][0]['params']['computerUse'], {'app':'Fixture App','persistModes':['session','always']})
        self.assertNotIn('private', json.dumps(view['requests']))
        for mode in ('session','always'):
            self.bridge.respond(THREAD,'computer',{'action':'accept','persist':mode})
            reply = self.fixture.requests[-1]['params']['response']
            self.assertEqual(reply, {'action':'accept','content':{},'_meta':{'persist':mode}})
        self.bridge.respond(THREAD,'computer',{'action':'decline'})
        self.assertEqual(self.fixture.requests[-1]['params']['response'], {'action':'decline','content':None})
        for response in ({'action':'accept','persist':'forever'}, {'action':'decline','persist':'always'},
                         {'action':'accept','_meta':{'persist':'always'}}):
            with self.assertRaises(ValueError): self.bridge.respond(THREAD,'computer',response)

    def test_computer_scope_cannot_be_added_to_other_or_session_only_requests(self):
        params = {'mode':'form','requestedSchema':{'type':'object','properties':{}},
                  '_meta':{'codex_approval_kind':'mcp_tool_call','connector_id':'computer-use',
                           'tool_params':{'app':'Fixture'},'persist':['session']}}
        self.fixture.state['requests']=[{'id':'computer','method':'mcpServer/elicitation/request','params':params}]
        self.bridge.view(THREAD)
        with self.assertRaises(ValueError):self.bridge.respond(THREAD,'computer',{'action':'accept','persist':'always'})
        self.bridge.respond(THREAD,'computer',{'action':'accept','persist':'session'})
        session=self.bridge.session(THREAD)
        with session.condition:
            session.state['requests'][0]['params']['_meta']['connector_id']='unrelated'
        with self.assertRaises(ValueError):self.bridge.respond(THREAD,'computer',{'action':'accept','persist':'session'})
        self.bridge.respond(THREAD,'computer',{'action':'accept','content':{}})
        self.assertNotIn('_meta',self.fixture.requests[-1]['params']['response'])
        with session.condition:session.state['requests']=[]
        with self.assertRaisesRegex(ValueError,'已处理或已过期'):
            self.bridge.respond(THREAD,'computer',{'action':'accept','persist':'always'})

    def test_stale_and_pending_approval_routing(self):
        self.fixture.state['requests'] = [{"id": 7, "method": "item/commandExecution/requestApproval", "params": {"command": "pwd", "availableDecisions": ['accept', 'decline']}}]
        self.bridge.session(THREAD)
        self.bridge.respond(THREAD, 7, {"decision": "accept"})
        call = self.fixture.requests[-1]
        self.assertEqual(call['method'], 'thread-follower-command-approval-decision')
        self.assertEqual(call['params'], {"conversationId": THREAD, "requestId": 7, "decision": "accept"})
        with self.assertRaises(ValueError):
            self.bridge.respond(THREAD, 9, {"decision": "accept"})
        with self.assertRaises(ValueError):
            self.bridge.respond(THREAD, 7, {"decision": "acceptForSession"})

    def test_user_input_exact_question_ids(self):
        self.fixture.state['requests'] = [{"id": 'q', "method": "item/tool/requestUserInput", "params": {"questions": [{"id": "choice"}]}}]
        self.bridge.session(THREAD)
        self.bridge.respond(THREAD, 'q', {"answers": {"choice": ["continue"]}})
        self.assertEqual(self.fixture.requests[-1]['params']['response']['answers']['choice']['answers'], ['continue'])
        with self.assertRaises(ValueError):
            self.bridge.respond(THREAD, 'q', {"answers": {"unknown": ['continue']}})

    def test_native_async_question_uses_steer_and_exact_reply_id(self):
        self.fixture.state['threadRuntimeStatus'] = {'type': 'active'}
        self.fixture.state['turns'] = [{'turnId': 'active', 'status': 'inProgress', 'items': [
            {'id': 'question', 'type': 'agentMessage', 'text': 'Continue?', 'delivery': 'async', 'questions': [{'title': 'Continue?', 'options': ['Yes', 'No']}]}]}]
        view = self.bridge.view(THREAD)
        pending = view['requests'][0]
        question = pending['params']['questions'][0]
        self.bridge.respond(THREAD, pending['id'], {'answers': {question['id']: ['Yes']}})
        call = self.fixture.requests[-1]
        self.assertEqual(call['method'], 'thread-follower-steer-turn')
        text = call['params']['input'][0]['text']
        self.assertIn('<send_user_message_question_reply>', text)
        payload = json.loads(text.split('\n')[1])
        self.assertEqual(payload[0]['questionItemId'], '["request_user_input_async","question",0]')
        self.assertEqual(payload[0]['answer'], 'Yes')

    def test_completed_async_question_can_resume_same_thread(self):
        self.fixture.state['turns'] = [{'turnId': 'last', 'status': 'completed', 'items': [
            {'id': 'question', 'type': 'agentMessage', 'text': 'Continue?', 'delivery': 'async', 'questions': [{'title': 'Continue?', 'options': []}]}]}]
        pending = self.bridge.view(THREAD)['requests'][0]
        question = pending['params']['questions'][0]
        self.bridge.respond(THREAD, pending['id'], {'answers': {question['id']: ['Yes']}})
        self.assertEqual(self.fixture.requests[-1]['method'], 'thread-follower-start-turn')

    def test_skip_async_question_preserves_other_answers_without_native_write(self):
        self.fixture.state['turns'] = [{'turnId': 'questions', 'status': 'completed', 'items': [
            {'id': 'card', 'type': 'agentMessage', 'questions': [
                {'title': 'First?', 'options': []}, {'title': 'Second?', 'options': []}]},
            {'id': 'other', 'type': 'agentMessage', 'questions': [{'title': 'Other?', 'options': []}]}]}]
        first, other = self.bridge.view(THREAD)['requests']
        one, two = first['params']['questions']
        before = len(self.fixture.requests)
        reply = self.bridge.respond(THREAD, first['id'], {'action': 'skip', 'questionId': one['id']})
        self.assertEqual(reply['status'], 'skipped')
        self.assertEqual(len(self.fixture.requests), before)
        self.assertEqual(self.bridge.view(THREAD)['requests'], [
            {**first, 'params': {'questions': [two]}}, other])
        self.assertEqual(self.bridge.respond(THREAD, first['id'],
            {'action': 'skip', 'questionId': one['id']})['status'], 'skipped')
        with self.assertRaises(ValueError):
            self.bridge.respond(THREAD, first['id'], {'answers': {one['id']: ['stale'], two['id']: ['Yes']}})
        self.bridge.respond(THREAD, first['id'], {'answers': {two['id']: ['Yes']}})
        call = self.fixture.requests[-1]
        self.assertEqual(call['method'], 'thread-follower-start-turn')
        reply_text = call['params']['turnStart']['request']['input'][0]['text']
        self.assertEqual(json.loads(reply_text.split('\n')[1]), [
            {'questionItemId': two['id'], 'question': 'Second?', 'answer': 'Yes'}])

    def test_skip_async_question_survives_new_gateway_and_rejects_approvals(self):
        self.fixture.state['turns'] = [{'turnId': 'questions', 'status': 'completed', 'items': [
            {'id': 'card', 'type': 'agentMessage', 'questions': [{'title': 'First?', 'options': []}]}]}]
        self.fixture.state['requests'] = [{'id': 'approval', 'method': 'item/commandExecution/requestApproval',
                                         'params': {'command': 'fixture'}}]
        pending = self.bridge.view(THREAD)['requests'][-1]
        question = pending['params']['questions'][0]['id']
        with self.assertRaises(ValueError):
            self.bridge.respond(THREAD, 'approval', {'action': 'skip', 'questionId': question})
        with self.assertRaises(ValueError):
            self.bridge.respond(THREAD, pending['id'], {'action': 'skip', 'questionId': 'wrong'})
        self.bridge.respond(THREAD, pending['id'], {'action': 'skip', 'questionId': question})
        self.bridge.close()
        self.bridge = Bridge(self.root, self.root / 'data', ipc_path=self.fixture.path,
                             codex_bin=self.root / 'fixture-codex-not-installed')
        remaining = self.bridge.view(THREAD)['requests']
        self.assertEqual([r['id'] for r in remaining], ['approval'])
        self.assertEqual(len(self.bridge.session(THREAD).state['turns'][0]['items'][0]['questions']), 1)

    def test_async_answer_and_cli_release_do_not_invert_locks(self):
        self.fixture.state['turns'] = [{'turnId': 'questions', 'status': 'completed', 'items': [
            {'id': 'card', 'type': 'agentMessage', 'questions': [{'title': 'First?', 'options': []}]}]}]
        pending = self.bridge.view(THREAD)['requests'][0]
        question = pending['params']['questions'][0]['id']
        original_send = self.bridge.send
        workers, results = [], []

        def send_after_release(*args, **kwargs):
            # Interleave before send takes the host gate. Release takes that gate
            # and activation_lock before action_lock; respond must hold none.
            released = threading.Event()
            def release():
                results.append(self.bridge._release_cli_connection(
                    THREAD, lambda stop: {'status': 'waiting'}, False))
                released.set()
            worker = threading.Thread(target=release, daemon=True)
            workers.append(worker)
            worker.start()
            self.assertTrue(released.wait(2), 'answer holds action_lock before entering send')
            return original_send(*args, **kwargs)

        try:
            with patch.object(self.bridge, 'send', side_effect=send_after_release):
                self.bridge.respond(THREAD, pending['id'], {'answers': {question: ['Yes']}})
        finally:
            for worker in workers:
                worker.join(timeout=2)
        self.assertEqual(results, [{'status': 'waiting'}])
        self.assertEqual(self.fixture.requests[-1]['method'], 'thread-follower-start-turn')

    def test_async_answer_rechecks_a_skip_during_owner_resolution(self):
        self.fixture.state['turns'] = [{'turnId': 'questions', 'status': 'completed', 'items': [
            {'id': 'card', 'type': 'agentMessage', 'questions': [{'title': 'First?', 'options': []}]}]}]
        pending = self.bridge.view(THREAD)['requests'][0]
        question = pending['params']['questions'][0]['id']
        original_target = self.bridge._target
        calls = []

        def resolve_target(thread_id):
            calls.append(thread_id)
            if len(calls) == 2:
                self.bridge.respond(THREAD, pending['id'], {'action': 'skip', 'questionId': question})
            return original_target(thread_id)

        with patch.object(self.bridge, '_target', side_effect=resolve_target):
            with self.assertRaisesRegex(ValueError, '已处理或已过期'):
                self.bridge.respond(THREAD, pending['id'], {'answers': {question: ['stale']}})
        self.assertFalse(self.bridge.submissions)
        self.assertFalse(any(r['method'] in ('thread-follower-start-turn', 'thread-follower-steer-turn')
                             for r in self.fixture.requests))

    def test_reply_to_one_async_card_keeps_other_card_across_turns(self):
        self.fixture.state['turns'] = [{'turnId': 'questions', 'status': 'completed', 'items': [
            {'id': name, 'type': 'agentMessage', 'questions': [{'title': name, 'options': ['Yes', 'No']}]}
            for name in ('first', 'second')]}]
        first, second = self.bridge.view(THREAD)['requests']
        self.bridge.respond(THREAD, first['id'], {'answers': {first['params']['questions'][0]['id']: ['Yes']}})
        call = next(r for r in self.fixture.requests if r['method'] == 'thread-follower-start-turn')
        reply = call['params']['turnStart']['request']['input']
        self.fixture.state['turns'].append({'turnId': 'reply', 'status': 'inProgress', 'items': [
            {'id': 'reply-first', 'type': 'userMessage', 'content': reply}]})
        self.fixture.state['threadRuntimeStatus'] = {'type': 'active'}
        self.fixture.revision += 1
        self.fixture.snapshot()
        session = self.bridge.session(THREAD)
        with session.condition:
            self.assertTrue(session.condition.wait_for(lambda: session.revision == 2, timeout=2))
        self.assertEqual(self.bridge.view(THREAD)['requests'], [second])
        self.bridge.respond(THREAD, second['id'], {'answers': {second['params']['questions'][0]['id']: ['No']}})
        call = self.fixture.requests[-1]
        self.assertEqual(call['method'], 'thread-follower-steer-turn')
        self.assertIn(second['params']['questions'][0]['id'],
                      [r['questionItemId'] for r in json.loads(call['params']['input'][0]['text'].split('\n')[1])])

    def test_model_settings_use_native_owner_without_turn_or_policy_change(self):
        self.bridge.catalog_reader.get_kind = lambda *a, **k: {'models': [{'id': 'model-b', 'efforts': ['low', 'high']}], 'skills': []}
        result = self.bridge.settings(THREAD, 'model-b', 'high')
        self.assertTrue(result['confirmed'])
        call = self.fixture.requests[-1]
        self.assertEqual(call['method'], 'thread-follower-update-thread-settings')
        self.assertEqual(call['version'], 2)
        self.assertEqual(call['params']['threadSettings'], {'model': 'model-b', 'effort': 'high'})
        self.assertFalse(any(r['method'] == 'thread-follower-start-turn' for r in self.fixture.requests))
        with self.assertRaises(ValueError):
            self.bridge.settings(THREAD, 'model-b', 'ultra')

    def test_unicode_model_id_from_cc_switch_can_be_applied(self):
        model = 'xmy:日卡/deepseek-v4.1-flash'
        self.bridge.catalog_reader.get_kind = lambda *a, **k: {
            'models': [{'id': model, 'efforts': ['low', 'medium', 'high', 'xhigh', 'max', 'ultra']}],
            'modelSource': 'api'}
        result = self.bridge.settings(THREAD, model, 'xhigh')
        self.assertTrue(result['confirmed'])
        self.assertEqual(result['model'], model)
        request = next(r for r in self.fixture.requests
                       if r['method'] == 'thread-follower-update-thread-settings')
        self.assertEqual(request['params']['threadSettings'], {'model': model, 'effort': 'xhigh'})

    def test_official_model_without_catalog_keeps_explicit_model_and_native_effort(self):
        self.bridge.catalog_reader.get_kind = lambda *a, **k: {'models': [{'id':'official-missing','efforts':[]}], 'modelSource':'codex'}
        result = self.bridge.settings(THREAD, 'official-missing', None)
        self.assertTrue(result['confirmed'])
        request = next(r for r in self.fixture.requests if r['method'] == 'thread-follower-update-thread-settings')
        self.assertEqual(request['params']['threadSettings'], {'model': 'official-missing'})

    def test_desktop_catalog_keeps_project_scope_instead_of_global_account_models(self):
        from unittest.mock import Mock
        from types import SimpleNamespace
        session = SimpleNamespace(origin='desktop', connected=True, runtime='desktop',
                                  condition=threading.Condition(), state={'cwd': '/fixture/project', 'modelProvider': 'project-api'},
                                  view=lambda: {'provider': 'project-api'})
        self.bridge.session = Mock(return_value=session)
        selected = {'models': [{'id': 'project-model', 'efforts': []}],
                    'modelSource': 'api', 'modelAccessName': 'Project access'}
        self.bridge.accounts = SimpleNamespace(current_models=Mock(
            side_effect=AssertionError('global account models bypass project configuration')))
        self.bridge.catalog_reader.get = Mock(return_value={**selected, 'skills': []})
        self.bridge.catalog_reader.get_kind = Mock(return_value=selected)
        try:
            for kind in ('models', None):
                result = self.bridge.catalog(THREAD, refresh=True, kind=kind)
                self.assertEqual(result['models'], selected['models'])
                self.assertEqual(result['modelAccessName'], 'Project access')
            with session.condition:
                cwd, provider = session.state['cwd'], session.state.get('modelProvider')
            self.bridge.catalog_reader.get_kind.assert_called_once_with('models', cwd, refresh=True, provider=provider)
            self.bridge.catalog_reader.get.assert_called_once_with(cwd, refresh=True, provider=provider)
            self.bridge.accounts.current_models.assert_not_called()
        finally:
            self.bridge.accounts = None

    def test_cold_model_catalog_reads_saved_settings_without_desktop_attach(self):
        from unittest.mock import Mock, patch
        saved = {**state(), 'cwd': '/saved/project', 'modelProvider': 'saved-api',
                 'latestModel': 'saved-model', 'latestReasoningEffort': 'xhigh',
                 'latestThreadSettings': {'effort': 'medium'}}
        models = {'models': [{'id': 'saved-model', 'efforts': ['xhigh']}],
                  'modelSource': 'api', 'fastMode': {'allowed': False}}
        self.bridge.catalog_reader.get_kind = Mock(return_value=models)
        with patch.object(self.bridge.store, 'history', return_value=saved) as history, \
                patch.object(self.bridge, '_attach', side_effect=AssertionError('catalog attached desktop')), \
                patch('bridge.app.service.open_in_desktop', side_effect=AssertionError('catalog opened desktop')):
            result = self.bridge.catalog(THREAD, kind='models')
        history.assert_called_once_with(THREAD, turn_limit=2, item_limit=40)
        self.bridge.catalog_reader.get_kind.assert_called_once_with(
            'models', '/saved/project', refresh=False, provider='saved-api')
        self.assertEqual(result['currentModel'], 'saved-model')
        self.assertEqual(result['currentEffort'], 'xhigh')
        self.assertIsNone(self.bridge.live[THREAD].owner)
        self.assertFalse(self.bridge.live[THREAD].connected)
        self.assertEqual(self.fixture.requests, [])

    def test_cold_model_catalog_survives_missing_rollout_without_attaching(self):
        from unittest.mock import Mock
        (self.root / 'sessions/fixture.jsonl').unlink()
        with sqlite3.connect(self.root / 'state_5.sqlite') as db:
            db.execute('ALTER TABLE threads ADD COLUMN model_provider TEXT')
            db.execute('UPDATE threads SET model_provider = ?', ('saved-api',))
        db.close()
        models = {'models': [{'id': 'available-model', 'efforts': []}]}
        self.bridge.catalog_reader.get_kind = Mock(return_value=models)
        with patch.object(self.bridge, '_attach', side_effect=AssertionError('catalog attached desktop')):
            result = self.bridge.catalog(THREAD, kind='models')
        self.bridge.catalog_reader.get_kind.assert_called_once_with(
            'models', '/workspace', refresh=False, provider='saved-api')
        self.assertEqual(result['models'], models['models'])
        self.assertIsNone(self.bridge.live[THREAD].history_state)
        self.assertFalse(self.bridge.live[THREAD].connected)
        self.assertEqual(self.fixture.requests, [])

    def test_cold_catalog_does_not_ignore_history_access_errors(self):
        from unittest.mock import Mock
        self.bridge.catalog_reader.get_kind = Mock()
        with patch.object(self.bridge.store, 'history', side_effect=PermissionError('history denied')):
            with self.assertRaises(PermissionError):
                self.bridge.catalog(THREAD, kind='models')
        self.bridge.catalog_reader.get_kind.assert_not_called()

    def test_upstream_model_without_effort_metadata_uses_original_provider_and_owner(self):
        self.fixture.state['cwd'] = '/workspace'
        reads = []
        def catalog(kind, cwd, **kwargs):
            reads.append((cwd, kwargs))
            return {'models': [{'id': 'gemini-fixture', 'efforts': []}], 'skills': [], 'modelSource': 'api'}
        self.bridge.catalog_reader.get_kind = catalog
        session = self.bridge.activate(THREAD)
        before = session.view()
        result = self.bridge.settings(THREAD, 'gemini-fixture', 'high')
        self.assertTrue(result['confirmed'])
        self.assertEqual(reads, [(before['cwd'], {'refresh': False, 'provider': 'custom-api'})])
        call = self.fixture.requests[-1]
        self.assertEqual(call['method'], 'thread-follower-update-thread-settings')
        self.assertEqual(call['params']['threadSettings'], {'model': 'gemini-fixture', 'effort': 'high'})
        after = session.view()
        for key in ('provider', 'cwd', 'owner'):
            self.assertEqual(after.get(key), before.get(key))
        self.assertFalse(any(r['method'] == 'thread-follower-start-turn' for r in self.fixture.requests))

    def test_explicit_skill_input_and_dedup(self):
        path = self.root / 'SKILL.md'
        path.write_text('---\nname: sample\n---\nSample')
        skill = {'id': 'sample-id', 'name': 'sample', 'path': str(path)}
        self.bridge.catalog_reader.get_kind = lambda kind, *a, **k: {'skills': [skill]}
        self.bridge.catalog_reader.validate_skills = lambda cwd, ids, refresh=False: ([skill] if set(ids) == {'sample-id'} else [])
        message_id = str(uuid.uuid4())
        self.bridge.send(THREAD, 'Use this skill', message_id, skills=['sample-id'])
        request = self.fixture.requests[-1]['params']['turnStart']['request']
        self.assertEqual(request['input'][1], {'type': 'skill', 'name': 'sample', 'path': str(path)})
        with self.assertRaises(ValueError):
            self.bridge.send(THREAD, 'Use this skill', message_id, skills=[])
        with self.assertRaises(ValueError):
            self.bridge.send(THREAD, 'Use this skill', str(uuid.uuid4()), skills=['/etc/passwd'])

    def test_remote_host_routes_send_settings_and_approval_to_mac_owner(self):
        host = 'remote-ssh-discovered:fixture'
        self.bridge.host = self.fixture.host = host
        self.bridge.catalog_reader.get = lambda *a, **k: {'models': [], 'skills': [], 'fastMode': {'allowed': False}}
        self.bridge.catalog_reader.get_kind = lambda kind, *a, **k: {kind: []}
        self.fixture.state['requests'] = [{'id': 7, 'method': 'item/commandExecution/requestApproval', 'params': {}}]
        self.assertTrue(self.bridge.view(THREAD)['connected'])
        self.bridge.send(THREAD, 'remote', str(uuid.uuid4()))
        call = self.fixture.requests[-1]
        self.assertEqual(call['hostId'], host)
        self.assertEqual(call['version'], 3)
        self.bridge.settings(THREAD, 'remote-model', 'high')
        self.assertEqual(self.fixture.requests[-1]['version'], 3)
        self.bridge.respond(THREAD, 7, {'decision': 'decline'})
        self.assertEqual(self.fixture.requests[-1]['hostId'], host)
        self.assertEqual(self.fixture.requests[-1]['version'], 2)
        self.assertEqual(self.bridge.view(THREAD)['files'], [])
        session = self.bridge.session(THREAD)
        self.bridge._event({'method': 'thread-stream-state-changed', 'version': 11, 'sourceClientId': 'owner',
                            'params': {'hostId': 'local', 'conversationId': THREAD, 'change': {'type': 'snapshot', 'revision': 90, 'conversationState': state()}}})
        self.assertNotEqual(session.revision, 90)

    def test_busy_send_rejection_creates_no_submission_and_can_be_queued(self):
        self.fixture.state['threadRuntimeStatus'] = {'type': 'active'}
        self.assertTrue(self.bridge.view(THREAD)['connected'])
        message_id = str(uuid.uuid4())
        with self.assertRaises(SubmissionRejected):
            self.bridge.send(THREAD, 'same text', message_id)
        self.assertNotIn(THREAD + ':' + message_id, self.bridge.submissions)
        self.assertFalse(any(r['method'] == 'thread-follower-start-turn' for r in self.fixture.requests))
        result = self.bridge.send(THREAD, 'same text', message_id, 'queue')
        self.assertEqual(result['status'], 'queued')

    def test_finished_task_rejects_steer_without_recording_and_allows_send(self):
        self.assertTrue(self.bridge.view(THREAD)['connected'])
        message_id = str(uuid.uuid4())
        with self.assertRaises(SubmissionRejected):
            self.bridge.send(THREAD, 'same text', message_id, 'steer')
        self.assertNotIn(THREAD + ':' + message_id, self.bridge.submissions)
        self.assertEqual(self.bridge.send(THREAD, 'same text', message_id)['status'], 'accepted')

    def test_project_grouping_recency_and_host_identity(self):
        from bridge.clients.codex.remote import AppHosts
        hosts = AppHosts(self.root)
        hosts.state = lambda: {
            'remote-projects': [{'id': 'p', 'hostId': 'remote', 'label': 'Work', 'remotePath': '/work'}],
            'thread-project-assignments': {THREAD: {'projectId': 'p', 'hostId': 'remote'}},
        }
        rows = hosts.decorate([{'id': THREAD, 'cwd': '/work/sub', 'recency_at': 5, 'updated_at': 20}], 'remote', 'Server')
        self.assertEqual(rows[0]['recency'], 5000)
        self.assertEqual(rows[0]['projectKey'], 'remote|p')
        self.assertEqual(rows[0]['projectName'], 'Work')
        unassigned = hosts.decorate([{'id': 'unassigned', 'cwd': '/work/sub'}], 'remote', 'Server')[0]
        self.assertEqual(unassigned['projectKey'], 'remote|unassigned')
        self.assertEqual(unassigned['projectName'], '未归类')
        with self.assertRaises(KeyError):
            self.bridge.for_host('unconfigured-host')

    def test_remote_sources_merge_before_pagination_and_surface_failures(self):
        from bridge.clients.codex.remote import RemoteUnavailable
        from unittest.mock import Mock
        remote = Mock()
        remote.host = 'remote'
        remote.lock = threading.RLock()
        remote.live = {}
        remote.origins = {}
        remote._access = self.bridge._access
        remote.session_pins.identifiers.return_value = ()
        remote.organization_commands.native_memberships.return_value = set()
        remote.store.list.return_value = [{'id': 'remote-thread', 'cwd': '/work', 'updated_at': 50}]
        self.bridge.hosts.hosts = lambda: {'remote': {'alias': 'server'}}
        self.bridge.for_host = lambda host: remote
        rows = self.bridge.list(limit=1)
        self.assertEqual(rows[0]['id'], 'remote-thread')
        self.assertEqual(self.bridge.list(limit=1, offset=1)[0]['id'], THREAD)
        remote.store.list.side_effect = RemoteUnavailable('offline')
        self.assertEqual(self.bridge.list()[0]['id'], THREAD)
        self.assertEqual(self.bridge.host_errors[0]['host'], 'remote')

    def test_queue_cancel_and_dispatch(self):
        self.fixture.state['threadRuntimeStatus'] = {"type": "active"}
        session = self.bridge.session(THREAD)
        first = str(uuid.uuid4())
        self.assertEqual(self.bridge.send(THREAD, 'later', first, 'queue')['status'], 'queued')
        self.bridge.cancel_queued(THREAD, first)
        self.assertEqual(len([r for r in self.fixture.requests if r['method'] == 'thread-follower-start-turn']), 0)
        second = str(uuid.uuid4())
        self.bridge.send(THREAD, 'next', second, 'queue')
        with session.condition:
            session.state['threadRuntimeStatus'] = {"type": "idle"}
        key = THREAD + ':' + second
        self.bridge._send_queued(session, key, self.bridge.submissions[key])
        self.assertEqual(self.bridge.submissions[key]['status'], 'accepted')

    def test_unknown_delivery_not_replayed_even_after_idle_changes(self):
        self.bridge.session(THREAD)
        self.bridge._call = lambda *a, **k: (_ for _ in ()).throw(IPCError('timeout'))
        message_id = str(uuid.uuid4())
        with self.assertRaises(IPCError):
            self.bridge.send(THREAD, 'maybe delivered', message_id)
        self.assertEqual(self.bridge.send(THREAD, 'maybe delivered', message_id)['status'], 'unknown')
        saved = json.loads((self.root / 'data/submissions.json').read_text(encoding='utf-8'))
        self.assertEqual(saved[THREAD + ':' + message_id]['status'], 'unknown')

    def test_ignore_unknown_is_durable_and_never_replays_or_cancels_other_records(self):
        message_id = str(uuid.uuid4())
        key = THREAD + ':' + message_id
        self.bridge.submissions[key] = {'text': 'uncertain', 'mode': 'send', 'status': 'unknown', 'at': 1}
        queued = str(uuid.uuid4())
        self.bridge.submissions[THREAD + ':' + queued] = {'text': 'queued', 'mode': 'queue', 'status': 'queued', 'at': 2}
        self.assertEqual(self.bridge.ignore_submission(THREAD, message_id)['status'], 'ignored')
        self.assertEqual(self.bridge.ignore_submission(THREAD, message_id)['status'], 'ignored')
        self.assertFalse(self.fixture.requests)
        saved = json.loads(self.bridge.ledger_path.read_text())
        self.assertEqual(saved[key]['status'], 'ignored')
        with self.assertRaises(ValueError): self.bridge.ignore_submission(THREAD, queued)
        with self.assertRaises(ValueError): self.bridge.ignore_submission(str(uuid.uuid4()), message_id)
        self.assertEqual(self.bridge.send(THREAD, 'uncertain', message_id)['status'], 'ignored')
        self.assertFalse(any(r['method'] == 'thread-follower-start-turn' for r in self.fixture.requests))

    def test_account_switch_keeps_old_custom_chat_on_its_desktop_owner(self):
        from bridge.features.accounts.accounts import Accounts
        manager = Accounts(self.bridge)
        self.bridge.accounts = manager
        (self.root / 'config.toml').write_text('model_provider="bridge_api"\n')
        manager.index['accounts'] = [{'id': 'a' * 32, 'kind': 'api'}]
        manager.mark_active('a' * 32)
        self.bridge.send(THREAD, 'continue old chat', str(uuid.uuid4()))
        call = next(r for r in self.fixture.requests if r['method'] == 'thread-follower-start-turn')
        self.assertEqual(call['targetClientId'], 'owner')
        self.assertTrue(call['params']['turnStart']['context']['inheritThreadSettings'])
        self.assertNotIn('modelProvider', call['params']['turnStart']['request'])
        self.assertEqual(self.fixture.state['modelProvider'], 'custom-api')



    def test_v13_canonical_snapshot_and_patches_preserve_owner_and_history(self):
        self.assertTrue(self.bridge.view(THREAD)['connected'])
        session = self.bridge.session(THREAD)
        value = state()
        value['turnHistory'] = {'kind': 'canonical', 'history': {'isComplete': True,
            'entitiesByKey': {'turn': {'turnId': 'turn', 'status': 'inProgress', 'items': [{'type': 'agentMessage', 'text': 'live'}]}},
            'islands': [{'entries': [{'value': 'turn'}]}]}}
        def emit(change, owner='owner', version=13):
            self.bridge._event({'method': 'thread-stream-state-changed', 'version': version, 'sourceClientId': owner,
                'params': {'hostId': 'local', 'conversationId': THREAD, 'change': change}})
        emit({'type': 'snapshot', 'revision': 50, 'conversationState': value})
        self.assertTrue(session.connected)
        self.assertEqual(normalize_state(session.state)['turns'][0]['messages'][0]['text'], 'live')
        change = {'type': 'patches', 'baseRevision': 50, 'revision': 51, 'patches': [
            {'op': 'replace', 'path': ['turnHistory', 'history', 'entitiesByKey', 'turn', 'items', 0, 'text'], 'value': 'updated'}]}
        emit(change, owner='another-owner')
        self.assertEqual(session.revision, 50)
        emit(change)
        self.assertEqual(session.revision, 51)
        self.assertEqual(normalize_state(session.state)['turns'][0]['messages'][0]['text'], 'updated')
        self.assertEqual(session.owner, 'owner')
        self.assertEqual(session.state['modelProvider'], 'custom-api')
        value['cwd'] = str(self.root)
        emit({'type': 'snapshot', 'revision': 52, 'conversationState': value}, version=99)
        self.assertTrue(session.connected)
        self.assertEqual(session.desktop_stream_version, 99)
        saved_state = copy.deepcopy(session.state)
        emit({'type': 'patches', 'baseRevision': 52, 'revision': 53,
              'patches': [{'op': 'remove', 'path': ['requests']}]}, version=99)
        self.assertFalse(session.connected)
        self.assertIn('更新 Bridge', session.error)
        self.assertEqual(session.state, saved_state)
        self.assertFalse(session.rebuild_recommended)
        self.assertFalse(session.access['canSend'])
        request_count = len(self.fixture.requests)
        with self.assertRaisesRegex(IPCError, '更新 Bridge'):
            self.bridge._call(session, 'thread-follower-start-turn', {})
        self.assertEqual(len(self.fixture.requests), request_count)
        emit({'type': 'snapshot', 'revision': 54, 'conversationState': state()}, version=13)
        self.assertTrue(session.connected)
        self.assertIsNone(session.desktop_stream_error)
        self.assertTrue(session.access['canSend'])

    def test_v13_system_error_after_failed_response_remains_connected_to_original_owner(self):
        self.assertTrue(self.bridge.view(THREAD)['connected'])
        session = self.bridge.session(THREAD)
        failed = state()
        failed['threadRuntimeStatus'] = {'type': 'systemError'}
        failed['turns'] = [{'turnId': 'failed-turn', 'status': 'failed',
                            'completedAt': 1794977273000,
                            'items': [{'id': 'error', 'type': 'agentMessage', 'text': '',
                                       'phase': 'final_answer'}]}]
        self.bridge._event({'method': 'thread-stream-state-changed', 'version': 13,
            'sourceClientId': 'owner', 'params': {'hostId': 'local', 'conversationId': THREAD,
            'change': {'type': 'snapshot', 'revision': 2, 'conversationState': failed}}})
        self.assertTrue(session.connected)
        self.assertIsNone(session.desktop_stream_error)
        self.assertEqual(session.state['threadRuntimeStatus']['type'], 'systemError')
        self.assertTrue(session.access['canSend'])


    def test_future_stream_changed_envelopes_pause_controls(self):
        self.assertTrue(self.bridge.view(THREAD)['connected'])
        session = self.bridge.session(THREAD)
        for change in (None, {'type': 'snapshot', 'revision': 'new-format'},
                       {'type': 'patches', 'revision': 2, 'baseRevision': 1, 'patches': {}},
                       {'type': 'patches', 'revision': 2, 'baseRevision': True, 'patches': []},
                       {'type': 'new-change', 'revision': 2}):
            self.bridge._event({'method': 'thread-stream-state-changed', 'version': 99, 'sourceClientId': 'owner',
                'params': {'hostId': 'local', 'conversationId': THREAD, 'change': change}})
            self.assertFalse(session.connected)
            self.assertFalse(session.access['canSend'])
            self.assertIn('更新 Bridge', session.error)
            self.bridge._event({'method': 'thread-stream-state-changed', 'version': 13, 'sourceClientId': 'owner',
                'params': {'hostId': 'local', 'conversationId': THREAD,
                           'change': {'type': 'snapshot', 'revision': 1, 'conversationState': state()}}})
            self.assertTrue(session.connected)


class ModelTests(unittest.TestCase):
    def test_async_answers_match_question_ids_across_canonical_turns(self):
        questions = {'turnId': 'questions', 'status': 'completed', 'items': [
            {'id': 'card', 'type': 'agentMessage', 'questions': [{'title': 'One'}, {'title': 'Two'}]}]}
        value = state()
        value['turns'] = [questions]
        first, second = normalize_state(value)['requests'][0]['params']['questions']
        def reply(question):
            return '<send_user_message_question_reply>\n' + json.dumps([
                {'questionItemId': question['id'], 'question': question['question'], 'answer': 'Yes'}
            ]) + '\n</send_user_message_question_reply>'
        answer = {'turnId': 'answer', 'status': 'completed', 'params': {'input': [
            {'type': 'text', 'text': reply(first)}]}, 'items': [
            {'id': 'rejected', 'type': 'steeringUserMessage', 'status': 'rejected', 'input': reply(second)}]}
        value['turnHistory'] = {'kind': 'canonical', 'history': {
            'entitiesByKey': {'q': questions, 'a': answer},
            'islands': [{'entries': [{'value': 'q'}, {'value': 'a'}]}]}}
        pending = normalize_state(value)['requests']
        self.assertEqual(len(pending), 1)
        self.assertEqual(pending[0]['params']['questions'], [second])
        answer['items'][0]['status'] = 'accepted'
        self.assertEqual(normalize_state(value)['requests'], [])

    def test_canonical_history(self):
        value = state()
        value['turnHistory'] = {'kind': 'canonical', 'history': {'isComplete': True, 'entitiesByKey': {
            'k': {'turnId': 'turn', 'params': {'input': [{'type': 'text', 'text': 'hello'}]}, 'items': [{'type': 'agentMessage', 'text': 'world'}]}},
            'islands': [{'entries': [{'value': 'k'}]}]}}
        messages = normalize_state(value)['turns'][0]['messages']
        self.assertEqual([x['text'] for x in messages], ['hello', 'world'])

    def test_array_patch(self):
        value = {'items': [1, 2]}
        value = apply_patches(value, [{'op': 'add', 'path': ['items', 1], 'value': 3}, {'op': 'remove', 'path': '/items/0'}])
        self.assertEqual(value, {'items': [3, 2]})

    def test_patch_copies_changed_paths_and_reuses_untouched_history(self):
        history = {'items': [{'text': 'saved'}]}
        value = {'history': history, 'live': {'items': [{'text': 'before'}]}}
        result = apply_patches(value, [
            {'op': 'replace', 'path': '/live/items/0/text', 'value': 'after'},
            {'op': 'add', 'path': '/live/items/-', 'value': {'text': 'next'}}])
        self.assertIs(result['history'], history)
        self.assertEqual(value['live']['items'], [{'text': 'before'}])
        self.assertEqual(result['live']['items'], [{'text': 'after'}, {'text': 'next'}])

    def test_partial_patch_failure_does_not_change_the_original_snapshot(self):
        value = {'items': [{'text': 'saved'}]}
        with self.assertRaises(KeyError):
            apply_patches(value, [
                {'op': 'replace', 'path': '/items/0/text', 'value': 'rejected'},
                {'op': 'remove', 'path': '/missing/child'}])
        self.assertEqual(value, {'items': [{'text': 'saved'}]})

    def test_identity_verification_not_exposed(self):
        req = normalize_request({'id': 'x', 'method': 'mcpServer/elicitation/request', 'params': {'_meta': {'openai/userVerification': {'token': 'secret'}}}})
        self.assertFalse(req['supported'])
        self.assertNotIn('secret', json.dumps(req))

    def test_unreadable_form_schema_preserves_pending_desktop_request(self):
        for schema in (None, [], 'future-schema', {'type': 'object', 'properties': []}):
            with self.subTest(schema=schema):
                value = state()
                value['requests'] = [{'id': 'pending', 'method': 'mcpServer/elicitation/request',
                                      'params': {'requestedSchema': schema}}]
                request = normalize_state(value)['requests'][0]
                self.assertEqual(request['id'], 'pending')
                self.assertFalse(request['supported'])
                self.assertEqual(request['params'], {'message': '请在桌面 App 处理此请求'})

    @unittest.skipUnless(os.name == 'nt', 'Windows drive path syntax')
    def test_reference_path_accepts_windows_drive_paths(self):
        from bridge.features.workspace.files import reference_path
        path = reference_path('D:\\workspace\\report.txt')
        self.assertTrue(path.is_absolute())
        self.assertEqual(path, PureWindowsPath('D:/workspace/report.txt'))

    @unittest.skipUnless(os.name == 'nt', 'Windows drive path syntax')
    def test_windows_drive_markdown_reference_remains_in_workspace(self):
        with tempfile.TemporaryDirectory(dir=str(ROOT / '.tmp')) as directory:
            root = Path(directory)
            workspace = root / 'workspace';workspace.mkdir()
            allowed = workspace / 'report.txt';allowed.write_text('report', encoding='utf-8')
            outside = root / 'private.txt';outside.write_text('private', encoding='utf-8')
            value = state();value['cwd'] = str(workspace)
            value['turns'] = [{'items': [{'type': 'agentMessage', 'text': f'[report]({allowed}) [private]({outside})'}]}]
            files = artifact_paths(value, root / '.codex')
            self.assertEqual([item['name'] for item in files.values()], ['report.txt'])

    def test_file_uri_image_view_links_plain_markdown_reference(self):
        with tempfile.TemporaryDirectory(dir=str(ROOT / '.tmp')) as directory:
            root = Path(directory)
            image = root / 'preview.png';image.write_bytes(b'PNG')
            value = {**state(), 'cwd': str(root), 'turns': [{'items': [
                {'type': 'ImageView', 'path': image.as_uri()},
                {'type': 'agentMessage', 'text': f'![preview]({image})'},
            ]}]}
            files = artifact_paths(value, root / '.codex')
            self.assertEqual(len(files), 1)
            self.assertEqual(next(iter(files.values()))['reference'], str(image))

    def test_artifacts_only_referenced_workspace_files(self):
        with tempfile.TemporaryDirectory(dir=str(ROOT / '.tmp')) as directory:
            root = Path(directory)
            workspace = root / 'workspace'
            workspace.mkdir()
            allowed = workspace / 'report.txt'
            allowed.write_text('report')
            outside = root / 'private.txt'
            outside.write_text('private')
            value = state()
            value['cwd'] = str(workspace)
            value['turns'] = [{'items': [{'type': 'agentMessage', 'text': f'[report]({allowed}) [private]({outside})'}]}]
            files = artifact_paths(value, root / '.codex')
            self.assertEqual([v['name'] for v in files.values()], ['report.txt'])

    def test_artifact_symlink_cannot_escape_workspace(self):
        with tempfile.TemporaryDirectory(dir=str(ROOT / '.tmp')) as directory:
            root = Path(directory)
            workspace = root / 'workspace'
            workspace.mkdir()
            outside = root / 'private.txt'
            outside.write_text('private', encoding='utf-8')
            link = workspace / 'outside.txt'
            try:
                link.symlink_to(outside)
            except OSError as exc:
                if getattr(exc, 'winerror', None) == 1314:
                    self.skipTest('Windows symlink privilege is not enabled')
                raise
            value = {**state(), 'cwd': str(workspace), 'turns': [
                {'items': [{'type': 'agentMessage', 'text': f'[link]({link})'}]}]}
            self.assertEqual(artifact_paths(value, root / '.codex'), {})

    def test_file_approval_includes_actual_pending_diff(self):
        value = state()
        value['turns'] = [{'items': [{'id': 'patch', 'type': 'fileChange', 'changes': [{'path': 'a.py', 'diff': '-old\n+new'}]}]}]
        value['requests'] = [{'id': 1, 'method': 'item/fileChange/requestApproval', 'params': {'itemId': 'patch'}}]
        request = normalize_state(value)['requests'][0]
        self.assertEqual(request['params']['changes'][0]['diff'], '-old\n+new')

    def test_mcp_form_validation(self):
        schema = {'type': 'object', 'properties': {'age': {'type': 'integer', 'minimum': 0}}, 'required': ['age']}
        validate_form({'age': 12}, schema)
        for value in [{}, {'age': True}, {'age': -1}, {'age': 1.5}]:
            with self.assertRaises(ValueError):
                validate_form(value, schema)


class HttpTests(unittest.TestCase):
    def test_explicit_project_directory_requires_auth_csrf_and_selected_host(self):
        from unittest.mock import Mock
        target = self.server.bridge
        target.register_project = Mock(return_value={'key': 'local|directory:fixture', 'cwd': '/fixture'})
        body = {'path': '/fixture', 'createDirectory': True, 'host': 'local'}
        self.assertEqual(self.request('POST', '/api/projects', body)[0], 401)
        headers = self.login()
        self.assertEqual(self.request('POST', '/api/projects', body, {'Cookie': headers['Cookie']})[0], 403)
        self.assertEqual(self.request('POST', '/api/projects', body, {**headers, 'Origin': 'https://other.test'})[0], 403)
        target.register_project.assert_not_called()
        self.assertEqual(self.request('POST', '/api/projects', body, headers)[0], 200)
        target.register_project.assert_called_once_with('/fixture', True, 'local')
        self.assertEqual(self.request('POST', '/api/projects', {**body, 'command': 'unwanted'}, headers)[0], 400)
        target.project_directories = Mock(return_value={'path': '/fixture', 'directories': []})
        browse = {'host':'local','path':None,'hidden':False,'name':None,'identity':None}
        self.assertEqual(self.request('POST', '/api/projects/browse', browse, {'Cookie':headers['Cookie']})[0], 403)
        target.project_directories.assert_not_called()
        self.assertEqual(self.request('POST', '/api/projects/browse', browse, headers)[0], 200)
        target.project_directories.assert_called_once_with(**browse)

    def test_wsl_create_and_connect_require_auth_csrf_and_selected_application(self):
        from unittest.mock import Mock
        identifier = 'wsl:' + 'a' * 32
        target = Mock()
        target.projects.return_value = [{'key': identifier + '|/fixture', 'cwd': '/fixture'}]
        target.project_environments.return_value = [{'key': 'cli|' + identifier, 'type': 'cli', 'host': identifier}]
        target.create_chat.return_value = {'id': THREAD, 'host': identifier}
        target.connect.return_value = {'ok': True}
        self.server.bridge.entries = Mock()
        self.server.bridge.entries.get.return_value = target
        manager = self.server.desktop_sessions = Mock()
        body = {'project': identifier + '|independent', 'title': 'Mobile', 'id': str(uuid.uuid4())}
        path = '/api/sessions?entry=' + identifier
        self.assertEqual(self.request('POST', path, body)[0], 401)
        headers = self.login()
        self.assertEqual(self.request('POST', path, body, {'Cookie': headers['Cookie']})[0], 403)
        target.create_chat.assert_not_called()
        status, _, listing = self.request('GET', '/api/projects?entry=' + identifier, headers=headers)
        self.assertEqual(status, 200)
        self.assertEqual(listing['environments'], target.project_environments.return_value)
        directory = {'path': '~/fixture', 'createDirectory': True, 'host': identifier}
        target.register_project.return_value = {'key': identifier + '|directory:fixture', 'host': identifier}
        self.assertEqual(self.request('POST', '/api/projects?entry=' + identifier, directory, {'Cookie': headers['Cookie']})[0], 403)
        target.register_project.assert_not_called()
        self.assertEqual(self.request('POST', '/api/projects?entry=' + identifier, directory, headers)[0], 200)
        target.register_project.assert_called_once_with('~/fixture', True, identifier)
        self.assertEqual(self.request('POST', path, body, headers)[0], 200)
        target.create_chat.assert_called_once_with(body['project'], body['title'], body['id'])
        self.assertEqual(self.request('POST', '/api/codex/entries', {'action': 'connect', 'id': identifier}, headers)[0], 200)
        target.connect.assert_called_once_with()
        manager.require_enabled.side_effect = ValueError('Application disabled')
        target.create_chat.reset_mock(); target.connect.reset_mock()
        self.assertEqual(self.request('POST', path, body, headers)[0], 400)
        self.assertEqual(self.request('POST', '/api/projects?entry=' + identifier, directory, headers)[0], 400)
        self.assertEqual(self.request('POST', '/api/codex/entries', {'action': 'connect', 'id': identifier}, headers)[0], 400)
        target.create_chat.assert_not_called(); target.connect.assert_not_called()

    def test_wsl_app_discovery_requires_login_and_csrf_in_application_management(self):
        from unittest.mock import Mock
        manager = self.server.desktop_sessions = Mock()
        manager.scan_wsl.return_value = {'clients': [], 'wslSupported': True}
        self.assertEqual(self.request('POST', '/api/clients', {'action': 'scan-wsl'})[0], 401)
        headers = self.login()
        self.assertEqual(self.request('POST', '/api/clients', {'action': 'scan-wsl'}, {'Cookie': headers['Cookie']})[0], 403)
        manager.scan_wsl.assert_not_called()
        self.assertEqual(self.request('POST', '/api/clients', {'action': 'scan-wsl'}, headers)[0], 200)
        manager.scan_wsl.assert_called_once_with()

    def test_wsl_environment_start_requires_protected_session_csrf_and_exact_target(self):
        from unittest.mock import Mock
        manager = self.server.desktop_sessions = Mock()
        manager.start_wsl.return_value = {'clients': []}
        route, body = '/api/clients/wsl/start', {'distribution': 'Ubuntu'}
        self.assertEqual(self.request('POST', route, body)[0], 401)
        headers = self.login()
        self.assertEqual(self.request('POST', route, body, {'Cookie':headers['Cookie']})[0], 403)
        self.assertEqual(self.request('POST', route, {**body,'command':'other'}, headers)[0], 400)
        self.assertEqual(self.request('POST', route+'?start=all', body, headers)[0], 400)
        manager.start_wsl.assert_not_called()
        self.assertEqual(self.request('POST', route, body, headers)[0], 200)
        manager.start_wsl.assert_called_once_with('Ubuntu')
        with patch.dict(self.server.auth.config, mode='none'):
            self.assertEqual(self.request('POST', route, body, headers)[0], 403)
        manager.start_wsl.assert_called_once()

    def test_wsl_session_routes_require_its_app_instead_of_windows_codex(self):
        from unittest.mock import Mock
        identifier = 'wsl:' + 'a' * 32
        target = Mock()
        target.host = identifier
        target.side_chats.find.return_value = None
        target.timeline_read.return_value = {'rows': [], 'meta': {}}
        manager = self.server.desktop_sessions = Mock()
        def require(provider):
            if provider != identifier:
                raise ValueError('此应用已关闭，请在应用管理中开启')
        manager.require_enabled.side_effect = require
        self.server.bridge.for_host = lambda host: target if host == identifier else self.server.bridge
        headers = self.login()
        self.assertEqual(self.request('GET', '/api/sessions?entry=' + identifier, headers=headers)[0], 200)
        self.assertEqual(self.request('GET', '/api/sessions?entry=desktop', headers=headers)[0], 400)
        path = '/api/sessions/' + THREAD + '/timeline?host=' + identifier
        self.assertEqual(self.request('GET', path, headers=headers)[0], 200)
        target.timeline_read.assert_called_once()
        manager.require_enabled.side_effect = ValueError('此应用已关闭，请在应用管理中开启')
        target.timeline_read.reset_mock()
        self.assertEqual(self.request('GET', path, headers=headers)[0], 400)
        target.timeline_read.assert_not_called()

    @classmethod
    def setUpClass(cls):
        cls.record = password_record('correct password test')

    def setUp(self):
        class EmptyBridge:
            host = 'local'
            host_errors = []
            hosts = type('Hosts', (), {'hosts': lambda self: {}})()
            def for_host(self, host):
                if host != "local":
                    raise KeyError(host)
                return self
            closed = threading.Event()
            def list(self, **kwargs):
                self.last_list = kwargs
                return ([], ['cli', 'desktop']) if kwargs.get('include_sources') else []
        config = {'auth': {'mode': 'password', 'username': 'admin', **self.record}, 'origins': []}
        self.server = GatewayServer(('127.0.0.1', 0), EmptyBridge(), config, ROOT / 'web')
        self.port = self.server.server_address[1]
        self.origin = 'http://127.0.0.1:' + str(self.port)
        self.server.origins.add(self.origin)
        self.server.hosts.add('127.0.0.1:' + str(self.port))
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()

    def request(self, method, path, body=None, headers=None, *, timeout=3):
        conn = http.client.HTTPConnection('127.0.0.1', self.port, timeout=timeout)
        base = {'Origin': self.origin, 'Content-Type': 'application/json'}
        base.update(headers or {})
        conn.request(method, path, body=json.dumps(body) if body is not None else None, headers=base)
        response = conn.getresponse()
        status, response_headers, data = response.status, dict(response.getheaders()), response.read()
        conn.close()
        return status, response_headers, json.loads(data)

    def login(self):
        status, headers, body = self.request('POST', '/api/login', {'username': 'admin', 'password': 'correct password test'})
        self.assertEqual(status, 200)
        self.assertIn('HttpOnly', headers['Set-Cookie'])
        return {'Cookie': headers['Set-Cookie'].split(';')[0], 'X-CSRF-Token': body['csrf']}

    def test_offline_delivery_endpoint_validates_gateway_account_and_exact_send_body(self):
        from unittest.mock import Mock
        from urllib.parse import urlencode
        from bridge.features.sessions.offline_delivery import DeliveryBlocked
        headers = self.login()
        account, rid = 'a' * 64, str(uuid.uuid4())
        params = {'host': 'local', 'gatewayId': self.server.auth.session_sync['gatewayId'], 'account': account, 'id': rid}
        path = '/api/sessions/' + THREAD + '/delivery?'
        route = path + urlencode(params)
        body = {'sessionId': THREAD, 'id': rid, 'text': 'offline fixture'}
        self.server.bridge.offline_delivery = deliver = Mock(return_value={
            'deliveryVersion': 1, 'ready': True, 'status': 'notFound', 'account': account})
        self.assertEqual(self.request('GET', route)[0], 401)
        self.assertEqual(self.request('POST', route, body, {'Cookie': headers['Cookie']})[0], 403)
        self.assertEqual(self.request('POST', path + urlencode({**params, 'gatewayId': 'wrong'}), body, headers)[2]['code'],
                         'offline_delivery_rejected')
        self.assertEqual(self.request('POST', route, {**body, 'mode': 'steer'}, headers)[2]['code'], 'offline_delivery_rejected')
        self.assertEqual(self.request('POST', route, {**body, 'sessionId': rid}, headers)[2]['code'], 'offline_delivery_rejected')
        deliver.assert_not_called()
        self.assertEqual(self.request('GET', route, headers=headers)[2]['deliveryVersion'], 1)
        deliver.assert_called_once_with(THREAD, rid, account, None)
        deliver.side_effect = DeliveryBlocked('busy', wait=True)
        status, _, response = self.request('POST', route, body, headers)
        self.assertEqual((status, response['code']), (409, 'offline_delivery_wait'))
        deliver.assert_called_with(THREAD, rid, account, body)

    def test_codex_http_delivery_returns_a_recoverable_skill_rejection(self):
        from urllib.parse import urlencode
        fixture = IntegrationTests()
        fixture.setUp()
        self.addCleanup(fixture.doCleanups)
        self.addCleanup(fixture.tearDown)
        self.server.bridge = fixture.bridge
        self.assertTrue(fixture.bridge.view(THREAD)['connected'])
        headers = self.login()
        account, rid = 'a' * 64, str(uuid.uuid4())
        path = '/api/sessions/' + THREAD + '/delivery?' + urlencode({
            'host': 'local', 'gatewayId': self.server.auth.session_sync['gatewayId'], 'account': account, 'id': rid})
        body = {'sessionId': THREAD, 'id': rid, 'text': 'offline text', 'skills': ['removed-skill']}
        with patch.object(fixture.bridge, '_management_identity', return_value=account), \
             patch.object(fixture.bridge.catalog_reader, 'validate_skills', return_value=[]):
            self.assertTrue(self.request('GET', path, headers=headers)[2]['ready'])
            status, _, rejected = self.request('POST', path, body, headers)
            self.assertEqual((status, rejected.get('code')), (409, 'offline_delivery_rejected'))
            self.assertEqual(self.request('GET', path, headers=headers)[2]['status'], 'rejected')
            self.assertEqual(self.request('POST', path, body, headers)[2]['status'], 'rejected')
        self.assertFalse([r for r in fixture.fixture.requests if r['method'] == 'thread-follower-start-turn'])

    def test_desktop_offline_delivery_uses_scoped_native_receipts_and_waits_between_turns(self):
        from unittest.mock import Mock
        from urllib.parse import urlencode
        from bridge.clients.manager import DesktopSessions
        headers = self.login()
        temp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(temp.cleanup)
        manager = self.server.desktop_sessions = DesktopSessions(Path(temp.name))
        self.addCleanup(manager.close)
        account, sid = 'a' * 64, 'fixture-native'
        detail = {'connected': True, 'session': {'id': sid, 'status': 'idle', 'updatedAt': 1, 'connectionState': 'unknown',
                                                   'runtimeKnown': True}, 'capabilities': {'attachments': True}}
        native = Mock()
        uncertain = set()
        def native_call(action, identifier, body):
            if action == 'detail':
                return detail
            if body['id'] in uncertain:
                raise TimeoutError('native acknowledgement unavailable')
            return {'status': 'accepted'}
        native.call.side_effect = native_call
        manager.adapters['deepseek'] = native
        manager.require_enabled = Mock()
        manager.config.setdefault('enabled', {})['deepseek'] = True
        manager._draft_account_identity = Mock(return_value=account)
        def path(rid, account=account):
            return '/api/desktop-sessions/deepseek/delivery?' + urlencode({
                'sessionId': sid, 'gatewayId': self.server.auth.session_sync['gatewayId'], 'account': account, 'id': rid})
        def send(rid, expected=account):
            return self.request('POST', path(rid, expected), {'sessionId': sid, 'id': rid, 'text': 'offline text'}, headers)
        first, second, legacy = (str(uuid.uuid4()) for _ in range(3))
        self.assertEqual(self.request('GET', path(first), headers=headers)[2]['ready'], True)
        self.assertEqual(send(first)[2], {'status': 'accepted', 'id': first})
        self.assertEqual(send(first)[2]['duplicate'], True)
        different = self.request('POST', path(first), {'sessionId': sid, 'id': first, 'text': 'different'}, headers)[2]
        self.assertNotIn('code', different)
        self.assertIn('同一消息标识', different['error'])
        self.assertEqual(send(second)[2]['code'], 'offline_delivery_wait')
        detail['session'].update(status='active', updatedAt=2)
        self.assertEqual(send(second)[2]['code'], 'offline_delivery_wait')
        detail['session'].update(status='idle', updatedAt=3)
        self.assertEqual(send(second)[2]['status'], 'accepted')
        third = str(uuid.uuid4())
        uncertain.add(third)
        detail['session']['updatedAt'] = 4
        self.assertEqual(send(third)[2]['status'], 'unknown')
        self.assertEqual(self.request('GET', path(third), headers=headers)[2]['status'], 'unknown')
        self.assertEqual(send(third)[2]['duplicate'], True)
        manager._draft_account_identity.return_value = 'b' * 64
        self.assertEqual(send(first)[2]['code'], 'offline_delivery_rejected')
        self.assertEqual(self.request('GET', path(first, 'b' * 64), headers=headers)[2]['status'], 'unknown')
        manager.db.execute('INSERT INTO requests VALUES (?,?,?)', (legacy, 'historical', '{"status":"accepted"}'))
        manager.db.commit()
        self.assertEqual(send(legacy, 'b' * 64)[2]['status'], 'unknown')
        self.assertEqual([item.args[0] for item in native.call.call_args_list].count('send'), 3)

    def test_only_pre_submission_rejections_have_the_safe_release_code(self):
        headers = self.login()
        payload = {'id': str(uuid.uuid4()), 'text': 'fixture', 'mode': 'send'}
        for error, code in [(SubmissionRejected('busy'), 'send_not_submitted'),
                            (ValueError('invalid request'), None), (IPCError('unknown delivery'), 'desktop_unavailable')]:
            with self.subTest(error=type(error).__name__):
                def reject(*args, **kwargs):
                    raise error
                self.server.bridge.send = reject
                status, _, body = self.request('POST', '/api/sessions/' + THREAD + '/send', payload, headers)
                self.assertEqual(status, 409 if isinstance(error, IPCError) else 400)
                self.assertEqual(body.get('code'), code)

    def test_session_list_source_contract(self):
        headers = self.login()
        status, _, body = self.request('GET', '/api/sessions?offset=100', headers=headers)
        self.assertEqual(status, 200)
        self.assertEqual(body['availableSources'], ['cli', 'desktop'])
        self.assertEqual(body['sessions'], [])
        self.assertEqual(self.server.bridge.last_list['source'], 'all')
        self.assertEqual(self.server.bridge.last_list['offset'], 100)
        status, _, body = self.request('GET', '/api/sessions?offset=100&source=cli&q=needle', headers=headers)
        self.assertEqual(status, 200)
        self.assertEqual(body['availableSources'], ['cli', 'desktop'])
        self.assertEqual(self.server.bridge.last_list['source'], 'cli')
        self.assertEqual(self.server.bridge.last_list['query'], 'needle')
        status, _, _ = self.request('GET', '/api/sessions?source=wsl', headers=headers)
        self.assertEqual(status, 200)
        self.assertEqual(self.server.bridge.last_list['source'], 'wsl')
        status, _, _ = self.request('GET', '/api/sessions?source=unknown', headers=headers)
        self.assertEqual(status, 400)

    def test_host_scoped_list_contract_is_authenticated_and_incomplete_on_failure(self):
        self.assertEqual(self.request('GET', '/api/sessions?scope=host&host=local')[0], 401)
        headers = self.login()
        status, _, body = self.request('GET', '/api/sessions?scope=host&host=local&offset=100', headers=headers)
        self.assertEqual(status, 200)
        self.assertEqual(body['remoteHosts'], [])
        self.assertTrue(body['complete'])
        self.assertEqual(self.server.bridge.last_list['limit'], 201)
        self.assertTrue(self.server.bridge.last_list['local_only'])
        self.server.bridge.host_errors = [{'host': 'local', 'label': '此电脑', 'error': 'Offline'}]
        status, _, body = self.request('GET', '/api/sessions?scope=host&host=local', headers=headers)
        self.assertEqual(status, 200)
        self.assertFalse(body['complete'])
        self.assertEqual(self.request('GET', '/api/sessions?scope=host&host=unknown', headers=headers)[0], 400)

    def test_host_scoped_list_discovers_and_reads_only_enabled_wsl_endpoint(self):
        from types import SimpleNamespace
        from unittest.mock import Mock
        identifier = 'wsl:' + 'a' * 32
        self.server.bridge.entries = SimpleNamespace(
            hosts=lambda: {identifier: {'label': 'WSL Ubuntu', 'kind': 'wsl-cli'}})
        target = Mock()
        target.list.return_value = ([], ['wsl'])
        self.server.bridge.for_host = lambda host: target if host == identifier else self.server.bridge
        manager = self.server.desktop_sessions = Mock()
        headers = self.login()
        status, _, body = self.request('GET', '/api/sessions?scope=host&host=local', headers=headers)
        self.assertEqual(status, 200)
        self.assertEqual(body['remoteHosts'], [identifier])
        path = '/api/sessions?scope=host&host=' + identifier
        self.assertEqual(self.request('GET', path)[0], 401)
        status, _, body = self.request('GET', path + '&offset=100&source=wsl', headers=headers)
        self.assertEqual(status, 200)
        self.assertTrue(body['complete'])
        self.assertEqual(body['remoteHosts'], [])
        self.assertEqual(body['availableSources'], ['wsl'])
        self.assertEqual(target.list.call_args.kwargs['source'], 'wsl')
        self.assertEqual(target.list.call_args.kwargs['limit'], 201)
        manager.require_enabled.assert_called_with(identifier)
        self.assertEqual(self.request('GET', path + '&source=cli', headers=headers)[0], 200)
        self.assertEqual(target.list.call_args.kwargs['source'], 'desktop')
        target.connect.assert_not_called()
        target.activate.assert_not_called()
        self.assertEqual(self.request('GET', path + '&entry=desktop', headers=headers)[0], 400)
        self.server.bridge.entries.hosts = lambda: {}
        self.assertEqual(self.request('GET', path, headers=headers)[0], 400)

    def test_independent_codex_hosts_are_only_read_from_their_own_list(self):
        from types import SimpleNamespace
        from unittest.mock import Mock
        profile, wsl = 'codex:' + 'a' * 32, 'wsl:' + 'b' * 32
        registry = {profile: {'kind': 'codex-local', 'displayName': 'Work Codex'},
                    wsl: {'kind': 'wsl-cli', 'label': 'Ubuntu'}}
        self.server.bridge.entries = SimpleNamespace(hosts=lambda: registry)
        self.server.bridge.hosts = SimpleNamespace(hosts=lambda: {'ssh-host': {'label': 'SSH'}})
        target = Mock()
        target.list.return_value = ([{'id': THREAD, 'host': profile}], ['cli', 'ide'])
        target.host_errors = []
        self.server.bridge.for_host = lambda host: target if host == profile else self.server.bridge
        manager = self.server.desktop_sessions = Mock()
        headers = self.login()
        status, _, body = self.request('GET', '/api/sessions?scope=host&host=local', headers=headers)
        self.assertEqual(status, 200)
        self.assertEqual(body['remoteHosts'], ['ssh-host', wsl])
        target.list.assert_not_called()
        status, _, body = self.request('GET', '/api/sessions?scope=host&host=' + profile, headers=headers)
        self.assertEqual(status, 200)
        self.assertEqual(body['remoteHosts'], [])
        self.assertEqual(body['sessions'][0]['host'], profile)
        self.assertEqual(body['availableSources'], ['cli', 'ide'])
        manager.require_enabled.assert_called_with(profile)
        registry.pop(profile)
        self.assertEqual(self.request('GET', '/api/sessions?scope=host&host=' + profile, headers=headers)[0], 400)

    def test_host_scoped_wsl_failure_reports_incomplete_without_other_hosts(self):
        from types import SimpleNamespace
        from unittest.mock import Mock
        from bridge.clients.codex.remote import RemoteUnavailable
        identifier = 'wsl:' + 'a' * 32
        self.server.bridge.entries = SimpleNamespace(hosts=lambda: {identifier: {'label': 'WSL Ubuntu'}})
        target = Mock()
        target.list.side_effect = RemoteUnavailable('Offline')
        self.server.bridge.for_host = lambda host: target if host == identifier else self.server.bridge
        self.server.bridge.host_errors = [{'host': 'local', 'error': 'Unrelated local failure'}]
        headers = self.login()
        status, _, body = self.request('GET', '/api/sessions?scope=host&host=' + identifier, headers=headers)
        self.assertEqual(status, 200)
        self.assertFalse(body['complete'])
        self.assertEqual(body['unavailableHosts'][0]['host'], identifier)
        self.assertEqual(body['remoteHosts'], [])
        self.assertEqual(self.server.bridge.host_errors[0]['host'], 'local')

    def test_wsl_only_inventory_does_not_require_or_read_disabled_native_codex(self):
        from types import SimpleNamespace
        from unittest.mock import Mock
        from bridge.clients.manager import DesktopSessions
        identifier = 'wsl:' + 'a' * 32
        enabled = {identifier: True}
        target = Mock(host=identifier)
        target.side_chats.find.return_value = None
        target.list.return_value = ([{'id': THREAD, 'host': identifier,
                                     'access': {'source': 'cli', 'runtime': 'wsl'}}], ['wsl'])
        target.timeline_read.return_value = {'rows': [], 'meta': {}}
        bridge = self.server.bridge
        bridge.entries = SimpleNamespace(
            hosts=lambda: {identifier: {'label': 'WSL Ubuntu'}} if enabled[identifier] else {},
            enabled=lambda host: enabled.get(host, False))
        bridge.hosts = SimpleNamespace(hosts=Mock(side_effect=AssertionError('Disabled native host discovery')))
        bridge.list = Mock(side_effect=AssertionError('Disabled native inventory read'))
        bridge.for_host = lambda host: target if host == identifier else bridge
        bridge.timeline_read = Mock(side_effect=AssertionError('Disabled native timeline read'))
        bridge.register_project = Mock(side_effect=AssertionError('Disabled native project write'))
        manager = self.server.desktop_sessions = DesktopSessions.__new__(DesktopSessions)
        manager.instance = manager.instances = None
        manager.bridge = bridge
        manager.config = {'enabled': {'codex': False}}
        headers = self.login()
        status, _, body = self.request('GET', '/api/sessions?scope=host&host=local', headers=headers)
        self.assertEqual(status, 200)
        self.assertEqual(body['sessions'], [])
        self.assertEqual(body['availableSources'], [])
        self.assertEqual(body['remoteHosts'], [identifier])
        self.assertTrue(body['complete'])
        bridge.list.assert_not_called()
        bridge.hosts.hosts.assert_not_called()
        status, _, body = self.request('GET', '/api/sessions?scope=host&host=' + identifier, headers=headers)
        self.assertEqual(status, 200)
        self.assertEqual(body['availableSources'], ['wsl'])
        self.assertEqual(body['sessions'][0]['access'], {'source': 'cli', 'runtime': 'wsl'})
        self.assertEqual(self.request('GET', '/api/sessions/' + THREAD + '/timeline?host=' + identifier,
                                      headers=headers)[0], 200)
        target.timeline_read.assert_called_once()
        self.assertEqual(self.request('GET', '/api/sessions/' + THREAD + '/timeline?host=local',
                                      headers=headers)[0], 400)
        self.assertEqual(self.request('POST', '/api/projects', {'path': '/fixture', 'host': 'local'},
                                      headers)[0], 400)
        self.assertEqual(self.request('GET', '/api/sessions?entry=desktop', headers=headers)[0], 400)
        self.assertEqual(self.request('GET', '/api/sessions?scope=host&host=unknown', headers=headers)[0], 400)
        bridge.timeline_read.assert_not_called()
        bridge.register_project.assert_not_called()
        enabled[identifier] = False
        self.assertEqual(self.request('GET', '/api/sessions?scope=host&host=local', headers=headers)[0], 400)
        self.assertEqual(self.request('GET', '/api/sessions?scope=host&host=' + identifier, headers=headers)[0], 400)
        self.assertEqual(self.request('GET', '/api/sessions/' + THREAD + '/timeline?host=' + identifier,
                                      headers=headers)[0], 400)
        target.timeline_read.assert_called_once()

    def test_gateway_language_updates_without_restart_and_before_login(self):
        with tempfile.TemporaryDirectory(dir=ROOT / '.tmp') as folder:
            self.server.ui_language_path = Path(folder) / 'ui-language.json'
            self.assertEqual(self.request('GET', '/api/auth')[2]['uiLanguage'], 'zh')
            for value, expected in [('{"language":"en"}', 'en'), ('{"language":"zh"}', 'zh'), ('broken', 'zh')]:
                self.server.ui_language_path.write_text(value)
                status, _, data = self.request('GET', '/api/auth')
                self.assertEqual(status, 200)
                self.assertFalse(data['authenticated'])
                self.assertEqual(data['uiLanguage'], expected)

    def test_wsl_registration_is_authenticated_csrf_guarded_and_path_free(self):
        from unittest.mock import Mock
        entries = Mock()
        entries.public.return_value = {'entries': []}
        entries.scan.return_value = {'entries': []}
        entries.configure.return_value = {'entries': []}
        self.server.bridge.entries = entries
        self.assertEqual(self.request('GET', '/api/codex/entries')[0], 401)
        self.assertEqual(self.request('POST', '/api/codex/entries', {'action': 'scan'})[0], 401)
        headers = self.login()
        self.assertEqual(self.request('GET', '/api/codex/entries', headers=headers)[0], 200)
        entries.scan.assert_not_called()
        self.assertEqual(self.request('POST', '/api/codex/entries', {'action': 'scan'},
                                      {'Cookie': headers['Cookie']})[0], 403)
        self.assertEqual(self.request('POST', '/api/codex/entries', {'action': 'scan'}, headers)[0], 200)
        entries.scan.assert_called_once_with()
        bad = {'action': 'configure', 'id': 'wsl:fixture', 'enabled': True, 'home': '/arbitrary'}
        self.assertEqual(self.request('POST', '/api/codex/entries', bad, headers)[0], 400)
        entries.configure.assert_not_called()
        self.assertEqual(self.request('POST', '/api/codex/entries',
                        {'action': 'configure', 'id': 'wsl:fixture', 'enabled': True}, headers)[0], 200)
        entries.configure.assert_called_once_with('wsl:fixture', True)

    def test_wsl_account_scope_cannot_fall_back_to_desktop_account_writes(self):
        from unittest.mock import Mock
        target = Mock()
        target.access_summary.return_value = {'scope': 'wsl', 'accounts': [], 'canSwitch': False}
        self.server.bridge.accounts = Mock()
        self.server.bridge.accounts.public.side_effect = AssertionError('must not read desktop account')
        self.server.bridge.for_host = lambda host: target if host == 'wsl:fixture' else None
        headers = self.login()
        status, _, value = self.request('GET', '/api/accounts?entry=wsl%3Afixture', headers=headers)
        self.assertEqual(status, 200)
        self.assertEqual(value['scope'], 'wsl')
        for path in ('/api/accounts/switch', '/api/account/reset', '/api/accounts/desktop-update'):
            self.assertEqual(self.request('POST', path+'?entry=wsl%3Afixture', {}, headers)[0], 400)
        self.server.bridge.accounts.switch.assert_not_called()
        self.server.bridge.accounts.public.assert_not_called()

    def test_computer_identity_is_only_available_after_login(self):
        from unittest.mock import patch
        with patch('bridge.api.httpd.socket.gethostname', return_value='demo-workstation'):
            status, _, public = self.request('GET', '/api/auth')
            self.assertEqual(status, 200)
            self.assertNotIn('computer', public)
            self.assertIsInstance(public['instanceId'], str)
            before = public['loginStatus']
            auth = self.login()
            status, _, private = self.request('GET', '/api/auth', headers=auth)
            self.assertEqual(private['computer']['name'], 'demo-workstation')
            self.assertIn(private['computer']['platform'], ['Darwin', 'Linux', 'Windows'])
            self.assertEqual(private['loginStatus'], before)

    def test_authenticated_navigation_targets_use_configuration_without_runtime_probes(self):
        from types import SimpleNamespace
        from unittest.mock import Mock
        from bridge.clients.manager import DesktopSessions
        entry = 'wsl:' + 'a' * 32
        manager = DesktopSessions.__new__(DesktopSessions)
        manager.instance = manager.instances = None
        manager.read_lock = threading.Lock()
        manager.adapters = {'claude': Mock(), 'deepseek': Mock()}
        manager.config = {'enabled': {'codex': False, 'claude': True, 'deepseek': False}}
        manager.bridge = SimpleNamespace(entries=SimpleNamespace(hosts=lambda: {entry: {}}))
        manager.applications = Mock(side_effect=AssertionError('runtime scan during authentication'))
        self.server.desktop_sessions = manager
        self.assertNotIn('enabledClients', self.request('GET', '/api/auth')[2])
        auth = self.login()
        self.assertEqual(self.request('GET', '/api/auth', headers=auth)[2]['enabledClients'], ['claude', entry])
        manager.config['enabled']['claude'] = False
        self.assertEqual(self.request('GET', '/api/auth', headers=auth)[2]['enabledClients'], [entry])
        manager.applications.assert_not_called()

    def test_ignore_submission_route_requires_login_csrf_and_exact_payload(self):
        from types import SimpleNamespace
        from unittest.mock import Mock
        ignore = Mock(return_value={'accounts': [], 'blockers': []})
        self.server.bridge.accounts = SimpleNamespace(ignore_submission=ignore)
        payload = {'threadId': THREAD, 'submissionId': str(uuid.uuid4()), 'host': 'local'}
        path = '/api/accounts/ignore-submission'
        # Auth rejects before reading the body; unread bytes can make Windows
        # reset the connection before the client receives the denial response.
        self.assertEqual(self.request('POST', path)[0], 401)
        auth = self.login()
        self.assertEqual(self.request('POST', path, headers={'Cookie': auth['Cookie']})[0], 403)
        ignore.assert_not_called()
        self.assertEqual(self.request('POST', path, {**payload, 'extra': True}, auth)[0], 400)
        ignore.assert_not_called()
        self.assertEqual(self.request('POST', path, payload, auth)[0], 200)
        ignore.assert_called_once_with(payload)

    def test_cross_site_link_can_open_homepage_only(self):
        navigation = {'Sec-Fetch-Site': 'cross-site', 'Sec-Fetch-Mode': 'navigate',
                      'Sec-Fetch-Dest': 'document', 'Sec-Fetch-User': '?1'}
        for path in ['/', '/?source=link']:
            with self.subTest(path=path):
                conn = http.client.HTTPConnection('127.0.0.1', self.port, timeout=3)
                self.addCleanup(conn.close)
                # A link from another site has Fetch Metadata but no Origin.
                conn.request('GET', path, headers=navigation)
                response = conn.getresponse()
                self.assertEqual(response.status, 200)
                self.assertTrue(response.getheader('Content-Type').startswith('text/html'))
                body = response.read()
                match = re.search(rb'<meta name="bridge-style-nonce" content="([A-Za-z0-9_-]{32})">', body)
                self.assertIsNotNone(match)
                self.assertIn("'nonce-" + match[1].decode() + "'", response.getheader('Content-Security-Policy'))
                self.assertEqual(response.getheader('Cache-Control'), 'no-store')
                self.assertEqual(body.replace(match[0], b'', 1), served_asset_bytes(ROOT / 'web', '/'))

    def test_cross_site_navigation_keeps_api_embedding_origin_and_host_guards(self):
        navigation = {'Sec-Fetch-Site': 'cross-site', 'Sec-Fetch-Mode': 'navigate',
                      'Sec-Fetch-Dest': 'document'}
        cases = [
            ('GET', '/api/auth', navigation),
            ('GET', '/api/sessions', navigation),
            ('GET', '/app.js', navigation),
            ('GET', '/', {**navigation, 'Sec-Fetch-Dest': 'iframe'}),
            ('GET', '/', {**navigation, 'Sec-Fetch-Mode': 'cors'}),
            ('GET', '/', {'Sec-Fetch-Site': 'cross-site'}),
            ('GET', '/', {**navigation, 'Origin': 'https://other.example'}),
            ('GET', '/', {**navigation, 'Host': 'other.example'}),
            ('POST', '/', navigation),
            ('POST', '/api/login', navigation),
        ]
        for method, path, headers in cases:
            with self.subTest(method=method, path=path, headers=headers):
                self.assertEqual(self.request(method, path, headers=headers)[0], 403)

    def test_pushplus_configuration_requires_login_and_csrf_and_hides_token(self):
        from bridge.features.notifications.channels import Notifications, settings
        from unittest.mock import patch
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as directory:
            self.server.notifications = Notifications(None, directory)
            path = '/api/notifications/pushplus'
            self.assertEqual(self.request('GET', path)[0], 401)
            headers = self.login()
            body = {'pushplusEnabled': True, 'pushplusToken': 'private-pushplus'}
            self.assertEqual(self.request('POST', path, body, {'Cookie': headers['Cookie']})[0], 403)
            status, _, result = self.request('POST', path, body, headers)
            self.assertEqual(status, 200)
            self.assertEqual(result, {'pushplusEnabled': True, 'hasPushplusToken': True})
            self.assertNotIn('private-pushplus', json.dumps(self.request('GET', path, headers=headers)))
            self.assertEqual(settings(directory)['pushplusToken'], 'private-pushplus')
            with patch('bridge.api.httpd.publish_pushplus') as send:
                self.assertEqual(self.request('POST', path+'/test', {}, headers)[0], 200)
                send.assert_called_once()
            self.assertEqual(self.request('POST', path, {'server':'https://other.example'}, headers)[0], 400)

    def test_third_party_channels_are_scoped_and_secrets_remain_masked(self):
        from bridge.features.notifications.channels import Notifications, settings
        from unittest.mock import patch
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as directory:
            self.server.notifications = Notifications(None, directory)
            headers = self.login()
            bark = '/api/notifications/channels/bark'
            ntfy = '/api/notifications/channels/ntfy'
            common = '/api/notifications/channels/common'
            self.assertEqual(self.request('GET', bark)[0], 401)
            self.assertEqual(self.request('POST', bark, {'barkEnabled': True}, {'Cookie': headers['Cookie']})[0], 403)
            body = {'barkEnabled': True, 'barkServer': 'https://api.day.app', 'barkKey': 'private-bark'}
            self.assertEqual(self.request('POST', bark, body, headers)[2]['hasBarkKey'], True)
            self.assertEqual(self.request('POST', ntfy, {'enabled': True, 'topic': 'test-topic'}, headers)[0], 200)
            self.assertEqual(self.request('POST', common, {'includeTitle': True, 'securityEnabled': False}, headers)[0], 200)
            self.assertEqual(settings(directory)['barkKey'], 'private-bark')
            self.assertTrue(settings(directory)['includeTitle'])
            self.assertFalse(settings(directory)['securityEnabled'])
            self.assertNotIn('private-bark', json.dumps(self.request('GET', bark, headers=headers)))
            self.assertEqual(self.request('POST', ntfy, {'barkKey': 'leak'}, headers)[0], 400)
            self.assertEqual(self.request('POST', common, {'pushplusToken': 'leak'}, headers)[0], 400)
            self.assertEqual(self.request('POST', bark, {'clearBarkKey': 'false'}, headers)[0], 400)
            self.assertEqual(self.request('POST', ntfy, {'clearToken': 1}, headers)[0], 400)
            self.assertEqual(settings(directory)['barkKey'], 'private-bark')
            with patch('bridge.api.httpd.publish_bark') as send_bark, patch('bridge.api.httpd.publish') as send_ntfy:
                self.assertEqual(self.request('POST', bark + '/test', {}, headers)[0], 200)
                send_bark.assert_called_once()
                send_ntfy.assert_not_called()
                self.assertEqual(self.request('POST', ntfy + '/test', {}, headers)[0], 200)
                send_ntfy.assert_called_once()
            self.assertEqual(self.request('POST', bark, {'barkServer': 'https://other.example', 'barkEnabled': False}, headers)[2]['hasBarkKey'], False)
            self.assertEqual(settings(directory)['barkKey'], '')

    def test_webhook_channel_saved_config_is_masked_and_test_uses_saved_values(self):
        from bridge.features.notifications.channels import Notifications, settings, WebhookDeliveryError
        from unittest.mock import patch
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as directory:
            self.server.notifications = Notifications(None, directory)
            headers = self.login()
            path = '/api/notifications/channels/webhook'
            url = 'https://receiver.example/private/secret?signature=private'
            body = {'webhookEnabled': True, 'webhookUrl': url,
                    'webhookHeaders': {'Authorization': 'Bearer secret'}}
            status, _, saved = self.request('POST', path, body, headers)
            self.assertEqual(status, 200)
            self.assertEqual(saved['webhookUrlDisplay'], 'https://receiver.example')
            self.assertTrue(saved['hasWebhookUrl'] and saved['hasWebhookHeaders'])
            self.assertNotIn('secret', json.dumps(saved))
            self.assertNotIn('private', json.dumps(self.request('GET', path, headers=headers)))
            self.assertEqual(settings(directory)['webhookHeaders'], {'Authorization': 'Bearer secret'})
            self.assertEqual(self.request('POST', path, {'token': 'other'}, headers)[0], 400)
            with patch('bridge.api.httpd.publish_webhook') as sender:
                self.assertEqual(self.request('POST', path + '/test', {'webhookUrl': 'https://other.example'}, headers)[0], 200)
                self.assertEqual(sender.call_args.args[0]['webhookUrl'], url)
                self.assertEqual(sender.call_args.kwargs['event'], 'test')
            feishu = 'https://open.feishu.cn/open-apis/bot/v2/hook/private'
            status, _, saved = self.request('POST', path, {'webhookUrl': feishu, 'webhookProvider': 'auto',
                'webhookSignEnabled': True, 'webhookSignSecret': 'private-sign-secret'}, headers)
            self.assertEqual(status, 200)
            self.assertEqual(saved['webhookResolvedProvider'], 'feishu')
            self.assertEqual(saved['webhookSignSecret'], '')
            self.assertTrue(saved['hasWebhookSignSecret'])
            self.assertNotIn('private-sign-secret', json.dumps(saved))
            self.assertEqual(self.request('GET', path)[0], 401)
            self.assertEqual(self.request('POST', path, {'webhookSignSecret': 'other'}, {'Cookie': headers['Cookie']})[0], 403)
            with patch('bridge.api.httpd.publish_webhook', side_effect=WebhookDeliveryError('飞书未接受通知（19021：签名或时间无效）')):
                status, _, error = self.request('POST', path + '/test', {}, headers)
                self.assertNotEqual(status, 200)
                self.assertIn('19021', json.dumps(error))

    def test_webhook_url_reveal_requires_auth_csrf_and_explicit_empty_body(self):
        from bridge.features.notifications.channels import Notifications, save_settings
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as directory:
            self.server.notifications = Notifications(None, directory)
            url = 'https://discord.com/api/webhooks/123/private-token'
            save_settings(directory, {'webhookUrl': url})
            path = '/api/notifications/channels/webhook/url'
            self.assertEqual(self.request('POST', path, {})[0], 401)
            auth = self.login()
            self.assertEqual(self.request('GET', path, headers=auth)[0], 405)
            self.assertEqual(self.request('POST', path, {}, {'Cookie': auth['Cookie']})[0], 403)
            self.assertEqual(self.request('POST', path, {'anything': True}, auth)[0], 400)
            status, headers, body = self.request('POST', path, {}, auth)
            self.assertEqual((status, body), (200, {'webhookUrl': url}))
            self.assertEqual(headers['Cache-Control'], 'no-store')
            self.assertEqual(self.request('GET', '/api/notifications/channels/webhook', headers=auth)[2]['webhookUrl'], '')

    def test_multiple_webhook_api_masks_secrets_and_targets_test_reveal_delete(self):
        from bridge.features.notifications.channels import Notifications, settings
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as directory:
            self.server.notifications = Notifications(None, directory)
            path = '/api/notifications/channels/webhook'
            self.assertEqual(self.request('POST', path + '/endpoints', {'action': 'upsert', 'webhookName': '飞书'})[0], 401)
            auth = self.login()
            self.assertEqual(self.request('POST', path + '/endpoints', {'action': 'upsert', 'webhookName': '飞书'},
                                          {'Cookie': auth['Cookie']})[0], 403)
            self.assertEqual(self.request('GET', path + '/endpoints', headers=auth)[0], 405)
            url = 'https://open.feishu.cn/open-apis/bot/v2/hook/private-token'
            status, _, saved = self.request('POST', path + '/endpoints', {'action': 'upsert',
                'webhookName': '飞书', 'webhookEnabled': True, 'webhookUrl': url,
                'webhookSignEnabled': True, 'webhookSignSecret': 'private-sign'}, auth)
            self.assertEqual(status, 200)
            webhook_id = saved['selectedWebhookId']
            self.assertEqual(saved['webhookEndpoints'][0]['webhookId'], webhook_id)
            self.assertNotIn('private-token', json.dumps(saved))
            self.assertNotIn('private-sign', json.dumps(saved))
            self.assertEqual(self.request('GET', path, headers=auth)[2]['webhookEndpoints'][0]['webhookUrl'], '')
            self.assertEqual(self.request('POST', path + '/url', {'webhookId': webhook_id},
                                          {'Cookie': auth['Cookie']})[0], 403)
            status, headers, revealed = self.request('POST', path + '/url', {'webhookId': webhook_id}, auth)
            self.assertEqual((status, revealed), (200, {'webhookUrl': url}))
            self.assertEqual(headers['Cache-Control'], 'no-store')
            with patch('bridge.api.httpd.publish_webhook') as sender:
                self.assertEqual(self.request('POST', path + '/test', {'webhookId': webhook_id}, auth)[0], 200)
                self.assertEqual(sender.call_args.args[0]['webhookUrl'], url)
            self.assertEqual(self.request('POST', path + '/endpoints', {'action': 'delete',
                'webhookId': webhook_id}, auth)[2]['selectedWebhookId'], '')
            self.assertEqual(settings(directory)['webhookEndpoints'], [])
            self.assertEqual(self.request('POST', path + '/url', {'webhookId': webhook_id}, auth)[0], 400)

    def test_rename_route_requires_csrf_and_routes_to_selected_host(self):
        from unittest.mock import Mock
        headers = self.login()
        remote = Mock()
        remote.side_chats.find.return_value = None
        remote.rename.return_value = {'id': THREAD, 'host':'remote', 'title':'New'}
        self.server.bridge.for_host = Mock(return_value=remote)
        path = '/api/sessions/'+THREAD+'/rename?host=remote'
        self.assertEqual(self.request('POST', path, {'title':'New'}, {'Cookie':headers['Cookie']})[0], 403)
        remote.rename.assert_not_called()
        self.assertEqual(self.request('POST', path, {'title':'New'}, headers)[0], 200)
        self.server.bridge.for_host.assert_called_once_with('remote')
        remote.rename.assert_called_once_with(THREAD, 'New')

    def test_skill_catalog_route_paginates_searches_and_hydrates_selection(self):
        from unittest.mock import Mock
        headers = self.login()
        catalog = self.server.bridge.catalog = Mock()
        catalog.return_value = {'kind': 'skills', 'skills': [], 'selectedSkills': [], 'total': 0}
        path = ('/api/sessions/' + THREAD + '/catalog?kind=skills&q=fixture&limit=5&offset=10'
                '&id=selected-1&id=selected-2&id=selected-1&host=local')
        status, _, body = self.request('GET', path, headers=headers)
        self.assertEqual(status, 200)
        self.assertEqual(catalog.call_args.args, (THREAD,))
        self.assertEqual(catalog.call_args.kwargs, {'refresh': False, 'kind': 'skills', 'query': 'fixture', 'offset': 10, 'limit': 5, 'ids': ['selected-1', 'selected-2']})
        self.assertEqual(self.request('GET', '/api/sessions/'+THREAD+'/catalog?kind=skills&limit=999', headers=headers)[0], 200)
        self.assertEqual(catalog.call_args.kwargs['limit'], 500)
        self.assertEqual(self.request('GET', '/api/sessions/'+THREAD+'/catalog?kind=skills&offset=-1', headers=headers)[0], 200)
        self.assertEqual(catalog.call_args.kwargs['offset'], 0)
        self.assertEqual(self.request('GET', '/api/sessions/'+THREAD+'/catalog?kind=skills&offset=bad', headers=headers)[0], 400)

    def test_web_appearance_assets_are_served_with_correct_types(self):
        for name, content_type in [('presentation.js', 'text/javascript'), ('presentation.css', 'text/css'),
                                   ('composer-toolbar-editor.css', 'text/css')]:
            conn = http.client.HTTPConnection('127.0.0.1', self.port, timeout=3)
            self.addCleanup(conn.close)
            conn.request('GET', '/' + name, headers={'Origin': self.origin})
            response = conn.getresponse()
            self.assertEqual(response.status, 200)
            self.assertTrue(response.getheader('Content-Type').startswith(content_type))
            self.assertEqual(response.read(), asset_bytes(ROOT / 'web', '/' + name))

    def test_saved_account_reset_route_requires_login_csrf_and_same_origin(self):
        from unittest.mock import Mock
        manager = Mock();manager.account.return_value = {'outcome':'reset','account':{'visible':True}}
        self.server.bridge.accounts = manager
        path = '/api/accounts/account'
        body = {'id':'a'*32,'operation':'consume','confirmed':True}
        self.assertEqual(self.request('POST', path, body)[0], 401)
        auth = self.login()
        self.assertEqual(self.request('POST', path, body, {'Cookie':auth['Cookie']})[0], 403)
        self.assertEqual(self.request('POST', path, body, {**auth,'Origin':'https://other.test'})[0], 403)
        manager.account.assert_not_called()
        self.assertEqual(self.request('POST', path, body, auth)[2]['outcome'], 'reset')
        manager.account.assert_called_once_with(body)

    def test_cli_access_route_requires_login_csrf_and_blocks_passwordless_writes(self):
        from unittest.mock import Mock
        manager = self.server.bridge.cli_access = Mock()
        manager.public.return_value = {'codex': {'accounts': []}, 'claude': {'accounts': []}}
        manager.change.return_value = {'savedId': 'fixture'}
        path = '/api/cli-access'
        value = {'provider': 'claude', 'action': 'saveApi'}
        self.assertEqual(self.request('GET', path)[0], 401)
        self.assertEqual(self.request('POST', path, value)[0], 401)
        auth = self.login()
        self.assertEqual(self.request('GET', path, headers=auth)[2], manager.public.return_value)
        self.assertEqual(self.request('POST', path, value, {'Cookie': auth['Cookie']})[0], 403)
        self.assertEqual(self.request('POST', path, value, {**auth, 'Origin': 'https://other.test'})[0], 403)
        manager.change.assert_not_called()
        self.assertEqual(self.request('POST', path, value, auth)[2]['savedId'], 'fixture')
        manager.change.assert_called_once_with(value)
        self.server.auth = Auth({'mode': 'none'})
        status, headers, body = self.request('POST', '/api/login', {})
        self.assertEqual(status, 200)
        passwordless = {'Cookie': headers['Set-Cookie'].split(';')[0], 'X-CSRF-Token': body['csrf']}
        self.assertEqual(self.request('POST', path, value, passwordless)[0], 403)
        manager.change.assert_called_once_with(value)

    def test_unsaved_model_catalog_requires_authenticated_same_origin_csrf(self):
        from unittest.mock import Mock
        manager = self.server.bridge.cli_access = Mock()
        manager.change.return_value = {'models': ['fixture-model']}
        value = {'provider': 'codex', 'action': 'modelsDraft', 'baseUrl': 'https://fixture.invalid/v1', 'apiKey': 'fake-key'}
        path = '/api/cli-access'
        self.assertEqual(self.request('POST', path, value)[0], 401)
        auth = self.login()
        self.assertEqual(self.request('POST', path, value, {'Cookie': auth['Cookie']})[0], 403)
        self.assertEqual(self.request('POST', path, value, {**auth, 'Origin': 'https://other.test'})[0], 403)
        manager.change.assert_not_called()
        self.assertEqual(self.request('POST', path, value, auth)[2], {'models': ['fixture-model']})
        manager.change.assert_called_once_with(value)

    def test_account_routes_require_login_csrf_and_same_origin(self):
        from unittest.mock import Mock
        account = self.server.bridge.account = Mock()
        account.read.return_value = {'visible': False}
        account.consume.return_value = {'outcome': 'reset', 'account': {'visible': True}}
        self.assertEqual(self.request('GET', '/api/account')[0], 401)
        self.assertEqual(self.request('POST', '/api/account/reset', {})[0], 401)
        account.read.assert_not_called();account.consume.assert_not_called()
        auth = self.login()
        self.assertEqual(self.request('GET', '/api/account', headers=auth)[2], {'visible': False})
        self.assertEqual(self.request('POST', '/api/account/reset', {}, {'Cookie': auth['Cookie']})[0], 403)
        self.assertEqual(self.request('POST', '/api/account/reset', {}, {**auth, 'Origin': 'https://other.test'})[0], 403)
        account.consume.assert_not_called()
        body = {'confirmed': True, 'requestId': str(uuid.uuid4()), 'creditId': 'card-1', 'accountKey': 'a'*64}
        self.assertEqual(self.request('POST', '/api/account/reset', body, auth)[2]['outcome'], 'reset')
        account.consume.assert_called_once_with(body)
        account.consume.side_effect = PermissionError('Only native login')
        self.assertEqual(self.request('POST', '/api/account/reset', body, auth)[0], 403)

    def test_mobile_pairing_persists_as_revocable_device_across_restart(self):
        from unittest.mock import patch
        from bridge.features.auth.pairing import Pairing
        for platform in ('Android', 'iOS'):
            with self.subTest(platform=platform):
                config = {'mode': 'none', 'sessionHours': 1}
                temporary = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
                self.addCleanup(temporary.cleanup)
                directory = Path(temporary.name)
                self.server.auth = Auth(config, directory)
                # Local test uses an approved non-loopback alias for QR issuance.
                origin = 'http://phone.example.test'
                self.server.auth.new_session('127.0.0.1')
                pairing = Pairing(self.server.auth, {origin})
                grant = pairing.control({'action': 'create', 'url': origin})
                ua = 'Mozilla/5.0 BridgeMobile/0.1-' + platform
                token, row = pairing.exchange(grant['url'].split('#pair=')[1], origin, '127.0.0.1', ua)
                headers = {'Cookie': Auth.COOKIE + '=' + token, 'User-Agent': ua}
                with patch('bridge.features.auth.auth.time.time', return_value=row['created'] + 30 * 86400):
                    self.server.auth = Auth(config, directory)
                    status, response, body = self.request('GET', '/api/auth', headers=headers)
                    self.assertEqual(status, 200)
                    self.assertTrue(body['authenticated'])
                    self.assertTrue(body['trustedDevice'])
                    self.assertIn('HttpOnly', response['Set-Cookie'])
                    self.assertIn('Max-Age=34560000', response['Set-Cookie'])
                    self.server.auth.manage({'action': 'revoke', 'id': Auth.key(token)})
                    self.server.auth = Auth(config, directory)
                    self.assertFalse(self.request('GET', '/api/auth', headers=headers)[2]['authenticated'])

    def test_login_cookie_lifetime_and_device_revocation(self):
        self.server.auth = Auth({'mode': 'none', 'sessionHours': 0})
        status, headers, body = self.request('POST', '/api/login', {}, {'User-Agent': 'iPhone Test'})
        self.assertEqual(status, 200)
        self.assertIn('Max-Age=34560000', headers['Set-Cookie'])
        auth = {'Cookie': headers['Set-Cookie'].split(';')[0], 'X-CSRF-Token': body['csrf']}
        row = self.server.auth.manage({})['sessions'][0]
        self.assertEqual(row['ip'], '127.0.0.1')
        self.assertEqual(row['userAgent'], 'iPhone Test')
        status, refreshed, body = self.request('GET', '/api/auth', headers=auth)
        self.assertTrue(body['authenticated'])
        self.assertIn('Max-Age=34560000', refreshed['Set-Cookie'])
        self.server.auth.manage({'action': 'revoke', 'id': row['id']})
        self.assertEqual(self.request('GET', '/api/sessions', headers=auth)[0], 401)

    def test_ip_rules_reject_login_pairing_and_existing_sessions(self):
        auth = self.login()
        self.server.auth.manage({'action': 'save', 'policy': {'blocklist': ['127.0.0.1']}})
        self.assertEqual(self.request('GET', '/api/sessions', headers=auth)[0], 403)
        self.assertEqual(self.request('POST', '/api/login', {})[0], 403)
        self.assertEqual(self.request('POST', '/api/pair', {'token': 'invalid'})[0], 403)
        # Desktop health discovery must still work while access is blocked.
        status, _, body = self.request('GET', '/api/auth', headers=auth)
        self.assertEqual(status, 200)
        self.assertFalse(body['authenticated'])
        self.server.auth.manage({'action': 'save', 'policy': {}})
        self.assertEqual(self.request('GET', '/api/sessions', headers=auth)[0], 401)
        self.assertEqual(self.request('POST', '/api/devices', {}, self.login())[0], 404)

    def test_forged_ip_headers_do_not_bypass_direct_access_rules(self):
        self.server.auth.manage({'action': 'save', 'policy': {'blocklist': ['127.0.0.1']}})
        headers = {'X-Forwarded-For': '192.0.2.7', 'CF-Connecting-IP': '192.0.2.7'}
        self.assertEqual(self.request('POST', '/api/login', {}, headers)[0], 403)

    def test_create_chat_requires_login_csrf_and_saved_project(self):
        from types import SimpleNamespace
        calls=[]
        self.server.bridge.projects=lambda:[{'key':'local|p','name':'Test','type':'desktop'}]
        self.server.bridge.create_chat=lambda *args: calls.append(args) or {'id':THREAD,'host':'local'}
        body={'project':'local|p','title':'New chat','id':str(uuid.uuid4())}
        self.assertEqual(self.request('GET','/api/projects')[0],401)
        self.assertEqual(self.request('POST','/api/sessions',body)[0],401)
        headers=self.login()
        self.assertEqual(self.request('POST','/api/sessions',body,{'Cookie':headers['Cookie']})[0],403)
        self.assertEqual(calls,[])
        self.assertEqual(self.request('GET','/api/projects',headers=headers)[2]['projects'][0]['key'],'local|p')
        status,_,result=self.request('POST','/api/sessions',body,headers)
        self.assertEqual(status,200)
        self.assertEqual(result['id'],THREAD)
        self.assertEqual(calls,[(body['project'],body['title'],body['id'])])

    def test_selected_project_host_is_forwarded_only_after_authentication(self):
        calls = []
        self.server.bridge.projects = lambda **options: calls.append(options) or []
        self.assertEqual(self.request('GET', '/api/projects?host=ssh')[0], 401)
        self.assertEqual(calls, [])
        self.assertEqual(self.request('GET', '/api/projects?host=ssh', headers=self.login())[0], 200)
        self.assertEqual(calls, [{'host': 'ssh'}])

    def test_explicit_reconnect_requires_auth_csrf_and_activation_flag(self):
        from types import SimpleNamespace
        calls = []
        self.server.bridge.activate = lambda tid: calls.append(tid) or SimpleNamespace(connected=True)
        path = '/api/sessions/' + THREAD + '/reconnect'
        self.assertEqual(self.request('POST', path, {'activate': True})[0], 401)
        headers = self.login()
        self.assertEqual(self.request('POST', path, {'activate': True}, {'Cookie': headers['Cookie']})[0], 403)
        self.assertEqual(calls, [])
        self.assertEqual(self.request('GET', path, headers=headers)[0], 404)
        status, _, body = self.request('POST', path, {'activate': True}, headers)
        self.assertEqual(status, 200)
        self.assertTrue(body['connected'])
        self.assertEqual(calls, [THREAD])

    def test_ssh_desktop_list_open_requires_exact_intent_and_csrf(self):
        from types import SimpleNamespace
        calls = []
        self.server.bridge.reconnect_session = lambda tid, **kw: calls.append((tid, kw)) or SimpleNamespace(connected=True)
        path = '/api/sessions/' + THREAD + '/reconnect'
        body = {'activate': True, 'sshDesktop': True}
        self.assertEqual(self.request('POST', path, body)[0], 401)
        headers = self.login()
        self.assertEqual(self.request('POST', path, body, {'Cookie': headers['Cookie']})[0], 403)
        for invalid in ({'sshDesktop': True}, {**body, 'sshDesktop': 1}, {**body, 'rebuild': True},
                        {**body, 'progressive': True}):
            self.assertEqual(self.request('POST', path, invalid, headers)[0], 400)
        self.assertEqual(calls, [])
        self.assertEqual(self.request('POST', path, body, headers)[0], 200)
        self.assertEqual(calls, [(THREAD, {'ssh_desktop': True})])
        loaded = {'sshLoadedCli': True}
        self.assertEqual(self.request('POST', path, loaded, {'Cookie': headers['Cookie']})[0], 403)
        for invalid in ({**loaded, 'activate': True}, {**loaded, 'sshLoadedCli': 1}, {**loaded, 'sshDesktop': True},
                        {**loaded, 'rebuild': True}, {**loaded, 'progressive': True}):
            self.assertEqual(self.request('POST', path, invalid, headers)[0], 400)
        self.assertEqual(len(calls), 1)
        self.assertEqual(self.request('POST', path, loaded, headers)[0], 200)
        self.assertEqual(calls[-1], (THREAD, {'ssh_loaded_cli': True}))

    def test_database_read_failure_has_actionable_http_error(self):
        from bridge.features.sessions.store import StoreUnavailable
        def unavailable(*args, **kwargs):
            raise StoreUnavailable('Database temporarily unavailable; retry')
        self.server.bridge.timeline_read = unavailable
        status, _, body = self.request('GET', '/api/sessions/' + THREAD + '/timeline', headers=self.login())
        self.assertEqual(status, 409)
        self.assertIn('retry', body['error'])
        self.assertNotIn('日志', body['error'])

    def test_remote_transport_rebuild_requires_auth_csrf_and_explicit_flags(self):
        from types import SimpleNamespace
        calls = []
        self.server.bridge.rebuild_connection = lambda tid: calls.append(tid) or SimpleNamespace(connected=True)
        path = '/api/sessions/' + THREAD + '/reconnect'
        body = {'activate': True, 'rebuild': True}
        self.assertEqual(self.request('POST', path, body)[0], 401)
        headers = self.login()
        self.assertEqual(self.request('POST', path, body, {'Cookie': headers['Cookie']})[0], 403)
        for invalid in ({'rebuild': True}, {'activate': True, 'rebuild': 1}, {**body, 'force': True}):
            self.assertEqual(self.request('POST', path, invalid, headers)[0], 400)
        self.assertEqual(calls, [])
        self.assertEqual(self.request('POST', path, body, headers)[0], 200)
        self.assertEqual(calls, [THREAD])

    def test_reverse_proxy_preserved_host_keeps_secure_login(self):
        origin='https://codex.example.test:9443'
        host='codex.example.test:9443'
        self.server.origins.add(origin);self.server.hosts.add(host);self.server.secure_hosts.add(host)
        device = DeviceSigner()
        headers = {'Host': host, 'Origin': origin,
                   'X-CMB-Device': device.sign(self.server, origin, 'POST', '/api/login')}
        status,response,body=self.request('POST','/api/login',{'username':'admin','password':'correct password test'},headers)
        self.assertEqual(status,200)
        self.assertIn('; Secure',response['Set-Cookie'])
        headers['Cookie']=response['Set-Cookie'].split(';')[0]
        self.assertEqual(self.request('GET', '/api/sessions', headers=headers)[0], 401)
        headers['X-CMB-Device'] = device.sign(self.server, origin, 'GET', '/api/sessions')
        self.assertEqual(self.request('GET','/api/sessions',headers=headers)[0],200)
        self.assertEqual(self.request('GET','/api/sessions',headers={**headers,'Host':'unconfigured.example','X-Forwarded-Host':host})[0],403)

    def test_page_scripts_are_served_with_same_origin_csp(self):
        import re
        conn = http.client.HTTPConnection('127.0.0.1', self.port, timeout=3)
        try:
            conn.request('GET', '/')
            response = conn.getresponse()
            self.assertEqual(response.status, 200)
            scripts = re.findall(r'<script (?:src|data-bridge-src)="([^"]+)"', response.read().decode())
            self.assertEqual([script.split('?', 1)[0] for script in scripts], ['/bootstrap.js', '/host.js', '/layout.js', '/vendor/markdown-it.min.js', '/vendor/katex/katex.min.js',
                                       '/vendor/texmath.js', '/message-actions.js', '/markdown.js', '/i18n.js', '/downloads.js', '/image-viewer.js', '/timeline.js', '/account.js', '/modes.js', '/composer-toolbar-editor.js', '/attachments.js', '/activity.js', '/fast-mode.js', '/accounts.js', '/client-accounts.js', '/cli-access.js', '/wsl-accounts.js', '/floating-panel.js', '/git-panel.js', '/vendor/xterm/xterm.js', '/vendor/xterm/addon-fit.js', '/command-terminal-panel.js', '/terminal-panel.js', '/permissions.js', '/side-chat.js', '/agents-panel.js', '/file-actions.js', '/code-syntax.js', '/vendor/prism/source-view.min.js', '/source-view.js', '/pdf-preview.js', '/html-preview.js', '/workbench.js', '/list-sync.js', '/client-lifecycle.js', '/project-picker.js', '/desktop-sessions.js', '/client-navigation.js', '/app.js', '/presentation.js'])
            for script in scripts:
                conn.request('GET', script)
                response = conn.getresponse()
                self.assertEqual(response.status, 200, script)
                self.assertIn('text/javascript', response.getheader('Content-Type'))
                self.assertIn("script-src 'self'", response.getheader('Content-Security-Policy'))
                self.assertTrue(response.read(), script)
        finally:
            conn.close()

    def test_progressive_routes_require_auth_and_forward_page_and_detail_options(self):
        calls = []
        def timeline_read(thread_id, mode='page', **options):
            calls.append((thread_id, mode, options))
            return {'rows': []}
        self.server.bridge.timeline_read = timeline_read
        path = '/api/sessions/' + THREAD + '/timeline?limit=20&before=epoch.key'
        self.assertEqual(self.request('GET', path)[0], 401)
        self.assertEqual(calls, [])
        auth = self.login()
        self.assertEqual(self.request('GET', path, headers=auth)[0], 200)
        self.assertEqual(calls[-1], (THREAD, 'page', {'limit': 20, 'before': 'epoch.key'}))
        path = '/api/sessions/' + THREAD + '/detail?key=epoch.key&offset=16000&version=v'
        self.assertEqual(self.request('GET', path, headers=auth)[0], 200)
        self.assertEqual(calls[-1][1:], ('detail', {'cursor': 'epoch.key', 'offset': 16000, 'version': 'v'}))

    def test_notification_route_is_authenticated_and_csrf_protected(self):
        class NotificationsFixture:
            def policy(self, thread, host, value):
                return {'available': True, 'watching': value['requests']=='on', 'notifyOnCompletion': value['completion']=='on'}
            def defaults(self, value=None):
                return value or {'requests':True,'completion':False}
        self.server.notifications = NotificationsFixture()
        self.server.bridge.host = 'local'
        path = '/api/sessions/'+THREAD+'/notifications'
        self.assertEqual(self.request('GET', path)[0], 401)
        auth = self.login()
        self.assertEqual(self.request('POST', path, {'requests':'on','completion':'off'}, {'Cookie': auth['Cookie']})[0], 403)
        status, _, value = self.request('POST', path, {'requests':'on','completion':'off'}, auth)
        self.assertEqual(status, 200)
        self.assertTrue(value['watching'])
        self.assertFalse(value['notifyOnCompletion'])
        status, _, value = self.request('POST', path, {'requests':'on','completion':'on'}, auth)
        self.assertEqual(status, 200)
        self.assertTrue(value['notifyOnCompletion'])

        defaults = '/api/notifications/defaults'
        self.assertEqual(self.request('GET', defaults)[0], 401)
        self.assertEqual(self.request('POST', defaults, {'requests':False,'completion':True}, {'Cookie':auth['Cookie']})[0], 403)
        self.assertEqual(self.request('POST', defaults, {'requests':False,'completion':True}, auth)[0], 200)

    def test_formula_css_fonts_and_path_boundary(self):
        conn = http.client.HTTPConnection('127.0.0.1', self.port, timeout=3)
        try:
            for path, mime in [('/vendor/katex/katex.min.css', 'text/css'),
                               ('/vendor/katex/fonts/KaTeX_Main-Regular.woff2', 'font/woff2')]:
                conn.request('GET', path)
                response = conn.getresponse()
                self.assertEqual(response.status, 200)
                self.assertIn(mime, response.getheader('Content-Type'))
                self.assertTrue(response.read())
            conn.request('GET', '/vendor/katex/fonts/../../../../.local/config.json')
            response = conn.getresponse()
            self.assertNotEqual(response.status, 200)
            response.read()
        finally:
            conn.close()

    def test_startup_does_not_require_reverse_dns(self):
        from unittest.mock import patch
        config = {'auth': {'mode': 'none'}, 'origins': []}
        with patch('socket.getfqdn', side_effect=AssertionError('Reverse DNS must not block startup')):
            server = GatewayServer(('127.0.0.1', 0), self.server.bridge, config, ROOT / 'web')
        try:
            self.assertEqual(server.server_name, '127.0.0.1')
            self.assertEqual(server.server_port, server.server_address[1])
        finally:
            server.server_close()

    def test_large_session_response_compression_and_negotiation(self):
        import gzip
        view = {'id': THREAD, 'turns': [{'messages': [{'text': '公式与历史内容 ' * 50000}]}]}
        self.server.bridge.view = lambda *args, **kwargs: view
        auth = self.login()
        for encoding, compressed in [('gzip, deflate, br', True), ('gzip;q=0', False), ('identity', False)]:
            with self.subTest(encoding=encoding):
                conn = http.client.HTTPConnection('127.0.0.1', self.port, timeout=3)
                try:
                    conn.request('GET', '/api/sessions/'+THREAD, headers={**auth, 'Accept-Encoding': encoding})
                    response = conn.getresponse()
                    self.assertEqual(response.status, 200)
                    body = response.read()
                    self.assertEqual(len(body), int(response.getheader('Content-Length')))
                    if compressed:
                        self.assertEqual(response.getheader('Content-Encoding'), 'gzip')
                        self.assertIn('Accept-Encoding', response.getheader('Vary'))
                        self.assertLess(len(body), 10000)
                        body = gzip.decompress(body)
                    else:
                        self.assertIsNone(response.getheader('Content-Encoding'))
                    self.assertEqual(json.loads(body), view)
                finally:
                    conn.close()

    def test_auth_csrf_origin_host_and_logout(self):
        self.assertEqual(self.request('GET', '/api/sessions')[0], 401)
        self.assertEqual(self.request('GET', '/api/sessions/'+THREAD+'/events')[0], 401)
        auth = self.login()
        self.assertEqual(self.request('GET', '/api/sessions', headers=auth)[0], 200)
        self.assertEqual(self.request('POST', '/api/logout', {}, {**auth, 'X-CSRF-Token': 'wrong'})[0], 403)
        self.assertEqual(self.request('POST', '/api/logout', {}, {**auth, 'Origin': 'https://evil.example'})[0], 403)
        self.assertEqual(self.request('GET', '/api/sessions', headers={**auth, 'Host': 'evil.example'})[0], 403)
        self.assertEqual(self.request('POST', '/api/logout', {}, auth)[0], 200)
        self.assertEqual(self.request('GET', '/api/sessions', headers=auth)[0], 401)

    def test_list_cache_identity_is_opaque_and_bound_to_authenticated_session(self):
        self.assertNotIn('listCacheIdentity', self.request('GET', '/api/auth')[2])
        first = self.login()
        one = self.request('GET', '/api/auth', headers=first)[2]
        self.assertEqual(len(one['listCacheIdentity']), 64)
        self.assertNotIn(one['csrf'], one['listCacheIdentity'])
        self.assertEqual(self.request('GET', '/api/auth', headers=first)[2]['listCacheIdentity'], one['listCacheIdentity'])
        second = self.login()
        two = self.request('GET', '/api/auth', headers=second)[2]
        self.assertNotEqual(two['listCacheIdentity'], one['listCacheIdentity'])
        self.assertEqual(self.request('POST', '/api/logout', {}, first)[0], 200)
        self.assertNotIn('listCacheIdentity', self.request('GET', '/api/auth', headers=first)[2])

    def test_wrong_password_and_explicit_passwordless(self):
        self.assertEqual(self.request('POST', '/api/login', {'username': 'admin', 'password': 'wrong'})[0], 403)
        self.server.auth = Auth({'mode': 'none'})
        self.assertEqual(self.request('GET', '/api/sessions')[0], 401)
        status, _, body = self.request('POST', '/api/login', {})
        self.assertEqual(status, 200)
        self.assertTrue(body['csrf'])

    def test_external_origin_has_secure_cookie_and_poll_transport(self):
        host = 'test-gateway.trycloudflare.com'
        origin = 'https://' + host
        self.server.origins.add(origin)
        self.server.hosts.add(host)
        self.server.secure_hosts.add(host)
        headers = {'Host': host, 'Origin': origin}
        status, _, body = self.request('GET', '/api/auth', headers=headers)
        self.assertEqual(body['transport'], 'poll')
        self.assertIn('deviceProof', body)
        headers['X-CMB-Device'] = DeviceSigner().sign(self.server, origin, 'POST', '/api/login')
        status, response_headers, body = self.request('POST', '/api/login', {'username': 'admin', 'password': 'correct password test'}, headers)
        self.assertEqual(status, 200)
        self.assertIn('; Secure', response_headers['Set-Cookie'])

    def test_poll_is_authenticated_and_returns_current_state(self):
        session = LiveSession(THREAD)
        session.state = state()
        session.connected = True
        self.server.bridge.session = lambda *a, **k: session
        self.server.bridge.view = lambda *a, **k: session.view()
        self.assertEqual(self.request('GET', '/api/sessions/'+THREAD+'/poll?after=-1')[0], 401)
        auth = self.login()
        finished = threading.Event()
        process_request = self.server.process_request_thread
        def complete_request(*args):
            try:
                process_request(*args)
            finally:
                finished.set()
        self.server.process_request_thread = complete_request
        status, _, value = self.request('GET', '/api/sessions/'+THREAD+'/poll?after=-1', headers=auth)
        self.assertEqual(status, 200)
        self.assertEqual(value['state']['id'], THREAD)
        self.assertTrue(finished.wait(3), 'Poll request did not finish cleanup')
        self.assertEqual(session.viewers, 0)

    def test_api_cannot_execute_arbitrary_rpc_or_read_files(self):
        auth = self.login()
        self.assertEqual(self.request('POST', '/api/rpc', {'method': 'arbitrary'}, auth)[0], 404)
        self.assertEqual(self.request('GET', '/.local/config.json', headers=auth)[0], 404)


if __name__ == '__main__':
    unittest.main()
