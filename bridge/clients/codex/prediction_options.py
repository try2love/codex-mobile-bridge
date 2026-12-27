"""Resolve one explicit sample. Never send history, a prompt or a token to a user-specified URL."""
import json
import re
import threading
import time
import unicodedata
from http.client import HTTPException
from pathlib import Path

from bridge.features.accounts import subscription
from bridge.features.accounts.draft_identity import codex_account_identity
from bridge.features.accounts.models import supports_effort, valid_effort, valid_model_id

from .daemon_network import daemon_version


DEFAULT_PROMPT = ('Predict one short message the user is likely to type next, in their language and voice. '
                  'If unclear or finished, leave the suggestion empty.')
SCHEMA = ('  Return only JSON matching this schema: '
          '{"type":"object","properties":{"suggestion":{"type":["string","null"]}},'
          '"required":["suggestion"],"additionalProperties":false}.')
UNAVAILABLE = '暂时无法读取当前账号的原生建议配置，请稍后重试或改用自定义'
CHANGED = '账号或会话已变化，请重新打开建议设置'
INVALID = '输入建议设置无效'


def configurable_sample(info):
    """The first desktop app-server supporting a sample model override was 0.173.0-alpha.4."""
    match = re.fullmatch(r'(\d{1,5})\.(\d{1,5})\.(\d{1,5})(?:-alpha\.(\d{1,5})(?:\.\d+)*)?(?:\+[\w.-]+)?',
                         daemon_version(info) or '')
    return bool(match and (*map(int, match.groups()[:3]), int(match[4] or 100000)) >= (0, 173, 0, 4))


def parent_model(state):
    mode = state.get('latestCollaborationMode') or {}
    return state.get('latestModel') or (mode.get('settings') or {}).get('model')


def valid_prompt(text, limit):
    return isinstance(text, str) and len(text) <= limit and all(
        c in '\n\r\t' or unicodedata.category(c) not in ('Cc', 'Cs') and
        unicodedata.bidirectional(c) not in ('RLO', 'LRO', 'RLE', 'LRE', 'PDF', 'RLI', 'LRI', 'FSI', 'PDI')
        for c in text)


def valid_suggestion(text):
    """Apply the same single-line draft rules to native results and older adapter replies."""
    return (valid_prompt(text, 500) and bool(text.strip()) and text.splitlines() == [text]
            and not text.strip().startswith('/') and '\t' not in text)


def custom_prompt(text=''):
    return ((text.strip() or DEFAULT_PROMPT) +
            ' Suggest a short single-line draft only. Do not answer, act, call tools, invent facts, '
            'request secrets or grant permission.' + SCHEMA)


class PredictionOptions:
    """Keep only the current account's config, never the access token or a custom prompt."""

    def __init__(self, home):
        self.home = Path(home)
        self.cache = None
        self.lock = threading.Lock()

    def _config(self, scope):
        with self.lock:
            try:
                auth = json.loads((self.home/'auth.json').read_text(encoding='utf-8'))
                tokens = auth.get('tokens') or {}
                token, account = tokens.get('access_token'), tokens.get('account_id')
                if (auth.get('auth_mode') not in (None, 'chatgpt') or not isinstance(token, str) or not token
                        or not isinstance(account, str) or not re.fullmatch(r'[A-Za-z0-9_-]{1,128}', account)
                        or (subscription.claims(token).get('https://api.openai.com/auth') or {}).get(
                            'chatgpt_account_id') != account):
                    raise ValueError
                if self.cache and self.cache[0] == scope and time.monotonic() < self.cache[1]:
                    return self.cache[2]
                self.cache = None
                value = subscription.request_json('wham/predictions/config', token, account_id=account)
                if not isinstance(value, dict):
                    raise ValueError
                self.cache = (scope, time.monotonic()+300, value)
                return value
            except (OSError, AttributeError, TypeError, ValueError, RecursionError, HTTPException):
                raise ValueError(UNAVAILABLE) from None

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
            excluded = config.get('unsupported_models', [])
            if (config.get('is_enabled') is not True or not isinstance(excluded, list)
                    or not all(valid_model_id(item) for item in excluded) or parent in excluded
                    or not isinstance(config.get('prompt_version'), str) or not config['prompt_version'].strip()):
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
            if set(data) - {'mode', 'account', 'model', 'effort', 'prompt'}:
                raise ValueError(INVALID)
            text = data.get('prompt', '')
            if not valid_prompt(text, 4000):
                raise ValueError(INVALID)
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
