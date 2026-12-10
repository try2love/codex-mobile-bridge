"""One gateway release observer; phones receive snapshots on the existing inbox stream."""
import json
import os
from pathlib import Path
import re
import threading
import time

from bridge.features.updates.release_catalog import PLATFORM_ASSETS


class ReleaseAnnouncements:
    INTERVAL = 60 * 60
    RETRY = 5 * 60
    LIMIT = 384 * 1024

    def __init__(self, directory, fetch, version_key):
        self.path = Path(directory) / 'release-announcements.json'
        self.fetch = fetch
        self.version_key = version_key
        self.lock = threading.RLock()
        self.stopped = threading.Event()
        self.worker = None
        self.changed = None
        self.value = {'schema': 1, 'checkedAt': 0, 'releases': [], 'platforms': {}}
        try:
            if self.path.stat().st_size <= self.LIMIT:
                value = json.loads(self.path.read_text(encoding='utf-8'))
                checked = value.get('checkedAt')
                if value.get('schema') == 1 and type(checked) is int and 0 < checked <= time.time() + 60:
                    self.value = {'schema': 1, 'checkedAt': checked,
                                  'releases': self.select(value['releases']),
                                  'platforms': {platform: self.select(value.get('platforms', {}).get(platform, []))
                                                for platform in PLATFORM_ASSETS if platform != 'Android'}}
        except (OSError, ValueError, TypeError, KeyError, AttributeError):
            pass

    def select(self, rows):
        """Keep one stable and one prerelease with verified download metadata."""
        latest = {}
        if not isinstance(rows, list):
            raise ValueError('Invalid release catalog')
        for row in rows:
            try:
                version = row['version']
                key = self.version_key(version)
                if (type(row['size']) is not int or not 0 < row['size'] <= 512 * 1024 * 1024
                        or not isinstance(row['sha256'], str) or not re.fullmatch('[a-f0-9]{64}', row['sha256'])
                        or not isinstance(row['notes'], str)):
                    continue
                preview = row.get('prerelease') is not False or '-' in version
                candidate = {name: row[name] for name in ('version', 'size', 'sha256')}
                candidate.update(notes=row['notes'][:12000], prerelease=preview)
                if preview not in latest or key > self.version_key(latest[preview]['version']):
                    latest[preview] = candidate
            except (ValueError, TypeError, KeyError):
                continue
        return [latest[k] for k in (False, True) if k in latest]

    def snapshot(self, changed, device):
        # Reuse the authenticated login's reported device metadata. It chooses
        # relevant public releases; it never confers authentication or install authority.
        try:
            current = device['appVersion']
            key = self.version_key(current)
            platform = device.get('platform')
            if device.get('kind') != 'app' or platform not in PLATFORM_ASSETS:
                raise ValueError('Unsupported device')
        except (ValueError, TypeError, KeyError):
            return {'schema': 1, 'checkedAt': 0, 'releases': []}
        value = self.catalog(changed)
        rows = value['releases'] if platform == 'Android' else value['platforms'].get(platform, [])
        return {'schema': 1, 'checkedAt': value['checkedAt'], 'platform': platform,
                'releases': [row for row in rows
                if self.version_key(row['version']) > key and ('-' in current or not row['prerelease'])]}

    def catalog(self, changed):
        """Authenticated cloud notice grants lack device metadata; the App filters locally."""
        with self.lock:
            self.changed = changed
            if self.worker is None and not self.stopped.is_set():
                self.worker = threading.Thread(target=self._run, daemon=True, name='mobile-release-announcements')
                self.worker.start()
            return {**self.value, 'releases': [dict(row) for row in self.value['releases']],
                    'platforms': {platform: [dict(row) for row in rows]
                                  for platform, rows in self.value['platforms'].items()}}

    def refresh(self):
        fetched = self.fetch()
        if not isinstance(fetched, list):
            raise ValueError('Invalid release catalog')
        platforms = {platform: self.select([row for row in fetched if isinstance(row, dict)
                     and row.get('platform', 'Android') == platform]) for platform in PLATFORM_ASSETS}
        value = {'schema': 1, 'checkedAt': int(time.time()), 'releases': platforms.pop('Android'),
                 'platforms': platforms}
        with self.lock:
            if self.stopped.is_set():
                return
            self.path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
            temporary = self.path.with_suffix('.tmp')
            with os.fdopen(os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), 'w', encoding='utf-8') as output:
                json.dump(value, output, ensure_ascii=False)
            temporary.replace(self.path)
            changed = any(self.value[key] != value[key] for key in ('releases', 'platforms')) or not self.value['checkedAt']
            self.value = value
            if changed and self.changed is not None:
                # The inbox generation changes, but its task cursor and unread counts do not.
                self.changed()

    def _run(self):
        with self.lock:
            delay = max(0, min(self.INTERVAL, self.value['checkedAt'] + self.INTERVAL - time.time()))
        while not self.stopped.wait(delay):
            try:
                self.refresh()
                delay = self.INTERVAL
            except (OSError, ValueError):
                # A failed check cannot erase a previously discovered release.
                delay = self.RETRY

    def close(self):
        self.stopped.set()
