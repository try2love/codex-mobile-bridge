"""Drafts may observe an eligible turn. A phone cannot submit history, a route, or credentials."""
import io
import json
import threading
import unittest
from types import SimpleNamespace
from unittest.mock import Mock, patch

from bridge.clients import desktop_suggestions as drafts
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
        self.manager.call.side_effect = lambda *_: self.read()
        self.request = {'generate': True, 'options': {'mode': 'native', 'account': 'a'}}
        self.reset()

    def read(self):
        self.session['composerPrediction'] = drafts.hint(self.manager, self.provider, 's', self.detail, 1)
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
