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
            sessions.adapters['antigravity'] = adapter
            adapter.accounts = lambda: native_rows
            with mock.patch.object(adapter.cli, 'available', return_value=True), \
                    mock.patch.object(adapter.cli, 'source_identity', return_value='pid-1'), \
                    mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=fake_rpc):
                out = sessions.client_accounts('antigravity', {'operation': 'details', 'id': 'app:hash1', 'refresh': True})
                self.assertEqual(out['provider'], 'antigravity')
                self.assertEqual(out['accounts'][0]['usage']['limits'][0]['windows'][0]['remainingPercent'], 42.0)

    def test_monitor_alerts_antigravity_low_quota_and_reset_to_full(self):
        mgr = FakeCodexAccountManager(self.root)
        # Enable a notification channel + both quota reminders
        (mgr.bridge.data_dir / 'notifications.json').write_text(
            json.dumps({'barkEnabled': True, 'barkKey': 'fixture'}),
            encoding='utf-8',
        )
        monitor = AccountMonitor(mgr)
        monitor.configure({'lowQuota': True, 'quotaReset': True})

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
            self.assertEqual(bark.call_args.args[1], 'Antigravity 额度不足')
            self.assertIn('Gemini Models (5h)', bark.call_args.args[2])

            # 2. Quota resets to 100% and server drops resetTime (resetsAt=None) -> triggers quotaReset once!
            adapter.cli._quota_cache.clear()
            state['gemini_5h'] = 1.0
            state['reset_gemini'] = None
            monitor.scan()
            monitor.scan()
            self.assertEqual(bark.call_count, 2)
            self.assertEqual(bark.call_args.args[1], 'Antigravity 额度已恢复')
            self.assertIn('100.0%', bark.call_args.args[2])

    def test_monitor_runs_antigravity_reminders_when_codex_observation_is_disabled(self):
        mgr = FakeCodexAccountManager(self.root)
        mgr.bridge.observation_enabled = lambda: False
        mgr.check_ready = mock.Mock(side_effect=AssertionError('Codex scan must stay gated off'))
        (mgr.bridge.data_dir / 'notifications.json').write_text(
            json.dumps({'barkEnabled': True, 'barkKey': 'fixture'}),
            encoding='utf-8',
        )
        monitor = AccountMonitor(mgr)
        monitor.continuation.scan = mock.Mock(side_effect=AssertionError('Codex continuation must stay gated off'))
        monitor.configure({'lowQuota': True, 'quotaReset': True, 'desktopUpdate': True})

        now = time.time()
        snapshots = [{
            'id': 'antigravity:hash-codex-off',
            'accountKey': 'hash-codex-off',
            'label': 'Antigravity (APP)',
            'usage': {
                'source': 'native',
                'status': 'ready',
                'checkedAt': now,
                'updatedAt': now,
                'limits': [{
                    'id': 'gemini-models',
                    'name': 'Gemini Models',
                    'windows': [{'kind': '5h', 'remainingPercent': 5.0, 'resetsAt': now + 3600}],
                }],
            },
        }]
        monitor.desktop_quota_reader = mock.Mock(return_value=snapshots)

        with mock.patch('bridge.features.accounts.monitor.publish_bark') as bark:
            monitor.scan()
        self.assertEqual(bark.call_count, 1)
        self.assertEqual(bark.call_args.args[1], 'Antigravity 额度不足')
        mgr.check_ready.assert_not_called()
        monitor.continuation.scan.assert_not_called()

    def test_manager_antigravity_quota_snapshots_respects_enabled_gateway_and_closed(self):
        bridge = FakeBridge(self.root)
        sessions = DesktopSessions(self.root / 'ds-gate', bridge, gateway_running=True)
        self.addCleanup(sessions.close)
        fake_adapter = mock.Mock()
        fake_adapter.quota_snapshots.return_value = [{'id': 'antigravity:h1', 'usage': {'status': 'ready'}}]
        sessions.adapters['antigravity'] = fake_adapter

        # Codex enabled by default, Antigravity disabled -> must NOT poll Antigravity
        sessions.config.setdefault('enabled', {})['codex'] = True
        sessions.config['enabled']['antigravity'] = False
        self.assertEqual(sessions.antigravity_quota_snapshots(), [])
        fake_adapter.quota_snapshots.assert_not_called()

        # Enable Antigravity with gateway running -> polls adapter
        sessions.config['enabled']['antigravity'] = True
        self.assertEqual(len(sessions.antigravity_quota_snapshots()), 1)
        self.assertEqual(fake_adapter.quota_snapshots.call_count, 1)

        # Gateway stopped -> skips polling
        sessions.gateway_running = False
        self.assertEqual(sessions.antigravity_quota_snapshots(), [])
        self.assertEqual(fake_adapter.quota_snapshots.call_count, 1)

        # Closed -> skips polling even if gateway_running is True
        sessions.gateway_running = True
        sessions.closed.set()
        self.assertEqual(sessions.antigravity_quota_snapshots(), [])
        self.assertEqual(fake_adapter.quota_snapshots.call_count, 1)

    def test_details_preserves_prior_limits_on_cold_unavailable_and_reads_metadata_once(self):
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
        metadata = mock.Mock(return_value=native_rows)
        responses = [
            {'email': 'demo@example.test', 'snapshot': {'status': 'unavailable', 'groups': []}},
            {
                'email': 'demo@example.test',
                'snapshot': {
                    'status': 'ready',
                    'checkedAt': 1000.0,
                    'groups': [{
                        'name': 'Gemini Models',
                        'models': ['Gemini 4 Neon'],
                        'windows': [{'kind': '5h', 'remainingPercent': 61.0, 'resetsAt': 2000.0}],
                    }],
                },
            },
            {'email': 'demo@example.test', 'snapshot': {'status': 'unavailable', 'groups': []}},
        ]
        reader = mock.Mock(side_effect=responses)
        store = AntigravityAccounts(self.root / 'saved-cold', self.home, metadata, quota_reader=reader)

        # 1. Cold unavailable with no prior limits stays 'unavailable' and reads metadata once
        first = store.details('app:hash1', refresh=True)
        self.assertEqual(metadata.call_count, 1)
        self.assertEqual(first['accounts'][0]['usage']['status'], 'unavailable')
        self.assertEqual(first['accounts'][0]['usage']['limits'], [])

        # 2. Successful read populates limits and still reads metadata only once
        metadata.reset_mock()
        second = store.details('app:hash1', refresh=True)
        self.assertEqual(metadata.call_count, 1)
        self.assertEqual(second['accounts'][0]['usage']['status'], 'ready')
        self.assertEqual(second['accounts'][0]['usage']['limits'][0]['windows'][0]['remainingPercent'], 61.0)

        # 3. Cold/evicted unavailable after a prior ready read preserves limits as status='error'
        metadata.reset_mock()
        third = store.details('app:hash1', refresh=True)
        self.assertEqual(metadata.call_count, 1)
        usage = third['accounts'][0]['usage']
        self.assertEqual(usage['status'], 'error')
        self.assertEqual(usage['error'], '额度查询失败，请稍后重试')
        self.assertEqual(usage['limits'][0]['windows'][0]['remainingPercent'], 61.0)

    def test_restore_clears_quota_cache_on_account_switch(self):
        vault = mock.Mock()
        vault.read.return_value = 'fixture-secret'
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
        gem = self.home / '.gemini'
        gem.mkdir(parents=True, exist_ok=True)
        for fname in ('jetski-standalone-oauth-token', 'antigravity-cli/antigravity-oauth-token', 'antigravity/antigravity-oauth-token'):
            p = gem / fname
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(json.dumps({'email': 'demo@example.test'}), encoding='utf-8')

        with mock.patch('bridge.clients.antigravity.accounts.Path.home', return_value=self.home), \
                mock.patch('bridge.clients.antigravity.accounts.NativeCredentials', return_value=vault), \
                mock.patch('bridge.clients.antigravity.accounts.login_processes', return_value=[]), \
                mock.patch('bridge.clients.antigravity.accounts.identity', return_value='demo@example.test'):
            store = AntigravityAccounts(
                self.root / 'saved-restore',
                self.home,
                lambda: native_rows,
                quota_reader=lambda surface='app', refresh=False: {
                    'email': 'demo@example.test',
                    'snapshot': {
                        'status': 'ready',
                        'checkedAt': 1000.0,
                        'groups': [{
                            'name': 'Gemini Models',
                            'models': ['Gemini 4 Neon'],
                            'windows': [{'kind': '5h', 'remainingPercent': 55.0}],
                        }],
                    },
                },
            )
            pub = store.import_current('Work Profile')
            saved_id = pub['accounts'][0]['id']
            detailed = store.details(saved_id, refresh=True)
            self.assertIn('usage', detailed['accounts'][0])
            self.assertTrue(store.quota_cache)

            restored = store.restore(saved_id)
            self.assertEqual(store.quota_cache, {})
            row = next(r for r in restored['accounts'] if r['id'] == saved_id)
            self.assertNotIn('usage', row)


if __name__ == '__main__':
    unittest.main()
