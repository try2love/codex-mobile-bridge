"""Request-local stage timings. Never capture a path, identity, payload or exception."""
from contextvars import ContextVar
import time


_active = ContextVar('session_timing', default=None)


class SessionTiming:
    def __init__(self, route):
        self.route = route
        self.started = self.since = time.monotonic()
        self.stage = 'gateway'
        self.totals = {}
        self.history_reads = self.index_reads = self.stalled = 0
        self.token = _active.set(self)

    def advance(self, stage, now):
        self.totals[self.stage] = self.totals.get(self.stage, 0) + now - self.since
        self.stage, self.since = stage, now

    def finish(self, started, now):
        _active.reset(self.token)
        self.advance(None, now)
        self.totals['preflight'] = self.started - started

    def fields(self):
        fields = ''.join(' %s_ms=%.1f' % (key, duration * 1000) for key, duration in self.totals.items())
        if self.history_reads:
            fields += (f' history_reads={self.history_reads} index_reads={self.index_reads}'
                       f' history_stalled={self.stalled}')
        return fields


def record_history_read(indexed, stalled):
    record = _active.get()
    if record is not None:
        record.history_reads += 1
        record.index_reads += int(indexed)
        record.stalled += int(stalled)


def session_phase(stage):
    """Call with a fixed label only. Detached background work has no request."""
    record = _active.get()
    if record is not None:
        record.advance(stage, time.monotonic())
