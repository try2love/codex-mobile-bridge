import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

from bridge.clients.errors import BridgeUnavailable
from bridge.clients.manager import DesktopSessions


ROOT = Path(__file__).resolve().parents[1]


class AccountModelBoundaries(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(self.temp.cleanup)
        self.manager = DesktopSessions(Path(self.temp.name))
        self.addCleanup(self.manager.close)
        self.identity = 'account-A'
        self.manager._account_model_identity = Mock(side_effect=lambda *args: self.identity)
        self.manager._account_model_live = Mock(return_value=False)
        self.manager._schedule_account_model_refresh = Mock()
        self.manager._read = Mock(return_value={'models': [{'id': 'fresh-A'}]})
        self.manager.model_store.write(self.identity, {'models': [{'id': 'cached-A'}]})

    def test_external_switch_during_disk_read_rejects_cached_catalog(self):
        manager = self.manager
        read = manager.model_store.read
        def switched(identity):
            value = read(identity)
            self.identity = 'account-B'
            return value
        with patch.object(manager.model_store, 'read', side_effect=switched):
            with self.assertRaisesRegex(BridgeUnavailable, '账号或配置已变化'):
                manager._account_models('deepseek')
        manager._read.assert_not_called()

    def test_conditional_cache_read_revalidates_without_lock_contention(self):
        manager = self.manager
        read = manager.model_store.read
        def switched(identity):
            value = read(identity)
            self.identity = 'account-B'
            return value
        with patch.object(manager.model_store, 'read', side_effect=switched):
            with self.assertRaisesRegex(BridgeUnavailable, '账号或配置已变化'):
                manager._account_models('deepseek', refresh_if=lambda value: False)
        manager._read.assert_not_called()

    def test_external_switch_during_cache_write_rejects_result(self):
        manager = self.manager
        write = manager.model_store.write
        def switched(identity, value):
            timestamp = write(identity, value)
            self.identity = 'account-B'
            return timestamp
        with patch.object(manager.model_store, 'write', side_effect=switched):
            with self.assertRaisesRegex(BridgeUnavailable, '账号或配置已变化'):
                manager._account_models('deepseek', refresh=True)
        self.assertIsNone(manager.model_store.read('account-B'))

    def test_rpc_switch_does_not_write_any_catalog(self):
        manager = self.manager
        def switched(*args, **kwargs):
            self.identity = 'account-B'
            return {'models': [{'id': 'wrong-account'}]}
        manager._read.side_effect = switched
        before = manager.model_store.read('account-A')
        with self.assertRaisesRegex(BridgeUnavailable, '账号或配置已变化'):
            manager._account_models('deepseek', refresh=True)
        self.assertEqual(manager.model_store.read('account-A'), before)
        self.assertIsNone(manager.model_store.read('account-B'))

    def test_refresh_outage_keeps_same_account_cache_and_timestamp(self):
        manager = self.manager
        before = manager.model_store.read('account-A')
        manager._read.side_effect = BridgeUnavailable('offline')
        result = manager._account_models('deepseek', refresh=True)
        self.assertEqual(result['models'], before[1]['models'])
        self.assertEqual(result['cache']['updatedAt'], before[0])
        self.assertEqual(result['cache']['identity'], 'account-A')
        self.assertEqual(result['cache']['state'], 'stale')

    def test_same_account_rebind_during_cache_read_rejects_old_generation(self):
        manager = self.manager
        read = manager.model_store.read
        def rebound(identity):
            value = read(identity)
            with manager.read_lock:
                manager.binding_epochs['deepseek'] += 1
            return value
        with patch.object(manager.model_store, 'read', side_effect=rebound):
            with self.assertRaisesRegex(BridgeUnavailable, '账号或配置已变化'):
                manager._account_models('deepseek')

    def test_refresh_predicate_switch_rejects_before_native_read(self):
        manager = self.manager
        manager._account_model_live.return_value = True
        def changed(value):
            self.identity = 'account-B'
            return True
        with self.assertRaisesRegex(BridgeUnavailable, '账号或配置已变化'):
            manager._account_models('deepseek', refresh_if=changed)
        manager._read.assert_not_called()

    def test_display_projection_switch_rejects_catalog(self):
        manager = self.manager
        adapter = Mock()
        adapter.store.resolve_session.return_value = {'surfaceDirKey': 'app'}
        adapter._settings = {'chat': {'model': 'cached-A'}}
        def changed(*args):
            self.identity = 'account-B'
            return 'cached-A', '', ''
        adapter.cli.resolve_model_display.side_effect = changed
        manager.adapters['antigravity'] = adapter
        with patch.object(manager, '_desktop_model_directory', return_value={
                'models': [{'id': 'cached-A'}], 'cache': {'identity': 'account-A'}}), \
             patch.object(manager, '_model_live', return_value=True):
            with self.assertRaisesRegex(BridgeUnavailable, '账号或配置已变化'):
                manager._catalog_models('antigravity', 'chat', {})
