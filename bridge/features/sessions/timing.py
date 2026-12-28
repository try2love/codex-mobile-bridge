"""Validated native clocks shared by process steps and completed turns."""
from datetime import datetime
import re


def native_datetime(text):
    # Python 3.9 accepts three or six fractional digits. Native clocks can
    # use any precision, including protobuf's nine-digit timestamps.
    if text.endswith('Z'):
        text = text[:-1] + '+00:00'
    text = re.sub(r'\.(\d+)', lambda m: '.' + (m.group(1)[:6]).ljust(6, '0'), text, count=1)
    return datetime.fromisoformat(text)


def instant_ms(value):
    if type(value) in (int, float) and 0 < value <= 8640000000000000:
        return int(value)
    if type(value) is str and len(value) <= 40 and 'T' in value:
        try:
            time = native_datetime(value)
            if time.tzinfo:
                return int(time.timestamp() * 1000)
        except (ValueError, OSError, OverflowError):
            pass
    return None


def turn_clock(*, started=None, completed=None, duration=None):
    """Only native boundaries or an explicit elapsed time establish a clock."""
    start, end = instant_ms(started), instant_ms(completed)
    if duration is not None:
        if not end or type(duration) is not int or not 0 <= duration < end:
            return {}
        start = end - duration
    if not start or (completed is not None and (not end or end < start)):
        return {}
    return {'turnStartedAt': start, **({'turnCompletedAt': end} if end else {})}
