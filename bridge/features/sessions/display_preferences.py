"""Gateway-wide display settings; login, drafts and history remain separate."""
import copy
import json
import math
import re
import threading
from pathlib import Path

from bridge.features.notifications.channels import write_json

KEYS = frozenset(('appearance', 'composer-preferences'))
LIST_KEY = re.compile(r'list-(source|mode):((?:codex|claude|deepseek)(?::[0-9a-f]{32})?|antigravity|zcode)')
SOURCES = {'codex': ('all', 'desktop', 'cli', 'ide', 'wsl'),
           'claude': ('all', 'code', 'cowork', 'cli'),
           'antigravity': ('all', 'app', 'cli', 'ide')}
MAX_BYTES = 64 * 1024
MAX_DEPTH = 16


def _validate(value, depth=0):
    if depth > MAX_DEPTH:
        raise ValueError('显示设置层级过深')
    if isinstance(value, dict):
        for key, item in value.items():
            if not isinstance(key, str):
                raise ValueError('显示设置字段必须为文字')
            _validate(item, depth + 1)
    elif isinstance(value, list):
        for item in value:
            _validate(item, depth + 1)
    elif value is not None and type(value) not in (str, bool, int, float):
        raise ValueError('显示设置必须为 JSON 数据')
    elif isinstance(value, float) and not math.isfinite(value):
        raise ValueError('显示设置数值无效')


def _valid_setting(key, value):
    if key in KEYS:
        return True
    match = LIST_KEY.fullmatch(key) if isinstance(key, str) else None
    if not match or set(value) != {'value'}:
        return False
    field, client = match.groups()
    if field == 'mode':
        return value['value'] in ('recent', 'project')
    return value['value'] in SOURCES.get(client.split(':')[0], ())


def _record(revision, values):
    if type(revision) is not int or revision < 0 or not isinstance(values, dict):
        raise ValueError('显示设置格式无效')
    if any(not isinstance(value, dict) for value in values.values()):
        raise ValueError('显示设置必须为对象')
    if not all(_valid_setting(key, value) for key, value in values.items()):
        raise ValueError('显示设置请求无效')
    _validate(values)
    record = {'revision': revision, 'values': values}
    try:
        raw = (json.dumps(record, ensure_ascii=False, allow_nan=False, indent=2) + '\n').encode('utf-8')
    except (ValueError, TypeError, UnicodeError, RecursionError):
        raise ValueError('显示设置格式无效') from None
    if len(raw) > MAX_BYTES:
        raise ValueError('显示设置总大小不能超过 64 KiB')
    return record


class DisplayPreferences:
    def __init__(self, directory=None):
        self.path = Path(directory) / 'display-preferences.json' if directory is not None else None
        self.condition = threading.Condition()
        self.revision, self.values = 0, {}
        if self.path is not None:
            try:
                with self.path.open('rb') as stream:
                    raw = stream.read(MAX_BYTES + 1)
            except FileNotFoundError:
                return
            if len(raw) > MAX_BYTES:
                raise ValueError('显示设置总大小不能超过 64 KiB')
            record = json.loads(raw)
            if not isinstance(record, dict) or set(record) != {'revision', 'values'}:
                raise ValueError('显示设置格式无效')
            _record(record['revision'], record['values'])
            self.revision, self.values = record['revision'], record['values']

    def snapshot(self):
        with self.condition:
            return {'revision': self.revision, 'values': copy.deepcopy(self.values)}

    def version(self):
        with self.condition:
            return self.revision

    def wait(self, previous, timeout):
        with self.condition:
            return self.condition.wait_for(lambda: self.revision != previous, timeout)

    def update(self, body):
        if (not isinstance(body, dict) or set(body) - {'key', 'value', 'ifAbsent'} or
                not isinstance(body.get('key'), str) or
                not isinstance(body.get('value'), dict) or type(body.get('ifAbsent', False)) is not bool):
            raise ValueError('显示设置请求无效')
        # Validate even an ignored import: this endpoint accepts display JSON only.
        _record(0, {body['key']: body['value']})
        with self.condition:
            if body.get('ifAbsent') and body['key'] in self.values:
                return self.snapshot()
            values = {**self.values, body['key']: copy.deepcopy(body['value'])}
            record = _record(self.revision + 1, values)
            if self.path is not None:
                write_json(self.path, record)
            self.revision, self.values = record['revision'], values
            self.condition.notify_all()
            return self.snapshot()
