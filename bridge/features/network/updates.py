"""Shared change sources for the gateway's authenticated listeners."""
import json
import threading
from pathlib import Path


def notification_revision(manager):
    def stamp(name):
        try:
            info = (Path(manager.data_dir) / name).stat()
        except FileNotFoundError:
            return None
        return info.st_ino, info.st_mtime_ns, info.st_size

    return (manager.mobile.version(), *(stamp(name) for name in
            ('notifications.json', 'notification-watches.json', 'notification-policies.json', 'settings.json', 'settings.user.json')))


class Source:
    def __init__(self, factory):
        self.factory = factory
        self.stop = threading.Event()
        self.revision = 0
        self.ready = False
        self.error = False
        self.lock = threading.Lock()
        self.listeners = set()
        self.thread = threading.Thread(target=self.run, daemon=True)

    def publish(self):
        with self.lock:
            for listener in self.listeners:
                listener.set()

    def run(self):
        failures = 0
        while not self.stop.is_set():
            try:
                probe, wait, interval = self.factory()
                previous = probe()
                if self.error:
                    self.revision += 1
                self.ready, self.error, failures = True, False, 0
                self.publish()
                while not self.stop.is_set():
                    if wait is None:
                        self.stop.wait(interval)
                    else:
                        wait(previous, interval)
                    if self.stop.is_set():
                        return
                    value = probe()
                    if value != previous:
                        previous = value
                        self.revision += 1
                        self.publish()
            except Exception:
                self.error = True
                self.publish()
                self.stop.wait(min(30, 2 ** min(failures, 5)))
                failures += 1

    def close(self):
        self.stop.set()
        self.publish()


class UpdateBroker:
    def __init__(self, limit=128):
        self.lock = threading.Lock()
        self.sources = {}
        self.limit = limit
        self.count = 0
        self.closed = False

    def acquire(self, specs, factory, listener, *, owner=None):
        keys = [(owner if spec['kind'] == 'terminal' else None,
                 json.dumps(spec, sort_keys=True, separators=(',', ':'))) for spec in specs]
        with self.lock:
            if self.closed or self.count >= self.limit or len(self.sources.keys() | set(keys)) > self.limit:
                raise OverflowError('Subscription capacity reached')
            sources = []
            for key, spec in zip(keys, specs):
                source = self.sources.get(key)
                if source is None:
                    source = Source(lambda spec=spec: factory(spec))
                    self.sources[key] = source
                    source.thread.start()
                with source.lock:
                    source.listeners.add(listener)
                sources.append((key, source))
            self.count += 1
            return sources

    def release(self, sources, listener):
        with self.lock:
            self.count -= 1
            for key, source in sources:
                with source.lock:
                    source.listeners.discard(listener)
                    empty = not source.listeners
                if empty and self.sources.get(key) is source:
                    del self.sources[key]
                    source.close()

    def close(self):
        with self.lock:
            self.closed = True
            for source in self.sources.values():
                source.close()
