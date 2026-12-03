"""Authenticated invalidations for direct, relayed and account Web clients."""
import json
import re
import select
import threading
import time

from bridge.features.network.updates import notification_revision
from bridge.features.sessions.sync import watch_file

PATH = '/api/cloud/events'
_PROVIDERS = {'codex', 'claude', 'deepseek', 'zcode', 'antigravity'}
_SCOPES = {
    'notifications': {'kind'}, 'clients': {'kind'},
    'list': {'kind', 'provider', 'entry'},
    **{kind: {'kind', 'provider', 'entry', 'host', 'id'} for kind in ('session', 'queue', 'agents')},
    'terminal': {'kind', 'provider', 'entry', 'host', 'id', 'terminal', 'mode'},
    'activity': {'kind', 'provider', 'entry', 'hosts'},
}


def parse_spec(raw):
    if len(raw) > 60000:
        raise ValueError('Subscription too large')
    return validate_spec(json.loads(raw))


def validate_spec(spec):
    if not isinstance(spec, dict):
        raise ValueError('Invalid subscription')
    kind = spec.get('kind')
    if kind not in _SCOPES or set(spec) != _SCOPES[kind]:
        raise ValueError('Invalid subscription')
    if kind in ('notifications', 'clients'):
        return spec
    if spec['provider'] not in _PROVIDERS:
        raise ValueError('Invalid provider')
    if not isinstance(spec['entry'], str) or len(spec['entry']) > 128:
        raise ValueError('Invalid entry')
    if kind == 'list':
        return spec
    if kind == 'terminal' and (spec['mode'] not in ('pty', 'command') or not isinstance(spec['terminal'], str)
                               or not re.fullmatch(r'[0-9a-f-]{36}', spec['terminal'])):
        raise ValueError('Invalid terminal')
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


def serve(handler, query, write):
    server = handler.server
    token, address = handler.token(), handler.client()['ip']
    try:
        if write:
            sizes = handler.headers.get_all('Content-Length', [])
            if (query or handler.headers.get('Transfer-Encoding') or len(sizes) != 1
                    or not sizes[0].isdigit() or len(sizes[0]) > 5 or not 0 < int(sizes[0]) <= 60000):
                raise ValueError('Invalid subscription length')
            body = handler.read_json()
            if set(body) != {'specs'}:
                raise ValueError('Invalid subscription')
            values = body['specs']
            if not isinstance(values, list) or not 1 <= len(values) <= 16:
                raise ValueError('Invalid subscription count')
            specs = [validate_spec(value) for value in values]
        else:
            if set(query) != {'spec'} or len(query['spec']) != 1:
                raise ValueError('Invalid subscription')
            specs = [parse_spec(query['spec'][0])]
        if any(spec['kind'] == 'terminal' for spec in specs) and server.auth.config.get('mode') == 'none':
            raise PermissionError('终端需要启用网关密码保护')
        wake = threading.Event()
        # Terminal handles belong to the issuing login, including on the cloud listener.
        owner = server.auth.key(token)
        sources = server.updates.acquire(specs, lambda spec: source_for(server, spec, owner), wake, owner=owner)
    except (ValueError, TypeError, KeyError):
        handler.close_connection = True
        return handler.output(400, {'error': 'Invalid subscription'})
    except OverflowError:
        return handler.output(429, {'error': 'Subscription capacity reached'})
    try:
        handler.close_connection = True
        handler.connection.settimeout(10)
        server.release_request_slot()
        handler.send_response(200)
        handler.headers_common()
        handler.send_header('Content-Type', 'text/event-stream')
        handler.send_header('X-Accel-Buffering', 'no')
        handler.send_header('Connection', 'close')
        handler.end_headers()
        previous, failed, heartbeat = {}, set(), 0
        while not server.updates_closed.is_set() and not server.updates.closed:
            # Authorize the same login for the lifetime of the connection.
            if not server.auth.get(token) or not server.auth.permitted(address):
                return
            wake.clear()
            now = time.monotonic()
            changed, errors = [], []
            for index, (_, source) in enumerate(sources):
                if source.error:
                    if not write:
                        return
                    if index not in failed:
                        errors.append(index)
                        failed.add(index)
                elif source.ready and source.revision != previous.get(index):
                    previous[index] = source.revision
                    failed.discard(index)
                    changed.append(index)
            if changed or errors:
                value = json.dumps({'changed': changed, 'unavailable': errors}, separators=(',', ':')) if write else 'changed'
                handler.wfile.write(b'data: ' + value.encode('ascii') + b'\n\n')
                heartbeat = now + 15
            elif now >= heartbeat:
                handler.wfile.write(b': heartbeat\n\n')
                heartbeat = now + 15
            wake.wait(.5)
            # This response owns the connection; readability means disconnect
            # or unexpected pipelining. Neither may retain a subscription.
            if select.select([handler.connection], [], [], 0)[0]:
                return
    except OSError:
        pass
    finally:
        server.updates.release(sources, wake)

def source_for(server, spec, owner=None):
    kind = spec['kind']
    if kind == 'notifications':
        manager = server.notifications
        if manager is None:
            raise ValueError('Notifications unavailable')
        return lambda: notification_revision(manager), lambda old, delay: manager.mobile.wait(old[0], delay), 1
    manager = server.desktop_sessions
    if kind == 'clients':
        if manager is None:
            raise ValueError('Clients unavailable')
        confirmed = None
        def clients():
            nonlocal confirmed
            value = manager.clients_status()
            if value.get('pending') and confirmed is not None:
                return confirmed
            confirmed = value if not value.get('pending') else None
            return value
        return clients, None, 1
    provider, entry = spec['provider'], spec['entry']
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
        return server.bridge.for_host(host)
    if kind == 'terminal':
        identifier = spec['id']
        if provider == 'codex':
            if not re.fullmatch(r'[0-9a-f-]{36}', identifier):
                raise ValueError('Invalid Codex session')
            enabled = lambda: manager and manager.require_enabled(spec['host'] if spec['host'].startswith(('wsl:', 'codex:')) else 'codex')
            target = bridge(spec['host'])
            terminals = target.wsl_terminals.manager if spec['host'].startswith('wsl:') else target.terminals
        else:
            enabled = lambda: manager.require_enabled(provider)
            target = manager.workspace_bridge(provider, identifier)
            terminals, identifier = target.terminals, target.identifier
        job = (terminals.session if spec['mode'] == 'pty' else terminals.get)(owner, identifier, spec['terminal'])
        def revision():
            enabled()
            return job.end, job.done.is_set()
        return revision, job.wait_for_output, .5
    if kind == 'list':
        def rows(values):
            return [tuple(row.get(key) for key in ('id', 'host', 'title', 'name', 'cwd', 'recency',
                'archived', 'bridgePinned', 'status', 'turnId', 'turnStatus', 'connected', 'backend', 'source'))
                for row in values]
        if provider != 'codex':
            def catalog():
                manager.require_enabled(provider)
                value = manager.list_with_activity(provider)
                return value.get('connected'), rows(value.get('sessions', []))
            return catalog, None, 5
        target = bridge(entry) if entry not in ('', 'desktop', 'all') else bridge('local')
        if getattr(target, 'wsl_terminals', None) is not None:
            return lambda: rows(target.list(limit=500, pin_order=True)), None, 15
        # The local catalog has a SQLite/WAL writer. Observe its files instead
        # of materializing both the active and archived list for every check.
        def catalog():
            from bridge.features.endpoints.registry import codex_list_hosts
            if manager:
                manager.require_enabled(entry if entry.startswith('codex:') else 'codex')
            entries = target.entries.hosts() if not entry and target.entries is not None else {}
            inventory = codex_list_hosts(target.hosts.hosts(cached=True), entries) if not entry else {}
            paths = sorted(target.codex_home.glob('state_*.sqlite*'))
            paths = [path for path in paths if not path.name.endswith('-shm')]
            local = tuple((str(path), watch_file(path)) for path in (*paths, target.session_pins.path))
            # Remote stores have no cross-host change hook. The shared probe
            # is read-only and scoped to the list's configured environments.
            remote = ()
            if inventory:
                remote = tuple(rows(target.list(limit=500, archived=archived, pin_order=True))
                               for archived in (False, True))
            return local, tuple(sorted(inventory)), remote
        return catalog, None, 10
    if kind in ('queue', 'agents'):
        if provider == 'codex':
            identifier = spec['id']
            if not re.fullmatch(r'[0-9a-f-]{36}', identifier):
                raise ValueError('Invalid Codex session')
            target = bridge(spec['host'])
            if kind == 'queue':
                def queue():
                    value = target.message_management(identifier)
                    return value['version'], value.get('draftAccountIdentity'), value.get('nativeQueue')
                return queue, None, 3
            def agents():
                value = target.subagents(identifier)
                return value, [target.store.history_revision(row['id']) for row in value.get('agents', [])]
            return agents, None, 5
        if kind == 'agents' and provider == 'antigravity':
            return lambda: manager.call(provider, 'tasks', spec['id']), None, 5
        raise ValueError('Unsupported subscription')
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
                       row.get('status'), row.get('turnId'), row.get('turnStatus'), bool(row.get('requests')), row.get('recency'))
                      for row in rows if row.get('id') in groups.get(row.get('host', 'local'), []))
    return activity, None, 5
