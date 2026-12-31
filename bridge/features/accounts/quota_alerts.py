"""Compare fresh per-account quota measurements and format a single alert per kind."""
from collections import Counter
import re
import time
from .account import number as numeric


def measurements(account):
    rows = []
    for pool in account.get('limits') or []:
        if not isinstance(pool, dict) or not pool.get('id'):
            continue
        for window in pool.get('windows') or []:
            if not isinstance(window, dict) or not window.get('kind'):
                continue
            key = f"{pool['id']}:{window.get('id') or window['kind']}"
            rows.append((key, pool, window))
    counts = Counter(key for key, _, _ in rows)
    return [(key, pool, window) for key, pool, window in rows if counts[key] == 1]


def period(minutes, english):
    if not numeric(minutes) or minutes <= 0:
        return 'personal' if english else '个人'
    if minutes == 7 * 1440:
        return 'weekly' if english else '周'
    for size, unit, zh in ((1440, 'day', '天'), (60, 'hour', '小时'), (1, 'minute', '分钟')):
        if minutes % size == 0:
            count = int(minutes / size)
            return f'{count}-{unit}' if english else f'{count} {zh}'
    return 'personal' if english else '个人'


def safe_label(value):
    # User labels can be the full login address or a pasted credential.
    text = ' '.join(str(value or '').split())
    if re.fullmatch(r'[\w +().－-]{1,28}', text) and not re.search(
            r'(?i)sk-|\d{7}|[a-z0-9_-]{18}|[a-f0-9]{12}', text):
        return text
    return ''


def changes(account, previous, now, preferences):
    rows = measurements(account)
    alerts, unchanged = [], []
    for key, pool, window in rows:
        remaining, reset = window.get('remainingPercent'), window.get('resetsAt')
        if not numeric(remaining) or not 0 <= remaining <= 100:
            continue
        before = previous.get(key, {})
        old, last = before.get('remainingPercent'), before.get('resetsAt')
        minutes = window.get('windowDurationMins')
        name = safe_label(pool.get('name'))
        if name.casefold() == 'codex' or name == pool['id'] and account.get('providerLabel') != 'Antigravity':
            name = ''
        legacy = f"{pool['id']}:{window['kind']}"
        current = {'pool': name, 'minutes': minutes, 'value': remaining}
        if preferences['lowQuota'] and remaining <= 10 and numeric(reset) and reset > now:
            alerts.append(dict(current, kind='lowQuota', key=f'{key}:{reset}', reset=reset,
                               legacy=f'{legacy}:{reset}'))
        if (not preferences['quotaReset'] or not numeric(old) or not 0 <= old <= 100
                or before.get('windowDurationMins') != minutes or before.get('kind', window['kind']) != window['kind']):
            continue
        if remaining == old:
            unchanged.append(current)
        if remaining <= old or not numeric(last) or last <= 0:
            continue
        if numeric(reset) and reset > max(now, last):
            stamp = reset
        elif reset is None and account.get('providerLabel') == 'Antigravity' and remaining == 100:
            stamp = f'reset:{last}'
        else:
            continue
        alerts.append(dict(current, kind='quotaReset', key=f'{key}:{stamp}', old=old,
                           legacy=f'{legacy}:{stamp}'))
    return alerts, unchanged, {key: window.copy() for key, _, window in rows}


def message(provider, rows, unchanged, english):
    low = rows[0]['kind'] == 'lowQuota'
    full = all(row['value'] == 100 for row in rows)
    if len(rows) == 1:
        label = period(rows[0]['minutes'], english)
    else:
        label = f'{len(rows)} windows' if english else f'{len(rows)} 项'
    if english:
        state = 'low' if low else 'refilled' if full else 'increased'
        title = f'{provider} {label} quota {state}' if len(rows) == 1 else f'{provider} quota {state} ({label})'
        public = 'Check your account for details.'
    else:
        state = '偏低' if low else '已回满' if full else '可用额度增加'
        title = f"{provider} {label}{'额度' if low or full else ''}{state}"
        public = '打开账号查看详情。'
    lines = []
    for row in rows:
        label = period(row['minutes'], english)
        prefix = ' '.join(filter(None, [row['pool'], label if len(rows) > 1 else '']))
        value = f"{row['value']:g}%"
        if low:
            value = f'{value} left' if english else '剩余 '+value
            try:
                date = time.strftime('%m-%d %H:%M', time.localtime(row['reset']))
                value += (' · Resets ' if english else '，重置时间 ')+date
            except (OSError, ValueError, OverflowError):
                pass
        else:
            value = f"{row['old']:g}% → {value}"
        lines.append((prefix+' '+value).strip())
    if not low and len(rows) == len(unchanged) == 1 and unchanged[0]['minutes'] != rows[0]['minutes']:
        row = unchanged[0]
        label = period(row['minutes'], english)
        lines.append(f"{label} unchanged at {row['value']:g}%" if english else f"{label}额度剩余 {row['value']:g}%，未变化")
    return title, public, '\n'.join(lines)
