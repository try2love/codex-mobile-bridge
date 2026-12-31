"""Resolve one explicit sample. Never send history, a prompt or a token to a user-specified URL."""
import json
import re
import threading
import time
from http.client import HTTPException
from pathlib import Path

from bridge.features.sessions.suggestions import (SCHEMA, CHANGED, INVALID, custom_prompt,
                                                  prompt_default, valid_prompt, valid_suggestion)
from bridge.features.accounts import subscription
from bridge.features.accounts.draft_identity import codex_account_identity, draft_identity
from bridge.features.accounts.models import supports_effort, valid_effort, valid_model_id

from .daemon_network import daemon_version


UNAVAILABLE = '暂时无法读取当前账号的原生建议配置，请稍后重试或改用自定义'
CACHE_SECONDS = 300


def configurable_sample(info):
    """The first desktop app-server supporting a sample model override was 0.173.0-alpha.4."""
    match = re.fullmatch(r'(\d{1,5})\.(\d{1,5})\.(\d{1,5})(?:-alpha\.(\d{1,5})(?:\.\d+)*)?(?:\+[\w.-]+)?',
                         daemon_version(info) or '')
    return bool(match and (*map(int, match.groups()[:3]), int(match[4] or 100000)) >= (0, 173, 0, 4))


def parent_model(state):
    mode = state.get('latestCollaborationMode') or {}
    return state.get('latestModel') or (mode.get('settings') or {}).get('model')


class PredictionOptions:
    """Keep only the current account's config, never the access token or a custom prompt."""

    def __init__(self, home):
        self.home = Path(home)
        self.cache = None
        self.lock = threading.Lock()

    def _config(self, scope, *, refresh=False, editable=False, cached=False):
        started = time.monotonic()
        with self.lock:
            try:
                auth = json.loads((self.home/'auth.json').read_text(encoding='utf-8'))
                tokens = auth.get('tokens') or {}
                token, account = tokens.get('access_token'), tokens.get('account_id')
                if editable and (auth.get('auth_mode') == 'apikey' or not account and auth.get('OPENAI_API_KEY')):
                    return {}
                if (auth.get('auth_mode') not in (None, 'chatgpt') or not isinstance(token, str) or not token
                        or not isinstance(account, str) or not re.fullmatch(r'[A-Za-z0-9_-]{1,128}', account)
                        or draft_identity('chatgpt', account) != scope[1]
                        or (subscription.claims(token).get('https://api.openai.com/auth') or {}).get(
                            'chatgpt_account_id') != account):
                    raise ValueError
                if (self.cache and self.cache[0] == scope and time.monotonic() < self.cache[1]
                        and (not refresh or self.cache[1] >= started + CACHE_SECONDS)):
                    return self.cache[2]
                if cached:
                    return None
                if self.cache and self.cache[0] != scope:
                    self.cache = None
                value = subscription.request_json('wham/predictions/config', token, account_id=account)
                if not isinstance(value, dict):
                    raise ValueError
                self.cache = (scope, time.monotonic()+CACHE_SECONDS, value)
                return value
            except (OSError, AttributeError, TypeError, ValueError, RecursionError, HTTPException):
                raise ValueError(UNAVAILABLE) from None

    @staticmethod
    def _enabled(config, parent):
        excluded = config.get('unsupported_models', [])
        return (config.get('is_enabled') is True and isinstance(excluded, list)
                and all(valid_model_id(item) for item in excluded) and parent not in excluded
                and isinstance(config.get('prompt_version'), str) and bool(config['prompt_version'].strip()))

    def prompt(self, state, account, *, refresh=False, cached=False):
        """Project only independently editable text. Never split a prompt containing a schema."""
        provider, parent = state.get('modelProvider'), parent_model(state)
        if not account or provider != 'openai' or not valid_model_id(parent):
            return prompt_default()
        owner = codex_account_identity(self.home, provider)
        if not owner:
            raise ValueError(CHANGED)
        config = self._config((account, owner), refresh=refresh, editable=True, cached=cached)
        if config is None:
            return {'cached': False}
        if owner != codex_account_identity(self.home, provider):
            raise ValueError(CHANGED)
        text = config.get('prompt')
        if not self._enabled(config, parent) or not valid_prompt(text, 4000) or not text.strip():
            return prompt_default()
        return {**prompt_default(text, config['prompt_version'], 'codex'), 'checkAfter': CACHE_SECONDS,
                'gateway': prompt_default()}

    def resolve(self, data, state, account, catalog):
        if not isinstance(data, dict) or data.get('mode') not in ('native', 'custom'):
            raise ValueError(INVALID)
        provider, parent = state.get('modelProvider'), parent_model(state)
        owner = codex_account_identity(self.home, provider)
        if not account or data.get('account') != account or not owner:
            raise ValueError(CHANGED)
        if (state.get('latestCollaborationMode') or {}).get('mode') == 'plan':
            raise ValueError('计划模式下暂不生成输入建议')
        if data['mode'] == 'native':
            if set(data) != {'mode', 'account'}:
                raise ValueError(INVALID)
            if provider != 'openai' or not valid_model_id(parent):
                raise ValueError('当前会话不支持原生建议配置，可改用自定义')
            config = self._config((account, owner))
            if not self._enabled(config, parent):
                raise ValueError('当前账号或模型未启用原生建议，可改用自定义')
            prompt = config.get('prompt_with_schema', '')
            if not isinstance(prompt, str):
                raise ValueError(UNAVAILABLE)
            if not prompt.strip():
                text = config.get('prompt')
                if not valid_prompt(text, 16000) or not text.strip():
                    raise ValueError(UNAVAILABLE)
                prompt = text + SCHEMA
            model = config.get('prediction_model', '')
            effort = config.get('prediction_reasoning_effort', '')
        else:
            if set(data) - {'mode', 'account', 'model', 'effort', 'prompt', 'followPrompt'}:
                raise ValueError(INVALID)
            text = data.get('prompt', '')
            follow = data.get('followPrompt', False)
            if not valid_prompt(text, 4000) or not isinstance(follow, bool) or follow and text:
                raise ValueError(INVALID)
            if follow:
                default = self.prompt(state, account)
                if default['source'] != 'codex':
                    raise ValueError(UNAVAILABLE)
                text = default['prompt']
            prompt = custom_prompt(text)
            model, effort = data.get('model', ''), data.get('effort', '')
        if (not valid_prompt(prompt, 16384) or not isinstance(model, str) or not isinstance(effort, str)
                or model and not valid_model_id(model) or effort and not valid_effort(effort)):
            raise ValueError(INVALID)
        resolved = {'prompt': prompt, 'owner': owner, 'parent': parent}
        if model or effort:
            selected = next((row for row in catalog()['models'] if row.get('id') == (model or parent)), None)
            if not selected:
                raise ValueError('建议模型已不可用，请重新选择')
            if model:
                resolved['model'] = model
            if effort:
                if provider != 'openai' or not supports_effort(selected, effort):
                    raise ValueError('建议模型不支持此思考强度，请重新选择')
                resolved['effort'] = effort
        if owner != codex_account_identity(self.home, provider):
            raise ValueError(CHANGED)
        return resolved
