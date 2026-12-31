"""Share passive change probes and keep only the latest revision."""
from concurrent.futures import ThreadPoolExecutor, TimeoutError as FutureTimeoutError
import json
import secrets
import threading
import time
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
    def __init__(self, factory, finished, *, quiet=False):
        self.quiet = quiet
        self.factory = factory
        self.stop = threading.Event()
        self.ready = threading.Event()
        self.lock = threading.Lock()
        self.listeners = {}
        self.state = (0, False)
        self.thread = threading.Thread(target=self.run, args=(finished,), daemon=True)

    def publish(self, failed=False):
        with self.lock:
            self.state = (self.state[0] + 1, failed)
            self.ready.set()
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
                        # A workspace has a checked baseline from the read that
                        # issued its handle. Only announce an actual gap.
                        if not self.quiet or previous or failures:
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


class SessionFollow:
    """One foreground view. A new stream always starts a new cursor namespace."""
    def __init__(self, source, listener):
        self.listener = listener
        self.source = source
        self.stream = secrets.token_hex(8)
        self.reader = None
        self.retry_at = 0
        self.retry_delay = 0

    def back_off(self, task):
        # A timed-out projection may still occupy a worker. Discard its result
        # and allow only a later foreground change to try the latest receipt.
        self.retry_at = None
        self.retry_delay = min(30, max(1, self.retry_delay * 2))

        def finished(_):
            self.retry_at = time.monotonic() + self.retry_delay

        task.add_done_callback(finished)

    def cursor(self, state):
        revision, failed = state
        return f'{self.stream}.{revision}' if revision and not failed else None


class UpdateBroker:
    def __init__(self, *, streams=48, sources=128):
        self.lock = threading.Lock()
        self.streams = threading.BoundedSemaphore(streams)
        self.sources = {}
        self.workers = threading.BoundedSemaphore(sources)
        self.closed = False
        self.joined = threading.Condition(self.lock)
        self.followers = {}
        # Never let slow native readers queue up or delay other topics.
        self.readers = ThreadPoolExecutor(max_workers=4, thread_name_prefix='session-update')
        self.reader_slots = threading.BoundedSemaphore(4)

    @staticmethod
    def _key(spec, owner):
        return owner if spec['kind'] in ('terminal', 'workspace') else None, json.dumps(spec, sort_keys=True, separators=(',', ':'))

    def follow(self, spec, owner, token, listener=None):
        # The socket and first HTTP request race. Only join an already
        # authorized listener. Never start a probe from a cache hint.
        key = owner, token, self._key(spec, owner)
        deadline = time.monotonic() + .025
        with self.joined:
            if listener is not None:
                item = self.followers.get(key)
                return item if item and item.listener is listener else None
            self.joined.wait_for(lambda: self.closed or key in self.followers, .025)
            follow = self.followers.get(key)
        if follow and not self.closed and follow.source.ready.wait(max(0, deadline - time.monotonic())):
            return follow

    def delta(self, follow, reader, cursor):
        retry_at = follow.retry_at
        if retry_at is None or retry_at > time.monotonic() or not self.reader_slots.acquire(blocking=False):
            return None
        try:
            task = self.readers.submit(reader.prepare, cursor)
        except RuntimeError:
            self.reader_slots.release()
            return None
        task.add_done_callback(lambda _: self.reader_slots.release())
        try:
            result = task.result(timeout=.08)
        # Python 3.10 distinguishes Future.result timeouts from native read timeouts.
        except (FutureTimeoutError, TimeoutError):
            follow.back_off(task)
            return None
        except Exception:
            # The ordinary authorized read remains responsible for errors.
            return None

        follow.retry_delay = 0
        return result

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
        topics = [{k: v for k, v in spec.items() if k != 'follow'} if 'follow' in spec else spec for spec in specs]
        keys = [self._key(spec, owner) for spec in topics]
        with self.lock:
            if self.closed:
                raise OverflowError('Update subscriptions closed')
            result = []
            try:
                for key, spec, request in zip(keys, topics, specs):
                    source = self.sources.get(key)
                    if source is None:
                        if not self.workers.acquire(blocking=False):
                            raise OverflowError('Update source capacity reached')
                        try:
                            source = Source(lambda spec=spec: factory(spec), self.workers.release,
                                            quiet=spec['kind'] == 'workspace')
                            source.thread.start()
                        except Exception:
                            self.workers.release()
                            raise
                        self.sources[key] = source
                    with source.lock:
                        source.listeners[listener] = owner
                    result.append((key, source))
                    if request.get('follow'):
                        self.followers[owner, request['follow'], key] = SessionFollow(source, listener)
                        self.joined.notify_all()
            except Exception:
                self._release(result, listener)
                raise
            return result

    def _release(self, sources, listener):
        for key, follow in tuple(self.followers.items()):
            if follow.listener is listener:
                del self.followers[key]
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
            self.followers.clear()
            self.readers.shutdown(wait=False, cancel_futures=True)
            self.joined.notify_all()
            for source in self.sources.values():
                source.stop.set()
                with source.lock:
                    for listener in source.listeners:
                        listener.set()
