"""Short-lived validators for recently viewed conversation windows."""
from collections import OrderedDict
import threading
import time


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
