"""Targeted regressions for core backend manager, HTTP/WS, notifications, assets, and providers."""
import base64
import http.client
import io
import json
import os
import socket
import stat
import tempfile
import threading
import unittest
import urllib.error
import uuid
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

from bridge.api import assets, httpd, updates
from bridge.clients.errors import DesktopInternalError
from bridge.clients.manager import DesktopSessions, DesktopWorkspace
from bridge.features.notifications.channels import Notifications, publish, write_json

ROOT = Path(__file__).resolve().parents[1]


class _FakeHTTPError(urllib.error.HTTPError):
    def __init__(self, code=500, body=b'{}', headers=None):
        super().__init__('https://example.test', code, 'err', headers or {}, io.BytesIO(body))
        self.closed = False

    def close(self):
        self.closed = True
        super().close()


class CoreManagerRegressionTests(unittest.TestCase):
    def setUp(self):
        (ROOT / '.tmp').mkdir(exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(self.temp.cleanup)
        self.manager = DesktopSessions(self.temp.name)
        self.addCleanup(self.manager.close)
        self.manager.config.setdefault('enabled', {}).update({
            'antigravity': True, 'claude': True, 'deepseek': True, 'zcode': True,
        })

    def _mock_antigravity(self, *, queued_by_sid=None, available_surfaces=None, rows=None):
        queued_by_sid = {} if queued_by_sid is None else queued_by_sid
        available_surfaces = {'app'} if available_surfaces is None else set(available_surfaces)
        rows = {} if rows is None else rows
        hooks = SimpleNamespace(get_queued_items=lambda sid: list(queued_by_sid.get(sid, [])))
        cli = SimpleNamespace(
            available=lambda surface: surface in available_surfaces,
            resolve_model_display=lambda surface, m, e: (m, e, m),
            overlay_live_quota=lambda surface, value: value,
        )
        store = SimpleNamespace(resolve_session=lambda sid: rows.get(sid))
        adapter = SimpleNamespace(
            directory=Path(self.temp.name) / 'desktop-sessions' / 'antigravity',
            home=Path(self.temp.name) / 'agy-home',
            hooks=hooks,
            cli=cli,
            store=store,
            _settings={},
            _session=lambda raw: {**raw, 'capabilities': {'rename': raw['surfaceDirKey'] in available_surfaces}},
            status=lambda: {'connected': bool(available_surfaces)},
            account_scope=lambda: 'agy-account',
            close=lambda: None,
            call=Mock(return_value={'status': 'accepted'}),
        )
        adapter.directory.mkdir(parents=True, exist_ok=True)
        self.manager.adapters['antigravity'] = adapter
        return adapter

    def test_p0_2_requests_scoping_and_hook_queue_drain_unblock_revert_and_archive(self):
        sid_a = '11111111-1111-4111-8111-111111111111'
        sid_b = '22222222-2222-4222-8222-222222222222'
        queued = {sid_a: [{'id': 'q1', 'text': 'hi', 'mode': 'queue'}]}
        adapter = self._mock_antigravity(queued_by_sid=queued)
        adapter.call.return_value = {'status': 'queued', 'id': 'q1', 'delivery': 'hook-queue'}
        res = self.manager.call('antigravity', 'send', sid_a, {'id': str(uuid.uuid4()), 'text': 'hi', 'mode': 'queue'})
        self.assertEqual(res['status'], 'queued')
        # request_scopes remains untouched (reserved for Claude WSL); request_owners records attribution.
        self.assertIsNone(self.manager.db.execute(
            "SELECT name FROM sqlite_master WHERE name='request_scopes'").fetchone())
        self.assertEqual(self.manager.db.execute('SELECT provider, sid FROM request_owners').fetchone(),
                         ('antigravity', sid_a))

        # Live queued item on sid_a blocks revert on sid_a and archive on antigravity,
        # but NEVER blocks revert on sid_b or archive on claude.
        msg_hash = 'a' * 64
        with self.assertRaisesRegex(ValueError, '撤回'):
            self.manager.call('antigravity', 'revert', sid_a,
                              {'id': str(uuid.uuid4()), 'stepIndex': 0, 'messageId': msg_hash})
        adapter.call.return_value = {'status': 'accepted'}
        rev_b = self.manager.call('antigravity', 'revert', sid_b,
                                  {'id': str(uuid.uuid4()), 'stepIndex': 0, 'messageId': msg_hash})
        self.assertEqual(rev_b['status'], 'accepted')

        claude_adapter = SimpleNamespace(
            directory=Path(self.temp.name) / 'desktop-sessions' / 'claude',
            home=Path(self.temp.name) / 'claude-home',
            close=lambda: None,
            call=Mock(side_effect=lambda action, sid, body: (
                {'capabilities': {'archive': True, 'unarchive': True}, 'runtimeKnown': True,
                 'status': 'idle', 'archiveSafe': True, 'requests': [], 'archived': False}
                if action == 'archive-state' else {'status': 'confirmed', 'archived': True})),
        )
        claude_adapter.directory.mkdir(parents=True, exist_ok=True)
        self.manager.adapters['claude'] = claude_adapter
        with patch.object(self.manager, '_adapter_call', side_effect=[
            {'capabilities': {'archive': True, 'unarchive': True}, 'runtimeKnown': True,
             'status': 'idle', 'archiveSafe': True, 'requests': [], 'archived': False},
            {'status': 'confirmed', 'archived': True},
            {'capabilities': {'archive': True, 'unarchive': True}, 'runtimeKnown': True,
             'status': 'idle', 'archiveSafe': True, 'requests': [], 'archived': True},
        ]):
            archived = self.manager.call('claude', 'archive', 'claude-sid',
                                         {'id': str(uuid.uuid4()), 'archived': True})
            self.assertTrue(archived['archived'])

        # Fail-closed if adapter.hooks is unavailable.
        saved_hooks = adapter.hooks
        adapter.hooks = None
        with self.assertRaisesRegex(ValueError, '撤回'):
            self.manager.call('antigravity', 'revert', sid_a,
                              {'id': str(uuid.uuid4()), 'stepIndex': 0, 'messageId': msg_hash})
        adapter.hooks = saved_hooks

        # Once hook queue drains, sid_a revert and antigravity archive succeed.
        queued[sid_a].clear()
        rev_a = self.manager.call('antigravity', 'revert', sid_a,
                                  {'id': str(uuid.uuid4()), 'stepIndex': 0, 'messageId': msg_hash})
        self.assertEqual(rev_a['status'], 'accepted')

        # Legacy row with no owner remains conservatively blocking.
        self.manager.db.execute('INSERT INTO requests VALUES (?,?,?)',
                                ('legacy-unknown', 'fp', json.dumps({'status': 'unknown'})))
        self.manager.db.commit()
        with self.assertRaisesRegex(ValueError, '撤回'):
            self.manager.call('antigravity', 'revert', sid_a,
                              {'id': str(uuid.uuid4()), 'stepIndex': 0, 'messageId': msg_hash})

    def test_p0_5_antigravity_direct_goal_contract(self):
        adapter = self._mock_antigravity()
        adapter.call.return_value = {'status': 'accepted', 'delivery': 'native', 'operation': 'set'}
        res = self.manager.call('antigravity', 'goal', 'sid-1',
                                {'id': str(uuid.uuid4()), 'operation': 'set', 'objective': 'Ship release'})
        self.assertEqual(res['status'], 'accepted')
        with self.assertRaises(ValueError):
            self.manager.call('antigravity', 'goal', 'sid-1',
                              {'id': str(uuid.uuid4()), 'operation': 'pause', 'expected': {}})
        with self.assertRaises(ValueError):
            self.manager.call('antigravity', 'goal', 'sid-1',
                              {'id': str(uuid.uuid4()), 'operation': 'set', 'objective': '   '})
        with self.assertRaises(ValueError):
            self.manager.call('antigravity', 'goal', 'sid-1',
                              {'id': str(uuid.uuid4()), 'operation': 'set', 'objective': 'x' * 4001})
        # Other providers keep existing pause/resume/clear/edit + expected:dict contract.
        with self.assertRaises(ValueError):
            self.manager.call('deepseek', 'goal', 'sid-1',
                              {'id': str(uuid.uuid4()), 'operation': 'set', 'objective': 'Ship'})

    def test_p0_7_desktop_workspace_has_local_true_for_terminal_info(self):
        self.assertTrue(DesktopWorkspace.local)
        ws = DesktopWorkspace(self.manager, 'antigravity', 'sid-1', self.temp.name)
        info = ws.terminal('sid-1', 'owner-1', 'info', {})
        self.assertEqual(info['mode'], 'pty')
        self.assertEqual(info['host'], 'local')
        self.assertEqual(info['cwd'], self.temp.name)
        self.assertTrue(info['shell'])

    def test_p1_15_account_refresh_forwards_refresh_true_without_surface(self):
        self._mock_antigravity()
        with patch.object(self.manager, '_read', return_value={'models': [{'id': 'm1'}]}) as read, \
                patch.object(self.manager, '_account_model_identity', return_value='id-1'):
            self.manager.call('antigravity', 'account', None, {'refresh': True})
            read.assert_called_once_with('antigravity', 'account', None, {'refresh': True})

    def test_p1_16_catalog_models_preserves_antigravity_current_model_and_effort(self):
        sid = 'agy-sid-1'
        adapter = self._mock_antigravity(
            available_surfaces={'app'},
            rows={sid: {'id': sid, 'surfaceDirKey': 'app', 'cwd': self.temp.name}},
        )
        adapter._settings[sid] = {'model': 'gemini-4', 'effort': 'high'}
        catalog_value = {
            'models': [{'id': 'gemini-4', 'nativeModel': 'MODEL_G4', 'efforts': ['low', 'high']}],
            'cache': {'state': 'fresh', 'updatedAt': 1.0, 'identity': 'id-app'},
        }
        with patch.object(self.manager, '_model_identity', return_value='id-app'), \
                patch.object(self.manager, '_desktop_model_directory', return_value=catalog_value):
            result = self.manager._catalog_models('antigravity', sid, {})
        self.assertEqual(result['currentModel'], 'gemini-4')
        self.assertEqual(result['currentEffort'], 'high')
        self.assertTrue(result['capabilities']['effort'])

    def test_p1_19_antigravity_fallback_for_cold_or_over_300_sessions(self):
        sid = '33333333-3333-4333-8333-333333333333'
        row = {'id': sid, 'surfaceDirKey': 'app', 'cwd': self.temp.name, 'host': 'local', 'title': 'Old chat'}
        adapter = self._mock_antigravity(available_surfaces={'app'}, rows={sid: row})
        adapter.call.return_value = {'sessions': [], 'connected': True}
        meta = self.manager._metadata_row('antigravity', sid)
        self.assertEqual(meta['id'], sid)
        self.assertTrue(meta['capabilities']['rename'])
        ws = self.manager.workspace_bridge('antigravity', sid)
        self.assertEqual(ws.root, self.temp.name)

    def test_p2_4_model_live_checks_session_surface_only(self):
        sid_app = 'app-sid'
        sid_ide = 'ide-sid'
        self._mock_antigravity(
            available_surfaces={'app'},
            rows={
                sid_app: {'id': sid_app, 'surfaceDirKey': 'app'},
                sid_ide: {'id': sid_ide, 'surfaceDirKey': 'ide'},
            },
        )
        self.assertTrue(self.manager._model_live('antigravity', sid_app))
        self.assertFalse(self.manager._model_live('antigravity', sid_ide))

    def test_p2_4_account_switch_uses_readonly_discover_clients_fallback(self):
        self._mock_antigravity()
        fake_store = SimpleNamespace()
        self.manager.account_stores[('antigravity', str(self.manager.adapters['antigravity'].home))] = fake_store
        discovered = {'antigravity': {'installations': [{'surface': 'app', 'executable': '/bin/agy'}]}}
        with patch.object(self.manager, '_descriptor', return_value={'id': 'antigravity', 'installations': []}), \
                patch.object(self.manager, '_discovery_preferences', return_value={}, create=True), \
                patch('bridge.clients.discovery.discover_clients', return_value=discovered) as disc, \
                patch('bridge.clients.antigravity.account_switch.switch_account', return_value={'ok': True}) as sw:
            out = self.manager.client_accounts('antigravity', {'operation': 'switch', 'id': 'acc-1'})
        self.assertTrue(out['ok'])
        disc.assert_called_once()
        self.assertEqual(sw.call_args.args[2]['installations'], discovered['antigravity']['installations'])


class HttpUpdatesNotificationsHardeningTests(unittest.TestCase):
    def setUp(self):
        (ROOT / '.tmp').mkdir(exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(self.temp.cleanup)

    def test_p1_2_mobile_snapshot_handles_independent_desktop_instance_ids(self):
        instance_id = 'claude:' + 'a' * 32
        desktop_sessions = SimpleNamespace(
            client_cache=(0, {'clients': [{'id': instance_id, 'connected': True}]}),
            enabled=lambda provider: True,
        )
        notifications = Notifications(SimpleNamespace(), self.temp.name, desktop_sessions=desktop_sessions)
        self.addCleanup(notifications.close)
        snapshot = notifications._mobile_snapshot(0)
        by_id = {row['id']: row for row in snapshot['clients']}
        self.assertIn(instance_id, by_id)
        self.assertEqual(by_id[instance_id]['unread'], 0)

    def test_p2_3_write_json_creates_0600_and_push_worker_is_initialized(self):
        target = Path(self.temp.name) / 'secret.json'
        write_json(target, {'token': 'secret'})
        if os.name != 'nt':
            self.assertEqual(stat.S_IMODE(target.stat().st_mode), 0o600)
        notifications = Notifications(SimpleNamespace(), self.temp.name)
        self.assertIsNone(notifications.push_worker)
        notifications.close()

    def test_p1_4_updates_accepts_antigravity_and_zcode_terminals(self):
        tid = str(uuid.uuid4())
        for provider in ('antigravity', 'zcode'):
            specs = updates.parse_specs({'specs': [{
                'kind': 'terminal', 'provider': provider, 'entry': '', 'host': 'local',
                'id': 'sid-1', 'terminal': tid, 'mode': 'pty',
            }]})
            self.assertEqual(specs[0]['provider'], provider)

    def test_p2_3_updates_has_input_detects_buffered_rfile_bytes(self):
        a, b = socket.socketpair()
        self.addCleanup(a.close)
        self.addCleanup(b.close)
        a.settimeout(5)
        rfile = a.makefile('rb', -1)
        self.addCleanup(rfile.close)
        b.sendall(b'FRAME1FRAME2')
        self.assertEqual(rfile.read(6), b'FRAME1')
        handler = SimpleNamespace(connection=a, rfile=rfile)
        self.assertTrue(updates._has_input(handler))
        self.assertEqual(rfile.read(6), b'FRAME2')
        self.assertFalse(updates._has_input(handler))

    def test_p2_3_assets_cache_invalidates_on_mtime_change_and_no_dead_helper(self):
        self.assertFalse(hasattr(assets, '_versioned_url'))
        web = Path(self.temp.name) / 'web'
        (web / 'features/chat').mkdir(parents=True)
        for url, (src, _) in assets.STATIC.items():
            for rel in ((src,) if isinstance(src, str) else src):
                p = web / rel
                p.parent.mkdir(parents=True, exist_ok=True)
                if not p.exists():
                    p.write_text('/* asset */', encoding='utf-8')
        index = web / 'index.html'
        app = web / (assets.STATIC['/app.js'][0] if isinstance(assets.STATIC['/app.js'][0], str) else assets.STATIC['/app.js'][0][0])
        app.write_text('console.log("v1");', encoding='utf-8')
        index.write_text('<script src="/app.js"></script>', encoding='utf-8')
        assets.clear_asset_caches()
        first = assets.served_asset_bytes(web, '/')
        second = assets.served_asset_bytes(web, '/')
        self.assertEqual(first, second)
        app.write_text('console.log("v2-updated");', encoding='utf-8')
        st = app.stat()
        os.utime(app, ns=(st.st_atime_ns, st.st_mtime_ns + 1_000_000))
        third = assets.served_asset_bytes(web, '/')
        self.assertNotEqual(first, third)

    def test_p2_1_http_error_closed_across_clients(self):
        # ntfy publish
        err = _FakeHTTPError(500)
        with patch('bridge.features.notifications.channels.build_opener') as opener:
            opener.return_value.open.side_effect = err
            with self.assertRaises(urllib.error.HTTPError):
                publish({'topic': 'test', 'server': 'http://127.0.0.1:9'}, 't', 'b')
        self.assertTrue(err.closed)

        # DeepSeek adapter HTTP 500 -> DesktopInternalError + closes HTTPError
        from bridge.clients.deepseek.adapter import DeepSeek
        ds_dir = Path(self.temp.name) / 'ds'
        ds_home = Path(self.temp.name) / 'ds-home'
        profile = ds_home / 'profiles/desktop/cordis.patch.yml'
        profile.parent.mkdir(parents=True)
        profile.write_text('[]\n')
        ds = DeepSeek(ds_dir, ds_home)
        ds.ensure_installed()
        (ds_dir / 'endpoint.json').write_text(json.dumps({'port': 12345}))
        err500 = _FakeHTTPError(500, json.dumps({'error': 'boom', 'internal': True}).encode())
        with patch('urllib.request.build_opener') as opener:
            opener.return_value.open.side_effect = err500
            with self.assertRaises(DesktopInternalError):
                ds.call('list')
        self.assertTrue(err500.closed)

        # DeepSeek accounts._request handles fp=None HTTPError cleanly (Python 3.9 compat)
        from bridge.clients.deepseek import accounts as ds_accounts
        err_none_fp = urllib.error.HTTPError('http://127.0.0.1:9/api/v0/users/get_user_summary', 401, 'unauth', {}, None)
        with patch('bridge.clients.deepseek.accounts.urllib.request.build_opener') as opener:
            opener.return_value.open.side_effect = err_none_fp
            with self.assertRaisesRegex(ValueError, '登录已失效'):
                ds_accounts._request('/api/v0/users/get_user_summary', 'tok')

        # shared_relay Controller
        from bridge.features.network.shared_relay import Controller, RelayError
        err403 = _FakeHTTPError(403)
        with patch('urllib.request.build_opener') as opener:
            opener.return_value.open.side_effect = err403
            with self.assertRaises(RelayError):
                Controller(self.temp.name, test_http=True).request('http://127.0.0.1:9/relay', {})
        self.assertTrue(err403.closed)

        # cloud_account Controller
        from bridge.features.network.cloud_account import Controller as CloudController, CloudError
        err502 = _FakeHTTPError(502, b'{"code":"upstream"}')
        with patch('urllib.request.build_opener') as opener:
            opener.return_value.open.side_effect = err502
            with self.assertRaises(CloudError):
                CloudController(self.temp.name).request('https://cloud.example.test', '/v1/test')
        self.assertTrue(err502.closed)

    def test_p2_1_gateway_server_closes_owned_resources_on_bind_oserror(self):
        sock = socket.socket()
        sock.bind(('127.0.0.1', 0))
        sock.listen(1)
        port = sock.getsockname()[1]
        self.addCleanup(sock.close)
        bridge = SimpleNamespace(accounts=SimpleNamespace())
        cfg = {'auth': {'mode': 'none'}, 'origins': [f'http://127.0.0.1:{port}']}
        with patch('bridge.api.httpd.Auth.close', autospec=True) as auth_close, \
                patch('bridge.api.httpd.MobileUpdates.close', autospec=True) as upd_close, \
                patch('bridge.api.httpd.UpdateBroker.close', autospec=True) as broker_close:
            with self.assertRaises(OSError):
                httpd.GatewayServer(('127.0.0.1', port), bridge, cfg, ROOT / 'web', data_dir=self.temp.name)
        auth_close.assert_called_once()
        upd_close.assert_called_once()
        broker_close.assert_called_once()

    def test_p1_22_p1_4_p1_5_p2_3_httpd_routes_and_desktop_internal_500(self):
        bridge = SimpleNamespace(accounts=SimpleNamespace())
        bridge.for_host = lambda host: bridge
        server = httpd.GatewayServer(
            ('127.0.0.1', 0), bridge,
            {'auth': {'mode': 'password', 'password': 'secret'}, 'origins': []},
            ROOT / 'web', data_dir=self.temp.name,
        )
        port = server.server_address[1]
        origin = f'http://127.0.0.1:{port}'
        server.origins.add(origin)
        server.hosts.add(f'127.0.0.1:{port}')
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        self.addCleanup(server.desktop_sessions.close)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)

        token, session = server.auth.new_session('127.0.0.1', 'test')
        headers = {
            'Host': f'127.0.0.1:{port}',
            'Origin': origin,
            'Cookie': f'{server.auth.cookie_name}={token}',
            'X-CSRF-Token': session['csrf'],
        }

        def req(method, path):
            conn = http.client.HTTPConnection('127.0.0.1', port, timeout=3)
            try:
                conn.request(method, path, headers=headers)
                resp = conn.getresponse()
                return resp.status, json.loads(resp.read())
            finally:
                conn.close()

        # P1-22: GET /api/desktop-sessions/antigravity/tasks?sessionId=s1&id=swarm:board
        server.desktop_sessions.config.setdefault('enabled', {})['antigravity'] = True
        with patch.object(server.desktop_sessions, 'call', return_value={'task': {'id': 'swarm:board'}, 'detail': {}}) as call:
            status, payload = req('GET', '/api/desktop-sessions/antigravity/tasks?sessionId=s1&id=swarm:board')
        self.assertEqual(status, 200)
        self.assertEqual(payload['task']['id'], 'swarm:board')
        call.assert_called_once_with('antigravity', 'tasks', 's1', {'taskId': 'swarm:board'})

        # P2-3: DesktopInternalError -> HTTP 500 with code=desktop_internal
        server.desktop_sessions.config['enabled']['deepseek'] = True
        with patch.object(server.desktop_sessions, 'call', side_effect=DesktopInternalError('boom')):
            status, payload = req('GET', '/api/desktop-sessions/deepseek/list')
        self.assertEqual(status, 500)
        self.assertEqual(payload['code'], 'desktop_internal')

        # P1-5: Codex WS terminal checks host entry (codex:<id>) rather than hardcoded 'codex'
        codex_entry = 'codex:' + 'b' * 32
        checked = []
        def fake_require(name):
            checked.append(name)
            if name == 'codex':
                raise ValueError('default codex disabled')
        ws_headers = {
            'Host': f'127.0.0.1:{port}',
            'Origin': origin,
            'Cookie': f'{server.auth.cookie_name}={token}',
            'Upgrade': 'websocket',
            'Connection': 'Upgrade',
            'Sec-WebSocket-Key': base64.b64encode(os.urandom(16)).decode(),
            'Sec-WebSocket-Version': '13',
            'Sec-WebSocket-Protocol': 'terminal.v1, ' + session['csrf'],
        }
        tid = '11111111-1111-4111-8111-111111111111'
        with patch.object(server.desktop_sessions, 'require_enabled', side_effect=fake_require), \
                patch('bridge.api.terminal_ws.serve', side_effect=lambda handler, *a: handler.output(200, {'upgraded': True})):
            conn = http.client.HTTPConnection('127.0.0.1', port, timeout=3)
            try:
                conn.request('GET', f'/api/sessions/{tid}/terminal?host={codex_entry}&id={tid}&after=0', headers=ws_headers)
                resp = conn.getresponse()
                self.assertEqual(resp.status, 200)
                resp.read()
            finally:
                conn.close()
        self.assertEqual(checked, [codex_entry])

        # P1-4: Desktop terminal WS upgrade matches antigravity and zcode
        for provider in ('antigravity', 'zcode'):
            fake_ws_bridge = SimpleNamespace(identifier=tid)
            with patch.object(server.desktop_sessions, 'workspace_bridge', return_value=fake_ws_bridge), \
                    patch('bridge.api.terminal_ws.serve', side_effect=lambda handler, *a: handler.output(200, {'provider': provider})):
                conn = http.client.HTTPConnection('127.0.0.1', port, timeout=3)
                try:
                    conn.request('GET', f'/api/desktop-sessions/{provider}/terminal?sessionId=s1&id={tid}&after=0', headers=ws_headers)
                    resp = conn.getresponse()
                    self.assertEqual(resp.status, 200)
                    self.assertEqual(json.loads(resp.read())['provider'], provider)
                finally:
                    conn.close()


if __name__ == '__main__':
    unittest.main()
