"""Reference-counted, bounded invalidations for the cloud listener."""
import json
import threading


class Source:
    def __init__(self, probe, wait, interval):
        self.probe, self.wait, self.interval = probe, wait, interval
        self.condition = threading.Condition()
        self.stop = threading.Event()
        self.revision = 0
        self.error = False
        self.references = 0
        self.previous = probe()
        self.thread = threading.Thread(target=self.run, daemon=True)

    def run(self):
        try:
            previous = self.previous
            while not self.stop.is_set():
                self.wait(previous, self.interval)
                if self.stop.is_set():
                    return
                value = self.probe()
                if value != previous:
                    previous = value
                    with self.condition:
                        self.revision += 1
                        self.condition.notify_all()
        except Exception:
            with self.condition:
                self.error = True
                self.condition.notify_all()

    def close(self):
        self.stop.set()
        with self.condition:
            self.condition.notify_all()


class CloudUpdates:
    def __init__(self, limit=128):
        self.lock = threading.Lock()
        self.sources = {}
        self.limit = limit
        self.count = 0
        self.closed = False

    def acquire(self, spec, factory):
        key = json.dumps(spec, sort_keys=True, separators=(',', ':'))
        with self.lock:
            if self.closed or self.count >= self.limit:
                raise OverflowError('Cloud subscription capacity reached')
            source = self.sources.get(key)
            if source is None:
                source = Source(*factory())
                self.sources[key] = source
                source.thread.start()
            source.references += 1
            self.count += 1
            return key, source

    def release(self, key, source):
        with self.lock:
            source.references -= 1
            self.count -= 1
            if not source.references:
                source.close()
                if self.sources.get(key) is source:
                    del self.sources[key]

    def close(self):
        with self.lock:
            self.closed = True
            for source in self.sources.values():
                source.close()
