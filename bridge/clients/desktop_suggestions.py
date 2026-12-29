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
    CHANGED, INVALID, manual_options, parse_suggestion, recent_dialogue, valid_suggestion,
)

UNSUPPORTED = '当前接入暂不支持单独生成建议'
UNAVAILABLE = '暂时无法生成输入建议'


def hint(manager, provider, sid, detail, binding, *, routes=None, candidate=None):
    """A reference to a recent, idle turn. Expose no dialogue, credential, or model request."""
    session = detail.get('session') or {}
    account = detail.get('draftAccountIdentity')
    model = session.get('model') or ''
    ready = provider == 'claude' and valid_suggestion(candidate)
    if (session.get('id') != sid or session.get('status') != 'idle'
            or session.get('requests') or detail.get('requests') or detail.get('queued')
            or session.get('loadingHistory') or detail.get('loadingHistory')
            or session.get('queuedCount') or session.get('activeTaskCount')
            or session.get('readOnly') or detail.get('readOnly') or session.get('archived')
            or isinstance(session.get('goal'), dict) and session['goal'].get('status') == 'active'
            or session.get('collaborationMode') == 'plan' or detail.get('connected') is False):
        return None
    if not ready and (not account or not isinstance(model, str)):
        return None
    native_revision = None
    generator = owner = ''
    if provider == 'deepseek':
        if ((detail.get('capabilities') or {}).get('standaloneSuggestions') is not True
                or type(session.get('suggestionSeq')) is not int or '/' not in model):
            return None
    elif provider == 'zcode':
        if not model.startswith('cmb-api:'):
            if getattr(manager.adapters.get(provider), 'pipe_revision', None) == 0:
                return {'status':'update-required'}
            native_revision = (detail.get('native') or {}).get('revision')
            if ((detail.get('capabilities') or {}).get('inputPrediction') is not True
                    or type(native_revision) is not int or native_revision < 0):
                return None
        elif '/' not in model:
            return None
    elif provider == 'claude':
        if ready:
            generator = 'native'
        elif routes and routes.get('route'):
            generator = routes['route']
        elif routes and routes.get('official'):
            from .claude.suggestions import local_owner
            adapter = manager.adapters[provider]
            try:
                owner = local_owner(adapter.cli.profile_resolver())
            except (AttributeError, OSError, ValueError):
                return None
            if not owner:
                return None
            generator = 'claude-code-confirm'
        elif sid not in manager.adapters[provider].index or not (routes or {}).get('savedApi'):
            return None
    elif provider == 'antigravity':
        from .antigravity.suggestions import executables
        if (not session.get('surfaceDirKey') or not detail.get('modelCatalogIdentity')
                or session.get('connectionState') != 'ready' or not executables()):
            return None
        generator = 'agy'
    else:
        return None
    # Native ZCode selects the model. A CLI can use its default if an older
    # desktop session did not record a model. API calls require a model ID.
    if native_revision is None and not ready and not valid_model_id(model) and (
            model or generator not in ('agy', 'claude-code', 'claude-code-confirm')):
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
    if generator:
        scope.extend((generator, owner, candidate if ready else None))
    if native_revision is not None:
        scope.extend((native_revision, detail['native'].get('logEpoch')))
    digest = hmac.new(manager.history_cursor_secret, json.dumps(scope).encode(), hashlib.sha256).hexdigest()
    value = {'sourceTurnId': digest[:32], 'id': digest[32:56], 'status': 'available', 'options': 1}
    if ready:
        value['status'] = 'ready'
    if generator:
        value['source'] = generator
    if native_revision is not None:
        value['nativeOnly'] = True
    return value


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
    reading = body.get('generate') is False
    keys = {'generate', 'sourceTurnId', 'predictionId'}
    if (not isinstance(body.get('predictionId'), str) or not isinstance(body.get('sourceTurnId'), str)
            or reading and (provider != 'claude' or set(body) != keys)
            or not reading and (set(body) != keys | {'options'} or body.get('generate') is not True
                                or not isinstance(body.get('options'), dict))):
        raise ValueError(INVALID)

    def read():
        manager.require_enabled(provider)
        detail = manager.call(provider, 'detail', sid, {'historyLimit': 40},
                              **({'_read_suggestion': True} if reading else {}))
        current = detail['session'].get('composerPrediction')
        if (not current or current.get('status') != ('ready' if reading else 'available')
                or current.get('sourceTurnId') != body['sourceTurnId'] or current.get('id') != body['predictionId']
                or manager.binding_epochs[provider] != binding):
            raise ValueError(CHANGED)
        return detail

    detail = read()
    if reading:
        candidate = detail.get('_nativeSuggestion')
        if not valid_suggestion(candidate):
            raise ValueError(CHANGED)
        return {'text': candidate.strip()}
    session = detail['session']
    account = detail['draftAccountIdentity']
    source = session['composerPrediction'].get('source')
    options = dict(body['options'])
    if source == 'claude-code-confirm' and options.pop('confirmClaudeCode', None) is not True:
        raise ValueError('请先确认本次使用本机 Claude Code 账号')
    model, effort, system = manual_options(options, account)
    parent = session.get('model') or ''
    selected = model or parent

    def verify():
        if (manager.binding_epochs[provider] != binding or manager._draft_account_identity(provider, sid, detail) != account
                or manager._model_identity(provider, sid) != detail.get('modelCatalogIdentity')):
            raise ValueError(CHANGED)

    def sample():
        if provider == 'zcode' and session['composerPrediction'].get('nativeOnly'):
            if body['options']['mode'] != 'native':
                raise ValueError('当前 ZCode 只支持原生输入建议，请选择跟随原生配置')
            result = manager._adapter_call(provider, 'prediction', sid, {
                'revision': detail['native']['revision'], 'account': account})
            read()
            candidate = result.get('text')
            return candidate.strip() if valid_suggestion(candidate) else None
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
        elif provider == 'antigravity' and source == 'agy':
            from .antigravity.suggestions import sample as google_sample
            adapter = manager.adapters[provider]
            level = effort or (session.get('effort') if selected and selected == parent else '') or ''
            canonical = selected
            if selected or level:
                _, canonical, level, _ = adapter.cli.canonicalize_model_selection(
                    selected or None, level, surface=session['surfaceDirKey'])
            raw = google_sample(adapter, session, canonical or '', level or '', system, text, verify)
        elif provider in ('zcode', 'claude'):
            use_cli = source in ('claude-code', 'claude-code-confirm')
            if effort and not use_cli:
                raise ValueError(INVALID)
            if provider == 'zcode':
                route, _, selected_id = selected.partition('/')
                if route != parent.partition('/')[0]:
                    raise ValueError(INVALID)
                credentials = manager._account_store(provider).suggestion_credentials(route, selected_id)
            else:
                if selected != parent or effort:
                    models = manager._catalog_models(provider, sid, {'section': 'models'})
                    row = next((item for item in models.get('models', []) if item.get('id') == selected), None)
                    if not row or effort and effort not in (row.get('efforts') or []):
                        raise ValueError(INVALID)
                selected_id = selected
                if use_cli:
                    from .claude.suggestions import sample as claude_sample
                    level = effort or (session.get('effort') if selected and selected == parent else '') or ''
                    raw = claude_sample(manager.adapters[provider], selected, level, system, text, read)
                elif source == 'claude-api':
                    from .claude.suggestions import api_credentials
                    credentials = api_credentials(manager.bridge.cli_access, account)
                else:
                    credentials = manager._account_store(provider).suggestion_credentials()
            if not use_cli:
                verify()
                raw = api_sample(credentials, selected_id, system, text)
        else:
            raise ValueError(UNSUPPORTED)
        read()
        return parse_suggestion(raw)

    result = manager.suggestion_cache.sample((provider, sid, binding, body['predictionId']), body['options'], sample)
    return {'text': result} if result else {}
