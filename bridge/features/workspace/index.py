"""Ephemeral, project-scoped accelerators. No files, credentials or write grants."""
from collections import OrderedDict
from concurrent.futures import Future
import os
import threading
import time


def identity(info):
    return (info.st_dev, info.st_ino, info.st_mode, info.st_size, info.st_mtime_ns, info.st_ctime_ns)


class WorkspaceIndex:
    """Keep names of visited directories only. Always reopen the authorized target."""
    def __init__(self):
        self.lock = threading.Lock()
        self.names = OrderedDict()
        self.reads = {}

    def directory(self, key, stamp, names=None):
        now = time.monotonic()
        with self.lock:
            prior = self.names.pop(key, None)
            if names is None:
                if prior and prior[0] > now and prior[1] == stamp:
                    self.names[key] = prior
                    return prior[2]
                return None
            for old in tuple(self.names):
                if self.names[old][0] <= now:
                    del self.names[old]
            peers = [item for item in self.names if item[0] == key[0]]
            if len(peers) >= 8:
                del self.names[peers[0]]
            self.names[key] = now + 300, stamp, names
            if len(self.names) > 48:
                self.names.popitem(last=False)

    def snapshot(self, key, scan):
        # Only overlapping, authorized reads can join. A later page rechecks
        # Git even if no directory events were observed (e.g. a nested edit).
        with self.lock:
            first = key not in self.reads
            if first:
                self.reads[key] = Future()
            task = self.reads[key]
        if not first:
            return task.result()
        try:
            value = scan()
        except BaseException as error:
            task.set_exception(error)
            raise
        else:
            task.set_result(value)
            return value
        finally:
            with self.lock:
                del self.reads[key]


class WorkspaceRead:
    """An optional, local-only reader supplied after routing and authorization."""
    def __init__(self, index, scope):
        self.index = index
        self.scope = scope

    def directory(self, key, stamp, names=None):
        return self.index.directory((self.scope, key), stamp, names)

    def status(self, git, known):
        root = git.workspace.root
        with git.workspace.directory([]) as (_, fd):
            stamp = identity(os.fstat(fd) if fd is not None else root.stat())
            key = self.scope, root, stamp, frozenset(known)
            return self.index.snapshot(key, lambda: git.scan_status(known))
