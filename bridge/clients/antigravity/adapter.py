"""Antigravity history, original-server writes and explicitly enabled hooks."""
import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import hashlib
import json
import logging
from pathlib import Path
import re
import sqlite3
import threading
import time

from bridge.clients.errors import BridgeUnavailable, ResumePreflightBlocked
from bridge.clients.file_mentions import file_mentions
from bridge.features.sessions.changes import SessionEvents
from bridge.features.sessions.create import ArchiveNotSent
from bridge.features.sessions.timing import instant_ms, turn_clock
from bridge.features.workspace.uploads import MAX_FILE, MAX_FILES, MAX_TOTAL, image_type
from bridge.platforms.antigravity import profile_lease
from .cli_session import AntigravityCli
from . import artifacts, permissions, review, side_chats
from .hook_ipc import HookIPCServer, conversation_id
from .model import COMPOSER_PRESENTATION, PERMISSION_OPTIONS, SLASH_NAME, SURFACE_LABELS, gateway_id, revert_message_id
from .quota import account_usage
from .setup import disable_plugin, ensure_plugin, inspect_plugin, plugin_directory
from .store import AntigravityStore, read_annotation_pbtxt, sqlite_read_error_code

_UNSET = object()
_LOCAL_REVIEW_COMMANDS = frozenset({'undo', 'rewind', 'fork', 'artifacts', 'btw', 'side'})
_SLASH_PREFIX_RE = re.compile(rf'^/({SLASH_NAME})(?:$|([ \t\r\n][\s\S]*))')
_KNOWN_NATIVE_SYSTEM_COMMANDS = frozenset({
    'goal', 'compact', 'schedule', 'browser', 'plan', 'grill-me', 'teamwork', 'learn', 'boost',
})
_BUSY_STRUCTURED_ERROR = '原会话运行中，排队或插话暂不支持 /指令 与 Skill，请等待当前回复结束后直接发送'


_DATA_IMAGE_URL_RE = re.compile(r'^data:(image/[a-zA-Z0-9.+-]+);base64,([A-Za-z0-9+/=\s]+)$')


def _parse_slash_prefix(text):
    if not isinstance(text, str):
        return None, ''
    match = _SLASH_PREFIX_RE.match(text)
    if not match:
        return None, text
    return match.group(1), match.group(2) or ''


class Antigravity:
    concurrent_stop = True
    supports_lightweight_detail = True

    def __init__(self, directory, home=None, model_catalog=None):
        self.directory = Path(directory).resolve()
        self.home = Path(home or Path.home()).expanduser().resolve()
        self.store = AntigravityStore(self.directory/'scratch', home=self.home)
        self.cli = AntigravityCli(self.home, model_catalog=model_catalog)
        self.hooks = None
        self.session_events = SessionEvents()
        self._lease = None
        self._lock = threading.RLock()
        self._request_local = threading.local()
        self.settings_file = self.directory/'session-settings.json'
        try:
            value = json.loads(self.settings_file.read_text(encoding='utf-8'))
            self._settings = value if isinstance(value, dict) else {}
        except (OSError, ValueError):
            self._settings = {}

    @staticmethod
    def _path_matches_surface(surface_root, cid, raw_paths):
        root_path = Path(surface_root)
        brain_dir = root_path / 'brain'
        conv_dir = brain_dir / cid
        if root_path.is_symlink() or brain_dir.is_symlink() or conv_dir.is_symlink():
            return False
        try:
            surface_resolved = root_path.resolve()
            brain_resolved = (surface_resolved / 'brain').resolve()
            conv_resolved = conv_dir.resolve()
        except OSError:
            return False
        if conv_resolved.parent != brain_resolved or conv_resolved.name != cid:
            return False
        convs_dir = root_path / 'conversations'
        pb_path = convs_dir / f'{cid}.pb'
        pb_ok = not convs_dir.is_symlink() and not pb_path.is_symlink()
        pb_resolved = None
        if pb_ok:
            try:
                pb_resolved = pb_path.resolve()
            except OSError:
                pb_resolved = None
        for raw in raw_paths:
            candidate = Path(raw).expanduser()
            if candidate.is_symlink():
                continue
            try:
                resolved = candidate.resolve()
            except OSError:
                continue
            if pb_resolved is not None and resolved == pb_resolved:
                return True
            if resolved == conv_resolved or conv_resolved in resolved.parents:
                # Reject any symlink component inside brain/<cid>.
                rel = None
                for base in (conv_dir, conv_resolved):
                    try:
                        rel = candidate.relative_to(base)
                        cur = base
                        break
                    except ValueError:
                        continue
                if rel is not None:
                    has_symlink = False
                    for part in rel.parts:
                        cur = cur / part
                        if cur.is_symlink():
                            has_symlink = True
                            break
                    if has_symlink:
                        continue
                    return True
        return False

    def _hook_session(self, payload):
        cid = conversation_id(payload)
        if not cid:
            return None

        raw_paths = []
        for key in ('transcriptPath', 'transcript_path', 'artifactDirectoryPath', 'artifact_directory_path'):
            val = payload.get(key)
            if isinstance(val, str) and val.strip():
                raw_paths.append(val.strip())

        valid_uuid = bool(re.fullmatch(r'[0-9a-fA-F-]{36}', cid))
        db_surfaces, unreadable_surfaces = self.store.find_surfaces_for_cid(cid)
        all_surfaces = self.store.surfaces()

        if raw_paths:
            # Never allow symlinked hook paths or paths lexically inside a surface root that fail containment.
            for raw in raw_paths:
                candidate = Path(raw).expanduser()
                if candidate.is_symlink():
                    return None
            for surface in db_surfaces:
                if self._path_matches_surface(surface['root'], cid, raw_paths):
                    return gateway_id(surface['key'], cid)
            if not db_surfaces and valid_uuid:
                for surface in all_surfaces:
                    if self._path_matches_surface(surface['root'], cid, raw_paths):
                        return gateway_id(surface['key'], cid)

            for raw in raw_paths:
                candidate = Path(raw).expanduser()
                for surface in all_surfaces:
                    root_path = Path(surface['root'])
                    try:
                        candidate.relative_to(root_path)
                        return None
                    except ValueError:
                        pass

            logging.getLogger(__name__).debug(
                'Antigravity hook session unresolved: cid=%s basenames=%s',
                cid[:8], [Path(r).name for r in raw_paths],
            )
            return None

        # Pathless payload: require verified absence from all other surfaces' DBs and brain dirs.
        if unreadable_surfaces:
            return None
        if len(db_surfaces) == 1:
            owner_key = db_surfaces[0]['key']
            for surface in all_surfaces:
                if surface['key'] != owner_key:
                    other_conv = Path(surface['root']) / 'brain' / cid
                    if other_conv.exists() and not other_conv.is_symlink():
                        return None
            return gateway_id(owner_key, cid)
        if not db_surfaces and valid_uuid:
            matched = []
            for surface in all_surfaces:
                conv_dir = Path(surface['root']) / 'brain' / cid
                if conv_dir.exists() and not conv_dir.is_symlink():
                    matched.append(surface['key'])
            if len(matched) == 1:
                return gateway_id(matched[0], cid)
        return None

    def ensure_plugin(self, *, automatic=False):
        with self._lock:
            if self.hooks is not None:
                return ensure_plugin(self.directory, self.home, automatic=automatic)
            if self._lease is None:
                self._lease = profile_lease(plugin_directory(self.home, writable=True)/'gateway.lock')
            try:
                self.hooks = HookIPCServer(self.directory, session_resolver=self._hook_session,
                                           session_events=self.session_events)
                return ensure_plugin(self.directory, self.home, automatic=automatic)
            except Exception:
                if self.hooks:
                    self.hooks.close()
                self.hooks = None
                self._lease.close()
                self._lease = None
                raise

    def disable_plugin(self):
        with self._lock:
            if self._lease is None:
                self._lease = profile_lease(plugin_directory(self.home, writable=True)/'gateway.lock')
            result = disable_plugin(self.directory, self.home)
            if self.hooks:
                self.hooks.close()
                self.hooks = None
            self._lease.close()
            self._lease = None
            return result

    def _current_scope(self):
        local = getattr(self, '_request_local', None)
        stack = getattr(local, 'stack', None) if local is not None else None
        return stack[-1] if stack else None

    @contextmanager
    def _request_scope(self):
        local = getattr(self, '_request_local', None)
        if local is None:
            local = threading.local()
            self._request_local = local
        stack = getattr(local, 'stack', None)
        if stack is None:
            stack = []
            local.stack = stack
        scope = {'live': {}, 'surface_scopes': {}}
        stack.append(scope)
        try:
            yield scope
        finally:
            stack.pop()

    def _available(self, surface):
        scope = self._current_scope()
        if scope is not None:
            live_cache = scope['live']
            if surface not in live_cache:
                live_cache[surface] = self.cli.available(surface)
            return live_cache[surface]
        return self.cli.available(surface)

    def status(self):
        with self._request_scope():
            surfaces = self.store.surfaces()
            connected = {surface: self._available(surface) for surface in SURFACE_LABELS}
            live = any(connected.values())
            return {'installed': bool(surfaces) or live, 'configured': bool(surfaces) or live, 'connected': live,
                    'connectedSurfaces': connected,
                    'historyAvailable': bool(surfaces),
                    'reason': '原生服务已连接' if live else ('可读取本机历史；实时操作需要电脑上相应的 Antigravity 原生服务' if surfaces else '原生服务尚未连接；请在电脑打开原客户端'),
                    'pluginEnabled': bool(self.hooks)}

    def control_runtime(self, descriptor, surface, operation):
        from bridge.platforms import antigravity_lifecycle as native
        from bridge.platforms.antigravity import invalidate_endpoint_cache
        from .account_switch import stop_idle
        if self.home != Path.home().resolve() or surface not in SURFACE_LABELS or operation not in ('start', 'stop'):
            raise ValueError('Antigravity 操作无效')
        with self.cli._lock:
            found = native.selected_installation(descriptor, surface)
            invalidate_endpoint_cache(surface)
            if operation == 'start' and self.cli.available(surface):
                return {'connected': True}
            try:
                if operation == 'start':
                    native.launch(found)
                elif surface == 'cli':
                    stop_idle(self, surface, cli=found)
                else:
                    plan = native.prepare(descriptor, surface=surface)
                    if not plan or plan['installation'] != found:
                        raise ValueError('无法核验所选应用，请刷新后重试')
                    stop_idle(self, surface, plan=plan)
            finally:
                invalidate_endpoint_cache(surface)
                self.cli._invalidate_trajectories_cache(surface)
            return {'connected': self.cli.available(surface)}

    def account_scope(self, surface=None):
        read_status = (
            self.cli._internal_user_status
            if type(self.cli) is AntigravityCli and 'user_status' not in self.cli.__dict__
            else self.cli.user_status
        )
        if surface is not None:
            if surface not in SURFACE_LABELS:
                raise ValueError('Antigravity 来源无效')
            status = read_status(surface, refresh=True)
            identity = status.get('email') or status.get('userId')
            if not isinstance(identity, str) or not identity:
                raise BridgeUnavailable('请先在对应 Antigravity 原客户端登录')
            return hashlib.sha256(identity.encode()).hexdigest()
        accounts = []
        surface_scopes = {}
        for surface in SURFACE_LABELS:
            if not self._available(surface):
                continue
            try:
                status = read_status(surface, refresh=True)
            except (OSError, ValueError, BridgeUnavailable):
                continue
            identity = status.get('email') or status.get('userId')
            if identity:
                accounts.append((surface, identity))
                surface_scopes[surface] = hashlib.sha256(identity.encode()).hexdigest()
        scope = self._current_scope()
        if scope is not None:
            scope['surface_scopes'] = surface_scopes
        return hashlib.sha256(json.dumps(accounts, sort_keys=True).encode()).hexdigest() if accounts else ''

    def accounts(self):
        """Project native identities into the shared account panel, without reading credentials."""
        accounts, notices = [], []
        for surface, label in SURFACE_LABELS.items():
            if not self._available(surface):
                notices.append(label+'：原生服务未连接')
                continue
            try:
                if hasattr(self.cli, 'invalidate_user_status_cache'):
                    self.cli.invalidate_user_status_cache(surface)
                user = self.cli.user_status(surface)
            except (OSError, ValueError, BridgeUnavailable):
                notices.append(label+'：账号状态暂不可用')
                continue
            identity = user.get('email') or user.get('userId')
            if not isinstance(identity, str) or not identity:
                notices.append(label+'：尚未登录')
                continue
            identifier = surface+':'+hashlib.sha256(identity.encode()).hexdigest()
            accounts.append({'id': identifier, 'surface': surface,
                             'name': label+' · '+(user.get('name') or identity),
                             'email': user.get('email') or '', 'kind': 'official',
                             'saved': False, 'canReadQuota': True})
        return {'accounts': accounts, 'activeIds': [row['id'] for row in accounts],
                'activeId': accounts[0]['id'] if accounts else None,
                'current': {'name': ' / '.join(row['name'] for row in accounts)},
                'readOnly': True, 'canImport': False, 'canSwitch': False,
                'capabilities': {'addApi': False, 'quota': True},
                'message': '；'.join(notices),
                'enrollmentHint': 'APP、CLI、IDE 的登录状态分别读取。请在对应原客户端登录或切换账号，再刷新此页。'}

    def account_quota(self, surface='app', *, refresh=False):
        """Read current quota snapshot alongside verified native account identity."""
        if surface not in SURFACE_LABELS:
            raise ValueError('Antigravity 来源无效')
        with self._request_scope():
            if not self._available(surface):
                return {'surface': surface, 'email': '', 'userId': '', 'snapshot': {'groups': [], 'status': 'unavailable'}}
            snap = self.cli.quota_snapshot(surface, refresh=refresh)
            user = {}
            try:
                user = self.cli.user_status(surface, refresh=False)
            except (OSError, ValueError, BridgeUnavailable):
                user = {}
        return {
            'surface': surface,
            'email': (user.get('email') or '').strip() if isinstance(user, dict) else '',
            'userId': str(user.get('userId') or '').strip() if isinstance(user, dict) else '',
            'snapshot': snap,
        }

    def quota_snapshots(self):
        """Collect per-account quota snapshots only from live surfaces."""
        seen = set()
        results = []
        with self._request_scope():
            for surface, label in SURFACE_LABELS.items():
                if not self._available(surface):
                    continue
                try:
                    user = self.cli.user_status(surface, refresh=False)
                    identity = user.get('email') or user.get('userId')
                    if not isinstance(identity, str) or not identity:
                        continue
                    acct_hash = hashlib.sha256(identity.encode()).hexdigest()
                    if acct_hash in seen:
                        continue
                    snap = self.cli.quota_snapshot(surface, refresh=False)
                    current = self.cli.user_status(surface, refresh=False)
                    if (current.get('email') or current.get('userId')) != identity:
                        continue
                except (OSError, ValueError, BridgeUnavailable):
                    continue
                usage = account_usage(snap)
                if usage.get('status') != 'ready' or not usage.get('limits'):
                    continue
                seen.add(acct_hash)
                results.append({
                    'id': f'antigravity:{acct_hash}',
                    'accountKey': acct_hash,
                    'label': f'Antigravity ({label})',
                    'usage': usage,
                })
        return results

    def project_environments(self):
        return [{'surface': row['key'], 'host': 'local', 'hostLabel': '此电脑', 'name': row['name'],
                 'scope': str(row['root']), 'createRequiresMessage': True, 'createTitle': True} for row in self.store.surfaces()]

    def _waiting_state(self, surface, *, live=True, fresh=False, expected_identity=None):
        if not live:
            return {}, set()
        if fresh:
            return self.cli.waiting_state_by_cid(surface=surface, max_age=0,
                                                **({'expected_identity': expected_identity} if expected_identity is not None else {}))
        try:
            return self.cli.waiting_state_by_cid(surface=surface)
        except (OSError, ValueError, BridgeUnavailable):
            return {}, set()

    def _turn_clock(self, row, page, *, live):
        turn = page['turns'][-1] if page.get('turns') else {}
        sequence = row.get('lastUserInputStepIndex')
        started = instant_ms(row.get('lastUserInputAt'))
        count = row.get('stepCount')
        # Some native summaries record last_user_input_time without an index.
        # Match that boundary to a visible user step at the log's second precision.
        if 'lastUserInputStepIndex' not in row and started:
            sequence = turn.get('sequence')
            user = next((msg for msg in turn.get('messages', ()) if msg.get('role') == 'user'
                         and msg.get('id') == f'step-{sequence}-user'), None)
            if not user or (instant_ms(user.get('timestamp')) or 0) // 1000 != started // 1000:
                return
        if (type(sequence) is not int or sequence != turn.get('sequence') or not started
                or type(count) is not int or not 0 <= sequence < count or page.get('_lastStepIndex') != count - 1):
            return
        final = next((msg for msg in reversed(turn['messages']) if msg.get('role') == 'assistant'), None)
        end = None
        created = instant_ms(final.get('timestamp')) if final else None
        if (live and turn.get('status') == 'completed' and turn.get('completionKnown') and final
                and final.get('id') == f'step-{count - 1}-assistant' and created
                and callable(getattr(self.cli, 'last_completion', None))):
            try:
                end = self.cli.last_completion(row['nativeId'], count, created // 1000,
                                               started, surface=row['surfaceDirKey'])
            except (BridgeUnavailable, ValueError, OSError):
                pass
        clock = turn_clock(started=started, completed=end)
        if not clock:
            return
        turn['startedAt'] = clock['turnStartedAt']
        if 'turnCompletedAt' in clock:
            turn['completedAt'] = clock['turnCompletedAt']
        for group in (page['messages'], turn['messages']):
            for msg in group:
                if msg.get('turnId') == turn['turnId']:
                    msg.update(clock)

    def _reply_models(self, page, surface):
        # The session selection applies to future sends. Each historical step
        # has its own model, including after a switch or a transcript rewind.
        labels = {}
        resolve = getattr(self.cli, 'resolve_recorded_model', None)
        for group in (page['messages'], *(turn.get('messages', []) for turn in page['turns'])):
            for message in group:
                raw = message.pop('_recordedModel', None)
                if not raw or not callable(resolve):
                    continue
                if raw not in labels:
                    try:
                        labels[raw] = resolve(surface, [raw], refresh_if_unknown=False)
                    except (OSError, ValueError, BridgeUnavailable):
                        labels[raw] = ('', '', '')
                model, effort, name = labels[raw]
                if model:
                    message['model'] = name or model
                    if effort:
                        message['effort'] = effort

    def _activity(self, row, live, waiting_state=None):
        key, cid = row['id'], row['nativeId']
        if waiting_state is None:
            waiting_state = self._waiting_state(row['surfaceDirKey'], live=live)
        waiting_by_cid, active_cids = waiting_state
        hook_requests = self.hooks.pending_approvals_for(key) if self.hooks else []
        requests = hook_requests + list(waiting_by_cid.get(cid) or [])
        hooked = bool(self.hooks and self.hooks.has_recent_heartbeat(key))
        active = row.get('status') == 'active' or hooked or cid in active_cids or bool(requests)
        return active, requests, hooked

    def watch_activity(self, sid):
        # A one-message detail still aligns to a full turn. Recheck only
        # the summary, hook and trajectory controls after the disk goes quiet.
        row = self.store.resolve_session(sid)
        if not row:
            raise ValueError('找不到 Antigravity 聊天')
        active, requests, _ = self._activity(row, self._available(row['surfaceDirKey']))
        return {'status': 'active' if active else 'idle', 'requests': requests}

    def _session(self, row, *, live=None, waiting_state=None, queued_count=None):
        key = row['id']
        cid = row['nativeId']
        surface = row['surfaceDirKey']
        if live is None:
            live = self._available(surface)
        active, requests, hooked = self._activity(row, live, waiting_state)
        if queued_count is None:
            queued_count = len(self.hooks.get_queued_items(key)) if self.hooks else 0
        work_mode = self._settings.get(key, {}).get('workMode')
        collaboration_mode = work_mode if (live and work_mode in ('default', 'plan')) else 'default'
        saved_settings = self._settings.get(key, {})
        raw_model = saved_settings.get('model') or ''
        raw_effort = saved_settings.get('effort') or ''
        proj_model, proj_effort, display_name = self.cli.resolve_model_display(surface, raw_model, raw_effort)
        title = row.get('title')
        archived = bool(row.get('archived'))
        plan_execute = bool(row.get('planExecute'))
        ann = {}
        if live:
            ann = self.cli.annotations_for(cid, surface=surface)
            if ann.get('title'):
                title = ann['title']
            if isinstance(ann.get('archived'), bool):
                archived = ann['archived']
            if isinstance(ann.get('planExecute'), bool):
                plan_execute = ann['planExecute']
        if surface == 'app':
            local = permissions.presentation(ann.get('localPermissionMode'), {})
            permission, label = local['mode'], local['label']
        else:
            permission = self.hooks.permission_mode(key) if self.hooks else 'desktop'
            label = next(option['label'] for option in PERMISSION_OPTIONS if option['value'] == permission)
        active_task_count = 0
        if live:
            active_reader = getattr(self.cli, 'active_task_count', None)
            if callable(active_reader):
                active_task_count = active_reader(cid, surface=surface)
        return {**row, 'title': title, 'archived': archived, 'planExecute': plan_execute,
                'status': 'active' if active else 'idle', 'requests': requests,
                'queuedCount': queued_count,
                'activeTaskCount': active_task_count,
                'model': proj_model, 'effort': proj_effort,
                **({'modelDisplayName': display_name} if display_name else {}),
                'collaborationMode': collaboration_mode,
                'permissionMode': permission,
                'permissionLabel': label,
                'composerCapabilities': dict(COMPOSER_PRESENTATION),
                'connectionState': 'ready' if live else 'detached', 'readOnly': not live,
                'capabilities': {'send': live, 'stop': live, 'models': live, 'effort': live, 'manualModels': live, 'manualEffort': False,
                                 'permissions': live if surface == 'app' else bool(self.hooks),
                                 'attachments': live, 'uploadFiles': live,
                                 'queue': hooked, 'steer': hooked, 'skills': live, 'multiSkills': live,
                                 'slashCommands': live, 'compactSupported': live, 'compact': live and not active and not queued_count,
                                 'rename': live, 'fork': live, 'revert': live, 'revertPreview': live, 'tasks': True,
                                 'plan': live, 'goal': live, 'goalPause': False, 'goalResume': False, 'goalEdit': False, 'goalCancel': False,
                                 'archive': live, 'unarchive': live}}

    def management(self):
        """Inspect each native source and existing per-session settings without starting it."""
        with self._request_scope():
            found = {row['key']: row for row in self.store.surfaces()}
            live = {surface: self._available(surface) for surface in SURFACE_LABELS}
            waiting = {surface: self._waiting_state(surface, live=live[surface]) for surface in SURFACE_LABELS}
            sessions = [self._session(row, live=live[row['surfaceDirKey']], waiting_state=waiting[row['surfaceDirKey']])
                        for row in self.store.list_sessions()]
            return {'surfaces': [
                {'id': surface, 'name': name, 'historyAvailable': surface in found,
                 'connected': live[surface],
                 'sessions': [row for row in sessions if row['surfaceDirKey'] == surface]}
                for surface, name in SURFACE_LABELS.items()],
                'plugin': {**inspect_plugin(self.directory, self.home), 'active': bool(self.hooks)},
                'permissionOptions': PERMISSION_OPTIONS}

    def record_path(self, sid):
        return self.record_snapshot(sid)[0]

    def watch_cursor(self, sid):
        """A rewind can leave JSONL untouched. Ignore writes belonging to other chats."""
        from bridge.features.sessions.sync import watch_file
        row = self.store.resolve_session(sid)
        if not row:
            raise ValueError('找不到 Antigravity 聊天')
        db = Path(row['surfaceRoot']) / 'conversation_summaries.db'
        wal = db.with_name(db.name + '-wal')
        previous = cursor = None
        seen = 0

        def probe(revision):
            nonlocal previous, cursor, seen
            marker = watch_file(db), watch_file(wal)
            before = cursor
            if previous != marker:
                cursor = self.store.summary_cursor(db, row['nativeId'])
                # A concurrent native transaction can make this read unavailable.
                previous = marker if cursor is not None else None
            if seen != revision or (before and cursor and before[2:] != cursor[2:]):
                self.cli.activity_changed(row['surfaceDirKey'])
            seen = revision
            return cursor

        return probe, (db, wal)

    def record_snapshot(self, sid):
        """Bind cached history to the native cursor even when JSONL hasn't changed."""
        from bridge.features.workspace.workspace import Workspace
        row = self.store.resolve_session(sid)
        if row is None:
            raise ValueError('找不到 Antigravity 聊天')
        cursor = (row.get('stepCount'), row.get('updatedAt'), row.get('lastUserInputAt'),
                  row.get('lastUserInputStepIndex'), row.get('status'))
        workspace = Workspace(row['surfaceRoot'])
        logs = 'brain/' + row['nativeId'] + '/.system_generated/logs/'
        for relative in (logs+'transcript.jsonl', logs+'transcript_full.jsonl', 'conversation_summaries.db'):
            try:
                info = workspace.info(relative)
                if info['kind'] == 'file':
                    return info['absolutePath'], cursor
            except (OSError, ValueError, PermissionError):
                continue
        return None, cursor

    @staticmethod
    def _build_media(body):
        """Convert data-URL resolvedImages into native SendUserCascadeMessage Media items."""
        media = []
        fallback_paths = []
        images = body.get('resolvedImages') or []
        if len(images) > MAX_FILES:
            raise ValueError('每条消息最多添加 10 个不同附件')
        total = 0
        for idx, row in enumerate(images):
            if not isinstance(row, dict):
                continue
            url = row.get('url')
            if isinstance(url, str):
                match = _DATA_IMAGE_URL_RE.match(url.strip())
                if not match:
                    raise ValueError('图片附件格式无效，请重新上传')
                mime = match.group(1).lower()
                raw_b64 = re.sub(r'\s+', '', match.group(2))
                if len(raw_b64) > 4 * ((MAX_FILE + 2) // 3):
                    raise ValueError('每个附件需为 1 字节至 20 MB')
                try:
                    decoded = base64.b64decode(raw_b64, validate=True)
                except ValueError as exc:
                    raise ValueError('图片附件编码无效，请重新上传') from exc
                if not decoded:
                    raise ValueError('图片附件内容为空，请重新上传')
                if len(decoded) > MAX_FILE:
                    raise ValueError('每个附件需为 1 字节至 20 MB')
                total += len(decoded)
                if total > MAX_TOTAL:
                    raise ValueError('每条消息的附件总计不能超过 100 MB')
                if image_type(decoded) != mime:
                    raise ValueError('图片附件类型与内容不匹配，请重新上传')
                name = str(row.get('name') or f'image-{idx + 1}.png').strip() or f'image-{idx + 1}.png'
                media.append({
                    'mime_type': mime,
                    'inline_data': base64.b64encode(decoded).decode('ascii'),
                    'description': name,
                    'display_name': name,
                })
            elif isinstance(row.get('path'), str) and row['path'].strip():
                fallback_paths.append(row)
        return media, fallback_paths

    @staticmethod
    def _build_scope_items(body):
        """Convert existing workspace resolvedReferences into native PathScopeItem entries."""
        scope_items = []
        fallback_refs = []
        for row in body.get('resolvedReferences') or []:
            if not isinstance(row, dict) or not isinstance(row.get('path'), str) or not row['path'].strip():
                continue
            candidate = Path(row['path'])
            if (candidate.is_absolute() and candidate.resolve() == candidate
                    and (candidate.is_file() or candidate.is_dir())):
                kind = 'directory' if candidate.is_dir() else 'file'
                if row.get('kind') not in (None, kind):
                    raise ValueError('项目引用类型已变化，请重新选择')
                scope_items.append({'item': {kind: {'absolute_uri': candidate.resolve().as_uri()}}})
            else:
                raise ValueError('项目引用已失效或目录已变化，请重新选择')
        return scope_items, fallback_refs

    @staticmethod
    def _prompt(body, *, exclude_scoped_references=False):
        text = str(body.get('text') or body.get('firstMessage') or '').strip()
        if _parse_slash_prefix(text)[0] in _LOCAL_REVIEW_COMMANDS:
            raise ValueError('此指令当前不可用，请使用菜单中的可用选项。')
        files = []
        if exclude_scoped_references:
            _, fallback_refs = Antigravity._build_scope_items(body)
            files.extend(fallback_refs)
        else:
            files.extend(row for row in (body.get('resolvedReferences') or []) if isinstance(row, dict) and isinstance(row.get('path'), str))
        for row in body.get('resolvedImages') or []:
            if isinstance(row, dict) and not isinstance(row.get('url'), str) and isinstance(row.get('path'), str):
                files.append(row)
        files.extend(row for row in (body.get('resolvedFiles') or []) if isinstance(row, dict) and isinstance(row.get('path'), str))
        return file_mentions(text, files) if files else text

    def _account(self, surface='app', refresh=False):
        payload = self.cli.catalog_models(surface=surface, refresh=refresh)
        user = payload['userStatus']
        has_effort = any(isinstance(row, dict) and bool(row.get('efforts')) for row in payload.get('models', []))
        out = {'account': {'provider': 'antigravity', 'name': user.get('name') or 'Antigravity',
                           'email': user.get('email') or '', 'tier': (user.get('userTier') or {}).get('name') or ''},
               'models': payload['models'], 'notice': payload['notice'],
               'capabilities': {'models': True, 'effort': has_effort, 'manualModels': True, 'manualEffort': False}}
        if payload.get('usageSummary'):
            out['usageSummary'] = payload['usageSummary']
        return out

    def _update_session_settings(self, key, *, model=_UNSET, effort=_UNSET, work_mode=_UNSET):
        with self._lock:
            next_settings = dict(self._settings)
            entry = dict(next_settings.get(key) or {})
            if model is not _UNSET:
                entry['model'] = model
            if effort is not _UNSET:
                if effort:
                    entry['effort'] = effort
                else:
                    entry.pop('effort', None)
            if work_mode is not _UNSET:
                if work_mode and work_mode != 'default':
                    entry['workMode'] = work_mode
                else:
                    entry.pop('workMode', None)
            if entry:
                next_settings[key] = entry
            else:
                next_settings.pop(key, None)
            self.directory.mkdir(parents=True, exist_ok=True, mode=0o700)
            temp = self.settings_file.with_suffix('.tmp')
            try:
                temp.write_text(json.dumps(next_settings), encoding='utf-8')
                temp.chmod(0o600)
                temp.replace(self.settings_file)
            except OSError:
                try:
                    temp.unlink()
                except OSError:
                    pass
                raise
            self._settings = next_settings

    def _commands_by_name(self, *, surface, cid=None, model=None, effort=None, cwd=None):
        rows = self.cli.slash_commands(
            surface=surface, conversation_id=cid, model=model or None, effort=effort or None, cwd=cwd,
        )
        return {row['name']: row for row in rows if isinstance(row, dict) and row.get('name')}

    def _slash_catalog(self, *, surface, cid, model, effort, cwd):
        try:
            commands = self.cli.slash_commands(
                surface=surface, conversation_id=cid, model=model or None, effort=effort or None, cwd=cwd,
            )
        except (OSError, ValueError, BridgeUnavailable):
            return {'commands': [], 'skills': [], 'pluginError': '暂时无法读取 Antigravity 原生指令与 Skill 列表'}
        skills = [
            {'id': cmd['name'], 'name': cmd['title'], 'description': cmd['description'], 'selectable': True}
            for cmd in commands if cmd.get('category') == 'skill'
        ]
        public_commands = [
            {'id': cmd['name'], 'name': cmd['title'], 'description': cmd['description'], 'category': cmd['category']}
            for cmd in commands
        ]
        return {'commands': public_commands, 'skills': skills}

    @staticmethod
    def _validate_plugins_arg(raw):
        if raw is None:
            return []
        if not isinstance(raw, list) or any(not isinstance(item, str) or not item.strip() for item in raw):
            raise ValueError('所选 Skill 参数无效')
        unique = list(dict.fromkeys(item.strip() for item in raw))
        if len(unique) > 8:
            raise ValueError('最多选择 8 个 Skill')
        return unique

    def _build_message_items(self, prompt, *, plugins, default_command=None, scope_items=None,
                             surface, cid=None, model=None, effort=None, cwd=None, expected_command=None):
        cmd_name, remainder = _parse_slash_prefix(prompt)
        if expected_command is not None and (not cmd_name or not isinstance(expected_command, dict)
                                              or expected_command.get('id') != cmd_name):
            raise BridgeUnavailable('原生指令已变化，请重新选择')
        extra_scope = list(scope_items or [])
        if not cmd_name and not plugins and not default_command and not extra_scope:
            return None
        items = []
        leading_cmd = None
        if cmd_name or plugins or default_command:
            commands_by_name = self._commands_by_name(surface=surface, cid=cid, model=model, effort=effort, cwd=cwd)
            offered_skills = {name: row for name, row in commands_by_name.items() if row.get('category') == 'skill'}
            for skill_id in plugins:
                if skill_id not in offered_skills:
                    raise ValueError('技能已不可用，请刷新后选择')
            leading_cmd = commands_by_name.get(cmd_name) if cmd_name else None
            if expected_command is not None and (not leading_cmd or leading_cmd.get('category') != expected_command.get('category')):
                raise BridgeUnavailable('原生指令已变化，请重新选择')
            if cmd_name and leading_cmd is None and cmd_name in _KNOWN_NATIVE_SYSTEM_COMMANDS:
                raise BridgeUnavailable(f'当前 Antigravity 原生环境暂未提供 /{cmd_name} 指令')
            seen_commands = set()
            if leading_cmd is not None:
                items.append({'item': {'slashCommand': {'info': dict(leading_cmd['info'])}}})
                seen_commands.add(leading_cmd['name'])
            elif default_command:
                mode_cmd = commands_by_name.get(default_command)
                if not mode_cmd:
                    raise BridgeUnavailable(f'当前 Antigravity 原生环境暂未提供 /{default_command} 模式')
                items.append({'item': {'slashCommand': {'info': dict(mode_cmd['info'])}}})
                seen_commands.add(mode_cmd['name'])
            for skill_id in plugins:
                if skill_id not in seen_commands:
                    items.append({'item': {'slashCommand': {'info': dict(offered_skills[skill_id]['info'])}}})
                    seen_commands.add(skill_id)
        items.extend(extra_scope)
        if not items:
            return None
        if leading_cmd is not None:
            if remainder:
                items.append({'text': remainder})
        elif prompt:
            text_chunk = ' ' + prompt if not prompt.startswith((' ', '\n', '\t')) else prompt
            items.append({'text': text_chunk})
        return items

    def _is_native_busy(self, surface_root, cid):
        """Classify only failures of the read before any native write."""
        try:
            return self.store.is_native_busy(surface_root, cid)
        except sqlite3.DatabaseError as exc:
            if sqlite_read_error_code(exc) in (5, 6):
                raise ResumePreflightBlocked('Antigravity 原生状态暂时不可读，请稍后再试') from None
            raise ResumePreflightBlocked('无法读取 Antigravity 原生状态，请在电脑端检查会话数据库') from None
        except ValueError as exc:
            raise ResumePreflightBlocked(str(exc)) from exc

    def _ensure_native_idle(self, row, key, cid, surface, *, waiting_msg, busy_msg, expected_identity=None):
        if not self._available(surface):
            raise ResumePreflightBlocked('原客户端服务未连接，请先打开 Antigravity 应用')
        native_busy = self._is_native_busy(row['surfaceRoot'], cid)
        try:
            waiting_by_cid, active_cids = self._waiting_state(
                surface, live=True, fresh=True,
                **({'expected_identity': expected_identity} if expected_identity is not None else {}),
            )
        except (OSError, ValueError, BridgeUnavailable) as exc:
            raise ResumePreflightBlocked(str(exc)) from exc
        if waiting_by_cid.get(cid) or (self.hooks and self.hooks.has_pending_approvals(key)):
            raise ResumePreflightBlocked(waiting_msg)
        if native_busy or cid in active_cids:
            raise ResumePreflightBlocked(busy_msg)

    def _reject_busy_structured_follow_up(self, prompt, body, *, surface, cid, model, effort, cwd, work_mode):
        try:
            plugins = self._validate_plugins_arg(body.get('plugins'))
        except ValueError as exc:
            raise ResumePreflightBlocked(str(exc)) from exc
        if plugins or body.get('nativeCommand') is not None:
            raise ResumePreflightBlocked(_BUSY_STRUCTURED_ERROR)
        if body.get('workMode') in ('plan', 'goal') or work_mode == 'plan':
            raise ResumePreflightBlocked(_BUSY_STRUCTURED_ERROR)
        cmd_name, _ = _parse_slash_prefix(prompt)
        if not cmd_name:
            return
        try:
            known_names = set(self._commands_by_name(surface=surface, cid=cid, model=model, effort=effort, cwd=cwd))
        except (OSError, ValueError, BridgeUnavailable, AttributeError):
            # A failed catalog cannot prove this is plain text rather than a workflow.
            raise ResumePreflightBlocked(_BUSY_STRUCTURED_ERROR) from None
        if cmd_name in (known_names | _KNOWN_NATIVE_SYSTEM_COMMANDS):
            raise ResumePreflightBlocked(_BUSY_STRUCTURED_ERROR)

    @staticmethod
    def _validate_title(raw):
        if not isinstance(raw, str) or not 1 <= len(raw.strip()) <= 120 or re.search(r'[\x00-\x1f\x7f]', raw):
            raise ValueError('标题为 1–120 字，不能包含控制字符')
        return raw.strip()

    def _send_prompt_or_items(self, cid, prompt, *, model, surface, effort=None, items=None,
                              media=None, turn_generation=None, before_send=None, expected_identity=None):
        selection = {'effort': effort} if effort else {}
        if media:
            selection['media'] = media
        if turn_generation is not None:
            selection['turn_generation'] = turn_generation
        if before_send is not None:
            selection['before_send'] = before_send
        if expected_identity is not None:
            selection['expected_identity'] = expected_identity
        if items is not None:
            return self.cli.send_user_message(cid, prompt, model=model, surface=surface, items=items, **selection)
        return self.cli.send_user_message(cid, prompt, model=model, surface=surface, **selection)

    def _create_side_chat(self, row, text):
        if (not isinstance(text, str) or not 1 <= len(text.strip()) <= 100000
                or row['surfaceDirKey'] != 'app' or not row.get('runtimeKnown')):
            raise ResumePreflightBlocked('请在原生主会话中输入侧边问题')
        try:
            identity = self.cli.source_identity('app')
            with self._lock:
                settings = dict(self._settings.get(row['id']) or {})
            model = settings.get('model') or self.cli.default_planner_model('app')
            effort = settings.get('effort') or None
        except (OSError, ValueError, BridgeUnavailable) as exc:
            raise ResumePreflightBlocked(str(exc)) from exc
        child = side_chats.start(self.cli, row, identity)
        key = gateway_id('app', child)
        result = {'status': 'accepted', 'sessionId': key, 'id': key, 'host': 'local'}
        try:
            self._send_prompt_or_items(child, text.strip(), model=model, effort=effort, surface='app',
                                       items=[{'text': text.strip()}], expected_identity=identity)
        except (OSError, ValueError, BridgeUnavailable):
            # The question may have arrived. Preserve the new ID in the receipt.
            return {**result, 'status': 'unknown', 'message': '侧边聊天已创建，请核对问题是否送达'}
        if settings.get('model'):
            try:
                self._update_session_settings(key, model=model, effort=effort or _UNSET)
            except OSError:
                result['notice'] = '请在侧边聊天中重新确认模型设置'
        return result

    def _undo(self, action, row, body):
        key, cid, surface = row['id'], row['nativeId'], row['surfaceDirKey']
        index, conversation_only = body.get('stepIndex'), body.get('conversationOnly', True)
        if type(index) is not int or index < 0 or not isinstance(conversation_only, bool):
            raise ResumePreflightBlocked('撤回参数无效')
        try:
            identity = self.cli.source_identity(surface)
            self._ensure_native_idle(row, key, cid, surface,
                waiting_msg='原会话等待确认，请先回应后再撤回',
                busy_msg='原会话正在运行，请先停止后再撤回', expected_identity=identity)
            if self.hooks and self.hooks.get_queued_items(key):
                raise ValueError('请先处理待发消息再撤回')
            live_count = self.cli.step_count_for(cid, surface=surface)
            count = live_count if type(live_count) is int else row.get('stepCount')
            steps = self.store.revert_steps(row['surfaceRoot'], cid, index,
                                            boundary=self.store.input_boundary(row, live_count))
            if revert_message_id(steps[0]) != body.get('messageId'):
                raise ValueError('原消息已变化或不属于该会话，请刷新后重新选择')
            if count and count <= index + 1:
                raise ValueError('这条消息之后已没有可撤销的内容。')
            if action == 'revert-preview' or 'revision' in body:
                version = review.revision(steps, count, row.get('updatedAt'), identity)
                if action == 'revert-preview':
                    try:
                        raw = self.cli.review_steps(cid, index, count, surface=surface, expected_identity=identity)
                    except (OSError, ValueError, BridgeUnavailable):
                        raw = []
                    return review.preview(steps, raw, count, version)
                if version != body['revision']:
                    raise ValueError('对话已变化，请重新查看撤销范围。')
        except (OSError, ValueError, sqlite3.DatabaseError, BridgeUnavailable) as exc:
            raise ResumePreflightBlocked(str(exc)) from exc
        result = self.cli.revert_to_step(cid, index, conversation_only=conversation_only,
                                         surface=surface, expected_identity=identity)
        meta = result.get('metadata') if isinstance(result, dict) else None
        uris = meta.get('revertedUris') if isinstance(meta, dict) else None
        reverted = list(dict.fromkeys(u for u in uris if isinstance(u, str) and u)) if isinstance(uris, list) else []
        # Only read back after the write. A timeout must never replay the command.
        try:
            tail = self.cli.review_steps(cid, index, index + 1, surface=surface, expected_identity=identity)
            verified = bool(tail and review.preview(steps, tail, index + 1, '')['complete'])
        except (OSError, ValueError, BridgeUnavailable):
            verified = False
        return {'status': 'accepted', 'stepIndex': index, 'revertedUris': reverted, 'verified': verified}

    def _stop_task(self, cid, surface, body):
        task_id = str(body.get('taskId') or '').strip()
        bg_match = re.fullmatch(r'bg:(\d+)', task_id)
        if not bg_match and (not re.fullmatch(r'[0-9a-fA-F-]{36}', task_id) or task_id == cid):
            raise ResumePreflightBlocked('后台任务标识无效')
        try:
            expected_identity = self.cli.source_identity(surface)
            if bg_match:
                live_bg = self.cli.list_background_tasks(cid, surface=surface, expected_identity=expected_identity)
                if not any(task.get('id') == task_id and task.get('cancellable') is True for task in live_bg):
                    raise ResumePreflightBlocked('找不到该运行中的后台任务或任务已结束')
            else:
                children = self.cli.running_child_cids(cid, surface=surface, expected_identity=expected_identity)
                if task_id not in children:
                    raise ResumePreflightBlocked('该子任务已结束或无法核验其属于当前会话')
        except (OSError, ValueError, BridgeUnavailable) as exc:
            raise ResumePreflightBlocked(str(exc)) from exc
        if bg_match:
            self.cli.stop_background_step(cid, int(bg_match.group(1)), surface=surface,
                                          expected_identity=expected_identity)
        else:
            child_key = gateway_id(surface, task_id)
            before_stop = (lambda: self.hooks.request_stop(child_key)) if self.hooks else None
            self.cli.stop_child_cascade(task_id, surface=surface, before_stop=before_stop,
                                        expected_identity=expected_identity)
        return {'status': 'accepted'}

    def call(self, action, sid=None, body=None):
        with self._request_scope() as scope:
            if action == 'detail' and isinstance(self.cli, AntigravityCli):
                with self.cli.detail_scope():
                    return self._call_in_scope(action, sid=sid, body=body, scope=scope)
            return self._call_in_scope(action, sid=sid, body=body, scope=scope)

    def _call_in_scope(self, action, *, sid=None, body=None, scope):
        body = body or {}
        turn_generation = self.cli.turn_generation() if action in ('send', 'goal', 'compact') else None
        if action == 'status':
            return self.status()
        if action in ('list', 'lifecycle'):
            rows = self.store.list_sessions()
            live = {surface: self._available(surface) for surface in {row['surfaceDirKey'] for row in rows}}
            waiting = {surface: self._waiting_state(surface, live=live[surface]) for surface in live}
            return {'connected': True, 'complete': True,
                    'sessions': [self._session(row, live=live[row['surfaceDirKey']], waiting_state=waiting[row['surfaceDirKey']]) for row in rows]}
        if action == 'projects':
            return {'projects': self.store.discover_projects(), 'createRequiresMessage': True, 'createModels': True}
        if action == 'account':
            if body.get('surface'):
                surface = body['surface']
                if surface not in SURFACE_LABELS:
                    raise ValueError('Antigravity 来源无效')
                if self._available(surface):
                    return self._account(surface, body.get('refresh') is True)
                return {'models': [], 'notice': '电脑原生服务尚未连接', 'capabilities': {'models': False, 'effort': False}}
            groups, errors = [], []
            for surface, label in SURFACE_LABELS.items():
                if not self._available(surface):
                    continue
                try:
                    value = self._account(surface, body.get('refresh') is True)
                except (OSError, ValueError, BridgeUnavailable):
                    value = {'models': [], 'notice': '原客户端模型暂不可用'}
                    errors.append(label+'：'+value['notice'])
                groups.append({'surface': surface, 'label': label, **value})
            return {'groups': groups, 'models': [], 'modelError': '；'.join(errors),
                    'notice': '' if groups else '电脑原生服务尚未连接',
                    'capabilities': {'models': bool(groups), 'effort': False}}
        if action == 'create':
            try:
                prompt = self._prompt(body)
                project = body.get('directoryProject') or next((p for p in self.store.discover_projects()
                                                               if p['key'] == body.get('projectKey')), None)
                if not prompt or not project:
                    raise ResumePreflightBlocked('请选择 Antigravity 项目并输入首条消息')
                surface = project.get('surface') or 'app'
                cwd = project.get('cwd')
                model = body.get('model')
                effort = body.get('effort')
                if body.get('manualEffort') is True:
                    raise ResumePreflightBlocked('Antigravity 暂不支持手动填写思考强度')
                raw_title = body.get('title')
                cleaned_title = self._validate_title(raw_title) if isinstance(raw_title, str) and raw_title.strip() else (
                    self._validate_title(raw_title) if raw_title not in (None, '') else '')
                plugins = self._validate_plugins_arg(body.get('plugins'))
                # Resolve once for command discovery, creation and the first turn.
                send_model = model if model or effort else self.cli.default_planner_model(surface)
                items = self._build_message_items(
                    prompt, plugins=plugins, default_command=None,
                    surface=surface, cid=None, model=send_model, effort=effort, cwd=cwd,
                )
            except (ValueError, BridgeUnavailable) as exc:
                raise ResumePreflightBlocked(str(exc)) from exc
            cid, expected_identity = self.cli.start_cascade(
                surface=surface, model=send_model, effort=effort, cwd=cwd,
            )
            title_unconfirmed = False
            if cleaned_title:
                try:
                    self.cli.update_annotations(cid, title=cleaned_title, surface=surface,
                                                expected_identity=expected_identity)
                except (OSError, ValueError, BridgeUnavailable):
                    title_unconfirmed = True
            self._send_prompt_or_items(cid, prompt, model=send_model, effort=effort, surface=surface, items=items,
                                       expected_identity=expected_identity)
            key = gateway_id(surface, cid)
            if model:
                try:
                    _, canonical_model, canonical_effort, _ = self.cli.canonicalize_model_selection(
                        model, effort, surface=surface, require_effort=False,
                    )
                except (OSError, ValueError, BridgeUnavailable):
                    canonical_model, canonical_effort = model, (effort or '')
                if canonical_model:
                    self._update_session_settings(key, model=canonical_model, effort=canonical_effort)
            return {'status': 'accepted', 'id': key, 'sessionId': key, 'result': {'id': key, 'sessionId': key},
                    **({'titleStatus': 'unconfirmed', 'notice': '会话已创建，标题结果待核对；请在原客户端检查'}
                       if title_unconfirmed else {})}
        row = self.store.resolve_session(sid)
        if row is None:
            raise ValueError('找不到此 Antigravity 会话')
        key, cid, surface = row['id'], row['nativeId'], row['surfaceDirKey']
        if action in ('side-chat', 'create-side-chat'):
            if surface != 'app' or not self._available(surface):
                raise ResumePreflightBlocked('请先在电脑打开原会话所属的 Antigravity 应用')
            if action == 'side-chat':
                return side_chats.listing(self.cli, row)
            return self._create_side_chat(row, body.get('text'))
        # Stop does not need the model/catalog or activity reads held by a send.
        if action == 'stop':
            if self.hooks:
                self.cli.stop(cid, surface=surface, before_stop=lambda: self.hooks.request_stop(key))
            else:
                self.cli.stop(cid, surface=surface)
            return {'status': 'accepted'}
        if action == 'stop-task':
            return self._stop_task(cid, surface, body)
        if action == 'artifact':
            return artifacts.read_document(row, body.get('documentId'), body.get('version'))
        if action == 'rename':
            try:
                title = self._validate_title(body.get('title'))
            except ValueError as exc:
                raise ResumePreflightBlocked(str(exc)) from exc
            if not self._available(surface):
                raise ResumePreflightBlocked('当前会话尚不能原生改名，请先打开原 Antigravity 应用')
            self.cli.update_annotations(cid, title=title, surface=surface)
            fresh_ann = self.cli.annotations_for(cid, surface=surface, fresh=True)
            confirmed_title = fresh_ann.get('title')
            if not confirmed_title:
                confirmed_title = read_annotation_pbtxt(row['surfaceRoot'], cid).get('title')
            if confirmed_title != title:
                raise BridgeUnavailable('改名结果待核对，请检查原客户端；不会重复提交')
            return {'status': 'confirmed', 'result': {'id': key, 'title': title}}
        if action in ('archive-state', 'archive'):
            live = self._available(surface)
            if action == 'archive-state':
                waiting_state = self._waiting_state(surface, live=live, fresh=True) if live else ({}, set())
                session = self._session(row, live=live, waiting_state=waiting_state, queued_count=0)
                native_known = True
                if live:
                    try:
                        if self.store.is_native_busy(row['surfaceRoot'], cid):
                            session['status'] = 'active'
                    except (ValueError, sqlite3.DatabaseError):
                        native_known = False
                has_approvals = bool(self.hooks and self.hooks.has_pending_approvals(key))
                queued_items = [] if (has_approvals or not self.hooks) else self.hooks.get_queued_items(key)
                if not has_approvals:
                    session['queuedCount'] = len(queued_items)
                pending_hooks = has_approvals or bool(queued_items)
                archive_safe = bool(live and native_known and session.get('runtimeKnown') is True
                                    and session['status'] == 'idle' and not session['requests'] and not pending_hooks)
                return {**session, 'archiveSafe': archive_safe, '_archiveFlags': {key: bool(session['archived'])}}
            archived = body.get('archived')
            if type(archived) is not bool:
                raise ArchiveNotSent('聊天归档设置无效')
            if not live:
                raise ArchiveNotSent('原客户端服务未连接，请先打开 Antigravity 应用')
            waiting_state = self._waiting_state(surface, live=True, fresh=True)
            session = self._session(row, live=True, waiting_state=waiting_state, queued_count=0)
            try:
                native_busy = self.store.is_native_busy(row['surfaceRoot'], cid)
            except (ValueError, sqlite3.DatabaseError) as exc:
                if not (body.get('disconnect') is True and archived is True):
                    msg = str(exc) if isinstance(exc, ValueError) else (
                        'Antigravity 原生状态暂时不可读，请稍后再试'
                        if sqlite_read_error_code(exc) in (5, 6)
                        else '无法读取 Antigravity 原生状态，请在电脑端检查会话数据库'
                    )
                    raise ArchiveNotSent(msg) from exc
                native_busy = True
            has_approvals = bool(self.hooks and self.hooks.has_pending_approvals(key))
            queued_items = [] if (has_approvals or not self.hooks) else self.hooks.get_queued_items(key)
            if not has_approvals:
                session['queuedCount'] = len(queued_items)
            pending_hooks = has_approvals or bool(queued_items)
            if body.get('disconnect') is True and archived is True:
                if session['status'] == 'active' or native_busy or session['requests'] or pending_hooks:
                    if self.hooks:
                        self.cli.stop(cid, surface=surface, before_stop=lambda: self.hooks.request_stop(key))
                    else:
                        self.cli.stop(cid, surface=surface)
                    scope['live'].pop(surface, None)
                # A successful cancellation RPC is not evidence that every task
                # or pending interaction has finished. Re-read before archiving.
                try:
                    fresh_row = self.store.resolve_session(key)
                    if fresh_row is None or fresh_row.get('runtimeKnown') is not True:
                        raise ValueError('聊天运行状态尚未确认')
                    native_busy = self.store.is_native_busy(fresh_row['surfaceRoot'], cid)
                    waiting_state = self._waiting_state(surface, live=True, fresh=True)
                    session = self._session(fresh_row, live=True, waiting_state=waiting_state, queued_count=0)
                    has_approvals = bool(self.hooks and self.hooks.has_pending_approvals(key))
                    queued_items = [] if (has_approvals or not self.hooks) else self.hooks.get_queued_items(key)
                    if not has_approvals:
                        session['queuedCount'] = len(queued_items)
                    pending_hooks = has_approvals or bool(queued_items)
                except (OSError, ValueError, sqlite3.DatabaseError, BridgeUnavailable) as exc:
                    raise ArchiveNotSent('停止后的聊天状态尚未确认，请在原客户端处理后重试') from exc
                if session['status'] != 'idle' or native_busy or session['requests'] or pending_hooks:
                    raise ArchiveNotSent('聊天仍有运行、排队或审批，请在原客户端处理后重试')
            elif session['status'] != 'idle' or native_busy or session['requests'] or pending_hooks:
                raise ArchiveNotSent('聊天有运行、排队、审批或未知状态，请先在原客户端处理')
            self.cli.update_annotations(cid, archived=archived, surface=surface)
            return {'status': 'accepted'}
        begin_turn = (lambda: self.hooks.begin_user_turn(key)) if self.hooks else None
        session = (
            self._session(
                row,
                live=self._available(surface),
                waiting_state=None if action == 'detail' else ({}, set()),
                queued_count=0,
            )
            if action in ('detail', 'catalog', 'access', 'work-mode', 'goal', 'compact', 'send')
            else None
        )
        if action == 'detail':
            background = body.get('background') is True
            history_before = bool(body.get('historyBefore'))
            notice = '原生服务未连接，可继续阅读历史和编辑草稿；发送及模型设置暂不可用。' if session['readOnly'] else ''
            if surface == 'app' and not session['readOnly'] and isinstance(self.cli, AntigravityCli):
                if row.get('runtimeKnown') is False:
                    child = side_chats.binding(self.cli, self.store, row)
                    if child:
                        row = child
                        session.update({k: child[k] for k in ('cwd', 'projectId', 'projectName', 'title',
                                                              'stepCount', 'sideChatParent')})
                        session['capabilities'].update(sideChat=False, fork=False, revert=False, revertPreview=False,
                                                       archive=False, rename=False, goal=False, compact=False,
                                                       compactSupported=False, queue=False, steer=False)
                    else:
                        # A transcript directory alone cannot prove who owns this conversation.
                        session.update(readOnly=True, connectionState='detached',
                                       capabilities={k: False for k in session['capabilities']})
                        notice = side_chats.UNVERIFIED
                elif not background and not history_before:
                    session['capabilities']['sideChat'] = side_chats.can_create(self.cli, row)
            # UI detail retains its write-preflight identity; notification and
            # history pagination scans never authorize a write.
            draft_account_identity = '' if (background or history_before) else self.account_scope()
            if not background and not history_before and not session['readOnly'] and session.get('model') and (
                    not session.get('modelDisplayName') or session['modelDisplayName'] == session['model']):
                try:
                    proj_model, proj_effort, display_name = self.cli.resolve_model_display(
                        surface, session['model'], session.get('effort') or '', refresh_if_unknown=True,
                    )
                    session['model'] = proj_model
                    session['effort'] = proj_effort
                    if display_name:
                        session['modelDisplayName'] = display_name
                except (OSError, ValueError, BridgeUnavailable):
                    pass
            raw_ls_steps = self.cli.step_count_for(cid, surface=surface) if not session['readOnly'] else None
            boundary = self.store.input_boundary(row, raw_ls_steps) if session['status'] == 'idle' else None
            page = self.store.read_transcript_page(row['surfaceRoot'], cid, limit=body.get('historyLimit') or 40,
                                                   before=body.get('historyBefore'), session_active=session['status'] == 'active',
                                                   reuse_compact=True, boundary=boundary)
            if not session['readOnly'] and not body.get('historyBefore'):
                expected_steps = max(
                    row.get('stepCount') if isinstance(row.get('stepCount'), int) else 0,
                    raw_ls_steps if isinstance(raw_ls_steps, int) else 0,
                )
                last_idx = page.get('_lastStepIndex')
                if last_idx is None:
                    last_idx = -1
                known_fn = getattr(self.cli, 'trajectory_known', None)
                known_in_ls = known_fn(cid, surface=surface) if callable(known_fn) else None
                updated_at = row.get('updatedAt') or 0
                recently_updated = isinstance(updated_at, (int, float)) and (time.time() - updated_at) < 15.0
                if (isinstance(last_idx, int) and expected_steps > last_idx + 1
                        and (expected_steps - (last_idx + 1)) <= 32
                        and not (last_idx == -1 and known_in_ls is False and session['status'] != 'active'
                                 and not recently_updated)):
                    try:
                        tail_errors = self.cli.tail_error_steps(
                            cid, last_idx + 1, surface=surface, expected_step_count=expected_steps,
                        )
                    except (OSError, ValueError, BridgeUnavailable):
                        tail_errors = []
                    if tail_errors:
                        page = self.store.read_transcript_page(
                            row['surfaceRoot'], cid,
                            limit=body.get('historyLimit') or 40,
                            before=body.get('historyBefore'),
                            session_active=session['status'] == 'active',
                            extra_tail_steps=tail_errors,
                            reuse_compact=True, boundary=boundary,
                        )
            changes = {}
            # A clicked patch may outlive the projection that supplied its row.
            # Only this explicit read can revalidate receipts on a background slice.
            if (not session['readOnly'] and session['status'] == 'idle'
                    and (body.get('fileReview') is True or not (history_before or background))):
                candidates = [item for turn in page['turns'] for item in turn.get('_editCandidates', ())]
                if candidates:
                    try:
                        changes = self.cli.recorded_edits(cid, candidates, expected_steps, surface=surface)
                    except (OSError, ValueError, BridgeUnavailable):
                        pass
            review.apply_changes(page, changes)
            if not background and not history_before:
                docs = artifacts.documents(row, page['messages'])
                if docs:
                    session['artifacts'] = docs
                    session['capabilities']['artifacts'] = True
            if not background and not history_before and not session.get('model'):
                recorded_models = page.get('_recordedModels') or []
                resolver = getattr(self.cli, 'resolve_recorded_model', None)
                if recorded_models and callable(resolver):
                    try:
                        rec_model, rec_effort, rec_display = resolver(
                            surface, recorded_models, refresh_if_unknown=not session['readOnly'],
                        )
                        if rec_model:
                            session['model'] = rec_model
                            session['effort'] = rec_effort
                            if rec_display:
                                session['modelDisplayName'] = rec_display
                    except (OSError, ValueError, BridgeUnavailable):
                        pass
            if page.get('contextUsage'):
                session['contextUsage'] = dict(page['contextUsage'])
            if session['status'] == 'active' and not body.get('historyBefore') and isinstance(page.get('liveProgress'), dict):
                session['liveProgress'] = dict(page['liveProgress'])
            if not background and not session['readOnly'] and not body.get('historyBefore'):
                has_transcript_usage = (
                    isinstance(session.get('contextUsage'), dict)
                    and session['contextUsage'].get('usedTokens') is not None
                )
                try:
                    ctx_meta = self.cli.context_window_metadata(
                        cid,
                        surface=surface,
                        step_count=row.get('stepCount'),
                        has_transcript_usage=has_transcript_usage,
                        model_hint=session.get('model') or '',
                    )
                except (OSError, ValueError, BridgeUnavailable):
                    ctx_meta = None
                if surface == 'app':
                    annotation = self.cli.annotations_for(cid, surface=surface)
                    local = permissions.presentation(annotation.get('localPermissionMode', 'native-inherit'),
                                                     (ctx_meta or {}).get('localPermissions', {}))
                    session.update(permissionMode=local['mode'], permissionLabel=local['label'])
                if isinstance(ctx_meta, dict) and ctx_meta.get('contextWindow'):
                    if isinstance(session.get('contextUsage'), dict):
                        session['contextUsage']['contextWindow'] = ctx_meta['contextWindow']
                    elif ctx_meta.get('estimatedTokensUsed') is not None:
                        session['contextUsage'] = {
                            'usedTokens': ctx_meta['estimatedTokensUsed'],
                            'contextWindow': ctx_meta['contextWindow'],
                            'measurement': 'session',
                            'estimated': True,
                        }
                session.update(self.cli.current_model_quota(surface, session.get('model'), session.get('modelDisplayName')))
            if not history_before:
                self._turn_clock(row, page, live=not background and not session['readOnly'])
            self._reply_models(page, surface)
            queued = [] if history_before else (self.hooks.get_queued_items(key) if self.hooks else [])
            session['queuedCount'] = len(queued)
            surface_scope = '' if (background or history_before) else (scope.get('surface_scopes') or {}).get(surface, '')
            return {'connected': True, 'session': session, **{k: page[k] for k in ('messages', 'turns', 'history')},
                    'readOnly': session['readOnly'],
                    'notice': notice,
                    'requests': session['requests'], 'queued': queued, 'capabilities': session['capabilities'],
                    'submissions': queued, 'draftAccountIdentity': draft_account_identity,
                    **({'_surfaceAccountScope': surface_scope} if surface_scope else {})}
        if action == 'catalog':
            section = str(body.get('section') or 'all')
            refresh = body.get('refresh') is True

            def resolve_catalog_current():
                cur_model, cur_effort = session['model'], session['effort']
                if cur_model:
                    return cur_model, cur_effort
                recorded_reader = getattr(self.store, 'read_recorded_models', None)
                resolver = getattr(self.cli, 'resolve_recorded_model', None)
                if callable(recorded_reader) and callable(resolver):
                    try:
                        recorded = recorded_reader(row['surfaceRoot'], cid)
                        if recorded:
                            rec_model, rec_effort, _ = resolver(surface, recorded, refresh_if_unknown=False)
                            if rec_model:
                                return rec_model, rec_effort
                    except (OSError, ValueError, BridgeUnavailable):
                        pass
                return cur_model, cur_effort

            if section == 'models':
                account_data = self._account(surface, refresh)
                cur_model, cur_effort = resolve_catalog_current()
                merged_caps = {
                    **session['capabilities'],
                    'effort': bool(account_data.get('capabilities', {}).get('effort')),
                }
                return {**account_data, 'currentModel': cur_model, 'currentEffort': cur_effort,
                        'capabilities': merged_caps, 'skills': []}
            if section == 'commands':
                slash_data = self._slash_catalog(
                    surface=surface, cid=cid, model=session['model'] or None, effort=session['effort'] or None, cwd=row.get('cwd'),
                )
                cur_model, cur_effort = resolve_catalog_current()
                return {'currentModel': cur_model, 'currentEffort': cur_effort, 'capabilities': session['capabilities'], **slash_data}
            with ThreadPoolExecutor(max_workers=2) as pool:
                account_future = pool.submit(self._account, surface, refresh)
                slash_future = pool.submit(
                    self._slash_catalog,
                    surface=surface, cid=cid, model=session['model'] or None, effort=session['effort'] or None, cwd=row.get('cwd'),
                )
                account_data = account_future.result()
                slash_data = slash_future.result()
            cur_model, cur_effort = resolve_catalog_current()
            merged_caps = {
                **account_data.get('capabilities', {}),
                **session['capabilities'],
                'effort': bool(account_data.get('capabilities', {}).get('effort')),
            }
            return {**account_data, 'currentModel': cur_model, 'currentEffort': cur_effort, 'capabilities': merged_caps, **slash_data}
        if action == 'tasks':
            child_tasks = self.store.list_tasks(row['surfaceRoot'], cid, live=False)
            bg_tasks = []
            running = set()
            is_live = False
            if self._available(surface):
                try:
                    identity = self.cli.source_identity(surface)
                    bg_tasks = self.cli.list_background_tasks(cid, surface=surface, expected_identity=identity)
                    running = self.cli.running_child_cids(cid, surface=surface, expected_identity=identity)
                    if self.cli.source_identity(surface) != identity:
                        raise BridgeUnavailable('原生服务进程已变化')
                    is_live = True
                except (OSError, ValueError, BridgeUnavailable):
                    bg_tasks = []
                    running = set()
            if is_live:
                for bg in bg_tasks:
                    bg.setdefault('kind', 'background')
                    step_match = re.fullmatch(r'bg:(\d+)', str(bg.get('id') or ''))
                    bg['expandable'] = bool(
                        step_match and self.store.has_background_log(row['surfaceRoot'], cid, int(step_match.group(1)))
                    )
                known_ids = set()
                for task in child_tasks:
                    tid = task.get('id')
                    if tid == 'swarm:board':
                        continue
                    known_ids.add(tid)
                    if tid in running:
                        task.update(status='running', cancellable=True)
                    elif task.get('status') == 'running':
                        task.update(status='completed', cancellable=False)
                for live_cid in sorted(running):
                    if live_cid == cid or live_cid in known_ids:
                        continue
                    ann_title = self.cli.annotations_for(live_cid, surface=surface).get('title')
                    child_tasks.append({
                        'id': live_cid,
                        'kind': 'subagent',
                        'title': str(ann_title or f'子代理 {live_cid[:8]}').strip(),
                        'status': 'running',
                        'cancellable': True,
                        'expandable': self.store.has_subagent_transcript(row['surfaceRoot'], live_cid),
                    })
                any_child_running = any(t.get('status') == 'running' for t in child_tasks if t.get('id') != 'swarm:board')
                for task in child_tasks:
                    if task.get('id') == 'swarm:board':
                        task['status'] = 'running' if any_child_running else 'completed'
                        task['cancellable'] = False
                        task['expandable'] = True
            all_tasks = bg_tasks + child_tasks
            task_id = body.get('taskId') if body.get('taskId') is not None else body.get('id')
            if task_id is not None and str(task_id).strip() != '':
                return self.store.read_task_detail(
                    row['surfaceRoot'],
                    cid,
                    str(task_id),
                    live=is_live,
                    running_cids=running,
                    bg_tasks=bg_tasks,
                    tasks=all_tasks,
                )
            return {'tasks': all_tasks}
        if action == 'image':
            return self.store.read_image(row['surfaceRoot'], cid, body.get('source'))
        if action == 'resume':
            if not self._available(surface):
                raise BridgeUnavailable('请先在电脑打开原会话所属的 Antigravity 应用')
            return {'status': 'ready'}
        if action == 'access':
            if surface == 'app':
                if session['readOnly']:
                    raise ResumePreflightBlocked('请先在电脑打开原会话所属的 Antigravity 应用')
                return permissions.access(self.cli, cid, body)
            if 'mode' in body and not self.hooks:
                raise ValueError('请在电脑网关启用 Antigravity 接入')
            mode = self.hooks.set_permission_mode(key, body['mode']) if 'mode' in body else session['permissionMode']
            return {'status': 'accepted', 'mode': mode, 'options': PERMISSION_OPTIONS}
        if action == 'respond':
            request_id = body.get('requestId')
            if not isinstance(request_id, str) or not request_id.strip():
                raise ValueError('缺少请求 ID')
            if request_id.startswith('agy-wait:'):
                self.cli.respond_interaction(cid, request_id, body.get('decision'), answers=body.get('answers'), surface=surface)
                return {'status': 'accepted'}
            if not self.hooks:
                raise ValueError('审批连接不可用')
            self.hooks.resolve_approval(key, request_id, body.get('decision'))
            return {'status': 'accepted'}
        if action == 'settings':
            if body.get('manualEffort') is True:
                raise ResumePreflightBlocked('Antigravity 暂不支持手动填写思考强度')
            model = body.get('model')
            effort = body.get('effort')
            try:
                _, canonical_model, canonical_effort, _ = self.cli.canonicalize_model_selection(
                    model, effort, surface=surface, require_effort=True,
                )
            except (OSError, ValueError, BridgeUnavailable) as exc:
                raise ResumePreflightBlocked(str(exc)) from exc
            self._update_session_settings(key, model=canonical_model, effort=canonical_effort)
            return {'status': 'accepted', 'model': canonical_model, **({'effort': canonical_effort} if canonical_effort else {})}
        if action == 'work-mode':
            mode = body.get('mode')
            if mode not in ('default', 'plan'):
                raise ResumePreflightBlocked('Antigravity 工作模式无效')
            self._ensure_native_idle(
                row, key, cid, surface,
                waiting_msg='原会话正在等待交互确认，请先回应后再切换工作模式',
                busy_msg=_BUSY_STRUCTURED_ERROR,
            )
            if mode == 'plan':
                try:
                    commands = self._commands_by_name(
                        surface=surface, cid=cid, model=session['model'] or None, effort=session['effort'] or None, cwd=row.get('cwd'),
                    )
                    if 'plan' not in commands:
                        raise ResumePreflightBlocked('当前 Antigravity 原生环境暂未提供 /plan 模式')
                except (OSError, ValueError, BridgeUnavailable) as exc:
                    raise ResumePreflightBlocked(str(exc)) from exc
            self._update_session_settings(key, work_mode=mode)
            return {'status': 'accepted', 'mode': mode}
        if action == 'goal':
            if body.get('operation') != 'set':
                raise ResumePreflightBlocked('Antigravity 暂不支持此目标状态操作，请在原对话继续交互')
            objective = str(body.get('objective') or '').strip()
            if not objective:
                raise ResumePreflightBlocked('请输入目标内容')
            if len(objective) > 4000:
                raise ResumePreflightBlocked('目标不能超过 4000 字')
            self._ensure_native_idle(
                row, key, cid, surface,
                waiting_msg='原会话正在等待交互确认，请先回应后再设定目标',
                busy_msg='请等待 Antigravity 原生会话空闲后再设定目标',
            )
            try:
                send_model = session['model'] or self.cli.default_planner_model(surface)
                commands = self._commands_by_name(
                    surface=surface, cid=cid, model=send_model, effort=session['effort'] or None, cwd=row.get('cwd'),
                )
                goal_cmd = commands.get('goal')
                if not goal_cmd:
                    raise ResumePreflightBlocked('当前 Antigravity 原生环境暂未提供 /goal 指令')
            except (OSError, ValueError, BridgeUnavailable) as exc:
                raise ResumePreflightBlocked(str(exc)) from exc
            self._send_prompt_or_items(
                cid, f'/goal {objective}', model=send_model, effort=session['effort'] or None, surface=surface,
                turn_generation=turn_generation, before_send=begin_turn,
                items=[{'item': {'slashCommand': {'info': dict(goal_cmd['info'])}}}, {'text': ' ' + objective}],
            )
            return {'status': 'accepted', 'delivery': 'native', 'operation': 'set'}
        if action == 'compact':
            self._ensure_native_idle(
                row, key, cid, surface,
                waiting_msg='原会话正在等待交互确认，请先回应后再压缩上下文',
                busy_msg='请等待 Antigravity 原生会话空闲后再压缩上下文',
            )
            try:
                send_model = session['model'] or self.cli.default_planner_model(surface)
                commands = self._commands_by_name(
                    surface=surface, cid=cid, model=send_model, effort=session['effort'] or None, cwd=row.get('cwd'),
                )
                compact_cmd = commands.get('compact')
                if not compact_cmd:
                    raise ResumePreflightBlocked('当前 Antigravity 原生环境暂未提供 /compact 指令')
            except (OSError, ValueError, BridgeUnavailable) as exc:
                raise ResumePreflightBlocked(str(exc)) from exc
            self._send_prompt_or_items(
                cid, '/compact', model=send_model, effort=session['effort'] or None, surface=surface,
                turn_generation=turn_generation, before_send=begin_turn,
                items=[{'item': {'slashCommand': {'info': dict(compact_cmd['info'])}}}],
            )
            return {'status': 'accepted', 'delivery': 'native'}
        if action == 'fork':
            try:
                expected_identity = self.cli.source_identity(surface)
                self._ensure_native_idle(
                    row, key, cid, surface,
                    waiting_msg='原会话正在等待交互确认，请先回应后再创建分支',
                    busy_msg='请等待 Antigravity 原生会话空闲后再创建分支',
                    expected_identity=expected_identity,
                )
            except (ValueError, BridgeUnavailable) as exc:
                raise ResumePreflightBlocked(str(exc)) from exc
            anchor = str(body.get('messageId') or '').strip()
            if not re.fullmatch(r'\d+', anchor):
                raise ResumePreflightBlocked('请选择原会话中可分支的消息')
            step_index = int(anchor)
            valid_steps = self.store.valid_fork_steps(row['surfaceRoot'], cid, boundary=self.store.input_boundary(row))
            if step_index not in valid_steps:
                raise ResumePreflightBlocked('请选择原会话中可分支的消息')
            new_cid = self.cli.fork_conversation(cid, step_index, cwd=row.get('cwd'), surface=surface,
                                                 expected_identity=expected_identity)
            new_key = gateway_id(surface, new_cid)
            with self._lock:
                src_settings = dict(self._settings.get(key) or {})
            result = {'id': new_key}
            if src_settings:
                try:
                    self._update_session_settings(
                        new_key,
                        model=src_settings.get('model', _UNSET),
                        effort=src_settings.get('effort', _UNSET),
                        work_mode=src_settings.get('workMode', _UNSET),
                    )
                except OSError:
                    # The native fork already succeeded. Retain its receipt so
                    # a local settings write failure cannot create another chat.
                    result['warning'] = '分支已创建，但继承的设置未保存；请在新会话中核对模型与模式。'
            return {'status': 'ready', 'result': result}
        if action == 'queue-action':
            if not self.hooks:
                raise ResumePreflightBlocked('排队连接不可用')
            operation, queue_id = body.get('operation'), body.get('queueId')
            if operation in ('cancel', 'edit'):
                item = self.hooks.remove_queued_item(key, queue_id)
            elif operation in ('queue', 'steer'):
                item = self.hooks.update_queue_mode(key, queue_id, operation)
            else:
                raise ResumePreflightBlocked('排队操作无效')
            if item is None:
                raise ResumePreflightBlocked('排队消息已发送或移除')
            return {'status': 'accepted', **({'text': item['text']} if operation == 'edit' else {})}
        if action == 'send':
            side = surface == 'app' and row.get('runtimeKnown') is False
            identity = None
            native_busy = False if side else self._is_native_busy(row['surfaceRoot'], cid)
            try:
                media, _ = self._build_media(body)
                scope_items, _ = self._build_scope_items(body)
                prompt = self._prompt(body, exclude_scoped_references=True)
                mode = body.get('mode') or 'send'
                plugins = self._validate_plugins_arg(body.get('plugins'))
                if (not prompt and not media and not scope_items) or mode not in ('send', 'queue', 'steer'):
                    raise ResumePreflightBlocked('Antigravity 消息或发送方式无效')
                if side:
                    identity = self.cli.source_identity(surface)
                    waiting_by_cid, active_cids, evidence = self.cli.waiting_state_by_cid(
                        surface=surface, expected_identity=identity, with_side_chats=True)
                    bound = side_chats.binding(self.cli, self.store, row, evidence=evidence)
                    if not bound or bound['status'] != 'idle' or mode != 'send':
                        raise ResumePreflightBlocked('请在 Antigravity 核对侧边聊天的归属和运行状态')
                    row = bound
                else:
                    waiting_by_cid, active_cids = self._waiting_state(surface, live=True, fresh=True)
            except (OSError, ValueError, BridgeUnavailable) as exc:
                raise ResumePreflightBlocked(str(exc)) from exc
            has_waiting = bool(waiting_by_cid.get(cid) or (self.hooks and self.hooks.has_pending_approvals(key)))
            if has_waiting and mode == 'send':
                raise ResumePreflightBlocked('原会话正在等待交互确认，请先回应后再发送')
            if native_busy or cid in active_cids or has_waiting:
                if mode not in ('queue', 'steer') or not self.hooks or not self.hooks.has_recent_heartbeat(key):
                    raise ResumePreflightBlocked(
                        '原会话正在等待交互确认，请先回应后再发送'
                        if has_waiting and not (native_busy or cid in active_cids)
                        else '原会话正在运行；请等待结束，或在原会话重新载入网关 Hook 后排队'
                    )
                if media:
                    raise ResumePreflightBlocked('原会话运行中，排队或插话暂不支持图片附件，请等待当前回复结束后直接发送')
                queued_prompt = self._prompt(body, exclude_scoped_references=False)
                self._reject_busy_structured_follow_up(
                    queued_prompt, {**body, 'plugins': plugins}, work_mode=session.get('collaborationMode'),
                    surface=surface, cid=cid, model=session['model'] or None, effort=session['effort'] or None, cwd=row.get('cwd'),
                )
                item = self.hooks.enqueue_follow_up(key, queued_prompt, mode=mode)
                return {'status': 'queued', 'id': item['id'], 'delivery': 'hook-' + mode}
            default_command = 'plan' if session.get('collaborationMode') == 'plan' else None
            try:
                send_model = session['model'] or self.cli.default_planner_model(surface)
                items = self._build_message_items(
                    prompt, plugins=plugins, default_command=default_command, scope_items=scope_items,
                    expected_command=body.get('nativeCommand'),
                    surface=surface, cid=cid, model=send_model, effort=session['effort'] or None, cwd=row.get('cwd'),
                )
            except (OSError, ValueError, BridgeUnavailable) as exc:
                raise ResumePreflightBlocked(str(exc)) from exc
            before_send = begin_turn if self.hooks and not waiting_by_cid.get(cid) and not self.hooks.has_pending_approvals(key) else None
            self._send_prompt_or_items(cid, prompt, model=send_model, effort=session['effort'] or None,
                                       surface=surface, items=items, media=media,
                                       turn_generation=turn_generation, before_send=before_send,
                                       expected_identity=identity)
            return {'status': 'accepted', 'delivery': 'native'}
        if action in ('revert-preview', 'revert'):
            return self._undo(action, row, body)
        raise ValueError('此 Antigravity 操作尚不支持')

    def close(self):
        with self._lock:
            if self.hooks:
                self.hooks.close()
                self.hooks = None
            if self._lease:
                self._lease.close()
                self._lease = None
