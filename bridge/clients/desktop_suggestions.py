"""Generate an isolated draft via the active application, never via its chat send operation."""
import hashlib
import hmac
import json
import re
from http.client import HTTPException
from urllib.parse import urlsplit
from urllib.request import HTTPSHandler, Request, build_opener

from bridge.features.accounts.accounts import Accounts
from bridge.features.accounts.models import NoRedirect, valid_model_id
from bridge.features.auth.tls import client_context
from bridge.features.sessions.suggestions import (
    CHANGED, INVALID, manual_options, parse_suggestion, recent_dialogue,
)

UNSUPPORTED = '当前接入暂不支持单独生成建议'
UNAVAILABLE = '暂时无法生成输入建议'


def hint(manager, provider, sid, detail, binding):
    """A reference to a recent, idle turn. Expose no dialogue, credential, or model request."""
    session = detail.get('session') or {}
    account = detail.get('draftAccountIdentity')
    model = session.get('model')
    if (not account or session.get('id') != sid or not valid_model_id(model)
            or session.get('status') != 'idle' or session.get('requests') or detail.get('requests')
            or session.get('loadingHistory') or detail.get('loadingHistory')
            or isinstance(session.get('goal'), dict) and session['goal'].get('status') == 'active'
            or session.get('collaborationMode') == 'plan' or detail.get('connected') is False):
        return None
    if provider == 'deepseek':
        if ((detail.get('capabilities') or {}).get('standaloneSuggestions') is not True
                or type(session.get('suggestionSeq')) is not int or '/' not in model):
            return None
    elif provider == 'zcode':
        if not model.startswith('cmb-api:') or '/' not in model:
            return None
    elif provider == 'claude':
        if sid not in manager.adapters[provider].index:
            return None
    else:
        return None
    messages = detail.get('messages')
    if not isinstance(messages, list):
        return None
    last = next((row for row in reversed(messages) if isinstance(row, dict) and row.get('role') in ('assistant', 'user') and row.get('text')), None)
    if not last or not isinstance(last.get('text'), str):
        return None
    scope = [binding, provider, sid, account, model, session.get('effort'), session.get('suggestionSeq'),
             detail.get('modelCatalogIdentity'), session.get('updatedAt'), last.get('turnId'), last.get('id'),
             last.get('key'), last.get('version'), len(last['text']), last['text'][-512:]]
    digest = hmac.new(manager.history_cursor_secret, json.dumps(scope).encode(), hashlib.sha256).hexdigest()
    return {'sourceTurnId': digest[:32], 'id': digest[32:56], 'status': 'available', 'options': 1}


def api_sample(credentials, model, system, text):
    """Only previously saved credentials, matching the active native route, reach this function."""
    base = Accounts.api_url(credentials['baseUrl'])
    key = credentials.get('apiKey')
    if not isinstance(key, str) or not re.fullmatch(r'[!-~]{1,8192}', key) or not valid_model_id(model):
        raise ValueError(UNSUPPORTED)
    headers = {'Content-Type': 'application/json', 'Accept': 'application/json', 'Authorization': 'Bearer ' + key}
    kind = credentials['apiFormat']
    user = {'role': 'user', 'content': text}
    if kind == 'anthropic-messages':
        if not urlsplit(base).path.endswith('/v1'):
            base += '/v1'
        endpoint = '/messages'
        headers['anthropic-version'] = '2023-06-01'
        if credentials.get('authScheme', 'x-api-key') == 'x-api-key':
            del headers['Authorization']
            headers['x-api-key'] = key
        payload = {'system': system, 'messages': [user], 'max_tokens': 1024}
    elif kind == 'openai-responses':
        endpoint = '/responses'
        payload = {'instructions': system, 'input': [user], 'store': False, 'max_output_tokens': 1024}
    elif kind == 'openai-chat-completions':
        endpoint = '/chat/completions'
        payload = {'messages': [{'role': 'system', 'content': system}, user], 'max_completion_tokens': 1024}
    else:
        raise ValueError(UNSUPPORTED)
    payload['model'] = model
    try:
        request = Request(base + endpoint, data=json.dumps(payload).encode(), headers=headers)
        with build_opener(NoRedirect(), HTTPSHandler(context=client_context())).open(request, timeout=22) as response:
            raw = response.read(65537)
        if len(raw) > 65536:
            raise ValueError()
        result = json.loads(raw)
        if kind == 'anthropic-messages' and result.get('stop_reason') == 'end_turn':
            return ''.join(b['text'] for b in result['content'] if b['type'] == 'text')
        if kind == 'openai-responses' and result.get('status') == 'completed':
            return ''.join(b['text'] for row in result['output'] if row['type'] == 'message'
                           for b in row['content'] if b['type'] == 'output_text')
        if kind == 'openai-chat-completions':
            choice = result['choices'][0]
            if choice['finish_reason'] == 'stop' and not choice['message'].get('tool_calls'):
                return choice['message']['content']
    except (OSError, HTTPException, ValueError, TypeError, IndexError, KeyError, AttributeError, RecursionError):
        raise ValueError(UNAVAILABLE) from None
    raise ValueError(UNAVAILABLE)


def predict(manager, provider, sid, body, binding):
    if (set(body) != {'options', 'generate', 'sourceTurnId', 'predictionId'} or body.get('generate') is not True
            or not isinstance(body['options'], dict) or not isinstance(body['predictionId'], str)
            or not isinstance(body['sourceTurnId'], str)):
        raise ValueError(INVALID)

    def read():
        manager.require_enabled(provider)
        detail = manager.call(provider, 'detail', sid, {'historyLimit': 40})
        current = detail['session'].get('composerPrediction')
        if (not current or current['sourceTurnId'] != body['sourceTurnId'] or current['id'] != body['predictionId']
                or manager.binding_epochs[provider] != binding):
            raise ValueError(CHANGED)
        return detail

    detail = read()
    session = detail['session']
    account = detail['draftAccountIdentity']
    model, effort, system = manual_options(body['options'], account)
    parent = session['model']
    selected = model or parent

    def sample():
        text = recent_dialogue(detail['messages'])
        if provider == 'deepseek':
            if selected.partition('/')[0] != parent.partition('/')[0]:
                raise ValueError(INVALID)
            if manager._draft_account_identity(provider, sid, detail) != account:
                raise ValueError(CHANGED)
            result = manager._adapter_call(provider, 'prediction', sid, {
                'seq': session['suggestionSeq'], 'parent': parent, 'model': selected,
                'effort': effort or (session.get('effort') if selected == parent else '') or '',
                'prompt': system, 'input': text})
            raw = result.get('text')
        elif provider in ('zcode', 'claude'):
            if effort:
                raise ValueError(INVALID)
            store = manager._account_store(provider)
            if provider == 'zcode':
                route, _, selected_id = selected.partition('/')
                if route != parent.partition('/')[0]:
                    raise ValueError(INVALID)
                credentials = store.suggestion_credentials(route, selected_id)
            else:
                if selected != parent:
                    models = manager._catalog_models(provider, sid, {'section': 'models'})
                    if not any(row.get('id') == selected for row in models.get('models', [])):
                        raise ValueError(INVALID)
                selected_id = selected
                credentials = store.suggestion_credentials()
            if (manager._draft_account_identity(provider, sid, detail) != account
                    or manager._model_identity(provider, sid) != detail.get('modelCatalogIdentity')
                    or manager.binding_epochs[provider] != binding):
                raise ValueError(CHANGED)
            raw = api_sample(credentials, selected_id, system, text)
        else:
            raise ValueError(UNSUPPORTED)
        read()
        return parse_suggestion(raw)

    result = manager.suggestion_cache.sample((provider, sid, binding, body['predictionId']), body['options'], sample)
    return {'text': result} if result else {}
