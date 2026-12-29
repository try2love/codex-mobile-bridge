"""Per-adapter, payload-free wakeups for already authorized session readers."""
from contextlib import ExitStack
import threading
import time

from bridge.platforms.file_events import file_events


def pending_marker(requests):
    """Track replacement of an approval without retaining any tool input."""
    if isinstance(requests, (tuple, list)):
        ids = (item.get('id') if isinstance(item, dict) else item for item in requests)
        return tuple(sorted(str(key) for key in ids if isinstance(key, (str, int)))) or bool(requests)
    return bool(requests)


def activity_changed(previous, state):
    status, pending = previous
    current = pending_marker(state.get('requests'))
    # A legacy activity reader only knows whether any approval is pending.
    if isinstance(current, bool) or isinstance(pending, bool):
        current, pending = bool(current), bool(pending)
    return status != state['status'] or current != pending


class SessionEvents:
    def __init__(self):
        self.lock = threading.Lock()
        self.listeners = {}

    def subscribe(self, sid, wake):
        with self.lock:
            self.listeners.setdefault(sid, set()).add(wake)

        def unsubscribe():
            with self.lock:
                listeners = self.listeners[sid]
                listeners.remove(wake)
                if not listeners:
                    del self.listeners[sid]

        return unsubscribe

    def publish(self, sid):
        # No native calls, content or user actions from an event handler.
        with self.lock:
            for wake in self.listeners.get(sid, ()):
                wake()


class SessionWait:
    """Block the existing subscription worker, without a second reader thread."""
    def __init__(self, paths, events, sid):
        self.revision = 0
        self.previous = None
        self.resources = ExitStack()
        self.fallback = threading.Event()
        self.file_backed = bool(paths)
        try:
            self.wait, self.signal = self.resources.enter_context(file_events(paths))
            self.interval = 1
        except (OSError, AttributeError, ValueError):
            self.wait, self.signal = self.fallback.wait, self.fallback.set
            self.interval = .2 if paths else 3
        if events is not None:
            try:
                self.resources.callback(events.subscribe(sid, self._notify))
            except Exception:
                self.close()
                raise

    def _notify(self):
        self.revision += 1
        self.signal()

    def __call__(self, previous, timeout):
        # Let the first change through immediately. A writer can emit a hook,
        # append both transcripts and commit the WAL in the same short burst.
        if self.previous is not None and self.previous != previous:
            settle = min(timeout, .06)
            time.sleep(settle)
            timeout -= settle
        self.previous = previous
        self.fallback.clear()
        if previous and self.revision != previous[-1]:
            return
        if not self.wait(timeout) and not self.file_backed:
            # Remote owners have no local records to recheck on lost events.
            self.revision += 1

    def close(self):
        self.resources.close()
