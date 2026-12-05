"""Flutter cloud event contract over the shared authenticated update broker."""
import json
import re
from bridge.api import updates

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



def canonical_spec(spec):
    spec = validate_spec(spec)
    if spec['kind'] == 'activity':
        provider, entry = spec['provider'], spec['entry']
        updates.parse_specs({'specs': [{'kind': 'list', 'provider': provider, 'entry': entry}]})
        if provider == 'codex':
            if entry and any(host != entry for host in spec['hosts']):
                raise ValueError('Host does not match entry')
            return updates.parse_specs({'specs': [{'kind': 'activity', 'hosts': spec['hosts']}]})[0]
        if any(host != 'local' for host in spec['hosts']):
            raise ValueError('Invalid desktop activity host')
        return spec
    return updates.parse_specs({'specs': [spec]})[0]


def serve(handler, query, write, auth):
    try:
        if write:
            sizes = handler.headers.get_all('Content-Length', [])
            if (query or handler.headers.get('Transfer-Encoding') or len(sizes) != 1
                    or not sizes[0].isdigit() or len(sizes[0]) > 5 or not 0 < int(sizes[0]) <= updates.MAX_BODY):
                raise ValueError('Invalid subscription length')
            body = handler.read_json()
            if not isinstance(body, dict) or set(body) != {'specs'}:
                raise ValueError('Invalid subscription')
            values = body['specs']
            if not isinstance(values, list) or not 1 <= len(values) <= 16:
                raise ValueError('Invalid subscription count')
            specs = [canonical_spec(value) for value in values]
        else:
            if set(query) != {'spec'} or len(query['spec']) != 1:
                raise ValueError('Invalid subscription')
            specs = [canonical_spec(parse_spec(query['spec'][0]))]
    except (ValueError, TypeError, KeyError, RecursionError):
        handler.close_connection = True
        return handler.output(400, {'error': 'Invalid subscription'})
    return updates.serve(handler, write, auth, specs=specs)
