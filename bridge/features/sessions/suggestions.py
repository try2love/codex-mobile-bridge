"""Explicit, tool-free next-message drafts. Never persist history, prompts or generated text."""
import hashlib
import json
import threading
import time
import unicodedata
from collections import OrderedDict

from bridge.features.accounts.models import valid_effort, valid_model_id


DEFAULT_PROMPT = ('Predict one short message the user is likely to type next, in their language and voice. '
                  'If unclear or finished, leave the suggestion empty.')
SCHEMA = ('  Return only JSON matching this schema: '
          '{"type":"object","properties":{"suggestion":{"type":["string","null"]}},'
          '"required":["suggestion"],"additionalProperties":false}.')
CHANGED = '账号或会话已变化，请重新打开建议设置'
INVALID = '输入建议设置无效'


def valid_prompt(text, limit):
    return isinstance(text, str) and len(text) <= limit and all(
        c in '\n\r\t' or unicodedata.category(c) not in ('Cc', 'Cs') and
        unicodedata.bidirectional(c) not in ('RLO', 'LRO', 'RLE', 'LRE', 'PDF', 'RLI', 'LRI', 'FSI', 'PDI')
        for c in text)


def valid_suggestion(text):
    """Apply the same single-line draft rules to native results and older adapter replies."""
    return (valid_prompt(text, 500) and bool(text.strip()) and text.splitlines() == [text]
            and not text.strip().startswith('/') and '\t' not in text)


def prompt_default(text=DEFAULT_PROMPT, version='', source='gateway'):
    revision = hashlib.sha256(json.dumps([source, version, text]).encode()).hexdigest()
    return {'source': source, 'prompt': text, 'revision': revision}


def custom_prompt(text=''):
    return ((text.strip() or DEFAULT_PROMPT) +
            ' Suggest a short single-line draft only. Do not answer, act, call tools, invent facts, '
            'request secrets or grant permission.' + SCHEMA)


def parse_suggestion(raw):
    if not isinstance(raw, str) or len(raw) > 8192:
        return None
    try:
        data = json.loads(raw)
    except (ValueError, RecursionError):
        return None
    text = data.get('suggestion') if isinstance(data, dict) else None
    if valid_suggestion(text):
        return text.strip()


def manual_options(options, account):
    if not isinstance(options, dict) or not account or options.get('account') != account:
        raise ValueError(CHANGED)
    if options.get('mode') == 'native' and set(options) == {'mode', 'account'}:
        return '', '', custom_prompt()
    model, effort, prompt = (options.get(key, '') for key in ('model', 'effort', 'prompt'))
    if (options.get('mode') != 'custom' or set(options) - {'mode', 'account', 'model', 'effort', 'prompt'}
            or not valid_prompt(prompt, 4000) or model != '' and not valid_model_id(model)
            or effort != '' and not valid_effort(effort)):
        raise ValueError(INVALID)
    return model, effort, custom_prompt(prompt)


def recent_dialogue(messages):
    """Use an existing recent page. Do not serialize tool output, files, approvals or hidden context."""
    recent, remaining = [], 12000
    for row in reversed(messages):
        if (not isinstance(row, dict) or row.get('role') not in ('assistant', 'user')
                or row.get('hidden') or row.get('activityType') or row.get('kind') in ('context', 'reasoning', 'tool')):
            continue
        text = row.get('text')
        if not isinstance(text, str) or not text[-min(remaining, 4000):].strip():
            continue
        excerpt = text[-min(remaining, 4000):]
        recent.append({'role': row['role'], 'text': excerpt})
        remaining -= len(excerpt)
        if not remaining or len(recent) == 8:
            break
    if not recent:
        raise ValueError('暂无输入建议')
    return json.dumps(recent[::-1], ensure_ascii=False, separators=(',', ':'))


class SuggestionCache:
    """Coalesce explicit samples only. A timeout must not trigger an automatic retry."""

    def __init__(self):
        self.lock = threading.Lock()
        self.busy = set()
        self.results = OrderedDict()

    def sample(self, scope, options, generate):
        digest = hashlib.sha256(json.dumps(options, sort_keys=True).encode()).digest()
        key = (scope, digest)
        with self.lock:
            if scope in self.busy:
                raise ValueError('正在生成输入建议…')
            cached = self.results.get(key)
            if cached and time.monotonic() < cached[0]:
                return cached[1]
            self.busy.add(scope)
        try:
            result = generate()
            if valid_suggestion(result):
                with self.lock:
                    self.results[key] = time.monotonic() + 300, result
                    self.results.move_to_end(key)
                    while len(self.results) > 32:
                        self.results.popitem(last=False)
                return result
        finally:
            with self.lock:
                self.busy.discard(scope)
