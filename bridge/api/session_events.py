"""Narrow foreground reply updates bound to an authorized recent read."""
from __future__ import annotations

from dataclasses import dataclass
import threading

from bridge.features.sessions.recent import ReplyFrame


def notification_page(server, read, host, thread_id):
    # A notification arriving during this read has not necessarily been seen.
    mobile = server.notifications.mobile if server.notifications else None
    checkpoint = mobile.checkpoint() if mobile else None
    result = read()
    if checkpoint is None or not thread_id or not isinstance(result, dict) or result.get('pending'):
        return result
    bookmark = {**checkpoint, 'host': host, 'threadId': thread_id}
    if isinstance(result.get('session'), dict):
        return {**result, 'notificationRead': bookmark}
    if isinstance(result.get('meta'), dict):
        return {**result, 'meta': {**result['meta'], 'notificationRead': bookmark}}
    return result


@dataclass(frozen=True)
class View:
    server: object
    scope: tuple
    target: object
    epoch: int | None
    host: str
    read: object
    adaptive: bool = False

    def current(self):
        _, provider, entry, host, sid = self.scope
        manager = self.server.desktop_sessions
        if self.server.updates_closed.is_set() or host != 'local':
            return False
        if provider == 'codex':
            if manager:
                manager.require_enabled('codex')
            return (getattr(self.target, 'local', False) and self.server.bridge.for_host('local') is self.target
                    and not (hasattr(self.target, 'side_chats') and self.target.side_chats.find(sid)))
        if entry:
            manager = manager.resolve_instance(provider, entry)
        if manager is not self.target or self.epoch is None or manager.binding_epochs.get(provider) != self.epoch:
            return False
        manager.require_enabled(provider)
        return True

    def change(self, base, cursor):
        if not self.current():
            return None
        # Reuse the exact, already resolved, passive HTTP reader. A stream can
        # neither name a route to invoke nor supply arguments to the reader.
        options = {'known': base.known, 'prefix': base.prefixes}
        if self.adaptive:
            options['adaptive'] = True
        page = notification_page(self.server, lambda: self.read(options), self.host, self.scope[-1])
        change = base.change(page, cursor)
        if change and self.current():
            return change, page


class ReplyReader:
    def __init__(self, view):
        self.view = view
        self.lock = threading.Lock()
        self.base = None

    def confirm(self, page, cursor, frame, hints):
        with self.lock:
            self.base = ReplyFrame.capture(page, cursor, frame, hints)

    def prepare(self, cursor):
        with self.lock:
            base = self.base
            if not base or base.cursor == cursor:
                return None
            self.base = None
        return self.view.change(base, cursor)


def reader(server, scope, target, host, read, options):
    if (scope[3] != 'local' or server.auth.config.get('mode') == 'none' or
            set(options) - {'ifVersion', 'known', 'prefix', 'adaptive', 'tip'}):
        return None
    epoch = getattr(target, 'binding_epochs', {}).get(scope[1])
    return ReplyReader(View(server, scope, target, epoch, host, read, options.get('adaptive', False)))
