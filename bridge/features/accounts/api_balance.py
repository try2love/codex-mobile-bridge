"""On-demand balances for API routes with a documented billing endpoint."""
import hashlib
import json
import re
import threading
import time
from collections import OrderedDict
from decimal import Decimal, InvalidOperation
from http.client import HTTPException
from urllib.error import HTTPError
from urllib.request import HTTPSHandler, Request, build_opener

from bridge.features.accounts.models import NoRedirect
from bridge.features.auth.tls import client_context


def provider_for(base):
    # Only exact first-party API roots are eligible. Never derive a billing
    # host from a model name or forward a compatible proxy's secret elsewhere.
    base = base.rstrip('/') if isinstance(base, str) else ''
    if base in ('https://api.deepseek.com', 'https://api.deepseek.com/v1',
                'https://api.deepseek.com/anthropic', 'https://api.deepseek.com/anthropic/v1'):
        return 'deepseek'
    if base in ('https://openrouter.ai/api', 'https://openrouter.ai/api/v1'):
        return 'openrouter'
    if base in ('https://api.openai.com', 'https://api.openai.com/v1'):
        return 'openai'
    return None


def _get(url, key):
    request = Request(url, headers={'Accept': 'application/json', 'Authorization': 'Bearer ' + key})
    opener = build_opener(NoRedirect(), HTTPSHandler(context=client_context()))
    with opener.open(request, timeout=6) as response:
        body = response.read(65537)
    if len(body) > 65536:
        raise ValueError()
    return json.loads(body, parse_float=Decimal)


def _amount(value):
    if type(value) not in (int, str, Decimal) or len(str(value)) > 64:
        raise ValueError()
    amount = Decimal(value)
    if not amount.is_finite() or abs(amount.adjusted()) > 30 or abs(amount.as_tuple().exponent) > 30:
        raise ValueError()
    return format(amount, 'f')


def _deepseek(key):
    data = _get('https://api.deepseek.com/user/balance', key)
    wallets = []
    for info in data['balance_infos']:
        currency = info['currency']
        if currency not in ('CNY', 'USD') or any(w['currency'] == currency for w in wallets):
            raise ValueError()
        wallet = {'currency': currency, 'remaining': _amount(info['total_balance'])}
        for field, name in (('topped_up_balance', 'toppedUp'), ('granted_balance', 'granted')):
            if field in info:
                wallet[name] = _amount(info[field])
        wallets.append(wallet)
    if not wallets:
        raise ValueError()
    return {'wallets': wallets}


def _openrouter(key):
    data = _get('https://openrouter.ai/api/v1/key', key)['data']
    if data['limit'] is None and data['limit_remaining'] is None:
        budget = {'unlimited': True}
    else:
        budget = {'currency': 'USD', 'limit': _amount(data['limit']),
                  'remaining': _amount(data['limit_remaining'])}
        if data.get('limit_reset') in ('daily', 'weekly', 'monthly'):
            budget['reset'] = data['limit_reset']
    # A standard key can read its budget even if the account wallet is private.
    try:
        account = _get('https://openrouter.ai/api/v1/credits', key)['data']
        remaining = Decimal(_amount(account['total_credits'])) - Decimal(_amount(account['total_usage']))
        return {'budget': budget, 'wallets': [{'currency': 'USD', 'remaining': _amount(remaining)}]}
    except HTTPError as exc:
        exc.close()
        return {'budget': budget, 'walletError': 'permission' if exc.code in (401, 403) else 'unavailable'}
    except (OSError, HTTPException, ValueError, InvalidOperation, KeyError, TypeError, RecursionError):
        return {'budget': budget, 'walletError': 'unavailable'}


_READERS = {'deepseek': _deepseek, 'openrouter': _openrouter}


def supports_balance(base):
    return provider_for(base) in _READERS


class ApiBalances:
    """Keep display data in memory only. A refresh never holds an account lock."""
    def __init__(self):
        self.entries = OrderedDict()
        self.lock = threading.Lock()

    def query(self, value, resolve, client='codex'):
        identifier, refresh = value.get('id'), value.get('refresh', False)
        if (set(value) - {'action', 'operation', 'provider', 'id', 'refresh'}
                or identifier is not None and not isinstance(identifier, str) or not isinstance(refresh, bool)):
            raise ValueError('账号详情请求无效')
        credentials = resolve(identifier)
        result = self.read(credentials, refresh, (client, identifier))
        if credentials != resolve(identifier):
            raise ValueError('账号身份已变化，请刷新列表')
        return result

    def read(self, credentials, refresh=False, account=None):
        base, key = credentials.get('baseUrl'), credentials.get('apiKey')
        provider = provider_for(base)
        if provider not in _READERS:
            return {'provider': provider, 'status': 'unsupported'}
        if not isinstance(key, str) or not re.fullmatch(r'[\x21-\x7e]{1,8192}', key):
            return {'provider': provider, 'status': 'error', 'error': 'credential'}
        scope = (account, hashlib.sha256((base + '\0' + key).encode()).digest())
        started = time.monotonic()
        with self.lock:
            row = self.entries.setdefault(scope, {'lock': threading.Lock()})
            self.entries.move_to_end(scope)
            if len(self.entries) > 32:
                self.entries.popitem(last=False)
        with row['lock']:
            previous = row.get('value', {})
            ttl = 60 if previous.get('error') else 300
            if previous and (started < row['at'] or not refresh and started - row['at'] < ttl):
                return previous
            try:
                data = _READERS[provider](key)
                result = dict(data, provider=provider, status='ready', updatedAt=time.time())
            except HTTPError as exc:
                exc.close()
                reason = {401: 'credential', 403: 'permission', 429: 'limited'}.get(exc.code, 'unavailable')
                result = {'error': reason}
            except (OSError, HTTPException, ValueError, InvalidOperation, KeyError, TypeError, RecursionError):
                result = {'error': 'unavailable'}
            if result.get('error'):
                stale = previous.get('updatedAt') and result['error'] in ('unavailable', 'limited')
                result = dict(previous if stale else {}, **result, status='stale' if stale else 'error', provider=provider)
            row.update(value=result, at=time.monotonic())
            return result
