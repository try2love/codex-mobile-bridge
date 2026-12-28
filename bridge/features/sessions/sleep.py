"""Small, input-only projections of native sleep tools and literal commands."""
import json
import re
from decimal import Decimal

from .timing import instant_ms


_UNITS = {'': 1000, 's': 1000, 'm': 60000, 'h': 3600000, 'd': 86400000}
_NUMBER = r'(?:[0-9]+(?:\.[0-9]+)?|\.[0-9]+)'
_INTERVAL = re.compile(rf'({_NUMBER})([smhd]?)')
_POWERSHELL = re.compile(rf'Start-Sleep\s+(?:(-Seconds|-Milliseconds)\s+)?({_NUMBER})', re.I)
_SHELL = re.compile(r"""(?:(?:/usr)?/bin/)?(?:ba|z)?sh\s+-(?:l?c|cl)\s+(['"])([^'"]+)\1""")
_PS_SHELL = re.compile(r"""(?:(?:[A-Z]:\\|/)[\w.\\/-]+[\\/])?(?:pwsh|powershell)(?:\.exe)?"""
                       r"""\s+(?:-NoProfile\s+)?-Command\s+(['"])([^'"]+)\1""", re.I)
_SAFE_MS = 2**53 - 1


def _literal(command):
    # String subclasses can be truncated previews of deferred IPC bodies.
    if type(command) is not str or len(command) > 2048 or '\n' in command or '\r' in command:
        return None
    command = command.strip()
    wrapper = _SHELL.fullmatch(command) or _PS_SHELL.fullmatch(command)
    if wrapper:
        command = wrapper[2].strip()
    first, separator, rest = command.partition('&&')
    if separator and (not rest.strip() or rest.lstrip().startswith('&')):
        return None
    power = _POWERSHELL.fullmatch(first.rstrip())
    if power:
        millis = (power[1] or '').lower() == '-milliseconds'
        if millis and not power[2].isdigit():
            return None
        duration = Decimal(power[2]) * (1 if millis else 1000)
    else:
        parts = first.split()
        if len(parts) < 2 or parts[0] not in ('sleep', '/bin/sleep', '/usr/bin/sleep'):
            return None
        duration = 0
        for value in parts[1:]:
            interval = _INTERVAL.fullmatch(value)
            if not interval:
                return None
            duration += Decimal(interval[1]) * _UNITS[interval[2]]
    if not 1 <= duration <= _SAFE_MS:
        return None
    return {'durationMs': int(duration), **({'prefix': True} if separator else {})}


def sleep_plan(tool, arguments):
    if tool not in ('sleep', 'clock.sleep', 'clock__sleep', 'schedule', 'exec_command', 'Bash', 'bash', 'pwsh', 'run_command'):
        return None
    if type(arguments) is str and len(arguments) <= 4096:
        try:
            arguments = json.loads(arguments)
        except (ValueError, RecursionError):
            return None
    if not isinstance(arguments, dict):
        return None
    if tool in ('sleep', 'clock.sleep', 'clock__sleep'):
        ms = arguments.get('durationMs', arguments.get('duration_ms'))
        if type(ms) is int and 0 < ms <= _SAFE_MS:
            return {'durationMs': ms}
        return None
    if tool == 'schedule':
        if arguments.get('CronExpression') or arguments.get('TimerCondition'):
            return None
        seconds = arguments.get('DurationSeconds')
        if type(seconds) is str and re.fullmatch(r'[0-9]{1,13}', seconds):
            seconds = int(seconds)
        if type(seconds) is int and 0 < seconds <= _SAFE_MS // 1000:
            return {'durationMs': seconds * 1000}
        return None
    command = arguments.get('cmd') if tool == 'exec_command' else arguments.get('command')
    if tool == 'run_command':
        command = arguments.get('CommandLine') or command
    return _literal(command)


def project_tool_sleep(row, tool, arguments, source=None):
    """Do not promote a request or a parent turn timestamp into an execution."""
    plan = sleep_plan(tool, arguments)
    if not plan:
        return
    if source:
        started = instant_ms(source.get('startedAtMs'))
        ended = instant_ms(source.get('completedAtMs'))
        if started and ended and ended >= started and not plan.get('prefix'):
            plan['elapsedMs'] = ended - started
        elif started and source.get('status') in ('inProgress', 'running', 'RUNNING') and source.get('completedAtMs') is None:
            plan.update(startedAt=started, running=True)
    row.update(sleep=plan, activityType='wait')


def start_tool_sleep(row, started_at):
    plan = row.get('sleep') if row else None
    started = instant_ms(started_at)
    if plan and started and 'elapsedMs' not in plan and not plan.get('running'):
        plan.update(startedAt=started, running=True)


def end_tool_sleep(row, completed_at=None):
    if row and row.get('sleep', {}).get('running'):
        plan = row['sleep']
        plan.pop('running')
        start = plan.pop('startedAt')
        end = instant_ms(completed_at)
        if end and end >= start and not plan.get('prefix'):
            plan['elapsedMs'] = end - start


def record_tool_timing(turn, method, params):
    """CLI and side-chat use the same envelope; keep it across item replacements."""
    item = params['item']
    key = item.get('id')
    if not isinstance(key, str) or not key:
        return
    plan = _native_plan(item)
    if not plan:
        if method == 'item/started':
            turn.get('_sleepTimings', {}).pop(key, None)
        return
    started = item.get('startedAtMs') or params.get('startedAtMs')
    timing = {'kind': item['type'], 'plan': plan, 'isInProgress': method == 'item/started'}
    if method == 'item/completed':
        previous = _event_timing(turn, item, plan)
        started = started or previous.get('startedAtMs')
        timing['completedAtMs'] = item.get('completedAtMs') or params.get('completedAtMs')
    timing['startedAtMs'] = started
    turn.setdefault('_sleepTimings', {})[key] = timing


def _event_timing(turn, item, plan):
    key = item.get('id')
    timings = turn.get('_sleepTimings')
    timing = timings.get(key) if isinstance(timings, dict) and isinstance(key, str) else None
    if isinstance(timing, dict) and timing.get('kind') == item['type'] and timing.get('plan') == plan:
        started = item.get('startedAtMs')
        if started is None or started == timing.get('startedAtMs'):
            return timing
    return {}


def _by_id(values, key):
    if not isinstance(values, dict) or not isinstance(key, str):
        return None
    if values.get('format') != 'grouped':
        return values.get(key)
    groups = values.get('groups')
    if isinstance(groups, dict):
        # Bucket layout is private. Look up the exact native ID, including
        # escaped object keys, without depending on a particular hash function.
        for group in groups.values():
            if isinstance(group, dict):
                if key in group and not key.startswith(':'):
                    return group[key]
                if ':' + key in group:
                    return group[':' + key]
    return None


def _native_plan(item):
    kind = item.get('type')
    if kind == 'sleep':
        return sleep_plan('sleep', item)
    if kind == 'commandExecution':
        return _literal(item.get('command'))
    if kind == 'dynamicToolCall' and not item.get('server') and item.get('namespace') in (None, 'clock'):
        return sleep_plan(item.get('tool') or item.get('toolName'), item.get('arguments'))


def native_sleep(item, turn=None, *, last=False):
    plan = _native_plan(item)
    if not plan:
        return None
    kind = item['type']
    key = item.get('id')
    timing = _by_id((turn or {}).get('itemTimingsById'), key)
    event = _event_timing(turn or {}, item, plan)
    if not isinstance(timing, dict):
        timing = event
    elif event.get('isInProgress') is False and timing.get('completedAtMs') is None:
        # A stale thread/read must not restart a completed wait. A different
        # start belongs to a new execution even if its native ID is reused.
        if timing.get('startedAtMs') is None or timing['startedAtMs'] == event.get('startedAtMs'):
            timing = event
    status = item.get('status')
    started = instant_ms(item.get('startedAtMs')) or instant_ms(timing.get('startedAtMs'))
    if not started and kind == 'commandExecution':
        started = instant_ms(_by_id((turn or {}).get('commandExecutionStartedAtMsById'), key))
    ended = item.get('completedAtMs')
    if ended is None:
        ended = timing.get('completedAtMs')
    # For commandExecution, durationMs is measured time, not the requested
    # delay. A compound command also includes work after the leading sleep.
    if ended is not None or status in ('completed', 'failed', 'interrupted', 'cancelled', 'canceled'):
        end = instant_ms(ended)
        elapsed = end - started if started and end else item.get('durationMs') if kind == 'commandExecution' else None
        if not plan.get('prefix') and type(elapsed) is int and 0 <= elapsed <= _SAFE_MS:
            plan['elapsedMs'] = elapsed
        return plan
    if turn is not None and (turn.get('status') != 'inProgress' or turn.get('turnCompletedAtMs') or turn.get('completedAt')):
        return plan
    if (timing.get('isInProgress') is False or item.get('exitCode') is not None
            or _by_id((turn or {}).get('completedItemIds'), key) is True):
        return plan
    # Native sleep has no status on some desktops. Only the last item in
    # the live turn can have that implicit state. Other tools need evidence.
    if status in ('inProgress', 'running') or status is None and (last if kind == 'sleep' else timing.get('isInProgress') is True):
        started = started or instant_ms(item.get('timestamp'))
        if started:
            plan.update(startedAt=started, running=True)
    return plan
