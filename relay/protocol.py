"""Shared relay boundary. No caller-selected HTTP destinations or raw IPC."""
import base64
import hashlib
import re
from urllib.parse import urlsplit

MAX_BODY = 20 * 1024 * 1024
MAX_FRAME = (MAX_BODY + 2) // 3 * 4 + 16384
UUID = r'[0-9a-f-]{36}'
SESSION_SYNC_HEADER = 'X-Bridge-Session-Sync'
UPDATES_PATH = '/api/updates'
CLOUD_UPDATES_PATH = '/api/cloud/events'
SESSION_SYNC_PATH = re.compile(r'/api/(?:sessions/' + UUID + r'/(?:sync|delivery)|desktop-sessions/(?:claude|deepseek|zcode|antigravity)/(?:sync|delivery)|session-transfers|history-transfer/(?:catalog|manifest|chunk|content))')
DIAGNOSTIC_UUID = r'[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}'
THREAD = re.compile(r'/api/sessions/' + UUID + r'(?:/(.*))?')
DESKTOP = re.compile(r'/api/desktop-sessions/(?:deepseek|claude|antigravity)/(.*)')
READ = {'', 'catalog', 'poll', 'timeline', 'detail', 'changes', 'sync', 'notifications', 'delivery',
        'side-chat', 'terminal', 'subagents', 'workspace', 'workspace/preview',
        'workspace/download', 'workspace/info', 'workspace/git-status', 'workspace/git-diff',
        'workspace/git-history', 'workspace/git-commit', 'workspace/git-history-diff',
        'workspace/git-branches'}
WRITE = {'send', 'delivery', 'stop', 'history', 'respond', 'reconnect', 'queue', 'settings',
         'permissions', 'uploads', 'message-action', 'rename', 'pin', 'archive', 'notifications',
         'goal/cancel', 'goal/edit', 'goal/status', 'prediction', 'side-chat', 'terminal',
         'workspace/upload', 'workspace/rename', 'workspace/git-action'}
DESKTOP_READ = {'delivery', 'list', 'detail', 'catalog', 'projects', 'account', 'access', 'terminal', 'notifications'} | {action for action in READ if action.startswith('workspace')}
DESKTOP_WRITE = {'delivery', 'pin', 'send', 'stop', 'settings', 'respond', 'create', 'access', 'uploads', 'terminal', 'notifications', 'archive'} | {action for action in WRITE if action.startswith('workspace/')}


def sync_gateway(header):
    match = re.fullmatch(r'1\.([0-9a-f]{32})', header)
    return match[1] if match else None


def phone_sync(gateway, phone):
    identity = hashlib.sha256(('relay-phone-v1\0' + gateway + '\0' + phone).encode()).hexdigest()
    return {'version': 1, 'gatewayId': gateway, 'identity': identity}


def origin(value, test_http=False):
    if not isinstance(value, str):
        raise ValueError('Relay URL required')
    p = urlsplit(value)
    if (not p.hostname or p.username or p.password or p.query or p.fragment
            or p.path not in ('', '/') or p.port == 0):
        raise ValueError('Relay URL must be an HTTPS origin without a path')
    if p.scheme != 'https' and not (test_http and p.scheme == 'http' and p.hostname in ('127.0.0.1', 'localhost', '::1')):
        raise ValueError('Relay requires HTTPS')
    return value.rstrip('/')


def validate(method, path, size=0):
    if not isinstance(path, str) or len(path) > 8192 or any(ord(c) < 32 for c in path):
        raise ValueError('Invalid request path')
    p = urlsplit(path)
    if p.scheme or p.netloc or p.fragment or '%' in p.path or '\\' in path or '//' in p.path:
        raise ValueError('Relative API path required')
    if method not in ('GET', 'POST') or type(size) is not int or not 0 <= size <= MAX_BODY:
        raise ValueError('Unsupported request or body too large')
    if method == 'GET' and size:
        raise ValueError('GET body is not allowed')
    if p.path == UPDATES_PATH and not p.query and (method == 'GET' or 0 < size <= 60000):
        return
    if p.path == CLOUD_UPDATES_PATH and (method == 'GET' or not p.query and 0 < size <= 60000):
        return
    if path == '/api/mobile/voice-source' and method == 'POST' and 0 < size <= 1024:
        return
    if path == '/api/mobile/voice-pack' and method == 'POST' and 0 < size <= 128:
        return
    if p.path == '/api/session-transfers':
        if method == 'GET' and not p.query:
            return
        raise PermissionError('This operation is not available through the shared relay')
    if (method == 'GET' and p.path in ('/api/history-transfer/catalog', '/api/history-transfer/manifest',
                                      '/api/history-transfer/chunk', '/api/history-transfer/content')
            or method == 'POST' and p.path == '/api/history-transfer/manifest' and not p.query):
        return
    if p.path == '/api/sessions/diagnostics':
        if method == 'GET' and (not p.query or re.fullmatch('thread=' + DIAGNOSTIC_UUID, p.query)):
            return
        raise PermissionError('This operation is not available through the shared relay')
    if ((method == 'GET' and (p.path == '/api/mobile/update' or re.fullmatch(r'/api/mobile/update/(?:status|packages)/[a-f0-9]{64}', p.path)))
            or (method == 'POST' and p.path == '/api/mobile/update/prepare')):
        return
    if p.path == '/api/sessions' or (p.path in ('/api/projects', '/api/mobile/events') and method == 'GET') or (p.path in ('/api/activity', '/api/mobile/events/read') and method == 'POST'):
        return
    # /api/clients permits explicit disable, native quit, confirmed initialization
    # and forceDesktop; the gateway still enforces auth, CSRF and target verification.
    # Discovery, installation, account configuration and DSH recovery stay local.
    if p.path in ('/api/clients', '/api/file-transfer'):
        return
    if path == '/api/suggestion-prompt' and method == 'POST' and 0 < size <= 1024:
        return
    if p.path == '/api/display-preferences' and '?' not in path:
        return
    if p.path == '/api/clients/claude/reconnect' and method == 'POST':
        return
    if p.path == '/api/cli-access' and not p.query:
        return
    if method == 'GET' and re.fullmatch(r'/api/desktop-sessions/(?:deepseek|claude|zcode|antigravity)/sync', p.path):
        return
    desktop = DESKTOP.fullmatch(p.path)
    if desktop:
        if p.path.startswith('/api/desktop-sessions/antigravity/'):
            allowed = ({'create-models', 'tasks', 'organization'} if method == 'GET' else
                       {'resume', 'compact', 'goal', 'queue-action', 'revert', 'fork', 'rename',
                        'stop-task', 'organization', 'projects/browse', 'projects/register', 'projects/trust'})
            if desktop[1] in allowed or method == 'GET' and re.fullmatch(r'images/[a-f0-9]{64}', desktop[1]):
                return
        if desktop[1] in (DESKTOP_READ if method == 'GET' else DESKTOP_WRITE):
            return
        if re.fullmatch('uploads/' + UUID + ('/preview' if method == 'GET' else '/thumb'), desktop[1]):
            return
    match = THREAD.fullmatch(p.path)
    if match:
        action = match[1] or ''
        if action in (READ if method == 'GET' else WRITE):
            return
        if method == 'GET' and re.fullmatch(r'(files|desktop-images|visualizations)/[a-f0-9]{64}', action):
            return
        if re.fullmatch('uploads/' + UUID + ('/preview' if method == 'GET' else '/thumb'), action):
            return
    raise PermissionError('This operation is not available through the shared relay')


def decode(value):
    if not isinstance(value, str) or len(value) > MAX_FRAME:
        raise ValueError('Invalid frame body')
    result = base64.b64decode(value, validate=True)
    if len(result) > MAX_BODY:
        raise ValueError('Body exceeds relay limit')
    return result


def content_type(value):
    if not isinstance(value, str) or len(value) > 160 or not re.fullmatch(r'[\w!#$&^_.+-]+/[\w!#$&^_.+-]+(?:;\s*charset=[\w-]+)?', value):
        raise ValueError('Invalid content type')
    return value


def download_headers(value, response=False):
    """Only range negotiation crosses the relay; never credentials or cookies."""
    allowed = {'ETag', 'Content-Range', 'Accept-Ranges', 'X-Chunk-SHA256'} if response else {'Range', 'If-Range'}
    if not isinstance(value, dict) or any(key not in allowed for key in value):
        raise ValueError('Invalid download headers')
    for key, item in value.items():
        if not isinstance(item, str) or len(item) > 256 or any(ord(c) < 32 or ord(c) > 126 for c in item):
            raise ValueError('Invalid download header')
        if key == 'Accept-Ranges' and item not in ('bytes', 'none'):
            raise ValueError('Invalid range support header')
        if key == 'Content-Range' and not re.fullmatch(r'bytes (?:\d+-\d+/\d+|\*/\d+)', item):
            raise ValueError('Invalid content range')
        if key == 'ETag' and not re.fullmatch(r'(?:W/)?"[^"\\]*"', item):
            raise ValueError('Invalid entity tag')
        if key == 'X-Chunk-SHA256' and not re.fullmatch(r'[0-9a-f]{64}', item):
            raise ValueError('Invalid history chunk checksum')
    return dict(value)
