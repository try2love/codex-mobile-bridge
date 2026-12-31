"""Ephemeral, project-scoped accelerators. No files, credentials or write grants."""
from collections import OrderedDict
from concurrent.futures import Future
from dataclasses import dataclass
import os
import secrets
import threading
import time

from .workspace import DIRECTORY_VIEW_LIMIT, display_absolute_path, metadata_stamp as stamp
from .changes import MAX_FILES, WorkspaceWatch, git_groups, visible_changes


@dataclass
class Observation:
    scope: tuple
    target: tuple
    groups: tuple
    cost: float
    current: object
    expires: float


class WorkspaceIndex:
    """Keep names of visited directories only. Always reopen the authorized target."""
    def __init__(self):
        self.lock = threading.Lock()
        self.names = OrderedDict()
        self.reads = {}
        self.observers = OrderedDict()

    def observe(self, plan):
        # Nothing supplied by a subscriber selects a filesystem path. The
        # opaque token can address only a prior read under this login.
        with self.lock:
            now = time.monotonic()
            for handle in tuple(self.observers):
                if self.observers[handle].expires <= now:
                    del self.observers[handle]
            same = next((k for k, v in self.observers.items()
                         if v.scope == plan.scope and v.target == plan.target), None)
            key = same or secrets.token_hex(16)
            self.observers[key] = plan
            self.observers.move_to_end(key)
            if len(self.observers) > 64:
                self.observers.popitem(last=False)
            return key

    def subscription(self, owner, key):
        def lookup():
            with self.lock:
                plan = self.observers.get(key)
                now = time.monotonic()
                if not plan or not owner or plan.scope[0] != owner or plan.expires <= now:
                    raise PermissionError('Workspace view expired')
                # Only a live subscriber keeps its own baseline warm.
                if plan.expires - now < 150:
                    plan.expires = now + 300
                    self.observers.move_to_end(key)
            if not plan.current():
                raise PermissionError('Workspace view expired')
            return plan
        lookup()
        watcher = WorkspaceWatch(lookup)
        return watcher.probe, watcher, .8

    def visited(self, scope, root):
        found = {}
        with self.lock:
            for (peer, (project, path, hidden)), (expires, _, names) in reversed(self.names.items()):
                if (scope == peer and expires > time.monotonic() and path.is_relative_to(root)
                        and project == str(root) and not hidden):
                    found.setdefault(path, names)
                    if len(found) == 3:
                        break
        return list(found.items())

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
    def __init__(self, index, scope, current=None, observer=None):
        self.index = index
        self.scope = scope
        self.current = current
        self.observer = observer
        self.started = time.monotonic()
        self.groups = ()
        self.files = {}
        self.large = False

    def response(self, result):
        if not self.groups or result.get('available') is False:
            return result
        now = time.monotonic()
        # Two browser windows under one login can display different baselines.
        plan = Observation(self.scope, (self.observer, *self.target), self.groups,
                           now - self.started, self.current, now + 300)
        return {**result, 'workspaceWatch': self.index.observe(plan)}

    def preview(self, directory, fd, name, info):
        if not self.current or display_absolute_path(directory.anchor).startswith('\\\\'):
            return
        parent = os.fstat(fd) if fd is not None else directory.stat()
        self.target = 'preview', directory, name
        # Sibling changes do not invalidate the file being read.
        self.groups = ((directory, (name,), (stamp(parent)[:2], (stamp(info),))),)

    def entry(self, name, info):
        if self.current and not self.large and len(self.files) < DIRECTORY_VIEW_LIMIT:
            self.files[name] = stamp(info)

    def listing(self, directory, offset, entries, view):
        if self.current and not self.large and self.before and not offset:
            self.target = 'files', directory, view
            names = tuple(item['name'] for item in entries[:MAX_FILES] if item['name'] in self.files)
            self.groups = ((directory, names, (self.before, tuple(self.files[n] for n in names))),)

    def git(self, root, history=False):
        if not self.current or display_absolute_path(root.anchor).startswith('\\\\'):
            return
        # Branch, history and change views replace one another in one Git tab.
        self.target = 'git', root
        try:
            visits = [] if history else self.index.visited(self.scope, root)
            self.groups = git_groups(root, visits, history)
        except (OSError, ValueError):
            self.groups = ()  # Missing or inaccessible watches never block a read.

    def git_page(self, root, result):
        self.groups = visible_changes(root, result.get('entries', ()), self.groups)

    def directory(self, key, stamp, names=None):
        if names is None:
            self.before = stamp
        return self.index.directory((self.scope, key), stamp, names)

    def status(self, git, known):
        root = git.workspace.root
        with git.workspace.directory([]) as (_, fd):
            self.git(root)
            directory = stamp(os.fstat(fd) if fd is not None else root.stat())
            key = self.scope, root, directory, self.groups, frozenset(known)
            return self.index.snapshot(key, lambda: git.scan_status(known))
