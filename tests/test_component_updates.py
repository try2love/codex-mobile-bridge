"""One-shot component activation and user intent are scoped to one installation."""
from contextlib import ExitStack
import tempfile
import threading
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

from bridge.clients.component_update import ComponentUpdate, activate_owned
from bridge.clients.manager import DesktopSessions, read_client_settings


class ComponentUpdateTests(unittest.TestCase):
    def test_two_idle_audits_and_no_automatic_replay(self):
        update = ComponentUpdate()
        with patch('bridge.clients.component_update.time.monotonic', side_effect=[0, 2, 21, 200, 215]):
            update.offer('a')
            for _ in range(2):
                self.assertFalse(update.begin('a'))
            update.blocked()
            self.assertFalse(update.begin('a'))
            self.assertFalse(update.begin('a'))
            self.assertTrue(update.begin('a'))
        update.failed()
        update.offer('a')
        self.assertFalse(update.should_check())
        self.assertEqual(update.view()['state'], 'failed')
        update.offer('b')
        self.assertTrue(update.should_check())
        self.assertFalse(update.begin('b'))

    def test_submitted_shutdown_survives_a_new_manager_and_requires_a_new_endpoint(self):
        update = ComponentUpdate()
        update.offer('old-owner', submitted=True)
        self.assertFalse(update.should_check())
        self.assertFalse(update.view()['canForce'])
        update.offer('old-owner')
        self.assertEqual(update.view()['state'], 'failed')
        update.offer('another-owner')
        self.assertTrue(update.should_check())

    def test_explicit_confirmation_is_bound_to_generation_and_force_capability(self):
        update = ComponentUpdate(False)
        update.offer('first')
        token = update.view()['target']
        update.offer('second')
        with self.assertRaises(ValueError):
            update.begin('second', token)
        update.offer('second', force_supported=False)
        with self.assertRaises(ValueError):
            update.begin('second', update.view()['target'])
        update.offer('second')
        token = update.view()['target']
        self.assertFalse(update.begin('second'))
        self.assertTrue(update.begin('second', token))
        with self.assertRaises(ValueError):
            update.begin('second', token)

    def test_owned_updates_offer_force_without_consuming_pending_receipts(self):
        scratch = Path(__file__).resolve().parents[1]/'.tmp'
        scratch.mkdir(exist_ok=True)
        for provider in ('deepseek', 'zcode'):
            with self.subTest(provider=provider), tempfile.TemporaryDirectory(dir=scratch) as root, ExitStack() as stack:
                manager = DesktopSessions(root, gateway_running=True)
                stack.callback(manager.close)
                manager.config['enabled'] = {provider: True}
                slot = manager.component_updates[provider]
                adapter = manager.adapters[provider] = Mock(receipts_path=None)
                row = {'id': provider, 'installed': True}
                identity = ('app', 'endpoint')
                receipts = [('first', 'old', '{"status":"unknown"}'), ('second', 'new', '{"status":"queued"}')]
                manager.db.executemany('INSERT INTO requests VALUES (?,?,?)', receipts)
                manager.db.commit()
                stack.enter_context(patch.object(manager, '_descriptor', return_value=row))
                audit = stack.enter_context(patch.object(manager, '_assert_idle'))
                force_stop = stack.enter_context(patch('bridge.clients.lifecycle.force_stop_client'))
                validate, replace = Mock(), Mock()
                def activate(token=None):
                    activate_owned(manager, provider, adapter, row, identity, {'running': True},
                        force=token, current=lambda: True, validate=validate,
                        inspect=lambda _: {'running': False, 'unknown': False}, replace=replace)
                with self.assertRaisesRegex(ValueError, '待核对'):
                    activate()
                self.assertTrue(slot.view()['canForce'])
                token = slot.view()['target']
                with self.assertRaises(ValueError):
                    activate('stale')
                with patch.object(manager.desktop_logins, 'pending', return_value=True), self.assertRaises(ValueError):
                    activate(token)
                for guards in (manager.locks, manager.interrupt_locks):
                    lock = threading.Lock()
                    with patch.dict(guards, {provider: lock}), lock, self.assertRaises(ValueError):
                        activate(token)
                force_stop.assert_not_called()
                activate(token)
                audit.assert_not_called()
                validate.assert_called_once()
                force_stop.assert_called_once()
                replace.assert_called_once()
                self.assertEqual(slot.view()['state'], 'applying')
                self.assertEqual(manager.db.execute('SELECT * FROM requests ORDER BY id').fetchall(), receipts)
                with self.assertRaises(ValueError):
                    activate(token)
                force_stop.assert_called_once()

    def test_settings_do_not_enable_disable_or_force_a_client(self):
        scratch = Path(__file__).resolve().parents[1]/'.tmp'
        scratch.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir=scratch) as root, ExitStack() as cleanup:
            manager = DesktopSessions(root, gateway_running=True)
            cleanup.callback(manager.close)
            manager.config['enabled'] = {'deepseek':True, 'codex':False}
            update = manager.component_updates['deepseek']
            update.offer('previous')
            base = {'action':'update-client-component','provider':'deepseek','target':update.view()['target']}
            with patch.object(manager, 'clients', return_value={'clients':[]}), \
                 patch.object(manager, '_stop_client') as stop:
                manager.control({**base,'automatic':False})
                updated = read_client_settings(manager.config_path)
                self.assertFalse(updated['componentAutoRestart']['deepseek'])
                self.assertEqual(updated['enabled'], manager.config['enabled'])
                self.assertFalse(update.should_check())
                for data in ({}, {'automatic':0}, {'enabled':True}, {'forceConfirmed':True},
                             {'automatic':True,'forceConfirmed':True}, {'forceConfirmed':1}):
                    with self.assertRaises(ValueError):
                        manager.control({**base, **data})
                manager.config['deepseekManualBinding'] = {'file':'test'}
                with self.assertRaises(ValueError):
                    manager.control({**base,'target':update.view()['target'],'forceConfirmed':True})
                stop.assert_not_called()
