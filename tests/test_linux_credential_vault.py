"""Unit tests for Linux Secret Service vault (secretstorage-first + GI fallback)."""
import builtins
import sys
import unittest
from types import SimpleNamespace
from unittest import mock

from bridge.platforms.linux import credential_vault


def _block_imports(blocked):
    real_import = builtins.__import__

    def _importer(name, globals=None, locals=None, fromlist=(), level=0):
        if name in blocked or any(name.startswith(prefix + '.') for prefix in blocked):
            raise ImportError(name)
        return real_import(name, globals, locals, fromlist, level)

    return _importer


def _make_fake_gi(item, collection, default_collection=None):
    service_proxy = mock.Mock()
    service_proxy.get_collections.return_value = [collection] if collection is not None else []
    fake_secret = SimpleNamespace(
        Service=SimpleNamespace(get_sync=mock.Mock(return_value=service_proxy)),
        ServiceFlags=SimpleNamespace(LOAD_COLLECTIONS=1),
        Collection=SimpleNamespace(for_alias_sync=mock.Mock(return_value=default_collection)),
        CollectionFlags=SimpleNamespace(LOAD_ITEMS=1),
        COLLECTION_DEFAULT='default',
        Schema=SimpleNamespace(new=mock.Mock(return_value='schema-obj')),
        SchemaFlags=SimpleNamespace(NONE=0, DONT_MATCH_NAME=2),
        SchemaAttributeType=SimpleNamespace(STRING=0),
        SearchFlags=SimpleNamespace(ALL=1, UNLOCK=2, LOAD_SECRETS=4),
        Value=SimpleNamespace(new=mock.Mock(side_effect=lambda text, length, ctype: (text, length, ctype))),
        Item=SimpleNamespace(create_sync=mock.Mock()),
        ItemCreateFlags=SimpleNamespace(REPLACE=1),
    )
    fake_glib = SimpleNamespace(Error=RuntimeError)
    fake_gi = SimpleNamespace(require_version=mock.Mock())
    fake_gi_repo = SimpleNamespace(Secret=fake_secret, GLib=fake_glib)
    return service_proxy, fake_secret, fake_gi, fake_gi_repo


class LinuxCredentialVaultTests(unittest.TestCase):
    def test_secretstorage_takes_priority_over_gi_when_available(self):
        item = mock.Mock()
        item.get_secret.return_value = b'ss-secret'
        collection = mock.Mock()
        collection.search_items.return_value = [item]
        connection = mock.Mock()
        fake_ss = SimpleNamespace(
            dbus_init=mock.Mock(return_value=connection),
            Collection=mock.Mock(return_value=collection),
            ItemNotFoundException=KeyError,
            get_default_collection=mock.Mock(),
        )
        fake_gi = SimpleNamespace(require_version=mock.Mock(side_effect=AssertionError('gi should not be used')))
        with mock.patch.dict(sys.modules, {'secretstorage': fake_ss, 'gi': fake_gi}):
            self.assertEqual(credential_vault.read('gemini', 'antigravity'), b'ss-secret')
            credential_vault.write('gemini', 'antigravity', b'ss-new')
        item.set_secret.assert_called_once_with(b'ss-new')
        fake_gi.require_version.assert_not_called()

    def test_gi_fallback_pins_login_collection_reads_writes_and_fails_closed(self):
        item = mock.Mock()
        item.get_locked.return_value = False
        item.get_secret.return_value = SimpleNamespace(get=lambda: b'gi-old')
        item.set_secret_sync.return_value = True
        item.delete_sync.return_value = True

        collection = mock.Mock()
        collection.get_object_path.return_value = '/org/freedesktop/secrets/collection/login'
        collection.get_locked.return_value = False
        collection.search_sync.return_value = [item]

        default_collection = mock.Mock()
        default_collection.get_object_path.return_value = '/org/freedesktop/secrets/collection/default'
        default_collection.get_locked.return_value = False
        default_collection.search_sync.return_value = [item]

        service_proxy, fake_secret, fake_gi, fake_gi_repo = _make_fake_gi(
            item, collection, default_collection
        )

        with mock.patch('builtins.__import__', side_effect=_block_imports({'secretstorage'})), \
                mock.patch.dict(sys.modules, {'gi': fake_gi, 'gi.repository': fake_gi_repo}):
            self.assertEqual(credential_vault.read('gemini', 'antigravity'), b'gi-old')
            collection.search_sync.assert_called_with(
                'schema-obj', {'service': 'gemini', 'username': 'antigravity'}, 1 | 4, None,
            )
            fake_secret.Collection.for_alias_sync.assert_not_called()
            service_proxy.unlock_sync.assert_not_called()

            credential_vault.write('gemini', 'antigravity', '新凭据'.encode('utf-8'))
            fake_secret.Value.new.assert_called_with('新凭据', -1, 'text/plain')
            item.set_secret_sync.assert_called_once_with(('新凭据', -1, 'text/plain'), None)

            collection.search_sync.return_value = []
            credential_vault.write('gemini', 'antigravity', b'created')
            fake_secret.Item.create_sync.assert_called_once()

            collection.search_sync.return_value = [item]
            credential_vault.write('gemini', 'antigravity', None)
            item.delete_sync.assert_called_once_with(None)

            # Fallback to default collection only when login collection is absent.
            service_proxy.get_collections.return_value = []
            self.assertEqual(credential_vault.read('gemini', 'antigravity'), b'gi-old')
            fake_secret.Collection.for_alias_sync.assert_called_once()
            service_proxy.get_collections.return_value = [collection]

            # Ambiguous multi-match rejected.
            collection.search_sync.return_value = [item, item]
            with self.assertRaisesRegex(ValueError, '多个匹配项'):
                credential_vault.read('gemini', 'antigravity')
            with self.assertRaisesRegex(ValueError, '多个匹配项'):
                credential_vault.write('gemini', 'antigravity', b'nope')
            collection.search_sync.return_value = [item]

            # Locked collection fails closed without calling unlock_sync.
            collection.get_locked.return_value = True
            with self.assertRaisesRegex(ValueError, '已锁定'):
                credential_vault.read('gemini', 'antigravity')
            with self.assertRaisesRegex(ValueError, '已锁定'):
                credential_vault.write('gemini', 'antigravity', b'nope')
            collection.get_locked.return_value = False

            # Locked item fails closed without calling unlock_sync.
            item.get_locked.return_value = True
            with self.assertRaisesRegex(ValueError, '已锁定'):
                credential_vault.read('gemini', 'antigravity')
            item.get_locked.return_value = False
            service_proxy.unlock_sync.assert_not_called()

            # Failed delete/update fails closed.
            item.set_secret_sync.return_value = False
            with self.assertRaisesRegex(ValueError, '更新'):
                credential_vault.write('gemini', 'antigravity', b'fail')
            item.set_secret_sync.return_value = True
            item.delete_sync.return_value = False
            with self.assertRaisesRegex(ValueError, '删除'):
                credential_vault.write('gemini', 'antigravity', None)

        with mock.patch('builtins.__import__', side_effect=_block_imports({'secretstorage', 'gi'})), \
                mock.patch.dict(sys.modules, {'gi': None, 'gi.repository': None}):
            with self.assertRaisesRegex(ValueError, 'Secret Service'):
                credential_vault.read('gemini', 'antigravity')
            with self.assertRaisesRegex(ValueError, 'Secret Service'):
                credential_vault.write('gemini', 'antigravity', b'value')


if __name__ == '__main__':
    unittest.main()
