import json
from pathlib import Path
import tempfile
import unittest
from unittest import mock
import uuid

from bridge.clients.antigravity.adapter import Antigravity
from bridge.clients.antigravity.model import gateway_id
from bridge.clients.errors import BridgeUnavailable, ResumePreflightBlocked
from bridge.clients.manager import DesktopSessions
from test_antigravity_annotations import CID, ROOT, _create_db


class SideQuestionTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(self.temp.cleanup)
        self.home = Path(self.temp.name)
        self.root = self.home / '.gemini/antigravity'
        self.workspace = self.home / 'project'
        self.workspace.mkdir()
        self.meta = {'workspaceUris': [self.workspace.as_uri()]}
        self.sid = gateway_id('app', CID)
        self.child = str(uuid.uuid4())
        self.child_id = gateway_id('app', self.child)
        _create_db(self.root, [(CID, 'Parent', 'question', 6, '2026-11-19T10:00:00Z',
                               json.dumps(self.meta['workspaceUris']), 'CASCADE_RUN_STATUS_IDLE',
                               'CORTEX_TRAJECTORY_SOURCE_CONVERSATION', '', '', 0, 0, 0, '')])
        self.directory = self.home / 'bridge'
        self.adapter = Antigravity(self.directory, home=self.home)
        self.addCleanup(self.adapter.close)
        self.identity = {'pid': 91}
        self.sent, self.created = [], []
        self.summaries = {CID: self.summary('CASCADE', 6)}
        self.summaries[CID]['annotations'] = {'sideQuestionCascadeIds': [self.child],
                                              'sideQuestionTitles': {self.child: 'Side thread'}}
        self.add_child(self.child)
        self.reference = CID
        self.prepare(self.adapter)

    def summary(self, kind, count):
        return {'trajectoryType': 'CORTEX_TRAJECTORY_TYPE_' + kind, 'trajectoryMetadata': dict(self.meta),
                'status': 'CASCADE_RUN_STATUS_IDLE', 'stepCount': count}

    def add_child(self, cid):
        self.summaries[cid] = self.summary('SIDE_QUESTION', 9)
        (self.root / 'brain' / cid).mkdir(parents=True, exist_ok=True)

    def prepare(self, adapter):
        adapter.cli.available = lambda surface: surface == 'app'
        adapter.cli.call_ls_rpc = self.rpc
        adapter.cli.source_identity = lambda surface='app': self.identity
        adapter.cli.default_planner_model = lambda surface: 'MOCK'
        adapter.cli._model = lambda *a, **k: 'MOCK'
        adapter.account_scope = lambda *a: 'scope'
        adapter.cli.current_model_quota = lambda *a: {}

    def rpc(self, method, payload=None, surface='app', expected_identity=None, **kwargs):
        self.assertEqual(surface, 'app')
        if method == 'GetAllCascadeTrajectories':
            return {'trajectorySummaries': self.summaries}
        if method in ('GetCascadeTrajectoryGeneratorMetadata', 'GetCascadeTrajectorySteps'):
            return {}
        self.assertEqual(expected_identity, self.identity)
        if method == 'StartCascade':
            self.assertEqual(payload['baseTrajectoryIdentifier'], {'cascadeId': CID})
            self.assertEqual(payload['trajectoryType'], 'CORTEX_TRAJECTORY_TYPE_SIDE_QUESTION')
            child = payload['cascadeId']
            self.assertNotIn(child, self.summaries)
            self.created.append(child)
            self.add_child(child)
            return {'cascadeId': child}
        if method == 'GetCascadeTrajectory':
            cid = payload['cascadeId']
            return {'trajectory': dict(self.summaries[cid], cascadeId=cid, metadata=self.meta,
                                       parentReferences=[{'conversationId': self.reference,
                                                          'trajectoryType': 'CORTEX_TRAJECTORY_TYPE_CASCADE'}])}
        self.assertEqual(method, 'SendUserCascadeMessage')
        self.assertNotEqual(payload['cascade_id'], CID)
        self.sent.append((payload['cascade_id'], payload['items']))
        return {}

    def test_only_native_children_share_the_parent_project_and_can_continue(self):
        self.assertTrue(self.adapter.call('detail', self.sid)['capabilities']['sideChat'])
        result = self.adapter.call('side-chat', self.sid)
        self.assertEqual([c['id'] for c in result['chats']], [self.child_id])
        detail = self.adapter.call('detail', self.child_id)
        self.assertEqual(detail['session']['title'], 'Side thread')
        self.assertEqual(detail['session']['cwd'], str(self.workspace))
        self.assertEqual(detail['session']['stepCount'], 9)
        self.assertEqual(detail['session']['sideChatParent']['id'], self.sid)
        self.assertFalse(detail['capabilities']['sideChat'])
        self.assertEqual(self.adapter.call('send', self.child_id, {'text': 'follow up'})['status'], 'accepted')
        self.assertEqual(self.sent, [(self.child, [{'text': 'follow up'}])])

    def test_missing_conflicting_or_busy_child_never_redirects_to_parent(self):
        for patch in [{'trajectoryType': 'CORTEX_TRAJECTORY_TYPE_CASCADE'},
                      {'status': 'CASCADE_RUN_STATUS_RUNNING'}, {'waitingSteps': [{}]},
                      {'parentConversationId': str(uuid.uuid4())},
                      {'parentCascadeId': str(uuid.uuid4()), 'trajectoryMetadata': {**self.meta, 'parentCascadeId': CID}},
                      {'trajectoryMetadata': {**self.meta, 'parentConversationId': str(uuid.uuid4())}},
                      {'trajectoryMetadata': {**self.meta, 'parentCascadeId': str(uuid.uuid4())}},
                      {'trajectoryMetadata': {'workspaceUris': [self.home.as_uri()]}}]:
            with mock.patch.dict(self.summaries[self.child], patch), self.assertRaises(ResumePreflightBlocked):
                self.adapter.call('send', self.child_id, {'text': 'hold'})
        second = str(uuid.uuid4())
        with mock.patch.dict(self.summaries, {second: dict(self.summaries[CID])}):
            with self.assertRaises(ResumePreflightBlocked):
                self.adapter.call('send', self.child_id, {'text': 'hold'})
        self.summaries[CID]['annotations'] = {}
        with self.assertRaises(ResumePreflightBlocked):
            self.adapter.call('send', self.child_id, {'text': 'hold'})
        self.assertFalse(self.sent)

    def test_unverified_side_chat_only_exposes_history_until_its_ownership_is_restored(self):
        with mock.patch.dict(self.summaries[CID], {'annotations': {}}):
            result = self.adapter.call('detail', self.child_id)
            self.assertTrue(result['readOnly'])
            self.assertNotEqual(result['session']['connectionState'], 'ready')
            for name in ('send', 'permissions', 'revert', 'models', 'stop', 'fork', 'sideChat'):
                self.assertFalse(result['capabilities'].get(name), name)
            self.assertIn('侧边聊天', result['notice'])
        self.adapter.cli._invalidate_trajectories_cache('app')
        result = self.adapter.call('detail', self.child_id)
        self.assertFalse(result['readOnly'])
        self.assertTrue(result['capabilities']['send'])
        self.assertEqual(result['session']['sideChatParent']['id'], self.sid)
        self.assertFalse(self.sent)

    def test_creation_requires_native_parent_and_never_sends_if_lineage_is_uncertain(self):
        with self.assertRaises(ResumePreflightBlocked):
            self.adapter.call('create-side-chat', self.child_id, {'text': 'nested'})
        self.assertFalse(self.created)
        self.reference = str(uuid.uuid4())
        with self.assertRaises(BridgeUnavailable):
            self.adapter.call('create-side-chat', self.sid, {'text': 'question'})
        self.assertEqual(len(self.created), 1)
        self.assertFalse(self.sent)

    def test_manager_duplicate_receipt_never_repeats_question_or_creation(self):
        settings = self.directory / 'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True, exist_ok=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        manager = DesktopSessions(self.directory)
        self.addCleanup(manager.close)
        self.prepare(manager.adapters['antigravity'])
        body = {'id': str(uuid.uuid4()), 'text': 'independent'}
        with self.assertRaises(ValueError):
            manager.call('claude', 'create-side-chat', self.sid, body)
        with self.assertRaises(ValueError):
            manager.call('antigravity', 'create-side-chat', self.sid, {**body, 'parent': CID})
        result = manager.call('antigravity', 'create-side-chat', self.sid, body)
        self.assertEqual(result['status'], 'accepted')
        again = manager.call('antigravity', 'create-side-chat', self.sid, body)
        self.assertEqual(result['sessionId'], again['sessionId'])
        self.assertEqual(result['sessionId'], gateway_id('app', self.created[0]))
        self.assertEqual(len(self.created), 1)
        self.assertEqual(self.sent, [(self.created[0], [{'text': 'independent'}])])

    def test_dedicated_commands_cannot_be_sent_as_normal_parent_text(self):
        for text in ('/btw', '/btw hi', '/side'):
            with self.assertRaises(ResumePreflightBlocked):
                self.adapter.call('send', self.sid, {'text': text})
        self.assertFalse(self.created or self.sent)

    def test_side_read_cache_cannot_authorize_a_send_after_parent_binding_changes(self):
        prior = self.adapter.call('detail', self.child_id)
        self.assertTrue(prior['session']['sideChatParent'])
        stale = self.adapter.cli.side_chat_index()
        self.summaries[CID]['annotations'].clear()
        with mock.patch.object(self.adapter.cli, 'side_chat_index', return_value=stale):
            with self.assertRaises(ResumePreflightBlocked):
                self.adapter.call('send', self.child_id, {'text': 'stay local'})
        self.assertFalse(self.sent)

    def test_first_send_uncertain_preserves_the_native_child_and_never_retries(self):
        with mock.patch.object(self.adapter.cli, 'send_user_message', side_effect=BridgeUnavailable('timeout')) as send:
            result = self.adapter.call('create-side-chat', self.sid, {'text': 'question'})
        self.assertEqual(result['status'], 'unknown')
        self.assertEqual(result['sessionId'], gateway_id('app', self.created[0]))
        self.assertEqual(send.call_count, 1)
        self.assertEqual(len(self.created), 1)
