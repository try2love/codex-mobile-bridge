"""Tests for Antigravity dual-pool account quota details and reminder alerts."""
import json
from pathlib import Path
import tempfile
import time
import unittest
from unittest import mock

from bridge.clients.antigravity.accounts import AntigravityAccounts
from bridge.clients.antigravity.adapter import Antigravity
from bridge.clients.antigravity.quota import account_usage
from bridge.clients.errors import BridgeUnavailable
from bridge.clients.manager import DesktopSessions
from bridge.features.accounts.monitor import AccountMonitor, DEFAULTS, events

ROOT = Path(__file__).resolve().parents[1]


class FakeBridge:
    def __init__(self, root):
        self.root = Path(root)
        self.data_dir = self.root / 'data'
        self.data_dir.mkdir(parents=True, exist_ok=True)
        self.accounts_root = self.root / 'codex-accounts'
        self.accounts_root.mkdir(parents=True, exist_ok=True)
        self.host = 'local'
        self.index = {'accounts': []}
        self.account = mock.Mock(read=mock.Mock(return_value={'visible': False}))
        self.accounts = mock.Mock()
        self.lock = __import__('threading').RLock()

    def observation_enabled(self):
        return True


class FakeCodexAccountManager:
    def __init__(self, root):
        self.bridge = FakeBridge(root)
        self.root = self.bridge.accounts_root
        self.lock = self.bridge.lock
        self.index = {'accounts': []}
        self.reset_dynamic_enabled = False
        self.reset_forecast = mock.Mock()
        self.updates = mock.Mock()
        self.info = mock.Mock(
            current=mock.Mock(return_value={}),
            current_login=mock.Mock(return_value=None),
            identity=None,
            entries={},
            source_stamp=mock.Mock(return_value='s0'),
        )

    def check_ready(self):
        return True


def _sample_quota_raw(*, gemini_5h=0.521, third_party_5h=1.0, reset_gemini='2026-12-13T18:00:00Z', reset_3p=None):
    b_3p_5h = {'bucketId': '3p-5h', 'window': '5h', 'remainingFraction': third_party_5h}
    if reset_3p:
        b_3p_5h['resetTime'] = reset_3p
    return {
        'groups': [
            {
                'displayName': 'Gemini Models',
                'description': 'Models within this group: Gemini 4 Neon, Orchestrator (Neon)',
                'buckets': [
                    {'bucketId': 'gemini-5h', 'window': '5h', 'remainingFraction': gemini_5h, 'resetTime': reset_gemini},
                    {'bucketId': 'gemini-weekly', 'window': 'weekly', 'remainingFraction': 0.88, 'resetTime': '2026-12-20T00:00:00Z'},
                ],
            },
            {
                'displayName': 'Claude and GPT models',
                'description': 'Models within this group: Claude Opus 5.5, Claude Sonnet 5.5',
                'buckets': [
                    b_3p_5h,
                    {'bucketId': '3p-weekly', 'window': 'weekly', 'remainingFraction': 1.0},
                ],
            },
        ]
    }


class AntigravityAccountQuotaTests(unittest.TestCase):
    def setUp(self):
        (ROOT / '.tmp').mkdir(exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()
        self.home = self.root / 'home'
        self.home.mkdir()

    def test_account_usage_projects_dual_pools_and_stale_errors(self):
        snap = {
            'status': 'ready',
            'checkedAt': 1797150586.0,
            'groups': [
                {
                    'name': 'Gemini Models',
                    'models': ['Gemini 4 Neon'],
                    'windows': [{'id': 'gemini-5h', 'kind': '5h', 'windowDurationMins': 300, 'remainingPercent': 52.1, 'resetsAt': 1797161916.0}],
                }
            ],
        }
        ready = account_usage(snap)
        self.assertEqual(ready['status'], 'ready')
        self.assertEqual(ready['checkedAt'], 1797150586.0)
        self.assertEqual(ready['limits'][0]['id'], 'gemini-models')
        self.assertEqual(ready['limits'][0]['windows'][0]['remainingPercent'], 52.1)

        stale = account_usage({**snap, 'status': 'stale'})
        self.assertEqual(stale['status'], 'error')
        self.assertTrue(stale['limits'])
        self.assertIn('重试', stale['error'])

        missing = account_usage({'status': 'unavailable', 'groups': []})
        self.assertEqual(missing['status'], 'unavailable')
        self.assertEqual(missing['limits'], [])

    def test_antigravity_accounts_details_and_manager_dispatch_preserve_vault_boundary(self):
        vault = mock.Mock()
        vault.read.return_value = 'fixture-secret'
        adapter = Antigravity(self.root / 'gw', home=self.home)
        self.addCleanup(adapter.close)
        native_rows = {
            'accounts': [{
                'id': 'app:hash1',
                'surface': 'app',
                'name': 'APP · Demo User',
                'email': 'demo@example.test',
                'kind': 'official',
                'saved': False,
                'canReadQuota': True,
            }],
            'activeIds': ['app:hash1'],
            'activeId': 'app:hash1',
            'capabilities': {'addApi': False, 'quota': True},
            'message': '',
        }

        with mock.patch('bridge.clients.antigravity.accounts.Path.home', return_value=self.home), \
                mock.patch('bridge.clients.antigravity.accounts.NativeCredentials', return_value=vault), \
                mock.patch('bridge.clients.antigravity.accounts.login_processes', return_value=[]):
            store = AntigravityAccounts(
                self.root / 'saved-accounts',
                self.home,
                lambda: native_rows,
                quota_reader=lambda surface='app', refresh=False: adapter.account_quota(surface=surface, refresh=refresh),
            )
            gem = self.home / '.gemini'
            gem.mkdir(parents=True, exist_ok=True)
            for fname in ('jetski-standalone-oauth-token', 'antigravity-cli/antigravity-oauth-token', 'antigravity/antigravity-oauth-token'):
                p = gem / fname
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_text(json.dumps({'email': 'demo@example.test'}), encoding='utf-8')
            with mock.patch('bridge.clients.antigravity.accounts.identity', return_value='demo@example.test'):
                pub = store.import_current('Work Profile')
            saved_id = pub['accounts'][0]['id']
            self.assertTrue(pub['capabilities']['quota'])
            self.assertTrue(pub['accounts'][0]['canReadQuota'])
            vault.reset_mock()

            def fake_rpc(method, payload=None, *, surface='app', expected_identity=None, return_identity=False):
                if method == 'GetUserStatus':
                    return {'userStatus': {'email': 'demo@example.test', 'name': 'Demo'}}
                if method == 'RetrieveUserQuotaSummary':
                    return {'response': _sample_quota_raw(gemini_5h=0.42)}
                return {}

            with mock.patch.object(adapter.cli, 'available', return_value=True), \
                    mock.patch.object(adapter.cli, 'source_identity', return_value='pid-1'), \
                    mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=fake_rpc):
                detailed = store.details(saved_id, refresh=True)
                # Vault never touched during public/details quota reads
                vault.read.assert_not_called()
                row = next(r for r in detailed['accounts'] if r['id'] == saved_id)
                self.assertEqual(row['usage']['status'], 'ready')
                self.assertEqual(len(row['usage']['limits']), 2)
                self.assertEqual(row['usage']['limits'][0]['windows'][0]['remainingPercent'], 42.0)

                # Subsequent error keeps previous cached limits with status='error'
                with mock.patch.object(adapter.cli, 'quota_snapshot', side_effect=BridgeUnavailable('down')):
                    errored = store.details(saved_id, refresh=True)
                err_row = next(r for r in errored['accounts'] if r['id'] == saved_id)
                self.assertEqual(err_row['usage']['status'], 'error')
                self.assertEqual(len(err_row['usage']['limits']), 2)

            # DesktopSessions manager routes antigravity operation='details'
            with mock.patch.object(adapter.cli, 'available', return_value=False):
                sessions = DesktopSessions(self.root / 'ds', FakeBridge(self.root), gateway_running=False)
            self.addCleanup(sessions.close)
            sessions.bridge.accounts.monitor = AccountMonitor(FakeCodexAccountManager(self.root))
            saved = sessions.bridge.accounts.monitor.account_number(
                AntigravityAccounts.reminder_identity(native_rows['accounts'][0]), create=True)
            sessions.adapters['antigravity'] = adapter
            adapter.accounts = lambda: native_rows
            with mock.patch.object(adapter.cli, 'available', return_value=True), \
                    mock.patch.object(adapter.cli, 'source_identity', return_value='pid-1'), \
                    mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=fake_rpc):
                out = sessions.client_accounts('antigravity', {'operation': 'details', 'id': 'app:hash1', 'refresh': True})
                self.assertEqual(out['provider'], 'antigravity')
                self.assertEqual(out['accounts'][0]['quotaNumber'], saved)
                self.assertEqual(out['accounts'][0]['usage']['limits'][0]['windows'][0]['remainingPercent'], 42.0)

    def test_temporary_unavailability_preserves_known_quota_but_never_reports_it_as_fresh(self):
        email = 'test@example.invalid'
        metadata = mock.Mock(return_value={'accounts': [{'email': email, 'surface': 'app', 'id': 'app:fixture'}]})
        unavailable = {'email': email, 'snapshot': {'status': 'unavailable'}}
        ready = {'email': email, 'snapshot': {'status': 'ready', 'checkedAt': 1000,
            'groups': [{'name': 'A', 'windows': [{'kind': '5h', 'remainingPercent': 41}]}]}}
        store = AntigravityAccounts(self.root / 'cold', self.home, metadata,
                                    quota_reader=mock.Mock(side_effect=[unavailable, ready, unavailable]))
        def read():
            return store.details('app:fixture', True)['accounts'][0]['usage']
        self.assertEqual(read()['status'], 'unavailable')
        previous = read()
        self.assertEqual(previous['status'], 'ready')
        failed = read()
        self.assertEqual(failed['status'], 'error')
        self.assertEqual(failed['limits'], previous['limits'])
        self.assertEqual(failed['checkedAt'], 1000)
        self.assertEqual(metadata.call_count, 3)

    def test_mobile_only_low_quota_with_disabled_codex_and_cold_adapter(self):
        from bridge.features.notifications.channels import Notifications
        from bridge.clients.manager import ClientAdapters, DesktopSessions
        from types import SimpleNamespace
        mgr = FakeCodexAccountManager(self.root)
        mgr.bridge.observation_enabled = lambda: False
        (mgr.bridge.data_dir / 'notifications.json').write_text(json.dumps({'mobileEnabled': True}))
        monitor = AccountMonitor(mgr)
        monitor.configure({'lowQuota': True})
        adapters = ClientAdapters()
        active = set()
        sessions = SimpleNamespace(adapters=adapters, gateway_running=False, enabled=lambda key: key in active,
                                   closed=monitor.closed, client_cache=(0, {'clients': []}))
        reader = mock.Mock(return_value=[None, {'id': 'antigravity:test', 'usage': {
            'status': 'ready', 'updatedAt': time.time(), 'limits': [{'id': 'pool', 'name': 'Gemini',
                'windows': [{'kind': '5h', 'remainingPercent': 4, 'resetsAt': int(time.time()) + 600}]}]}}])
        adapters.defer('antigravity', lambda: SimpleNamespace(quota_snapshots=reader))
        monitor.desktop_quota_reader = lambda: DesktopSessions.antigravity_quota_snapshots(sessions)
        manager = Notifications(None, mgr.bridge.data_dir, desktop_sessions=sessions)
        self.addCleanup(manager.close)
        monitor.mobile_quota = manager.quota_notice
        monitor.scan()
        reader.assert_not_called()
        active.add('antigravity')
        monitor.scan()
        reader.assert_not_called()
        sessions.gateway_running = True
        monitor.scan()
        monitor.scan()
        events = manager.mobile_snapshot()['events']
        self.assertEqual([(e['kind'], e['provider'], e['threadId']) for e in events], [('lowQuota', 'antigravity', '')])
        self.assertNotIn('antigravity:test', json.dumps(events))
        active.clear()
        monitor.scan()
        self.assertEqual(reader.call_count, 2)
        self.assertEqual(manager.mobile_snapshot()['events'], [])

    def test_distinct_pools_do_not_compare_each_others_previous_measurements(self):
        now = time.time()
        def usage(reset):
            return account_usage({'status':'ready', 'checkedAt':now, 'groups':[
                {'name':name,'windows':[{'id':name,'kind':'5h','remainingPercent':pct,'resetsAt':reset}]}
                for name,pct in [('模型一',100),('模型二',5)]]})
        monitor = AccountMonitor(FakeCodexAccountManager(self.root))
        monitor.configure({'quotaReset': True})
        with mock.patch.object(monitor, 'deliver') as delivery:
            monitor.observe('antigravity:one', usage(now+60))
            monitor.observe('antigravity:one', usage(now+120))
            self.assertEqual(len(monitor.previous['antigravity:one']), 2)
            delivery.assert_not_called()

    def test_monitor_alerts_antigravity_low_quota_and_reset_to_full(self):
        mgr = FakeCodexAccountManager(self.root)
        # Enable a notification channel + both quota reminders
        (mgr.bridge.data_dir / 'notifications.json').write_text(
            json.dumps({'barkEnabled': True, 'barkKey': 'fixture'}),
            encoding='utf-8',
        )
        monitor = AccountMonitor(mgr)
        monitor.configure({'lowQuota': True, 'quotaReset': True, 'quotaDetails': True})

        adapter = Antigravity(self.root / 'gw', home=self.home)
        self.addCleanup(adapter.close)

        now = time.time()
        reset_ts = time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime(now + 3600))
        state = {'gemini_5h': 0.08, 'reset_gemini': reset_ts, 'user': 'demo@example.test'}

        def fake_rpc(method, payload=None, *, surface='app', expected_identity=None, return_identity=False):
            if method == 'GetUserStatus':
                return {'userStatus': {'email': state['user'], 'name': 'Demo'}}
            if method == 'RetrieveUserQuotaSummary':
                return {'response': _sample_quota_raw(
                    gemini_5h=state['gemini_5h'],
                    reset_gemini=state['reset_gemini'],
                )}
            return {}

        # Stub DesktopSessions helper via callback injection cleanly (without bridge.features -> bridge.clients edge)
        monitor.desktop_quota_reader = adapter.quota_snapshots

        with mock.patch.object(adapter.cli, 'available', side_effect=lambda s='app': s == 'app'), \
                mock.patch.object(adapter.cli, 'source_identity', return_value='pid-1'), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=fake_rpc), \
                mock.patch('bridge.features.accounts.monitor.publish_bark') as bark:
            # 1. Initial scan: Gemini 5h is 8% -> triggers Antigravity lowQuota reminder once
            monitor.scan()
            monitor.scan()
            self.assertEqual(bark.call_count, 1)
            self.assertEqual(bark.call_args.args[1], 'Antigravity 5 小时额度偏低')
            self.assertIn('Gemini Models', bark.call_args.args[2])

            # 2. Quota resets to 100% and server drops resetTime (resetsAt=None) -> triggers quotaReset once!
            adapter.cli._quota_cache.clear()
            state['gemini_5h'] = 1.0
            state['reset_gemini'] = None
            monitor.scan()
            monitor.scan()
            self.assertEqual(bark.call_count, 2)
            self.assertEqual(bark.call_args.args[1], 'Antigravity 5 小时额度已回满')
            self.assertIn('8% → 100%', bark.call_args.args[2])


if __name__ == '__main__':
    unittest.main()
