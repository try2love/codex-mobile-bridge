"""Isolated account, model catalog, and config contract. No real login or sampling."""
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

from bridge.clients.codex.configuration import current_app_server
from bridge.clients.codex.prediction_options import PredictionOptions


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

    def test_sampling_uses_the_current_app_server_protocol(self):
        for version in ('0.180.0', '0.180.0-alpha.5.1', '0.180.1+build.3', '1.0.0'):
            self.assertTrue(current_app_server({'userAgent': 'codex_desktop/'+version+' (Mac)'}))
        for version in ('0.173.0-alpha.4', '0.179.9', '0.180.0-alpha.4', '0.181.0-alpha.1', 'unknown', '0.175.1 cli/0.180.0'):
            self.assertFalse(current_app_server({'userAgent': 'codex_desktop/'+version}))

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
