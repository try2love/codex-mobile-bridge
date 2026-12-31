import json
import unittest
from concurrent.futures import ThreadPoolExecutor
from decimal import Decimal
from io import BytesIO
from urllib.error import HTTPError
from unittest.mock import Mock, patch

import test_accounts
from bridge.clients.manager import DesktopSessions
from bridge.features.accounts.api_balance import ApiBalances, _get


DEEP = {'baseUrl': 'https://api.deepseek.com/v1', 'apiKey': 'fixture-secret'}
ROUTER = {'baseUrl': 'https://openrouter.ai/api/v1', 'apiKey': 'fixture-router'}
BALANCE = {'balance_infos': [
    {'currency': 'CNY', 'total_balance': '0.00', 'granted_balance': '0', 'topped_up_balance': '0.00'},
    {'currency': 'USD', 'total_balance': '0.000000101'}], 'secret': 'discard-me'}


class ApiBalanceTests(unittest.TestCase):
    def setUp(self):
        self.reader = ApiBalances()

    def test_only_exact_origins_and_no_private_response_fields(self):
        with patch('bridge.features.accounts.api_balance._get', return_value=BALANCE) as get:
            for url in ('https://api.deepseek.com.custom/v1', 'http://api.deepseek.com',
                        'https://api.deepseek.com/custom', 'https://user@api.deepseek.com/v1',
                        'https://openrouter.ai/api/v1?x=1', 'https://api.openai.com/v1'):
                self.assertEqual(self.reader.read(dict(DEEP, baseUrl=url))['status'], 'unsupported')
            get.assert_not_called()
            value = self.reader.read(DEEP)
            get.assert_called_once_with('https://api.deepseek.com/user/balance', DEEP['apiKey'])
        self.assertEqual(value['wallets'], [
            {'currency': 'CNY', 'remaining': '0.00', 'toppedUp': '0.00', 'granted': '0'},
            {'currency': 'USD', 'remaining': '0.000000101'}])
        self.assertNotIn('discard-me', json.dumps(value))
        self.assertNotIn(DEEP['apiKey'], json.dumps(value))

    def test_transport_does_not_follow_redirects_or_read_oversized_bodies(self):
        with patch('bridge.features.accounts.api_balance.build_opener') as build:
            response = build.return_value.open.return_value.__enter__.return_value
            response.read.return_value = b' ' * 65537
            with self.assertRaises(ValueError):
                _get('https://api.deepseek.com/user/balance', 'demo')
            self.assertIsNone(build.call_args.args[0].redirect_request(None, None, 302, '', {}, 'https://other.test'))
            response.read.assert_called_once_with(65537)

    def test_router_distinguishes_limits_from_optional_account_credits(self):
        with patch('bridge.features.accounts.api_balance._get') as get:
            body = BytesIO()
            get.side_effect = [{'data': {'limit': 25, 'limit_remaining': 0, 'limit_reset': 'monthly'}},
                               HTTPError('', 403, 'private', {}, body)]
            value = self.reader.read(ROUTER)
            self.assertEqual(value['budget'], {'currency': 'USD', 'limit': '25', 'remaining': '0', 'reset': 'monthly'})
            self.assertEqual(value['walletError'], 'permission')
            self.assertTrue(body.closed)
            self.assertNotIn('wallets', value)
            get.side_effect = [{'data': {'limit': None, 'limit_remaining': None}},
                               {'data': {'total_credits': 5, 'total_usage': Decimal('0.81')}}]
            value = self.reader.read(ROUTER, True)
            self.assertEqual(value['budget'], {'unlimited': True})
            self.assertEqual(value['wallets'], [{'currency': 'USD', 'remaining': '4.19'}])

    def test_only_reuse_errors_within_current_route_and_preserve_time(self):
        with patch('bridge.features.accounts.api_balance._get', return_value=BALANCE) as get:
            value = self.reader.read(DEEP)
            get.side_effect = OSError('private')
            self.assertIs(self.reader.read(DEEP), value)
            stale = self.reader.read(DEEP, True)
            self.assertEqual(stale['updatedAt'], value['updatedAt'])
            self.assertEqual(stale['status'], 'stale')
            self.assertNotIn('wallets', self.reader.read(dict(DEEP, apiKey='other')))
            self.assertNotIn('wallets', self.reader.read(dict(DEEP, baseUrl='https://api.deepseek.com/anthropic')))
            body = BytesIO()
            get.side_effect = HTTPError('', 401, 'private', {}, body)
            self.assertEqual(self.reader.read(DEEP, True), {'provider': 'deepseek', 'status': 'error', 'error': 'credential'})
            self.assertTrue(body.closed)
            get.side_effect = None
            for bad in (None, 'NaN', True, '1e9999999', {'invalid': 0}):
                get.return_value = {'balance_infos': [{'currency': 'USD', 'total_balance': bad}]}
                self.assertEqual(self.reader.read(DEEP, True)['status'], 'error')

    def test_changed_account_and_concurrent_reads(self):
        with patch('bridge.features.accounts.api_balance._get', return_value=BALANCE) as get:
            with ThreadPoolExecutor(max_workers=5) as pool:
                results = list(pool.map(self.reader.read, [DEEP]*5))
            self.assertEqual(get.call_count, 1)
            self.assertTrue(all(item == results[0] for item in results))
            with self.assertRaises(ValueError):
                self.reader.query({'id': 'active'}, Mock(side_effect=[DEEP, ROUTER]))
            with self.assertRaises(ValueError):
                self.reader.query({'id': 'active', 'baseUrl': 'https://other.test'}, Mock())

    def test_desktop_queries_only_resolve_selected_account(self):
        manager = object.__new__(DesktopSessions)
        manager.api_balances = self.reader
        manager.config = {}
        manager._account_store = Mock()
        resolve = manager._account_store.return_value.api_credentials
        resolve.return_value = DEEP
        with patch('bridge.features.accounts.api_balance._get', return_value=BALANCE):
            for family in ('claude', 'deepseek', 'zcode'):
                result = manager.client_accounts(family, {'operation': 'balance', 'id': 'saved'})
                self.assertEqual(result['status'], 'ready')
                resolve.assert_called_with('saved')
            manager.client_accounts('deepseek', {'operation': 'balance', 'id': 'current-api'})
            resolve.assert_called_with(None, current=True)
            manager.config['deepseekManualBinding'] = True
            with self.assertRaises(ValueError):
                manager.client_accounts('deepseek', {'operation': 'balance', 'id': 'current-api'})


class SavedApiBalanceTests(unittest.TestCase):
    setUp = test_accounts.AccountsTests.setUp
    tearDown = test_accounts.AccountsTests.tearDown

    def test_saved_api_explicit_query_is_separate_from_models_and_monitor(self):
        with patch('bridge.features.accounts.api_balance._get', return_value=BALANCE) as get:
            row = self.manager.add_api({'name': 'Test', 'model': 'fixture', **DEEP})['accounts'][-1]
            self.assertTrue(self.manager.public()['apiBalance'])
            get.assert_not_called()
            value = self.manager.control({'action': 'account', 'operation': 'balance', 'id': row['id']})
            self.assertEqual(value['wallets'][0]['remaining'], '0.00')
            self.assertNotIn('wallets', json.dumps(self.manager.public()))
            self.assertEqual(get.call_count, 1)
            with patch.object(self.manager.info, 'read_identity', return_value={
                    'kind': 'api', 'baseUrl': DEEP['baseUrl'], 'key': DEEP['apiKey']}):
                current = self.manager.account({'operation': 'balance'})
                self.assertEqual(value['wallets'], current['wallets'])
                self.assertEqual(current, self.manager.account({'operation': 'balance'}))
            self.assertEqual(get.call_count, 2)
            self.manager.state.update(phase='switching')
            with self.assertRaises(ValueError):
                self.manager.account({'operation': 'balance', 'id': row['id']})
