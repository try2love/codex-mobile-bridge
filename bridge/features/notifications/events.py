"""Authenticated companion inbox. Delivery to an inbox is not OS push delivery."""
from bridge.features.notifications.providers import PROVIDERS, QUOTA_KINDS, desktop_provider, desktop_client

import hashlib
import json
import re
import secrets
import threading
import time
import uuid
from pathlib import Path

from bridge.features.notifications.channels import read_json, write_json


class MobileEvents:
    LIMIT = 200
    PROVIDERS = PROVIDERS

    @staticmethod
    def provider(event):
        return desktop_provider(event['host']) or 'codex'

    @staticmethod
    def client(event):
        return desktop_client(event['host']) or 'codex'

    def __init__(self, directory):
        self.path = Path(directory) / 'mobile-events.json'
        self.lock = threading.RLock()
        self.condition = threading.Condition(self.lock)
        self.listeners = set()
        self.generation = 0
        self.closed = False
        self.receipts = {}
        self.waiting_receipts = {}
        self.value = read_json(self.path, {'streamId': uuid.uuid4().hex, 'cursor': 0, 'events': []})
        if 'pending' not in self.value:
            self.value['pending'] = [self.metadata(event) for event in self.value['events']
                                     if event['sequence'] > self.seen(event)]

    @staticmethod
    def session_key(host, thread_id):
        return json.dumps([host, thread_id], separators=(',', ':'))

    @staticmethod
    def codex_entry(host):
        if desktop_client(host):
            return None
        return host if host.startswith('codex:') else 'codex'

    def seen(self, event):
        return max(self.value.get('seen', {}).get(self.client(event), 0),
                   self.value.get('entrySeen', {}).get(self.codex_entry(event['host']), 0),
                   self.value.get('sessionSeen', {}).get(self.session_key(event['host'], event['threadId']), 0))

    @staticmethod
    def metadata(event):
        # Keep unread counts independent of the bounded inbox body history.
        return {key: event[key] for key in ('sequence', 'host', 'threadId', 'kind')}

    def version(self):
        with self.lock:
            return self.generation

    def subscribe(self, listener):
        # Callbacks only signal their owner; they must not perform I/O here.
        with self.lock:
            self.listeners.add(listener)

    def unsubscribe(self, listener):
        with self.lock:
            self.listeners.discard(listener)

    def changed(self):
        with self.condition:
            self.generation += 1
            self.condition.notify_all()
            for listener in self.listeners:
                listener()

    def wait(self, version, timeout):
        with self.condition:
            self.condition.wait_for(lambda: self.closed or self.generation != version, timeout)

    def issue_receipts(self, owner, host, snapshot, *, followup=False):
        """At most two single-use signals. A new snapshot replaces this login's entire set."""
        with self.condition:
            now = time.monotonic()
            self.receipts = {key: row for key, row in self.receipts.items()
                             if row[0] != owner and row[2] > now}
            stale = [key for key, login in self.waiting_receipts.items() if login == owner]
            for key in stale:
                del self.waiting_receipts[key]
            if stale:
                self.condition.notify_all()
            result = {}
            names = ('inboxReceipt', 'inboxFollowupReceipt') if followup else ('inboxReceipt',)
            for offset, name in enumerate(names, 1):
                if self.closed or len(self.receipts) >= 128:
                    break
                key = secrets.token_hex(32)
                self.receipts[key] = (owner, host, now + 900, snapshot['streamId'], snapshot['cursor'] + offset)
                result[name] = key
            return result

    def wait_receipt(self, key, host, valid, progress):
        with self.condition:
            row = self.receipts.get(key)
            if not row or row[1] != host or self.closed or len(self.waiting_receipts) >= 8:
                return False
            owner, _, expires, stream, target = self.receipts.pop(key)
            if expires <= time.monotonic():
                return False
            self.waiting_receipts[key] = owner
        try:
            deadline = time.monotonic() + 300
            while valid(owner):
                # Never hold the inbox lock while writing to a slow client.
                progress()
                with self.condition:
                    # Read marks and settings changes must not consume the transfer.
                    remaining = deadline - time.monotonic()
                    changed = self.condition.wait_for(lambda: self.closed or key not in self.waiting_receipts
                                                      or stream != self.value['streamId'] or self.value['cursor'] >= target,
                                                      min(30, remaining))
                    if self.closed or key not in self.waiting_receipts:
                        return False
                    if changed or time.monotonic() >= deadline:
                        break
            else:
                return False
            return valid(owner)
        finally:
            with self.condition:
                self.waiting_receipts.pop(key, None)

    def close(self):
        with self.condition:
            self.closed = True
            self.changed()

    def append(self, keys, row, title, body, completed, *, session_title='', quota_kind=None):
        identity = hashlib.sha256('\n'.join(sorted(keys)).encode()).hexdigest()
        with self.lock:
            if any(event['id'] == identity for event in self.value['events']):
                return
            before = self.value
            cursor = before['cursor'] + 1
            event = {'id': identity, 'sequence': cursor, 'threadId': row['id'], 'host': row['host'],
                     'trace': keys[0][-64:][:16] if len(keys[0]) >= 64 else '',
                     'kind': 'attention' if completed == 'attention' else 'completion' if completed else 'request', 'title': title, 'body': body,
                     'createdAt': time.time()}
            if quota_kind in QUOTA_KINDS:
                event['kind'] = quota_kind
                event['alertTitle'] = title
                event['alertBody'] = body
                event['quotaRoute'] = f"quota-{before['streamId']}-{cursor}"
                if row.get('quotaDetail'):
                    event.update(quotaDetail=row['quotaDetail'], quotaNumber=row['quotaNumber'])
            # Body may be an answer preview, so never infer a chat name from it.
            name = ' '.join(session_title[:120].split())
            if name:
                event['sessionTitle'] = name
            updated = {**before, 'cursor': cursor, 'events': (before['events'] + [event])[-self.LIMIT:],
                       'pending': before['pending'] + [self.metadata(event)]}
            write_json(self.path, updated)
            self.value = updated
            self.changed()

    def acknowledge_marker(self, marker):
        # Direct HTTP and the encrypted inbox must accept exactly the same scopes.
        required = {'provider', 'streamId', 'through'}
        if not isinstance(marker, dict) or set(marker) not in (required, required | {'entry'}, required | {'host', 'threadId'}):
            raise ValueError('通知已读参数无效')
        scope = {}
        if 'entry' in marker:
            if not isinstance(marker['entry'], str):
                raise ValueError('通知已读参数无效')
            scope = {'entry': marker['entry']}
        if 'host' in marker:
            if not isinstance(marker['host'], str) or not isinstance(marker['threadId'], str):
                raise ValueError('通知已读会话无效')
            scope = {'host': marker['host'], 'thread_id': marker['threadId']}
        self.acknowledge(marker['provider'], marker['streamId'], marker['through'], **scope)

    def acknowledge(self, provider, stream, through, *, host=None, thread_id=None, entry=None):
        if (provider not in (*self.PROVIDERS, 'all') and not desktop_client('desktop:' + str(provider))) or type(through) is not int or through < 0:
            raise ValueError('通知已读参数无效')
        scoped = host is not None or thread_id is not None
        if entry is not None and (scoped or provider != 'codex' or not isinstance(entry, str)
                                  or not re.fullmatch(r'codex(?::[0-9a-f]{32})?', entry)):
            raise ValueError('通知已读参数无效')
        if scoped and (not isinstance(host, str) or not 1 <= len(host) <= 256
                       or not isinstance(thread_id, str) or not 1 <= len(thread_id) <= 512
                       or any(ord(c) < 32 for c in host + thread_id)
                       or provider != self.client({'host': host})):
            raise ValueError('通知已读会话无效')
        with self.lock:
            if stream != self.value['streamId'] or through > self.value['cursor']:
                raise ValueError('通知状态已变化，请刷新后重试')
            seen = dict(self.value.get('seen', {}))
            session_seen = dict(self.value.get('sessionSeen', {}))
            if entry is not None:
                # The main list includes SSH and WSL. Independent homes have their own list.
                pending = [event for event in self.value['pending'] if event['sequence'] > through
                           or self.codex_entry(event['host']) != entry]
                if len(pending) == len(self.value['pending']):
                    return
                session_seen = {key: cursor for key, cursor in session_seen.items()
                                if cursor > through or self.codex_entry(json.loads(key)[0]) != entry}
                updated = {**self.value, 'sessionSeen': session_seen, 'pending': pending,
                           'entrySeen': {**self.value.get('entrySeen', {}), entry: through}}
                write_json(self.path, updated)
                self.value = updated
                self.changed()
                return
            if scoped:
                key = self.session_key(host, thread_id)
                if through <= max(seen.get(provider, 0), session_seen.get(key, 0)):
                    return
                if not any(event['host'] == host and event['threadId'] == thread_id
                           and event['sequence'] <= through for event in self.value['pending']):
                    return
                session_seen[key] = through
                updated = {**self.value, 'sessionSeen': session_seen,
                           'pending': [event for event in self.value['pending']
                                       if not (event['host'] == host and event['threadId'] == thread_id
                                               and event['sequence'] <= through)]}
                write_json(self.path, updated)
                self.value = updated
                self.changed()
                return
            known = (set(self.PROVIDERS) | {self.client(event) for event in self.value['pending']} | set(seen)
                     | {self.client({'host': json.loads(key)[0]}) for key in session_seen})
            providers = known if provider == 'all' else (provider,) if provider in known else ()
            if all(through <= seen.get(item, 0) for item in providers):
                return
            for item in providers:
                seen[item] = max(through, seen.get(item, 0))
            session_seen = {key: cursor for key, cursor in session_seen.items()
                            if cursor > seen.get(self.client({'host': json.loads(key)[0]}), 0)}
            updated = {**self.value, 'seen': seen, 'pending': [event for event in self.value['pending']
                       if event['sequence'] > seen.get(self.client(event), 0)]}
            if 'sessionSeen' in self.value:
                updated['sessionSeen'] = session_seen
            write_json(self.path, updated)
            self.value = updated
            self.changed()

    def checkpoint(self):
        with self.lock:
            return {key: self.value[key] for key in ('streamId', 'cursor')}

    def read(self, after=0, allowed=None, *, include_title=False):
        if type(after) is not int or after < 0:
            raise ValueError('通知游标格式不正确')
        with self.lock:
            # A bounded snapshot accompanies incremental reads, including stream resets.
            # These are the most recent notifications, not a live task-status claim.
            latest = {}
            seen = self.value.get('seen', {})
            counts = dict.fromkeys(self.PROVIDERS, 0)
            for event in self.value['pending']:
                if allowed is None or allowed(event):
                    counts[self.provider(event)] += 1
            events = []
            for item in self.value['events']:
                if allowed is not None and not allowed(item):
                    continue
                provider = self.provider(item)
                event = {**item, 'provider': provider, 'clientId': self.client(item), 'unread': item['sequence'] > self.seen(item)}
                latest[provider] = {'provider': provider, 'kind': event['kind'], 'sequence': event['sequence']}
                if event['sequence'] > after:
                    if not include_title:
                        event.pop('sessionTitle', None)
                    events.append(event)
            return {'streamId': self.value['streamId'], 'cursor': self.value['cursor'],
                    'unread': counts, 'seen': dict(seen), 'summary': list(latest.values()), 'events': events}
