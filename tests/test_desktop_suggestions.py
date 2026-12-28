"""Drafts may observe an eligible turn. A phone cannot submit history, a route, or credentials."""
import io
import tempfile
from pathlib import Path
import json
import threading
import unittest
from types import SimpleNamespace
from unittest.mock import Mock, patch

from bridge.clients import desktop_suggestions as drafts, suggestion_process
from bridge.clients.antigravity import suggestions as google
from bridge.clients.claude import suggestions as claude
from bridge.clients.claude.cli_session import _Owned
from bridge.clients.manager import DesktopSessions
from bridge.clients.codex import cli_predictions
from bridge.features.sessions.suggestions import SuggestionCache, recent_dialogue


class DraftTests(unittest.TestCase):
    def setUp(self):
        self.session = {'id': 's', 'status': 'idle', 'model': 'deepseek-account/m', 'effort': 'high',
                        'suggestionSeq': 12}
        self.detail = {'session': self.session, 'draftAccountIdentity': 'a', 'modelCatalogIdentity': 'catalog',
                       'capabilities': {'standaloneSuggestions': True},
                       'messages': [{'role': 'user', 'text': 'question', 'attachments': ['secret']},
                                    {'role': 'activity', 'text': 'command'},
                                    {'role': 'assistant', 'kind': 'reasoning', 'text': 'private'},
                                    {'role': 'assistant', 'text': 'answer', 'id': '1'}]}
        self.provider = 'deepseek'
        self.manager = Mock(history_cursor_secret=b'secret', suggestion_cache=SuggestionCache(),
                            binding_epochs={'deepseek': 1, 'zcode': 1, 'claude': 1})
        self.manager.adapters = {'claude': SimpleNamespace(index={'s': {}})}
        self.manager._draft_account_identity.return_value = 'a'
        self.manager._model_identity.return_value = 'catalog'
        self.manager._adapter_call.return_value = {'text': '{"suggestion":"next"}'}
        self.manager.call.side_effect = lambda *_, **kw: self.read()
        self.request = {'generate': True, 'options': {'mode': 'native', 'account': 'a'}}
        self.reset()

    def read(self):
        self.session['composerPrediction'] = drafts.hint(self.manager, self.provider, 's', self.detail, 1,
                                                           routes=getattr(self, 'routes', {'savedApi': True}),
                                                           candidate=self.detail.get('_nativeSuggestion'))
        return self.detail

    def reset(self):
        hint = self.read()['session']['composerPrediction']
        self.request.update(predictionId=hint['id'], sourceTurnId=hint['sourceTurnId'])

    def predict(self, **override):
        return drafts.predict(self.manager, self.provider, 's', {**self.request, **override}, 1)

    def test_same_turn_and_options_reuse_only_text_never_call_send(self):
        self.assertEqual(self.predict(), {'text': 'next'})
        self.assertEqual(self.predict(), {'text': 'next'})
        self.manager._adapter_call.assert_called_once()
        provider, action, sid, body = self.manager._adapter_call.call_args.args
        self.assertEqual((provider, action, sid), ('deepseek', 'prediction', 's'))
        self.assertEqual(json.loads(body['input']), [{'role': 'user', 'text': 'question'},
                                                   {'role': 'assistant', 'text': 'answer'}])
        self.assertEqual(body['effort'], 'high')
        self.predict(options={'mode': 'custom', 'account': 'a', 'prompt': 'one line', 'model': 'deepseek-account/z'})
        self.assertEqual(self.manager._adapter_call.call_count, 2)
        self.assertEqual(self.manager._adapter_call.call_args.args[3]['effort'], '')
        self.assertLess(len(recent_dialogue([{'role': 'user', 'text': 'a'*10**6}]*10)), 12200)

    def test_stale_unsupported_and_arbitrary_addresses_fail_closed(self):
        for override in [{'generate': False}, {'messages': []}, {'options': {'account': 'b', 'mode': 'native'}},
                         {'options': {'account': 'a', 'mode': 'native', 'url': 'https://invalid'}},
                         {'options': {'account': 'a', 'mode': 'custom', 'model': 'another/model'}}]:
            with self.assertRaises(ValueError):
                self.predict(**override)
        for change in [{'status': 'active'}, {'requests': [{}]}, {'goal': {'status': 'active'}},
                       {'suggestionSeq': 13}, {'collaborationMode': 'plan'}]:
            with patch.dict(self.session, change), self.assertRaises(ValueError):
                self.predict()
        self.detail['capabilities'] = {}
        with self.assertRaises(ValueError):
            self.predict()
        self.provider = 'antigravity'
        self.assertIsNone(self.read()['session']['composerPrediction'])
        self.manager._adapter_call.assert_not_called()

    def test_drift_during_generation_discards_text_and_does_not_cache(self):
        def start(*args):
            self.session['suggestionSeq'] += 1
            return {'text': '{"suggestion":"outdated"}'}
        self.manager._adapter_call.side_effect = start
        with self.assertRaises(ValueError):
            self.predict()
        self.assertFalse(self.manager.suggestion_cache.results)

    def test_reentrant_requests_never_run_two_samples(self):
        cache = self.manager.suggestion_cache

        def outer():
            with self.assertRaises(ValueError):
                cache.sample('a', {}, self.fail)
            return 'ok'

        self.assertEqual(cache.sample('a', {}, outer), 'ok')
        self.assertEqual(cache.sample('a', {}, self.fail), 'ok')

    def test_native_claude_read_keeps_text_out_of_snapshots_and_never_runs_a_command(self):
        with tempfile.TemporaryDirectory(dir='.tmp') as root:
            manager = DesktopSessions(Path(root)/'gateway')
            try:
                candidate = '请继续检查'
                def native(provider, action, *args):
                    self.assertEqual((provider, action), ('claude', 'detail'))
                    return {'session': dict(self.session, backend='code', cwd=root), 'messages': [dict(self.detail['messages'][-1])],
                            'capabilities': {'send': True}, '_nativeSuggestion': candidate}

                with patch.object(manager, '_adapter_call', side_effect=native), patch.object(
                        manager, '_model_identity', return_value='catalog'), patch.object(
                        manager, '_draft_account_identity', return_value='a'), patch.object(
                        manager, 'require_enabled'), patch.object(suggestion_process, 'complete') as process:
                    detail = manager.call('claude', 'detail', 's', {'historyMode': 'conversation'})
                    hint = detail['session']['composerPrediction']
                    self.assertEqual((hint['source'], hint['status']), ('native', 'ready'))
                    self.assertNotIn(candidate, json.dumps(detail, ensure_ascii=False))
                    self.assertNotIn('_nativeSuggestion', detail)
                    request = {'generate': False, 'predictionId': hint['id'], 'sourceTurnId': hint['sourceTurnId']}
                    self.assertEqual(manager.call('claude', 'prediction', 's', request), {'text': candidate})
                    for extra in ({'generate': True}, {'options': {}}, {'messages': []}):
                        with self.assertRaises(ValueError):
                            manager.call('claude', 'prediction', 's', {**request, **extra})
                    candidate = '第二条'
                    with self.assertRaises(ValueError):
                        manager.call('claude', 'prediction', 's', request)
                    process.assert_not_called()
            finally:
                manager.close()

    def test_claude_code_event_requires_the_matching_successful_turn(self):
        turn = {'type': 'result', 'session_id': 'native'}
        event = {'type': 'prompt_suggestion', 'session_id': 'native', 'suggestion': 'follow up'}
        for frames, expected in (([turn, event], 'follow up'), ([event], None),
                                 ([turn, dict(event, session_id='other')], None),
                                 ([dict(turn, is_error=True), event], None), ([turn, event, turn], None)):
            owned = SimpleNamespace(process=SimpleNamespace(stdout=map(json.dumps, frames)), active=False, notify=None,
                                    pending={}, events=[], condition=threading.Condition(), native='native', suggestion=None)
            _Owned._read(owned)
            self.assertEqual(owned.suggestion, expected)

    def test_claude_desktop_fallback_needs_confirmation_for_this_account_and_this_turn(self):
        self.provider = 'claude'
        self.session['model'] = 'claude-session'
        self.routes = {'official': True}
        adapter = self.manager.adapters['claude']
        adapter.cli = Mock()
        with patch.object(claude, 'local_owner', return_value='owner') as owner, patch.object(
                claude, 'sample', return_value='{"suggestion":"continue"}') as sample:
            self.reset()
            self.assertEqual(self.session['composerPrediction']['source'], 'claude-code-confirm')
            for confirmed in [False, None, 'yes', 1]:
                with self.assertRaisesRegex(ValueError, '先确认'):
                    self.predict(options={**self.request['options'], 'confirmClaudeCode': confirmed})
            sample.assert_not_called()
            options = {**self.request['options'], 'confirmClaudeCode': True}
            self.assertEqual(self.predict(options=options), {'text': 'continue'})
            self.assertEqual(self.predict(options=options), {'text': 'continue'})
            sample.assert_called_once()
            self.assertEqual(sample.call_args.args[1:3], ('claude-session', 'high'))
            self.assertNotIn('private', sample.call_args.args[4])
            owner.return_value = 'other'
            with self.assertRaisesRegex(ValueError, '已变化'):
                self.predict(options=options)
            owner.return_value = ''
            self.assertIsNone(self.read()['session']['composerPrediction'])
            sample.assert_called_once()
        self.manager._adapter_call.assert_not_called()

    def test_antigravity_shares_manual_options_and_never_sends_to_the_running_session(self):
        self.provider = 'antigravity'
        self.manager.binding_epochs[self.provider] = 1
        adapter = self.manager.adapters[self.provider] = Mock()
        self.session.update(surfaceDirKey='app', connectionState='ready', model='', effort='')
        with patch.object(google, 'executables', return_value=['agy']), patch.object(
                google, 'sample', return_value='{"suggestion":"inspect"}') as sample:
            self.reset()
            self.assertEqual(self.session['composerPrediction']['source'], 'agy')
            self.assertEqual(self.predict(), {'text': 'inspect'})
            self.assertEqual(sample.call_args.args[2:4], ('', ''))
            adapter.cli.canonicalize_model_selection.return_value = ('MODEL_A', 'm', 'dynamic', 'Demo')
            custom = {'mode': 'custom', 'model': 'm', 'effort': 'dynamic', 'prompt': 'one line', 'account': 'a'}
            self.assertEqual(self.predict(options=custom), {'text': 'inspect'})
            self.assertEqual(self.predict(options=custom), {'text': 'inspect'})
            self.assertEqual(sample.call_count, 2)
            self.assertEqual(sample.call_args.args[2:4], ('m', 'dynamic'))
            self.assertIn('one line', sample.call_args.args[4])
            self.assertNotIn('secret', sample.call_args.args[5])
            self.session['connectionState'] = 'detached'
            self.assertIsNone(self.read()['session']['composerPrediction'])
        self.manager._adapter_call.assert_not_called()

    def test_old_zcode_private_holder_never_receives_a_prediction(self):
        self.provider = 'zcode'
        self.session['model'] = 'account:test/Flash'
        self.detail.update(native={'revision': 7}, capabilities={'inputPrediction': True})
        self.reset()
        self.manager.adapters['zcode'] = SimpleNamespace(pipe_revision=0)
        self.assertEqual(self.read()['session']['composerPrediction'], {'status': 'update-required'})
        with self.assertRaises(ValueError):
            self.predict()
        self.manager._adapter_call.assert_not_called()

    def test_zcode_native_prediction_sends_only_the_attached_revision_and_account(self):
        self.provider = 'zcode'
        self.session['model'] = 'account:test/Flash'
        self.detail.update(native={'revision': 7}, capabilities={'inputPrediction': True})
        self.manager._adapter_call.return_value = {'text': ' 继续测试'}
        self.reset()
        self.assertTrue(self.session['composerPrediction']['nativeOnly'])
        self.assertEqual(self.predict(), {'text': '继续测试'})
        self.assertEqual(self.predict(), {'text': '继续测试'})
        self.manager._adapter_call.assert_called_once_with('zcode', 'prediction', 's', {'revision': 7, 'account': 'a'})
        self.manager._account_store.assert_not_called()
        with self.assertRaises(ValueError):
            self.predict(options={'mode': 'custom', 'account': 'a', 'prompt': 'override'})
        self.detail['native']['revision'] += 1
        with self.assertRaises(ValueError):
            self.predict()
        self.reset()
        self.manager._adapter_call.return_value = {'text': '/exit'}
        self.assertEqual(self.predict(), {})
        self.detail['capabilities'].clear()
        self.assertIsNone(self.read()['session']['composerPrediction'])

    def test_api_credentials_cannot_be_overridden_and_tools_are_absent(self):
        for provider, model in [('claude', 'm'), ('zcode', 'cmb-api:1/m')]:
            self.provider = provider
            self.session['model'] = model
            self.reset()
            store = self.manager._account_store.return_value
            store.suggestion_credentials.return_value = {
                'baseUrl': 'https://test.invalid/v1', 'apiKey': 'fixture-key', 'apiFormat': 'anthropic-messages'}
            with patch.object(drafts, 'build_opener') as opener:
                response = {'stop_reason': 'end_turn', 'content': [{'type': 'text', 'text': '{"suggestion":"ok"}'}]}
                opener.return_value.open.return_value = io.BytesIO(json.dumps(response).encode())
                self.assertEqual(self.predict(), {'text': 'ok'})
                req = opener.return_value.open.call_args.args[0]
                self.assertEqual(req.full_url, 'https://test.invalid/v1/messages')
                self.assertNotIn('tools', json.loads(req.data))
                self.assertNotIn(b'fixture-key', req.data)
            self.assertEqual(self.predict(), {'text': 'ok'})
        with self.assertRaises(ValueError):
            self.predict(options={'mode': 'custom', 'account': 'a', 'model': 'cmb-api:another/m'})

    def test_cli_uses_bound_loaded_process_without_resuming_or_sending(self):
        meta = {'sampleOwner': 'owner', 'connectionToken': 'token'}
        state = {'id': 's', 'modelProvider': 'openai', 'cwd': '/a', 'latestModel': 'current',
                 'threadRuntimeStatus': {'type': 'idle'}, 'turns': [{'turnId': 't', 'status': 'completed'}],
                 '_sampleConnection': cli_predictions.connection(meta)}
        hint = cli_predictions.hint(state)
        client = Mock(process=object())
        client.request.side_effect = [{'thread': {'id': 's', 'cwd': '/a', 'modelProvider': 'openai',
                                                   'status': {'type': 'idle'}}},
                                      {'sourceTurnId': 't', 'text': '{"suggestion":"ok"}'}]
        cli = SimpleNamespace(client=client, lock=threading.RLock(), states={'s': state},
                              metadata={'s': meta}, joined={'s': client.process}, requests={})
        prefs = Mock()
        prefs.resolve.return_value = {'prompt': 'test', 'model': 'custom', 'effort': 'extended'}
        with patch.object(cli_predictions, 'bind', return_value='owner'):
            args = (cli, 's', hint, {'account': 'a'}, lambda: 'a', prefs, None)
            self.assertEqual(cli_predictions.sample(*args), 'ok')
            meta['restrictedSamples'] = {'t'}
            with self.assertRaises(ValueError):
                cli_predictions.sample(*args)
            meta.clear()
            with self.assertRaises(ValueError):
                cli_predictions.sample(*args)
        self.assertEqual([c.args[0] for c in client.request.call_args_list], ['thread/read', 'thread/sample'])
        self.assertTrue(client.request.call_args.args[1]['disableMcp'])
        self.assertEqual(client.request.call_args.args[1]['effort'], 'extended')
        self.assertIs(client.request.call_args.kwargs['expected_process'], client.process)
