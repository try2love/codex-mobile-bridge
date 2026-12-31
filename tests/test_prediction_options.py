"""Isolated account, model catalog, and config contract. No real login or sampling."""
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

from bridge.clients.codex.prediction_options import PredictionOptions, configurable_sample


class PredictionOptionTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.home = Path(directory.name)
        self.settings = PredictionOptions(self.home)
        self.state = {'modelProvider': 'openai', 'cwd': '/project', 'latestModel': 'current'}
        self.catalog = Mock(return_value={'models': [
            {'id': 'current', 'efforts': ['new-level', 'low']}, {'id': 'other', 'efforts': ['dynamic']}]})
        self.account = 'a' * 64
        self.login('first')
        self.config = {'is_enabled': True, 'prompt': 'Native instructions.', 'prompt_version': 'next',
                       'prediction_model': '', 'prediction_reasoning_effort': 'new-level'}

    def login(self, account):
        tokens = {'access_token': 'fake', 'account_id': account}
        (self.home/'auth.json').write_text(json.dumps({'auth_mode': 'chatgpt', 'tokens': tokens}))
        self.claims = {'https://api.openai.com/auth': {'chatgpt_account_id': account}}

    def resolve(self, **settings):
        return self.settings.resolve({'account': self.account, 'mode': 'native', **settings},
                                     self.state, self.account, self.catalog)

    def test_version_boundary_includes_model_override_and_excludes_unknown_legacy_versions(self):
        for version in ('0.173.0-alpha.4', '0.173.0', '0.180.0-alpha.5.1', '1.0.0'):
            self.assertTrue(configurable_sample({'userAgent': 'codex_desktop/'+version+' (Mac)'}))
        for version in ('0.173.0-alpha.3', '0.168.2', 'unknown'):
            self.assertFalse(configurable_sample({'userAgent': 'codex_desktop/'+version}))

    @patch('bridge.clients.codex.prediction_options.subscription.request_json')
    def test_editable_prompt_follows_login_cache_without_sending_private_config(self, request):
        self.config.update(prompt_with_schema='PRIVATE SCHEMA', prompt_version='v1')
        request.side_effect = lambda *a, **kw: dict(self.config)
        read = lambda **kw: self.settings.prompt(self.state, self.account, **kw)
        with patch('bridge.clients.codex.prediction_options.subscription.claims', return_value=self.claims), \
                patch('bridge.clients.codex.prediction_options.time.monotonic', return_value=1) as clock:
            self.assertEqual(read(cached=True), {'cached': False})
            request.assert_not_called()
            first = read()
            self.assertEqual(read(cached=True), first)
            self.assertEqual(set(first), {'prompt', 'revision', 'source', 'checkAfter', 'gateway'})
            self.assertEqual(first['prompt'], self.config['prompt'])
            self.assertNotIn('PRIVATE', repr(first))
            self.assertEqual(first['source'], 'codex')
            self.config.update(prompt='Updated')
            clock.return_value += first['checkAfter'] - 1
            self.assertEqual(read(), first)
            clock.return_value += 2
            new = read()
            self.assertNotEqual(new['revision'], first['revision'])
            options = self.resolve(mode='custom', followPrompt=True, prompt='', model='other', effort='dynamic')
            self.assertIn('Updated', options['prompt'])
            self.assertNotIn('PRIVATE', options['prompt'])
            self.assertEqual((options['model'], options['effort']), ('other', 'dynamic'))
            self.assertEqual(request.call_count, 2)
            self.config.update(prompt_version='v2')
            clock.return_value += 1
            self.assertNotEqual(read(refresh=True)['revision'], new['revision'])
            for value in ('', 'X'*4001, 'bad\0text', None):
                clock.return_value += 1
                self.config.update(prompt=value)
                self.assertEqual(read(refresh=True)['source'], 'gateway')
                with self.assertRaises(ValueError):
                    self.resolve(mode='custom', followPrompt=True)
            with self.assertRaises(ValueError):
                self.resolve(mode='custom', followPrompt=True, prompt='My own')
            self.login('other')
            with self.assertRaises(ValueError):
                read()

    @patch('bridge.clients.codex.prediction_options.subscription.request_json')
    def test_prompt_does_not_contact_native_service_for_api_providers(self, request):
        for provider in ['openai', 'external']:
            (self.home/'auth.json').write_text(json.dumps({'auth_mode':'apikey','OPENAI_API_KEY':'fake'}))
            value = self.settings.prompt(dict(self.state, modelProvider=provider), self.account)
            self.assertEqual(value['source'], 'gateway')
        request.assert_not_called()

    @patch('bridge.clients.codex.prediction_options.subscription.request_json')
    def test_native_uses_verified_private_config_and_reuses_it_only_for_that_login(self, request):
        request.return_value = self.config
        with patch('bridge.clients.codex.prediction_options.subscription.claims', side_effect=lambda _: self.claims):
            options = self.resolve()
            self.assertNotIn('model', options)
            self.assertIn('Native instructions.', options['prompt'])
            self.assertIn('"suggestion"', options['prompt'])
            self.assertEqual(options['effort'], 'new-level')
            self.assertNotIn('fake', repr(options))
            self.assertEqual(options, self.resolve())
            request.assert_called_once_with('wham/predictions/config', 'fake', account_id='first')
            self.login('second')
            self.config = {**self.config, 'prediction_model': 'other', 'prediction_reasoning_effort': 'dynamic',
                           'prompt_with_schema': 'Complete native schema'}
            request.return_value = self.config
            self.assertEqual(self.resolve()['prompt'], 'Complete native schema')
            self.assertEqual(self.resolve()['model'], 'other')
            self.assertEqual(request.call_count, 2)
            self.claims = {}
            with self.assertRaises(ValueError):
                self.resolve()
            self.assertEqual(request.call_count, 2)

    @patch('bridge.clients.codex.prediction_options.subscription.request_json')
    def test_rejected_or_unavailable_native_policy_never_falls_back(self, request):
        with patch('bridge.clients.codex.prediction_options.subscription.claims', return_value=self.claims):
            for changes in ({'is_enabled': False}, {'unsupported_models': ['current']},
                            {'prompt': ''}, {'prompt_with_schema': []}, {'prediction_model': 'removed'},
                            {'prediction_reasoning_effort': 'missing'}, {'prediction_model': False},
                            {'prediction_reasoning_effort': []}, {'unsupported_models': [None]}):
                request.return_value = {**self.config, **changes}
                self.settings = PredictionOptions(self.home)
                with self.assertRaises(ValueError):
                    self.resolve()
            self.settings = PredictionOptions(self.home)
            request.side_effect = OSError('fake token')
            with self.assertRaises(ValueError) as error:
                self.resolve()
            self.assertNotIn('fake token', str(error.exception))

    @patch('bridge.clients.codex.prediction_options.subscription.request_json')
    def test_custom_only_uses_the_selected_model_and_never_contacts_native_config(self, request):
        result = self.resolve(mode='custom', prompt='我的偏好\n短一些', model='other', effort='dynamic')
        self.assertIn('我的偏好\n短一些', result['prompt'])
        self.assertEqual((result['model'], result['effort']), ('other', 'dynamic'))
        self.assertNotIn('model', self.resolve(mode='custom'))
        for changes in ({'effort': 'dynamic'}, {'model': 'other', 'effort': 'low'},
                        {'model': 'not-installed'}, {'prompt': '\0'}, {'prompt': 'a'*4001},
                        {'account': 'b'*64}, {'prompt': {}}, {'tools': True}, {'mode': 'native', 'prompt': 'change'}):
            with self.assertRaises(ValueError):
                self.resolve(**{'mode': 'custom', **changes})
        self.state['latestCollaborationMode'] = {'mode': 'plan'}
        with self.assertRaises(ValueError):
            self.resolve()
        request.assert_not_called()
