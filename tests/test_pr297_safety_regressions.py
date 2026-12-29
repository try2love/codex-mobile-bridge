"""Exercise account and Hook boundaries through production dispatch with isolated data."""
import json
import uuid
import unittest
from unittest import mock

import test_antigravity_adapter as fixtures
from test_antigravity_adapter import _create_surface_db, CID
from antigravity_hook_fixture import native_hook
from bridge.clients.antigravity.adapter import Antigravity
from bridge.clients.antigravity.hook_ipc import HookIPCServer
from bridge.clients.antigravity.model import gateway_id
from bridge.clients.manager import DesktopSessions


class AntigravityReviewRegressions(unittest.TestCase):
    setUp = fixtures.AntigravitySafetyTests.setUp
    adapter = fixtures.AntigravitySafetyTests.adapter

    def test_native_account_switch_in_same_process_rejects_old_catalog_before_settings_write(self):
        _create_surface_db(self.root, [self.row])
        settings = self.directory / 'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        manager = DesktopSessions(self.directory)
        self.addCleanup(manager.close)
        adapter = manager.adapters['antigravity']
        account = ['account-a']
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'source_identity', return_value='same-process'), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=lambda *args, **kwargs: {'userStatus': {'email': account[0]}}):
            sid = gateway_id('app', CID)
            identity = manager._model_identity('antigravity', sid)
            account[0] = 'account-b'
            with self.assertRaisesRegex(ValueError, '账号已切换'):
                manager.call('antigravity', 'settings', sid, {
                    'id': str(uuid.uuid4()), 'model': 'MODEL_EXPLICIT', 'modelCatalogIdentity': identity})
            self.assertNotIn(sid, adapter._settings)

    def test_authenticated_foreign_home_hook_cannot_inherit_local_auto_allow(self):
        adapter = self.adapter()
        self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)
        payload = native_hook('pre_tool_use', CID, transcriptPath=str(self.home.parent / 'foreign/.gemini/antigravity/brain' / CID / 'transcript.jsonl'))
        with mock.patch.object(HookIPCServer, '_start_server'):
            hooks = HookIPCServer(self.directory / 'hooks', session_resolver=adapter._hook_session)
            self.addCleanup(hooks.close)
            hooks.set_permission_mode(sid, 'auto-allow')
            self.assertIsNone(adapter._hook_session(payload))
            self.assertNotEqual(hooks.dispatch_hook_event('pre_tool_use', payload).get('decision'), 'allow')

    def test_full_only_subagent_detail_is_bounded_reconciled_and_confined(self):
        child = 'aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee'
        row = (child, 'Child', '', 1, '2026-12-01T00:00:00Z', '[]', 'CASCADE_RUN_STATUS_IDLE', '', '', CID, 1, 0, 0, '')
        _create_surface_db(self.root, [self.row, row])
        adapter = Antigravity(self.directory, home=self.home)
        self.addCleanup(adapter.close)
        logs = self.root / 'brain' / child / '.system_generated/logs'
        logs.mkdir(parents=True)
        full = logs / 'transcript_full.jsonl'
        full.write_text('\n'.join(json.dumps({'step_index': index, 'type': 'USER_INPUT', 'content': text}) for index, text in [(0, 'old'), (0, 'current')]) + '\n')
        tasks = adapter.store.list_tasks(self.root, CID)
        self.assertTrue(tasks[0]['expandable'])
        detail = adapter.store.read_task_detail(self.root, CID, child, tasks=tasks)
        self.assertEqual([entry['text'] for entry in detail['detail']['entries']], ['current'])
        full.unlink()
        foreign = self.home.parent / 'foreign.jsonl'
        foreign.write_text('{"step_index":0,"type":"USER_INPUT","content":"private"}\n')
        full.symlink_to(foreign)
        with self.assertRaises(ValueError):
            adapter.store.read_task_detail(self.root, CID, child)
