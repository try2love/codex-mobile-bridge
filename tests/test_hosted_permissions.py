"""Desktop permission presets cross the hosted and legacy adapter contracts."""
import copy
import json
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

from bridge.app.service import Bridge, LiveSession
from bridge.clients.codex.app_server import AppServerError, AppServerUnsupported, AppServerUnknownResult
from bridge.features.sessions.model import permission_mode
import test_hosted_desktop as support
import test_codex_cli_session as cli_support


class HostedPermissionTests(unittest.TestCase):
    def setUp(self):
        area = Path(__file__).resolve().parents[1] / '.tmp/reliability-integration-20261129/session'
        area.mkdir(parents=True, exist_ok=True)
        factory = tempfile.TemporaryDirectory
        with patch.object(support.tempfile, 'TemporaryDirectory', side_effect=lambda: factory(dir=area)):
            support.HostedSessionTests.setUp(self)
        self.sessions._queue_refresh = Mock()
        self.live = LiveSession('t')
        self.live.connected = True
        self.live.owner = 'original-owner'
        self.live.state = self.sessions.attach('t')
        self.effective = {'approvalPolicy': 'on-request', 'approvalsReviewer': 'user',
                          'sandboxPolicy': {'type': 'workspaceWrite'}, 'activePermissionProfile': {'id': ':workspace'}}
        self.sessions.native_event({'method': 'thread/settings/updated', 'params': {
            'threadId': 't', 'threadSettings': copy.deepcopy(self.effective)}})
        self.publish()
        self.effect = True
        self.failure = None
        self.native_settings = []
        original = self.router.write
        def write(data):
            message = json.loads(data)
            if message.get('method') != 'thread/settings/update':
                return original(data)
            self.writes.append(message)
            params = message['params']
            self.native_settings.append(params)
            if self.failure == 'unknown':
                return
            if self.failure:
                self.router.from_native({'id': message['id'], 'error': self.failure})
                return
            if self.effect:
                self.effective = {'approvalPolicy': params['approvalPolicy'], 'approvalsReviewer': params['approvalsReviewer'],
                    'sandboxPolicy': {'type': 'dangerFullAccess' if params['permissions'] == ':danger-full-access' else 'workspaceWrite'},
                    'activePermissionProfile': {'id': params['permissions']}}
                self.sessions.native_event({'method': 'thread/settings/updated', 'params': {
                    'threadId': 't', 'threadSettings': copy.deepcopy(self.effective)}})
                self.publish()
            self.router.from_native({'id': message['id'], 'result': {}})
        self.router.write = write
        self.bridge = SimpleNamespace(native_host='local',
            _target=lambda thread_id: self.live,
            _access=lambda *args: {'canChangePermissions': True},
            _call=lambda session, method, params: self.sessions.call(session.id, method, params, timeout=.02))
        platform = patch('bridge.features.sessions.linux_permissions.enabled', return_value=False)
        platform.start(); self.addCleanup(platform.stop)
        wait = patch.object(self.live.condition, 'wait_for', side_effect=lambda predicate, timeout: predicate())
        wait.start(); self.addCleanup(wait.stop)

    def publish(self):
        with self.live.condition:
            self.live.state = copy.deepcopy(self.sessions.states['t'])
            self.live.changed()

    def test_three_desktop_presets_reach_native_rpc_and_effective_state(self):
        identity = {key: self.live.state[key] for key in ('id', 'cwd', 'modelProvider', 'latestModel')}
        for preset in ('auto-review', 'full-access', 'ask'):
            with self.subTest(preset=preset):
                result = Bridge.permissions(self.bridge, 't', preset, confirmed=True, expected_runtime='desktop')
                self.assertEqual(result, {'applied': True, 'confirmed': True, 'permissionMode': preset})
                self.assertEqual(permission_mode(self.live.state), preset)
                self.assertEqual(set(self.native_settings[-1]), {'threadId', 'permissions', 'approvalPolicy', 'approvalsReviewer'})
                self.assertEqual({key: self.live.state[key] for key in identity}, identity)
                self.assertEqual(self.live.owner, 'original-owner')
                self.assertNotIn('thread/resume', [message.get('method') for message in self.writes])

    def test_native_ack_without_effective_state_is_unconfirmed_and_reports_current_mode(self):
        self.effect = False
        result = Bridge.permissions(self.bridge, 't', 'full-access', confirmed=True)
        self.assertEqual(result, {'applied': True, 'confirmed': False, 'permissionMode': 'ask'})
        self.assertEqual(permission_mode(self.live.state), 'ask')

    def test_native_rejection_and_unknown_result_are_not_replayed_or_projected(self):
        for error, expected in (({'code': -32602, 'message': 'restricted by policy'}, AppServerError),
                                ('unknown', AppServerUnknownResult)):
            with self.subTest(error=error):
                self.failure = error
                before = len(self.native_settings)
                with self.assertRaises(expected):
                    Bridge.permissions(self.bridge, 't', 'full-access', confirmed=True)
                self.assertEqual(len(self.native_settings), before + 1)
                self.assertEqual(permission_mode(self.live.state), 'ask')

    def test_invalid_desktop_profile_is_rejected_before_native_write(self):
        for profile in ({'id': ':danger-full-access', 'extends': None}, {'id': ':workspace', 'extends': 'custom'},
                        {'id': ':workspace', 'extends': None, 'cwd': '/other'}):
            with self.subTest(profile=profile):
                with self.assertRaises(AppServerUnsupported):
                    self.sessions.call('t', 'thread-follower-update-thread-settings', {'threadSettings': {
                        'permissions': ':workspace', 'approvalPolicy': 'on-request', 'approvalsReviewer': 'user',
                        'activePermissionProfile': profile}})
        self.assertEqual(self.native_settings, [])

    def test_legacy_desktop_receives_original_profile_field(self):
        def call(session, method, params):
            settings = params['threadSettings']
            self.assertEqual(settings['activePermissionProfile'], {'id': settings['permissions'], 'extends': None})
            with session.condition:
                session.state['latestThreadSettings'] = copy.deepcopy(settings)
                session.changed()
            return {'applied': True}
        self.bridge._call = Mock(side_effect=call)
        self.assertTrue(Bridge.permissions(self.bridge, 't', 'auto-review')['confirmed'])
        self.assertEqual(self.native_settings, [])


class CliPermissionContractTests(unittest.TestCase):
    setUp = cli_support.CliSessionTests.setUp
    tearDown = cli_support.CliSessionTests.tearDown

    def test_cli_native_permission_contract_stays_three_fields(self):
        self.sessions.attach('thread-a', explicit=True)
        self.sessions._queue_refresh = Mock()
        settings = {'permissions': ':workspace', 'approvalPolicy': 'on-request', 'approvalsReviewer': 'auto_review'}
        self.assertEqual(self.sessions.call('thread-a', 'thread-follower-update-thread-settings',
                         {'threadSettings': settings}), {'applied': True})
        self.assertIn(('thread/settings/update', {'threadId': 'thread-a', **settings}), self.fake.sent)
        before = len(self.fake.sent)
        with self.assertRaises(AppServerUnsupported):
            self.sessions.call('thread-a', 'thread-follower-update-thread-settings', {'threadSettings': {
                **settings, 'activePermissionProfile': {'id': ':workspace', 'extends': None}}})
        self.assertNotIn('thread/settings/update', [method for method, _ in self.fake.sent[before:]])


if __name__ == '__main__':
    unittest.main()
