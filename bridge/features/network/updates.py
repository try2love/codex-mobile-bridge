"""Share passive change probes and keep only the latest revision."""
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
    def __init__(self, factory, finished):
        self.factory = factory
        self.stop = threading.Event()
        self.lock = threading.Lock()
        self.listeners = {}
        self.state = (0, False)
        self.thread = threading.Thread(target=self.run, args=(finished,), daemon=True)

    def publish(self, failed=False):
        with self.lock:
            self.state = (self.state[0] + 1, failed)
            for listener in self.listeners:
                listener.set()

    def run(self, finished):
        failures = 0
        try:
            while not self.stop.is_set():
                try:
                    probe, wait, interval = self.factory()
                    try:
                        previous = probe()
                        self.publish()
                        failures = 0
                        while not self.stop.is_set():
                            if wait is None:
                                self.stop.wait(interval)
                            else:
                                wait(previous, interval)
                            if self.stop.is_set():
                                break
                            value = probe()
                            if value != previous:
                                previous = value
                                self.publish()
                    finally:
                        if hasattr(wait, 'close'):
                            wait.close()
                except Exception:
                    if not self.state[1]:
                        self.publish(failed=True)
                    self.stop.wait(min(30, 2 ** min(failures, 5)))
                    failures += 1
        finally:
            finished()


class UpdateBroker:
    def __init__(self, *, streams=48, sources=128):
        self.lock = threading.Lock()
        self.streams = threading.BoundedSemaphore(streams)
        self.sources = {}
        self.workers = threading.BoundedSemaphore(sources)
        self.closed = False

    @staticmethod
    def _key(spec, owner):
        return owner if spec['kind'] == 'terminal' else None, json.dumps(spec, sort_keys=True, separators=(',', ':'))

    def sole_listener_check(self, spec, *, owner):
        """Return a guard only for a single viewer. Recheck before skipping a broadcast."""
        key = self._key(spec, owner)
        def current():
            with self.lock:
                source = self.sources.get(key)
                if self.closed or not owner or not source or len(source.listeners) != 1:
                    return None
                listener = next(iter(source.listeners))
                return listener if source.listeners[listener] == owner else None
        original = current()
        if original is not None:
            return lambda: current() is original

    def acquire(self, specs, factory, listener, *, owner):
        keys = [self._key(spec, owner) for spec in specs]
        with self.lock:
            if self.closed:
                raise OverflowError('Update subscriptions closed')
            result = []
            try:
                for key, spec in zip(keys, specs):
                    source = self.sources.get(key)
                    if source is None:
                        if not self.workers.acquire(blocking=False):
                            raise OverflowError('Update source capacity reached')
                        try:
                            source = Source(lambda spec=spec: factory(spec), self.workers.release)
                            source.thread.start()
                        except Exception:
                            self.workers.release()
                            raise
                        self.sources[key] = source
                    with source.lock:
                        source.listeners[listener] = owner
                    result.append((key, source))
            except Exception:
                self._release(result, listener)
                raise
            return result

    def _release(self, sources, listener):
        for key, source in sources:
            with source.lock:
                source.listeners.pop(listener, None)
                if not source.listeners and self.sources.get(key) is source:
                    del self.sources[key]
                    source.stop.set()

    def release(self, sources, listener):
        with self.lock:
            self._release(sources, listener)

    def close(self):
        with self.lock:
            self.closed = True
            for source in self.sources.values():
                source.stop.set()
                with source.lock:
                    for listener in source.listeners:
                        listener.set()
