"""Cloud-only invalidation stream carried inside the existing encrypted relay."""
import json
import re
import select
import time
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

from bridge.api.httpd import Handler


def parse_spec(raw):
    if len(raw) > 60000:
        raise ValueError('Subscription too large')
    spec = json.loads(raw)
    if not isinstance(spec, dict):
        raise ValueError('Invalid subscription')
    kind = spec.get('kind')
    fields = {'notifications': {'kind'}, 'session': {'kind', 'provider', 'entry', 'host', 'id'},
              'activity': {'kind', 'provider', 'entry', 'hosts'}}
    if kind not in fields or set(spec) != fields[kind]:
        raise ValueError('Invalid subscription')
    if kind == 'notifications':
        return spec
    if spec['provider'] not in ('codex', 'claude', 'deepseek', 'zcode', 'antigravity'):
        raise ValueError('Invalid provider')
    if not isinstance(spec['entry'], str) or len(spec['entry']) > 128:
        raise ValueError('Invalid entry')
    groups = spec['hosts'] if kind == 'activity' else {spec['host']: [spec['id']]}
    if not isinstance(groups, dict) or not 1 <= len(groups) <= 20:
        raise ValueError('Invalid hosts')
    for host, ids in groups.items():
        if not isinstance(host, str) or not 1 <= len(host) <= 256 or not isinstance(ids, list) or len(ids) > 500:
            raise ValueError('Invalid scope')
        if any(not isinstance(sid, str) or not 1 <= len(sid) <= 512 or any(ord(c) < 32 for c in sid) for sid in ids):
            raise ValueError('Invalid session')
    if kind == 'activity':
        spec['hosts'] = {host: sorted(set(ids)) for host, ids in groups.items()}
    return spec


class CloudHandler(Handler):
    def _handle_method(self, write):
        if urlsplit(self.path).path != '/api/cloud/events':
            return super()._handle_method(write)
        try:
            self.check_request(write)
            if write or self.command != 'GET':
                return self.output(405, {'error': 'Read only'})
            if not self.authorized():
                return
            query = parse_qs(urlsplit(self.path).query, keep_blank_values=True)
            if set(query) != {'spec'} or len(query['spec']) != 1:
                raise ValueError('Invalid subscription')
            spec = parse_spec(query['spec'][0])
            key, source = self.server.cloud_updates.acquire(spec, lambda: self.source(spec))
        except (ValueError, TypeError, KeyError):
            return self.output(400, {'error': 'Invalid cloud subscription'})
        except PermissionError:
            return self.output(403, {'error': 'Cloud access denied'})
        except OverflowError:
            return self.output(429, {'error': 'Subscription capacity reached'})
        except Exception:
            return self.output(503, {'error': 'Cloud source unavailable'})
        try:
            self.close_connection = True
            self.send_response(200)
            self.headers_common()
            self.send_header('Content-Type', 'text/event-stream')
            self.send_header('Cache-Control', 'no-store')
            self.send_header('X-Accel-Buffering', 'no')
            self.send_header('Connection', 'close')
            self.end_headers()
            previous, heartbeat = -1, 0
            while not source.stop.is_set() and not source.error:
                # Do not emit after the relay's internal authorization was revoked.
                if not self.login_session() or not self.server.auth.permitted(self.client()['ip']):
                    return
                now = time.monotonic()
                revision = source.revision
                if revision != previous or now >= heartbeat:
                    payload = b'data: changed\n\n' if revision != previous else b': heartbeat\n\n'
                    self.wfile.write(payload)
                    self.wfile.flush()
                    previous, heartbeat = revision, now + 15
                with source.condition:
                    if source.revision == previous and not source.error:
                        source.condition.wait(.5)
                # This response owns the connection; readability means disconnect
                # or invalid pipelining. Neither may retain a source subscription.
                if select.select([self.connection], [], [], 0)[0]:
                    return
        except (ConnectionError, OSError):
            pass
        finally:
            self.server.cloud_updates.release(key, source)

    def source(self, spec):
        kind = spec['kind']
        if kind == 'notifications':
            manager = self.server.notifications
            if manager is None:
                raise ValueError('Notifications unavailable')
            preferences = Path(manager.data_dir) / 'notifications.json'
            def probe():
                try:
                    stat = preferences.stat()
                    stamp = (stat.st_mtime_ns, stat.st_size)
                except FileNotFoundError:
                    stamp = None
                return manager.mobile.version(), stamp
            return probe, lambda old, delay: manager.mobile.wait(old[0], delay), 1
        provider, entry = spec['provider'], spec['entry']
        manager = self.server.desktop_sessions
        if provider != 'codex':
            if manager is None:
                raise ValueError('Desktop unavailable')
            if entry:
                if not re.fullmatch(r'(claude|deepseek):[0-9a-f]{32}', entry):
                    raise ValueError('Invalid entry')
                manager = manager.resolve_instance(provider, entry)
            manager.require_enabled(provider)
        def bridge(host):
            if entry and entry != host:
                raise ValueError('Host does not match entry')
            if manager:
                manager.require_enabled(host if host.startswith(('wsl:', 'codex:')) else 'codex')
            return self.server.bridge.for_host(host)
        if kind == 'session':
            if provider == 'codex' and not re.fullmatch(r'[0-9a-f-]{36}', spec['id']):
                raise ValueError('Invalid Codex session')
            if provider == 'codex':
                target = bridge(spec['host'])
                temporary = target.side_chats.find(spec['id']) if hasattr(target, 'side_chats') else None
                if temporary:
                    from bridge.features.sessions.temporary_session import TemporarySession
                    target = TemporarySession(target, temporary)
                source = target.sync_watch_source(spec['id'])
            else:
                source = manager.sync_watch_source(provider, spec['id'])
            if source is None:
                raise ValueError('This source has no change subscription')
            return source
        # Upstream exposes no unified activity event. One passive read per shared
        # scope replaces each phone's polling; source lifetime follows visibility.
        groups = spec['hosts']
        def activity():
            if provider == 'codex':
                rows = [row for host, ids in groups.items() for row in bridge(host).activity(ids)]
                connected = True
            else:
                manager.require_enabled(provider)
                value = manager.list_with_activity(provider)
                rows, connected = value.get('sessions', []), value.get('connected') is not False
            return sorted((row.get('host', 'local'), row['id'],
                           row.get('connected', False) if provider == 'codex' else connected,
                           row.get('status'), row.get('turnId'), row.get('turnStatus'), bool(row.get('requests')))
                          for row in rows if row.get('id') in groups.get(row.get('host', 'local'), []))
        # Source handles cancellation in short waits, while expensive reads retain
        # a five-second cadence independently of subscriber count.
        cached, deadline = None, 0
        def probe_activity():
            nonlocal cached, deadline
            if time.monotonic() >= deadline:
                cached, deadline = activity(), time.monotonic() + 5
            return cached
        return probe_activity, lambda old, delay: time.sleep(delay), 1
