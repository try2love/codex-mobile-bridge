"""Short-lived validators for recently viewed conversation windows."""
from collections import OrderedDict
from dataclasses import dataclass
import hashlib
import json
import threading
import time

from . import sync


class RecentWindows:
    """Keep only row versions. Visibility, controls and files always come from a fresh read."""
    def __init__(self):
        self.lock = threading.Lock()
        self.views = OrderedDict()

    def remember(self, scope, page, frame):
        index = page.get('index')
        if (not frame or not index or len(index) > 100 or page.get('reset') or
                (page.get('session') or page.get('meta') or {}).get('loadingHistory')):
            return False
        versions = {item['key']: item['version'] for item in index}
        active = any(item.get('turnStatus') in ('inProgress', 'active') for item in index)
        now = time.monotonic()
        with self.lock:
            for key, record in tuple(self.views.items()):
                if record[0] <= now:
                    del self.views[key]
            self.views.pop(scope, None)
            peers = [key for key in self.views if key[0] == scope[0]]
            if len(peers) >= 3:
                # Keep the selected chat and prefer still-running neighbours.
                del self.views[next((key for key in peers if not self.views[key][1]), peers[0])]
            self.views[scope] = (now + 300, active, frame, versions)
            if len(self.views) > 96:
                self.views.popitem(last=False)
        return True

    def restore(self, scope, frame, supplied):
        with self.lock:
            entry = self.views.get(scope)
            if not entry or entry[0] <= time.monotonic() or entry[2] != frame:
                return None
            versions = entry[3]
            if any(versions.get(key) != version for key, version in supplied.items()):
                return None
            return versions.copy()


# A live receipt carries validators, never message content, capabilities,
# approval identifiers, or attachment grants. An edit is usable only against
# the same authorized envelope and the exact preceding index and turn state.
def _control(page):
    data = {k: v for k, v in page.items() if k not in (
        'index', 'turns', 'rows', 'version', 'sourceVersion', 'notModified', 'unchanged', 'reusedBytes')}
    for name in ('session', 'meta'):
        if name in data:
            meta = data[name]
            if (not isinstance(meta, dict) or meta.get('requests') or meta.get('loadingHistory') or
                    meta.get('connected') is False):
                return None
            if name == 'meta':
                data[name] = {k: v for k, v in meta.items() if k != 'sequence'}
    return sync.digest(data)


def _reply_prefix(row, prior):
    text = row.get('text')
    count = row.get('bodyChars')
    tag = row.get('bodyHash')
    if (not text and not row.get('textOffset')) or not count or not tag:
        return None
    if not row.get('truncated'):
        return count, tag, count, tag, False
    if not row.get('textOffset'):
        return len(text), hashlib.sha256(text.encode()).hexdigest()[:24], count, tag, True
    if prior and prior[0] == row['textOffset'] and not text:
        return prior[0], prior[1], count, tag, True
    return None


@dataclass(frozen=True)
class ReplyFrame:
    cursor: str
    source: str
    version: str
    frame: str
    control: str
    known: dict
    prefixes: dict

    @classmethod
    def capture(cls, page, cursor, frame, hints):
        index = page.get('index')
        if (not cursor or not frame or not index or len(index) > 100 or
                not page.get('version') or not page.get('sourceVersion') or page.get('reset') or
                page.get('requests') or page.get('deleted') or page.get('pending') or page.get('processTip')):
            return None
        running = [row['key'] for row in index if row.get('role') == 'assistant'
                   and row.get('turnStatus') in ('active', 'inProgress')]
        if not running:
            return None
        control = _control(page)
        if not control:
            return None
        rows = {row['key']: row for row in page.get('rows', [])}
        prefixes = {}
        for key in running[-4:]:
            hint = hints.get(key)
            if key in rows:
                hint = _reply_prefix(rows[key], hint)
            if hint:
                prefixes[key] = hint
        return cls(cursor, page['sourceVersion'], page['version'], frame, control,
                   {row['key']: row['version'] for row in index}, prefixes)

    def change(self, page, cursor):
        # pack_recent compares the complete prior turn/index projection, not
        # just a native sequence. Structural changes stay on the read route.
        packed = sync.pack_recent(page, self.frame, self.known)
        if packed.get('baseFrame') != self.frame or len(packed['rows']) != 1:
            return None
        row = packed['rows'][0]
        if (row.get('role') != 'assistant' or row.get('turnStatus') not in ('inProgress', 'active') or
                row.get('attachments') or row.get('interaction') or not row.get('bodyHash') or
                row.get('truncated') and ('textOffset' not in row or 'bodyTail' not in row)):
            return None
        current = self.capture(page, cursor, packed['frame'], self.prefixes)
        if not current or current.control != self.control:
            return None
        edit = {key: row[key] for key in (
            'key', 'turnId', 'version', 'text', 'truncated', 'textOffset', 'bodyHash', 'bodyChars', 'bodyBase',
            'bodyTail', 'totalChars', 'textLength', 'byteLength') if key in row}
        delta = {'from': self.cursor, 'baseFrame': self.frame, 'baseVersion': self.version,
                 'baseSource': self.source, 'sourceVersion': current.source, 'version': current.version,
                 'frame': current.frame, 'edit': edit, 'reusedBytes': packed.get('reusedBytes', 0)}
        if 'sequence' in packed.get('meta', {}):
            delta['sequence'] = packed['meta']['sequence']
        if len(json.dumps(delta, separators=(',', ':')).encode()) > 3500:
            return None
        return current, delta
