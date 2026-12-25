"""Read-only SQLite summary index and JSONL transcript reader for Antigravity."""
import base64
from collections import OrderedDict
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import re
import sqlite3
import stat
import sys
import threading
import time

from bridge.features.workspace.paths import file_uri_path
from bridge.features.workspace.uploads import MAX_FILE, image_type
from .model import (
    SURFACE_LABELS, advance_turn_completion_known, advance_turn_status, compute_turn_fork_points, extract_user_text, gateway_id,
    IndexedStep, is_user_turn_step, normalize_steps, recorded_planner_model, revert_message_id,
)

SURFACE_DIRS = (
    ('app', '.gemini/antigravity'),
    ('ide', '.gemini/antigravity-ide'),
    ('cli', '.gemini/antigravity-cli'),
)

_FRACTION_RE = re.compile(r'\.(\d+)')
_MAX_FULL_FIELD_CHARS = 65536
_MAX_COMPACT_CACHE = 4
_MAX_COMPACT_CACHE_BYTES = 16 * 1024 * 1024
_MAX_FULL_INDEX_CACHE = 8
_MAX_ANNOTATION_BYTES = 65536
_MAX_ANNOTATION_CACHE = 512
_MAX_TASK_DETAIL_BYTES = 65536
_TRANSCRIPT_CACHE_TTL = 1.0
_PROJECTS_CACHE_TTL = 5.0
_ANNOTATION_CACHE = OrderedDict()
_ANNOTATION_CACHE_LOCK = threading.Lock()
_PBTXT_ESCAPE_RE = re.compile(r'\\([0-7]{1,3}|x[0-9a-fA-F]{2}|u[0-9a-fA-F]{4}|U[0-9a-fA-F]{8}|[abfnrtv\\\'"])')
_PBTXT_SIMPLE_ESCAPES = {
    'a': b'\a', 'b': b'\b', 'f': b'\f', 'n': b'\n', 'r': b'\r', 't': b'\t', 'v': b'\v',
    '\\': b'\\', "'": b"'", '"': b'"',
}


def sqlite_read_error_code(error):
    # Python 3.9 exposes the message but not the SQLite result code.
    code = getattr(error, 'sqlite_errorcode', None)
    if code is not None:
        return code & 0xff
    return {'database is locked': 5, 'database table is locked': 6,
            'unable to open database file': 14}.get(str(error).lower())


def _decode_pbtxt_string(raw):
    """Decode a protobuf text-format string literal (UTF-8 or octal/hex/C escapes)."""
    out = bytearray()
    pos = 0
    for match in _PBTXT_ESCAPE_RE.finditer(raw):
        out.extend(raw[pos:match.start()].encode('utf-8'))
        esc = match.group(1)
        if esc in _PBTXT_SIMPLE_ESCAPES:
            out.extend(_PBTXT_SIMPLE_ESCAPES[esc])
        elif esc.startswith('x'):
            out.append(int(esc[1:], 16))
        elif esc.startswith(('u', 'U')):
            out.extend(chr(int(esc[1:], 16)).encode('utf-8', errors='replace'))
        else:
            out.append(int(esc, 8) & 0xFF)
        pos = match.end()
    out.extend(raw[pos:].encode('utf-8'))
    return out.decode('utf-8', errors='replace')


def _skip_pbtxt_ws_and_comments(text, pos):
    n = len(text)
    while pos < n:
        ch = text[pos]
        if ch in ' \t\r\n,;':
            pos += 1
        elif ch == '#':
            nl = text.find('\n', pos)
            pos = n if nl < 0 else nl + 1
        else:
            break
    return pos


def _read_pbtxt_quoted(text, pos):
    """Consume a single- or double-quoted protobuf text string starting at pos."""
    n = len(text)
    quote = text[pos]
    pos += 1
    start = pos
    while pos < n:
        ch = text[pos]
        if ch == '\\' and pos + 1 < n:
            pos += 2
            continue
        if ch == quote:
            return text[start:pos], pos + 1
        pos += 1
    return None, n


def _parse_annotation_pbtxt(text):
    """Parse top-level title and archived fields from single- or multi-line .pbtxt."""
    result = {}
    n = len(text)
    pos = 0
    depth = 0
    while pos < n:
        pos = _skip_pbtxt_ws_and_comments(text, pos)
        if pos >= n:
            break
        ch = text[pos]
        if ch in ('"', "'"):
            _, pos = _read_pbtxt_quoted(text, pos)
            continue
        if ch in '{<[':
            depth += 1
            pos += 1
            continue
        if ch in '}>]':
            depth = max(0, depth - 1)
            pos += 1
            continue
        if depth > 0:
            if ch.isalnum() or ch in '_-+.':
                while pos < n and (text[pos].isalnum() or text[pos] in '_-+.'):
                    pos += 1
            else:
                pos += 1
            continue
        # Top-level (depth == 0) field parsing
        if not (ch.isalpha() or ch == '_'):
            pos += 1
            continue
        ident_start = pos
        while pos < n and (text[pos].isalnum() or text[pos] == '_'):
            pos += 1
        field = text[ident_start:pos]
        pos = _skip_pbtxt_ws_and_comments(text, pos)
        if pos >= n:
            break
        if text[pos] in '{<':
            depth += 1
            pos += 1
            continue
        if text[pos] != ':':
            continue
        pos = _skip_pbtxt_ws_and_comments(text, pos + 1)
        if pos >= n:
            break
        if text[pos] in '{<[':
            depth += 1
            pos += 1
            continue
        if field == 'title' and text[pos] in ('"', "'"):
            parts = []
            while pos < n and text[pos] in ('"', "'"):
                raw_chunk, pos = _read_pbtxt_quoted(text, pos)
                if raw_chunk is not None:
                    parts.append(_decode_pbtxt_string(raw_chunk))
                next_pos = _skip_pbtxt_ws_and_comments(text, pos)
                if next_pos < n and text[next_pos] in ('"', "'"):
                    pos = next_pos
                else:
                    break
            result['title'] = ''.join(parts).strip()
            continue
        if text[pos] in ('"', "'"):
            while pos < n and text[pos] in ('"', "'"):
                _, pos = _read_pbtxt_quoted(text, pos)
                next_pos = _skip_pbtxt_ws_and_comments(text, pos)
                if next_pos < n and text[next_pos] in ('"', "'"):
                    pos = next_pos
                else:
                    break
            continue
        val_start = pos
        while pos < n and (text[pos].isalnum() or text[pos] in '_-+.'):
            pos += 1
        val = text[val_start:pos]
        if field == 'archived':
            lower = val.lower()
            if lower == 'true':
                result['archived'] = True
            elif lower == 'false':
                result['archived'] = False
        elif field == 'plan_execute':
            lower = val.lower()
            if lower == 'true':
                result['planExecute'] = True
            elif lower == 'false':
                result['planExecute'] = False
    return result


def _read_annotation_pbtxt(surface_root, conversation_id):
    """Return (parsed_fields, file_present) for annotations/<cid>.pbtxt safely."""
    if not re.fullmatch(r'[0-9a-fA-F-]{36}', str(conversation_id or '')):
        return {}, False
    ann_dir = Path(surface_root) / 'annotations'
    path = ann_dir / f'{conversation_id}.pbtxt'
    try:
        if ann_dir.is_symlink() or path.is_symlink():
            return {}, False
        st = path.stat()
        if not stat.S_ISREG(st.st_mode) or st.st_size > _MAX_ANNOTATION_BYTES:
            return {}, False
        cache_key = (str(path), st.st_mtime_ns, st.st_size)
        with _ANNOTATION_CACHE_LOCK:
            cached = _ANNOTATION_CACHE.get(cache_key)
            if cached is not None:
                _ANNOTATION_CACHE.move_to_end(cache_key)
                return dict(cached), True
        text = path.read_text(encoding='utf-8', errors='replace')
    except OSError:
        return {}, False
    parsed = _parse_annotation_pbtxt(text)
    with _ANNOTATION_CACHE_LOCK:
        _ANNOTATION_CACHE[cache_key] = dict(parsed)
        _ANNOTATION_CACHE.move_to_end(cache_key)
        while len(_ANNOTATION_CACHE) > _MAX_ANNOTATION_CACHE:
            _ANNOTATION_CACHE.popitem(last=False)
    return dict(parsed), True


def read_annotation_pbtxt(surface_root, conversation_id):
    """Read top-level title/archived metadata from annotations/<cid>.pbtxt safely."""
    parsed, _ = _read_annotation_pbtxt(surface_root, conversation_id)
    return parsed


def parse_timestamp(value):
    """Parse Antigravity SQLite/ISO timestamps (including nanosecond precision) to epoch seconds."""
    if isinstance(value, (int, float)):
        return float(value)
    if not isinstance(value, str) or not value.strip():
        return 0.0
    text = value.strip()
    if text.endswith('Z'):
        text = text[:-1] + '+00:00'
    text = _FRACTION_RE.sub(lambda m: '.' + (m.group(1)[:6]).ljust(6, '0'), text, count=1)
    try:
        dt = datetime.fromisoformat(text)
        if dt.tzinfo is None:
            dt = dt.replace(tzinfo=timezone.utc)
        return dt.timestamp()
    except ValueError:
        return 0.0


def local_file_path(uri, *, windows=None):
    """Decode a local file URI once, retaining Windows drive and UNC identity."""
    path = file_uri_path(uri, windows=windows, allow_unc=True)
    return str(path) if path else ''


def parse_workspace_uris(raw):
    """Extract the primary local workspace path from workspace_uris JSON."""
    if not isinstance(raw, str) or not raw.strip():
        return ''
    try:
        uris = json.loads(raw)
    except ValueError:
        uris = [raw.strip()]
    if not isinstance(uris, list):
        return ''
    for item in uris:
        if not isinstance(item, str) or not item.strip():
            continue
        item = item.strip()
        if item[:5].lower() == 'file:':
            path = local_file_path(item)
            if path:
                return str(Path(path))
        elif os.path.isabs(item):
            return str(Path(item))
    return ''


def _copy_json_container(value):
    if isinstance(value, dict):
        return {key: _copy_json_container(item) for key, item in value.items()}
    if isinstance(value, list):
        return [_copy_json_container(item) for item in value]
    return value


def _stat_sig(path):
    try:
        if path.is_symlink():
            return None
        st = path.stat()
    except OSError:
        return None
    if not stat.S_ISREG(st.st_mode):
        return None
    return (st.st_dev, st.st_ino, st.st_size, st.st_mtime_ns, st.st_ctime_ns)


def _fstat_sig(fd):
    st = os.fstat(fd)
    return (st.st_dev, st.st_ino, st.st_size, st.st_mtime_ns, st.st_ctime_ns)


def _cap_large_fields(step):
    """Bound oversized fields from transcript_full.jsonl so mobile browsers stay responsive."""
    if not isinstance(step, dict):
        return step
    copied = dict(step)
    for key in ('content', 'thinking'):
        val = copied.get(key)
        if isinstance(val, str) and len(val) > _MAX_FULL_FIELD_CHARS:
            copied[key] = val[:_MAX_FULL_FIELD_CHARS] + '\n…（内容过长，已在手机端截断预览）'
    return copied


class AntigravityStore:
    """Discover and read local Antigravity surfaces without mutating state."""

    _SUMMARY_COLUMNS = (
        'conversation_id, title, preview, step_count, last_modified_time, '
        'workspace_uris, status, source, project_id, parent_conversation_id, '
        'nesting_depth, not_fully_idle, killed'
    )
    _MAX_SID_INDEX = 4096

    def __init__(self, scratch_dir, home=None):
        self.scratch_dir = Path(scratch_dir)
        self.home = Path(home).expanduser().resolve() if home else Path.home().resolve()
        self._transcript_cache = OrderedDict()
        self._compact_cache = OrderedDict()
        self._full_index_cache = OrderedDict()
        self._recorded_models_cache = OrderedDict()
        self._projects_cache = None
        self._cache_lock = threading.Lock()
        self._sid_index = OrderedDict()
        self._native_sids = OrderedDict()

    def _remember_sids(self, mapping, *, native=False):
        if not mapping:
            return
        with self._cache_lock:
            for sid, target in mapping.items():
                self._sid_index[sid] = target
                self._sid_index.move_to_end(sid)
                if native:
                    self._native_sids[sid] = None
                    self._native_sids.move_to_end(sid)
            while len(self._sid_index) > self._MAX_SID_INDEX:
                self._sid_index.popitem(last=False)
            while len(self._native_sids) > self._MAX_SID_INDEX:
                self._native_sids.popitem(last=False)

    def surfaces(self):
        """Return existing surface directories in priority order (2.0 -> IDE -> CLI)."""
        found = []
        seen = set()
        for key, rel in SURFACE_DIRS:
            root = (self.home / rel).resolve()
            if root in seen:
                continue
            if (root / 'conversation_summaries.db').is_file() or (root / 'brain').is_dir():
                seen.add(root)
                found.append({'key': key, 'name': SURFACE_LABELS[key], 'root': root})
        return found

    def surface_root(self, key='app'):
        for item in self.surfaces():
            if item['key'] == key:
                return item['root']
        rel = dict(SURFACE_DIRS).get(key, '.gemini/antigravity')
        return (self.home / rel).resolve()

    @staticmethod
    def _read_db(db_path, read, default, *, strict=False):
        if not db_path.is_file():
            return default
        for attempt in range(3):
            try:
                conn = sqlite3.connect(db_path.resolve().as_uri() + '?mode=ro', uri=True, timeout=0.5)
                try:
                    conn.row_factory = sqlite3.Row
                    return read(conn)
                finally:
                    conn.close()
            except sqlite3.DatabaseError as exc:
                transient = isinstance(exc, sqlite3.OperationalError) and sqlite_read_error_code(exc) in (5, 6, 14)
                if transient and attempt < 2:
                    time.sleep(0.05 * (attempt + 1))
                    continue
                if strict:
                    raise
                # Unavailable native state is never evidence of idle. Do not
                # combine independently copied main/WAL/SHM files.
                return default

    def _query_db(self, db_path, sql, params=(), *, strict=False):
        return self._read_db(db_path, lambda conn: [dict(row) for row in conn.execute(sql, params)],
                             [], strict=strict)

    @staticmethod
    def _backend_for(dir_key, source):
        if dir_key == 'ide':
            return 'ide'
        if dir_key == 'cli' or source == 'CORTEX_TRAJECTORY_SOURCE_CLI':
            return 'cli'
        return 'app'

    def _query_summaries_with_archived(self, db_path, sql, params=()):
        def read(conn):
            query_sql = sql
            if '{columns}' in sql:
                table_cols = {
                    row[1]
                    for row in conn.execute('PRAGMA table_info(conversation_summaries)')
                }
                cols = ', '.join([self._SUMMARY_COLUMNS, *(name for name in
                    ('last_user_input_time', 'last_user_input_step_index') if name in table_cols)])
                query_sql = sql.format(columns=cols)
            rows = [dict(row) for row in conn.execute(query_sql, params)]
            ids = [row['conversation_id'] for row in rows]
            fts_archived = set()
            try:
                if ids:
                    fts_rows = conn.execute(
                        'SELECT DISTINCT conversation_id FROM conversations_fts WHERE archived = 1 '
                        'AND conversation_id IN (' + ','.join('?' for _ in ids) + ')', ids)
                    fts_archived = {str(r[0]).strip() for r in fts_rows if r[0]}
            except sqlite3.OperationalError as exc:
                if 'no such table' not in str(exc) and 'no such column' not in str(exc):
                    raise
            return rows, fts_archived
        return self._read_db(db_path, read, ([], set()))

    def _row_to_summary(self, dir_key, root, row, *, fts_archived=()):
        cid = str(row.get('conversation_id') or '').strip()
        if not re.fullmatch(r'[0-9a-fA-F-]{36}', cid):
            return None
        sid = gateway_id(dir_key, cid)
        cwd = parse_workspace_uris(row.get('workspace_uris') or '')
        annotation, has_pbtxt = _read_annotation_pbtxt(root, cid)
        title = str(annotation.get('title') or row.get('title') or '').strip()
        if not title:
            preview = extract_user_text(str(row.get('preview') or '')).splitlines()
            title = (preview[0][:80] if preview and preview[0].strip() else '') or f'聊天 {cid[:8]}'
        if isinstance(annotation.get('archived'), bool):
            archived = annotation['archived']
        elif has_pbtxt:
            # Proto3 omits default archived: false when serializing .pbtxt.
            archived = False
        else:
            archived = cid in fts_archived
        updated_at = parse_timestamp(row.get('last_modified_time'))
        raw_input_time = row.get('last_user_input_time')
        input_ts = parse_timestamp(raw_input_time) if raw_input_time not in (None, '') else 0.0
        last_user_input_at = (
            input_ts if input_ts >= 1e12 else input_ts * 1000.0
        ) if input_ts > 0.0 else None
        active = bool(row.get('not_fully_idle')) or str(row.get('status') or '').endswith('_RUNNING')
        backend = self._backend_for(dir_key, str(row.get('source') or ''))
        project_name = Path(cwd).name if cwd else SURFACE_LABELS.get(dir_key, 'Antigravity')
        try:
            step_count = int(row.get('step_count') or 0)
        except (TypeError, ValueError):
            step_count = 0
        summary = {
            'id': sid,
            'nativeId': cid,
            'surfaceDirKey': dir_key,
            'surfaceRoot': str(root),
            'provider': 'antigravity',
            'host': 'local',
            'backend': backend,
            'title': title,
            'cwd': cwd,
            'projectId': cwd or f'{dir_key}:unassigned',
            'projectName': project_name,
            'updatedAt': updated_at,
            'archived': archived,
            'planExecute': bool(annotation.get('planExecute')),
            'status': 'active' if active else 'idle',
            'notFullyIdle': bool(row.get('not_fully_idle')),
            'stepCount': step_count,
            'runtimeKnown': True,
        }
        if last_user_input_at is not None:
            summary['lastUserInputAt'] = last_user_input_at
        if type(row.get('last_user_input_step_index')) is int and row['last_user_input_step_index'] >= 0:
            summary['lastUserInputStepIndex'] = row['last_user_input_step_index']
        return summary

    def _cold_brain_summary(self, surface, cid):
        sid = gateway_id(surface['key'], cid)
        with self._cache_lock:
            if sid in self._native_sids:
                return None  # A previously flushed row cannot become a new cold conversation.
        if self._query_db(surface['root'] / 'conversation_summaries.db',
                          'SELECT conversation_id FROM conversation_summaries WHERE conversation_id = ? LIMIT 1',
                          (cid,)):
            return None  # In particular, a child row must not reappear as top-level brain history.
        candidate_dir = surface['root'] / 'brain' / cid
        if candidate_dir.is_symlink() or not candidate_dir.is_dir():
            return None
        transcript = candidate_dir / '.system_generated/logs/transcript.jsonl'
        try:
            mtime = transcript.stat().st_mtime if transcript.is_file() else 0.0
        except OSError:
            mtime = 0.0
        annotation = read_annotation_pbtxt(surface['root'], cid)
        return {
            'id': sid,
            'nativeId': cid,
            'surfaceDirKey': surface['key'],
            'surfaceRoot': str(surface['root']),
            'provider': 'antigravity',
            'host': 'local',
            'backend': surface['key'],
            'title': str(annotation.get('title') or '').strip() or f'聊天 {cid[:8]}',
            'cwd': '',
            'projectId': f'{surface["key"]}:unassigned',
            'projectName': surface['name'],
            'updatedAt': mtime,
            'archived': bool(annotation.get('archived')),
            'planExecute': bool(annotation.get('planExecute')),
            'status': 'idle',
            'notFullyIdle': False,
            'stepCount': 0,
            'runtimeKnown': False,
        }

    def list_sessions(self):
        """Return all top-level conversations across discovered surfaces."""
        sessions = []
        seen_native = set()
        index_updates = {}
        sql = (
            'SELECT {columns} '
            'FROM conversation_summaries '
            'WHERE nesting_depth = 0 AND (parent_conversation_id IS NULL OR parent_conversation_id = "") '
            'ORDER BY last_modified_time DESC LIMIT 300'
        )
        for surface in self.surfaces():
            db_path = surface['root'] / 'conversation_summaries.db'
            rows, fts_archived = self._query_summaries_with_archived(db_path, sql)
            for row in rows:
                cid = str(row.get('conversation_id') or '').strip()
                if not cid or (surface['root'], cid) in seen_native:
                    continue
                seen_native.add((surface['root'], cid))
                summary = self._row_to_summary(surface['key'], surface['root'], row, fts_archived=fts_archived)
                if summary is not None:
                    sessions.append(summary)
                    index_updates[summary['id']] = (surface['key'], surface['root'], cid)
        sessions.sort(key=lambda item: item.get('updatedAt', 0), reverse=True)
        self._remember_sids(index_updates, native=True)
        return sessions

    def _resolve_indexed_session(self, sid):
        with self._cache_lock:
            cached = self._sid_index.get(sid)
        if not cached:
            return None
        dir_key, root, cid = cached
        surface = next((s for s in self.surfaces() if s['key'] == dir_key and s['root'] == root), None)
        if surface is not None:
            db_path = root / 'conversation_summaries.db'
            rows, fts_archived = self._query_summaries_with_archived(
                db_path,
                'SELECT {columns} FROM conversation_summaries '
                'WHERE conversation_id = ? AND nesting_depth = 0 '
                'AND (parent_conversation_id IS NULL OR parent_conversation_id = "") LIMIT 1',
                (cid,),
            )
            if rows:
                summary = self._row_to_summary(dir_key, root, rows[0], fts_archived=fts_archived)
                if summary is not None:
                    self._remember_sids({sid: cached}, native=True)
                    return summary
            cold = self._cold_brain_summary(surface, cid)
            if cold is not None:
                return cold
        with self._cache_lock:
            if self._sid_index.get(sid) == cached:
                self._sid_index.pop(sid, None)
        return None

    def resolve_session(self, sid):
        """Find a conversation by its source-scoped gateway UUID."""
        if not isinstance(sid, str) or not re.fullmatch(r'[0-9a-fA-F-]{36}', sid):
            return None
        indexed = self._resolve_indexed_session(sid)
        if indexed is not None:
            return indexed
        for item in self.list_sessions():
            if item['id'] == sid:
                return item
        # Gateway IDs are UUIDv5 identities, not reversible native IDs. Scan only
        # IDs in bounded batches, then read the matching full summary by its PK.
        for surface in self.surfaces():
            db_path = surface['root'] / 'conversation_summaries.db'
            def find_id(conn):
                cursor = conn.execute('SELECT conversation_id FROM conversation_summaries '
                                      'WHERE nesting_depth = 0 AND '
                                      '(parent_conversation_id IS NULL OR parent_conversation_id = "")')
                while True:
                    batch = cursor.fetchmany(128)
                    if not batch:
                        return None
                    for row in batch:
                        if gateway_id(surface['key'], row[0]) == sid:
                            return row[0]
            cid = self._read_db(db_path, find_id, None)
            if cid:
                rows, archived = self._query_summaries_with_archived(
                    db_path,
                    'SELECT {columns} FROM conversation_summaries WHERE conversation_id = ? '
                    'AND nesting_depth = 0 AND (parent_conversation_id IS NULL OR parent_conversation_id = "")',
                    (cid,),
                )
                if rows:
                    summary = self._row_to_summary(surface['key'], surface['root'], rows[0], fts_archived=archived)
                    if summary is not None:
                        self._remember_sids({sid: (surface['key'], surface['root'], cid)}, native=True)
                        return summary
        # Also check brain/<cid> directory if session was just created before summary flush
        for surface in self.surfaces():
            for candidate_dir in (surface['root'] / 'brain').glob('*') if (surface['root'] / 'brain').is_dir() else ():
                cid = candidate_dir.name
                if not re.fullmatch(r'[0-9a-fA-F-]{36}', cid) or candidate_dir.is_symlink():
                    continue
                if gateway_id(surface['key'], cid) == sid:
                    cold = self._cold_brain_summary(surface, cid)
                    if cold is not None:
                        self._remember_sids({sid: (surface['key'], surface['root'], cid)})
                        return cold
        return None

    def find_surfaces_for_cid(self, conversation_id):
        """Return (matched_surfaces, unreadable_surface_keys) via O(1) PK lookup per surface."""
        cid = str(conversation_id or '').strip()
        if not cid:
            return [], set()
        matched = []
        unreadable = set()
        for surface in self.surfaces():
            db_path = surface['root'] / 'conversation_summaries.db'
            if not db_path.is_file():
                continue
            try:
                rows = self._query_db(
                    db_path,
                    'SELECT conversation_id FROM conversation_summaries WHERE conversation_id = ? LIMIT 1',
                    (cid,),
                    strict=True,
                )
            except sqlite3.DatabaseError:
                unreadable.add(surface['key'])
                continue
            if rows:
                matched.append(surface)
        return matched, unreadable

    @staticmethod
    def summary_cursor(db, cid):
        # The shared database can change often. Do not run full discovery, read
        # conversation content or wait for the database from a long poll.
        if db.is_symlink() or not db.is_file():
            return None
        try:
            conn = sqlite3.connect(db.as_uri() + '?mode=ro', uri=True, timeout=0)
            try:
                return conn.execute('SELECT step_count, last_modified_time, status, not_fully_idle '
                                    'FROM conversation_summaries WHERE conversation_id = ? LIMIT 1', (cid,)).fetchone()
            finally:
                conn.close()
        except (OSError, sqlite3.DatabaseError):
            return None

    def is_native_busy(self, surface_root, conversation_id):
        """Check fresh SQLite not_fully_idle flag before launching cold CLI resume."""
        db_path = Path(surface_root) / 'conversation_summaries.db'
        rows = self._query_db(
            db_path,
            'SELECT not_fully_idle, status FROM conversation_summaries WHERE conversation_id = ? LIMIT 1',
            (conversation_id,), strict=True,
        )
        if not rows or rows[0].get('not_fully_idle') is None:
            raise ValueError('无法核验原生会话是否空闲，请在电脑检查会话')
        row = rows[0]
        if row['not_fully_idle'] or str(row.get('status') or '').endswith('_RUNNING'):
            return True
        if str(row.get('status') or '').endswith('_IDLE'):
            return False
        raise ValueError('无法核验原生会话是否空闲，请在电脑检查会话')

    @staticmethod
    def _confined_sys_path(surface_root, conversation_id, *rel_parts):
        """Resolve a path strictly inside brain/<cid>/.system_generated/, rejecting symlinks."""
        if not re.fullmatch(r'[0-9a-fA-F-]{36}', str(conversation_id or '')):
            return None
        base = Path(surface_root)
        brain_dir = base / 'brain'
        conv_dir = brain_dir / conversation_id
        sys_dir = conv_dir / '.system_generated'
        for ancestor in (brain_dir, conv_dir, sys_dir):
            if ancestor.is_symlink():
                return None
        cur = sys_dir
        for part in rel_parts:
            if not isinstance(part, str) or not part or part in ('.', '..') or '/' in part or '\\' in part or '\x00' in part:
                return None
            cur = cur / part
            if cur.is_symlink():
                return None
        try:
            sys_resolved = sys_dir.resolve()
            target_resolved = cur.resolve()
        except OSError:
            return None
        if target_resolved != sys_resolved and sys_resolved not in target_resolved.parents:
            return None
        return cur

    @staticmethod
    def _read_bounded_tail(path, max_bytes=_MAX_TASK_DETAIL_BYTES):
        """Read at most the last max_bytes of a non-symlink file; return (bytes, truncated)."""
        if path is None or path.is_symlink() or not path.is_file():
            return b'', False
        try:
            with path.open('rb') as stream:
                size = os.fstat(stream.fileno()).st_size
                truncated = size > max_bytes
                if truncated:
                    stream.seek(size - max_bytes)
                data = stream.read(max_bytes)
            return data, truncated
        except OSError:
            return b'', False

    @classmethod
    def _read_safe_json(cls, path, max_bytes=_MAX_TASK_DETAIL_BYTES):
        if path is None or path.is_symlink() or not path.is_file():
            return {}
        try:
            if path.stat().st_size > max_bytes:
                return {}
            data = json.loads(path.read_text(encoding='utf-8', errors='replace'))
            return data if isinstance(data, dict) else {}
        except (OSError, ValueError):
            return {}

    def has_background_log(self, surface_root, conversation_id, step_index):
        if type(step_index) is not int or step_index < 0:
            return False
        log_path = self._confined_sys_path(surface_root, conversation_id, 'tasks', f'task-{step_index}.log')
        return bool(log_path is not None and log_path.is_file())

    def has_subagent_transcript(self, surface_root, child_cid):
        for name in ('transcript.jsonl', 'transcript_full.jsonl'):
            path = self._confined_sys_path(surface_root, child_cid, 'logs', name)
            if path is not None and path.is_file():
                return True
        return False

    def _load_task_metadata(self, surface_root, conversation_id):
        empty = {
            'has_swarm': False,
            'swarm_meta': {},
            'plan': {},
            'members_doc': {},
            'members_by_cid': {},
            'board_entries': [],
            'board_truncated': False,
            'subagents_by_cid': {},
        }
        sys_dir = self._confined_sys_path(surface_root, conversation_id)
        if sys_dir is None or not sys_dir.is_dir():
            return empty

        swarm_meta = {}
        plan = {}
        members_doc = {}
        members_by_cid = {}
        board_entries = []
        board_truncated = False
        has_swarm = False
        swarm_dir = self._confined_sys_path(surface_root, conversation_id, 'swarm')
        if swarm_dir is not None and swarm_dir.is_dir():
            swarm_json_path = self._confined_sys_path(surface_root, conversation_id, 'swarm', 'swarm.json')
            board_path = self._confined_sys_path(surface_root, conversation_id, 'swarm', 'board.jsonl')
            plan_path = self._confined_sys_path(surface_root, conversation_id, 'swarm', 'plan.json')
            members_path = self._confined_sys_path(surface_root, conversation_id, 'swarm', 'members.json')
            has_swarm = any(p is not None and p.is_file() for p in (swarm_json_path, board_path, plan_path, members_path))
            swarm_meta = self._read_safe_json(swarm_json_path)
            plan = self._read_safe_json(plan_path)
            members_doc = self._read_safe_json(members_path)
            raw_members = members_doc.get('members')
            if isinstance(raw_members, dict):
                for name, info in raw_members.items():
                    if not isinstance(info, dict):
                        continue
                    mcid = str(info.get('conversation_id') or '').strip()
                    if re.fullmatch(r'[0-9a-fA-F-]{36}', mcid) and mcid != conversation_id:
                        members_by_cid[mcid] = {'name': str(name).strip(), **info}
            if board_path is not None and board_path.is_file():
                try:
                    raw_board, board_truncated = self._read_bounded_tail(board_path, _MAX_TASK_DETAIL_BYTES)
                    text_board = raw_board.decode('utf-8', errors='replace')
                    if board_truncated:
                        nl = text_board.find('\n')
                        text_board = text_board[nl + 1:] if nl >= 0 else ''
                    for line in text_board.splitlines():
                        line = line.strip()
                        if not line:
                            continue
                        try:
                            item = json.loads(line)
                        except ValueError:
                            continue
                        if isinstance(item, dict):
                            board_entries.append(item)
                except OSError:
                    pass

        subagents_by_cid = {}
        subagents_dir = self._confined_sys_path(surface_root, conversation_id, 'subagents')
        if subagents_dir is not None and subagents_dir.is_dir():
            try:
                for sub_path in sorted(subagents_dir.glob('*.json')):
                    confined = self._confined_sys_path(surface_root, conversation_id, 'subagents', sub_path.name)
                    doc = self._read_safe_json(confined)
                    if not doc:
                        continue
                    scid = str(doc.get('conversationId') or sub_path.stem).strip()
                    if re.fullmatch(r'[0-9a-fA-F-]{36}', scid) and scid != conversation_id:
                        subagents_by_cid[scid] = doc
            except OSError:
                pass

        return {
            'has_swarm': has_swarm,
            'swarm_meta': swarm_meta,
            'plan': plan,
            'members_doc': members_doc,
            'members_by_cid': members_by_cid,
            'board_entries': board_entries,
            'board_truncated': board_truncated,
            'subagents_by_cid': subagents_by_cid,
        }

    def _discover_child_rows(self, surface_root, conversation_id, meta=None):
        if meta is None:
            meta = self._load_task_metadata(surface_root, conversation_id)
        db_path = Path(surface_root) / 'conversation_summaries.db'
        cols = (
            'conversation_id, title, agent_name, status, not_fully_idle, '
            'killed, step_count, parent_conversation_id, last_modified_time'
        )
        rows = list(self._query_db(
            db_path,
            f'SELECT {cols} FROM conversation_summaries WHERE parent_conversation_id = ? '
            'ORDER BY last_modified_time DESC LIMIT 128',
            (conversation_id,),
        ))
        seen = {str(r.get('conversation_id') or '') for r in rows if r.get('conversation_id')}
        seen.discard('')

        extra_cids = [
            cid for cid in (*meta['members_by_cid'].keys(), *meta['subagents_by_cid'].keys())
            if cid and cid != conversation_id and cid not in seen
        ]
        if extra_cids:
            marks = ','.join('?' for _ in extra_cids)
            extra_rows = self._query_db(
                db_path,
                f'SELECT {cols} FROM conversation_summaries WHERE conversation_id IN ({marks}) '
                'ORDER BY last_modified_time DESC',
                tuple(extra_cids),
            )
            for r in extra_rows:
                cid = str(r.get('conversation_id') or '')
                if cid and cid != conversation_id and cid not in seen:
                    seen.add(cid)
                    rows.append(r)

        if seen and len(rows) < 128:
            parent_list = list(seen)[:64]
            marks = ','.join('?' for _ in parent_list)
            nested_rows = self._query_db(
                db_path,
                f'SELECT {cols} FROM conversation_summaries WHERE parent_conversation_id IN ({marks}) '
                'ORDER BY last_modified_time DESC LIMIT 128',
                tuple(parent_list),
            )
            for r in nested_rows:
                cid = str(r.get('conversation_id') or '')
                if cid and cid != conversation_id and cid not in seen:
                    seen.add(cid)
                    rows.append(r)

        for cid in (*meta['members_by_cid'].keys(), *meta['subagents_by_cid'].keys()):
            if not cid or cid == conversation_id or cid in seen:
                continue
            seen.add(cid)
            member = meta['members_by_cid'].get(cid) or {}
            sub_doc = meta['subagents_by_cid'].get(cid) or {}
            sub_desc = sub_doc.get('subagentDescriptor') if isinstance(sub_doc.get('subagentDescriptor'), dict) else {}
            phase = str(member.get('phase') or member.get('desired_state') or sub_doc.get('state') or '')
            rows.append({
                'conversation_id': cid,
                'title': str(member.get('name') or sub_desc.get('role') or f'子代理 {cid[:8]}'),
                'agent_name': str(sub_desc.get('typeName') or member.get('role') or ''),
                'status': 'CASCADE_RUN_STATUS_RUNNING' if ('RUNNING' in phase or 'ALIVE' in phase) else 'CASCADE_RUN_STATUS_IDLE',
                'not_fully_idle': 1 if 'RUNNING' in phase else 0,
                'killed': 1 if member.get('killed') else 0,
                'step_count': 0,
                'parent_conversation_id': conversation_id,
                'last_modified_time': '',
            })
        return rows[:128]

    def _build_swarm_board_summary(self, meta, *, any_running=False):
        members_map = meta['members_doc'].get('members') if isinstance(meta['members_doc'].get('members'), dict) else {}
        goal_obj = meta['plan'].get('goal') if isinstance(meta['plan'].get('goal'), dict) else {}
        swarm_title = str(
            goal_obj.get('title')
            or meta['members_doc'].get('title')
            or meta['swarm_meta'].get('title')
            or ''
        ).strip()
        board_sub = []
        if members_map:
            board_sub.append(f'{len(members_map)} 名成员')
        if meta['board_entries']:
            board_sub.append(f"{len(meta['board_entries'])} 条留言")
        goal_line = str(goal_obj.get('line') or '').strip()
        if goal_line:
            board_sub.append(goal_line[:64] + ('…' if len(goal_line) > 64 else ''))
        board_item = {
            'id': 'swarm:board',
            'kind': 'swarm',
            'title': swarm_title or 'Swarm Board',
            'status': 'running' if any_running else 'completed',
            'cancellable': False,
            'expandable': True,
        }
        if board_sub:
            board_item['subtitle'] = ' · '.join(board_sub)
        return board_item

    def list_tasks(self, surface_root, conversation_id, *, live=False):
        """Return subagent child conversations and synthetic Swarm board task for AgentsPanel."""
        meta = self._load_task_metadata(surface_root, conversation_id)
        rows = self._discover_child_rows(surface_root, conversation_id, meta)
        plan_tasks = meta['plan'].get('tasks') if isinstance(meta['plan'].get('tasks'), dict) else {}
        tasks = []
        for row in rows:
            cid = str(row.get('conversation_id') or '')
            if not cid or cid == conversation_id:
                continue
            member = meta['members_by_cid'].get(cid) or {}
            sub_doc = meta['subagents_by_cid'].get(cid) or {}
            sub_desc = sub_doc.get('subagentDescriptor') if isinstance(sub_doc.get('subagentDescriptor'), dict) else {}
            raw_status = str(row.get('status') or '')
            if row.get('killed') or member.get('killed'):
                status = 'killed'
            elif row.get('not_fully_idle') or raw_status.endswith('_RUNNING'):
                status = 'running'
            elif 'ERROR' in raw_status or 'FAIL' in raw_status:
                status = 'failed'
            else:
                status = 'completed'
            member_name = str(member.get('name') or '').strip()
            sub_role = str(sub_desc.get('role') or '').strip()
            title = str(row.get('title') or member_name or sub_role or row.get('agent_name') or f'子代理 {cid[:8]}').strip()

            subtitle_parts = []
            role_label = str(member.get('role') or sub_role or sub_desc.get('typeName') or row.get('agent_name') or '').strip()
            if role_label and role_label != title:
                subtitle_parts.append(role_label)
            model_label = str(member.get('applied_model') or member.get('model') or '').strip()
            if model_label:
                subtitle_parts.append(model_label)
            step_count = row.get('step_count')
            if isinstance(step_count, int) and step_count > 0:
                subtitle_parts.append(f'{step_count} 步')
            brief_raw = str(plan_tasks.get(member_name) or plan_tasks.get(title) or '').strip()
            if brief_raw:
                first_line = brief_raw.splitlines()[0].strip()
                subtitle_parts.append(first_line[:72] + ('…' if len(first_line) > 72 else ''))

            expandable = bool(self.has_subagent_transcript(surface_root, cid) or member)
            item = {
                'id': cid,
                'kind': 'subagent',
                'title': title,
                'status': status,
                'cancellable': bool(live and status == 'running'),
                'expandable': expandable,
            }
            if subtitle_parts:
                item['subtitle'] = ' · '.join(subtitle_parts)
            tasks.append(item)

        if meta['has_swarm']:
            any_running = any(t['status'] == 'running' for t in tasks)
            tasks.insert(0, self._build_swarm_board_summary(meta, any_running=any_running))
        return tasks

    @staticmethod
    def _reconcile_steps_from_text(text):
        steps = []
        for idx, line in enumerate(text.splitlines()):
            line = line.strip()
            if not line:
                continue
            try:
                obj = json.loads(line)
            except ValueError:
                continue
            if not isinstance(obj, dict):
                continue
            step_idx = obj.get('step_index')
            if not isinstance(step_idx, int):
                step_idx = idx
                obj['step_index'] = step_idx
            while steps and steps[-1].get('step_index', 0) >= step_idx:
                steps.pop()
            steps.append(obj)
        return steps

    def read_task_detail(self, surface_root, conversation_id, task_id, *, live=False, running_cids=(), bg_tasks=(), tasks=None):
        """Return bounded detail for swarm:board, bg:<step>, or a verified child subagent."""
        if not re.fullmatch(r'[0-9a-fA-F-]{36}', str(conversation_id or '')):
            raise ValueError('原生会话路径无效')
        if self._confined_sys_path(surface_root, conversation_id) is None:
            raise ValueError('原生会话路径无效')
        if not isinstance(task_id, str) or not task_id.strip():
            raise ValueError('任务标识无效')
        task_id = task_id.strip()
        if any(sep in task_id for sep in ('/', '\\', '..', '\x00')):
            raise ValueError('任务标识无效')

        meta = self._load_task_metadata(surface_root, conversation_id)
        rows = self._discover_child_rows(surface_root, conversation_id, meta)
        row_by_cid = {str(r.get('conversation_id') or ''): r for r in rows}
        running_set = set(running_cids or ())
        summary_by_id = {t['id']: dict(t) for t in (tasks or ()) if isinstance(t, dict) and t.get('id')}

        if task_id == 'swarm:board':
            if not meta['has_swarm']:
                raise ValueError('当前会话没有 Swarm 留言板记录')
            members_map = meta['members_doc'].get('members') if isinstance(meta['members_doc'].get('members'), dict) else {}
            if members_map and conversation_id not in row_by_cid:
                db_path = Path(surface_root) / 'conversation_summaries.db'
                parent_rows = self._query_db(
                    db_path,
                    'SELECT conversation_id, status, not_fully_idle, killed '
                    'FROM conversation_summaries WHERE conversation_id = ? LIMIT 1',
                    (conversation_id,),
                )
                if parent_rows:
                    row_by_cid[conversation_id] = parent_rows[0]
            goal_obj = meta['plan'].get('goal') if isinstance(meta['plan'].get('goal'), dict) else {}
            plan_tasks = meta['plan'].get('tasks') if isinstance(meta['plan'].get('tasks'), dict) else {}
            threads = meta['plan'].get('threads') if isinstance(meta['plan'].get('threads'), list) else []
            overview_lines = []
            swarm_title = str(
                goal_obj.get('title')
                or meta['members_doc'].get('title')
                or meta['swarm_meta'].get('title')
                or 'Swarm Board'
            ).strip()
            overview_lines.append(f'### {swarm_title}')
            if goal_obj.get('line'):
                overview_lines.append(str(goal_obj['line']).strip())
            if threads:
                overview_lines.append('\n**工作分组**')
                for th in threads:
                    if isinstance(th, dict) and th.get('title'):
                        th_tasks = ', '.join(str(x) for x in (th.get('tasks') or []) if x)
                        overview_lines.append(f"- **{th['title']}**：{th.get('goal') or ''} ({th_tasks})".strip())
            if members_map:
                overview_lines.append('\n**成员阵容**')
                for name, info in members_map.items():
                    if not isinstance(info, dict):
                        continue
                    role = str(info.get('role') or 'worker').strip()
                    model = str(info.get('applied_model') or info.get('model') or '').strip()
                    mcid = str(info.get('conversation_id') or '').strip()
                    member_row = row_by_cid.get(mcid) if mcid else None
                    raw_member_status = str((member_row or {}).get('status') or '')
                    db_running = bool(
                        member_row and (member_row.get('not_fully_idle') or raw_member_status.endswith('_RUNNING'))
                    )
                    db_idle = bool(member_row and not db_running)
                    if info.get('killed') or (member_row and member_row.get('killed')):
                        phase = 'KILLED'
                    elif mcid and mcid in running_set:
                        phase = 'RUNNING'
                    else:
                        phase = str(info.get('phase') or info.get('desired_state') or '').strip()
                        if phase == 'RUNNING':
                            if 'ERROR' in raw_member_status or 'FAIL' in raw_member_status:
                                phase = 'FAILED'
                            elif mcid == conversation_id:
                                if not live or db_idle or not member_row:
                                    phase = 'IDLE'
                            elif not live or db_idle or (live and mcid):
                                phase = 'IDLE'
                    brief = str(plan_tasks.get(name) or '').strip()
                    line = f'- **@{name}** ({role}' + (f' · {model}' if model else '') + (f' · {phase}' if phase else '') + ')'
                    if brief:
                        line += f'：{brief.splitlines()[0].strip()}'
                    overview_lines.append(line)

            entries = []
            for idx, entry in enumerate(meta['board_entries']):
                entries.append({
                    'seq': entry.get('seq', idx + 1),
                    'agent': str(entry.get('agent') or 'unknown').strip(),
                    'kind': str(entry.get('kind') or '').strip(),
                    'time': str(entry.get('time') or '').strip(),
                    'text': str(entry.get('text') or '').strip(),
                })
            any_running = bool(running_set) or any(
                not r.get('killed') and (r.get('not_fully_idle') or str(r.get('status') or '').endswith('_RUNNING'))
                for r in rows
            )
            task_summary = summary_by_id.get('swarm:board') or self._build_swarm_board_summary(meta, any_running=any_running)
            return {
                'task': task_summary,
                'detail': {
                    'kind': 'swarm',
                    'entries': entries,
                    'text': '\n'.join(overview_lines).strip(),
                    'truncated': bool(meta['board_truncated']),
                },
            }

        bg_match = re.fullmatch(r'bg:(\d+)', task_id)
        if bg_match:
            step_idx = int(bg_match.group(1))
            matched_bg = next((t for t in (bg_tasks or ()) if isinstance(t, dict) and t.get('id') == task_id), None)
            log_path = self._confined_sys_path(surface_root, conversation_id, 'tasks', f'task-{step_idx}.log')
            if log_path is None:
                raise ValueError('后台任务日志路径无效')
            has_log = log_path.is_file()
            if not matched_bg and not has_log:
                raise ValueError('找不到属于当前会话的后台任务记录')
            log_text = ''
            truncated = False
            if has_log:
                try:
                    raw, truncated = self._read_bounded_tail(log_path, _MAX_TASK_DETAIL_BYTES)
                    log_text = raw.decode('utf-8', errors='replace')
                except OSError:
                    log_text = ''
                    truncated = False
            task_summary = summary_by_id.get(task_id) or (
                dict(matched_bg) if matched_bg else {
                    'id': task_id,
                    'kind': 'background',
                    'title': f'后台任务 #{step_idx}',
                    'status': 'completed',
                    'cancellable': False,
                    'expandable': has_log,
                }
            )
            return {
                'task': task_summary,
                'detail': {
                    'kind': 'background',
                    'text': log_text,
                    'truncated': truncated,
                },
            }

        if not re.fullmatch(r'[0-9a-fA-F-]{36}', task_id) or task_id == conversation_id:
            raise ValueError('找不到属于当前会话的子代理任务')
        if task_id not in row_by_cid and task_id not in running_set:
            raise ValueError('找不到属于当前会话的子代理任务')
        target_row = row_by_cid.get(task_id) or {'conversation_id': task_id, 'status': 'CASCADE_RUN_STATUS_RUNNING'}
        raw_status = str(target_row.get('status') or '')
        is_killed = bool(target_row.get('killed') or (meta['members_by_cid'].get(task_id) or {}).get('killed'))
        if live:
            is_active = (not is_killed) and (task_id in running_set)
        else:
            is_active = (not is_killed) and bool(
                task_id in running_set or target_row.get('not_fully_idle') or raw_status.endswith('_RUNNING')
            )

        compact_path = self._confined_sys_path(surface_root, task_id, 'logs', 'transcript.jsonl')
        if compact_path is None:
            raise ValueError('子代理记录路径无效')
        # The native client can emit only the full log. Keep the same path and byte bounds.
        transcript_path = compact_path
        if not transcript_path.is_file():
            transcript_path = self._confined_sys_path(surface_root, task_id, 'logs', 'transcript_full.jsonl')
            if transcript_path is None:
                raise ValueError('子代理记录路径无效')
        truncated = False
        entries = []
        if transcript_path.is_file():
            try:
                raw, truncated = self._read_bounded_tail(transcript_path, _MAX_TASK_DETAIL_BYTES)
                text_data = raw.decode('utf-8', errors='replace')
                if truncated:
                    # The final JSONL delimiter does not start another complete record.
                    nl = text_data.rstrip('\r\n').find('\n')
                    if nl >= 0:
                        text_data = text_data[nl + 1:]
                    else:
                        stripped = text_data.strip()
                        try:
                            parsed_single = json.loads(stripped)
                            text_data = stripped if isinstance(parsed_single, dict) else ''
                        except ValueError:
                            text_data = ''
                            if stripped:
                                entries.append({
                                    'id': 'truncated-tail',
                                    'role': 'activity',
                                    'title': '日志尾部预览（单行超过 64 KiB）',
                                    'text': stripped,
                                })
                steps = self._reconcile_steps_from_text(text_data) if text_data else []
                if steps and transcript_path == compact_path:
                    truncated_indices = {
                        step['step_index']
                        for step in steps
                        if isinstance(step.get('truncated_fields'), list) and step['truncated_fields']
                    }
                    if truncated_indices:
                        full_path = self._confined_sys_path(surface_root, task_id, 'logs', 'transcript_full.jsonl')
                        if full_path is not None and full_path.is_file():
                            try:
                                full_raw, full_truncated = self._read_bounded_tail(full_path, _MAX_TASK_DETAIL_BYTES)
                                full_text = full_raw.decode('utf-8', errors='replace')
                                if full_truncated:
                                    full_nl = full_text.find('\n')
                                    full_text = full_text[full_nl + 1:] if full_nl >= 0 else ''
                                full_steps = self._reconcile_steps_from_text(full_text) if full_text else []
                                hydrated = {
                                    s['step_index']: _cap_large_fields(s)
                                    for s in full_steps
                                    if s.get('step_index') in truncated_indices
                                }
                                if hydrated:
                                    steps = [hydrated.get(s.get('step_index'), s) for s in steps]
                            except OSError:
                                pass
                if steps:
                    messages, _, _ = normalize_steps(steps, session_active=is_active)
                    for msg in messages:
                        entry = {
                            'id': msg.get('id') or '',
                            'role': msg.get('role') or 'activity',
                            'text': msg.get('text') or '',
                        }
                        if msg.get('title'):
                            entry['title'] = msg['title']
                        if msg.get('timestamp') is not None:
                            entry['timestamp'] = msg['timestamp']
                        entries.append(entry)
            except OSError:
                entries = []
                truncated = False

        member = meta['members_by_cid'].get(task_id) or {}
        plan_tasks = meta['plan'].get('tasks') if isinstance(meta['plan'].get('tasks'), dict) else {}
        member_name = str(member.get('name') or target_row.get('title') or '').strip()
        intro_text = ''
        if member:
            role = str(member.get('role') or 'worker').strip()
            model = str(member.get('applied_model') or member.get('model') or '').strip()
            brief = str(plan_tasks.get(member_name) or '').strip()
            header_lines = [f'Swarm 成员：@{member_name} ({role}' + (f' · {model}' if model else '') + ')']
            if brief:
                header_lines.append(brief)
            intro_text = '\n'.join(header_lines).strip()
        if member_name and meta['board_entries']:
            for idx, bentry in enumerate(meta['board_entries']):
                if str(bentry.get('agent') or '').strip() == member_name:
                    seq = bentry.get('seq', idx + 1)
                    entries.append({
                        'id': f'worker-board-{seq}',
                        'role': 'assistant',
                        'title': f'Swarm #{seq}',
                        'text': str(bentry.get('text') or '').strip(),
                    })

        task_summary = summary_by_id.get(task_id) or {
            'id': task_id,
            'kind': 'subagent',
            'title': str(target_row.get('title') or member_name or f'子代理 {task_id[:8]}').strip(),
            'status': 'running' if is_active else ('killed' if is_killed else ('failed' if ('ERROR' in raw_status or 'FAIL' in raw_status) else 'completed')),
            'cancellable': bool(live and is_active),
            'expandable': bool(transcript_path.is_file() or member),
        }
        return {
            'task': task_summary,
            'detail': {
                'kind': 'subagent',
                'entries': entries,
                'text': intro_text,
                'truncated': truncated,
            },
        }

    @staticmethod
    def _load_reconciled_steps(compact_path, *, index_stamp=None):
        steps = []
        offset = 0
        with compact_path.open('rb') as stream:
            if index_stamp and _fstat_sig(stream.fileno()) != index_stamp:
                raise ValueError('历史读取期间发生变化')
            for idx, raw in enumerate(stream):
                start = offset
                offset += len(raw)
                line = raw.decode('utf-8', errors='replace').strip()
                if not line:
                    continue
                try:
                    obj = json.loads(line)
                except ValueError:
                    continue
                if not isinstance(obj, dict):
                    continue
                step_idx = obj.get('step_index')
                if not isinstance(step_idx, int):
                    step_idx = idx
                    obj['step_index'] = step_idx
                # Branch reconciliation: if new step index is <= last step index,
                # the transcript rewound or branched. Prune the earlier abandoned steps.
                while steps and steps[-1].get('step_index', 0) >= step_idx:
                    steps.pop()
                steps.append(IndexedStep(obj, (index_stamp, start, len(raw))) if index_stamp else obj)
            if index_stamp and _fstat_sig(stream.fileno()) != index_stamp:
                raise ValueError('历史读取期间发生变化')
        return steps

    @staticmethod
    def _read_indexed_page(path, page):
        stamp = page[0].location[0]
        rows = []
        with path.open('rb') as stream:
            if path.is_symlink() or _fstat_sig(stream.fileno()) != stamp:
                raise ValueError('历史读取期间发生变化')
            for step in page:
                _, offset, length = step.location
                stream.seek(offset)
                raw = stream.read(length)
                if len(raw) != length:
                    raise ValueError('历史读取期间发生变化')
                row = json.loads(raw.decode('utf-8', errors='replace').strip())
                if not isinstance(row, dict):
                    raise ValueError('历史读取期间发生变化')
                if not isinstance(row.get('step_index'), int):
                    row['step_index'] = step['step_index']
                if row['step_index'] != step['step_index']:
                    raise ValueError('历史读取期间发生变化')
                rows.append(row)
            if _fstat_sig(stream.fileno()) != stamp or _stat_sig(path) != stamp:
                raise ValueError('历史读取期间发生变化')
        return rows

    @staticmethod
    def input_boundary(row, live_count=None):
        """An idle native rewind can leave both JSONL files unchanged until the next turn."""
        count, last_input = row.get('stepCount'), row.get('lastUserInputAt')
        if (row.get('status') != 'idle' or not row.get('runtimeKnown') or type(count) is not int
                or count <= 0 or live_count not in (None, count) or not last_input
                or row.get('lastUserInputStepIndex', count - 1) != count - 1):
            return None
        updated = row.get('updatedAt') or 0
        if updated < 1e12:
            updated *= 1000
        if abs(last_input - updated) > 1:
            return None
        return count - 1, int(last_input / 1000)

    @staticmethod
    def _visible_steps(steps, boundary):
        if boundary and steps and steps[-1]['step_index'] >= boundary[0]:
            for pos in range(len(steps) - 1, -1, -1):
                step = steps[pos]
                if step['step_index'] <= boundary[0]:
                    if (step['step_index'] == boundary[0] and step.get('type') == 'USER_INPUT'
                            and int(parse_timestamp(step.get('created_at'))) == boundary[1]):
                        return steps[:pos + 1], True
                    break
        return steps, False

    def valid_fork_steps(self, surface_root, conversation_id, *, boundary=None):
        """Return valid native turn-end step indices eligible for ForkConversation."""
        if not re.fullmatch(r'[0-9a-fA-F-]{36}', str(conversation_id or '')):
            return set()
        conv_dir = Path(surface_root) / 'brain' / conversation_id
        if conv_dir.is_symlink():
            return set()
        compact_path = conv_dir / '.system_generated' / 'logs' / 'transcript.jsonl'
        if not compact_path.is_file():
            return set()
        all_steps, _ = self._visible_steps(self._load_reconciled_steps(compact_path), boundary)
        points = compute_turn_fork_points(all_steps, session_active=False)
        messages, _, _ = normalize_steps(all_steps, session_active=False, turn_fork_points=points)
        return {int(msg['forkMessageId']) for msg in messages if isinstance(msg.get('forkMessageId'), str) and msg['forkMessageId'].isdigit()}

    def revert_steps(self, surface_root, conversation_id, step_index, *, boundary=None):
        path = self._confined_sys_path(surface_root, conversation_id, 'logs', 'transcript.jsonl')
        if path is None:
            raise ValueError('原生会话路径无效')
        # This is write authorization, so never read the display-page cache.
        steps, _ = self._visible_steps(self._load_reconciled_steps(path), boundary)
        for pos, step in enumerate(steps):
            if step.get('step_index') == step_index and step.get('type') == 'USER_INPUT':
                return steps[pos:]
        raise ValueError('目标不是当前原会话的用户消息')

    def revert_anchor(self, surface_root, conversation_id, step_index):
        return revert_message_id(self.revert_steps(surface_root, conversation_id, step_index)[0])

    def read_transcript_page(self, surface_root, conversation_id, *, limit=40, before=None,
                             session_active=False, extra_tail_steps=None, reuse_compact=False, boundary=None):
        """Read a reverse-paginated slice of transcript.jsonl with targeted full-line hydration."""
        if not re.fullmatch(r'[0-9a-fA-F-]{36}', str(conversation_id or '')) or (Path(surface_root) / 'brain' / conversation_id).is_symlink():
            raise ValueError('原生会话路径无效')
        if extra_tail_steps:
            return self._read_transcript_page(
                surface_root, conversation_id, limit=limit,
                before=before, session_active=session_active,
                extra_tail_steps=extra_tail_steps, reuse_compact=reuse_compact, boundary=boundary,
            )
        logs_dir = Path(surface_root) / 'brain' / conversation_id / '.system_generated' / 'logs'
        key = (str(logs_dir), int(limit or 40), '' if before is None else str(before), bool(session_active), boundary)
        started = time.monotonic()
        def signature():
            result = []
            for name in ('transcript.jsonl', 'transcript_full.jsonl'):
                try:
                    stat = (logs_dir / name).stat()
                    result.append((stat.st_dev, stat.st_ino, stat.st_size, stat.st_mtime_ns, stat.st_ctime_ns))
                except OSError:
                    result.append(None)
            return tuple(result)
        stamp = signature()
        with self._cache_lock:
            self._sweep_expired_caches_locked(started)
            for old_key in list(self._transcript_cache):
                if old_key[0] == key[0] and self._transcript_cache[old_key][0] != stamp:
                    del self._transcript_cache[old_key]
            cached = self._transcript_cache.get(key)
            if cached and started - cached[2] < _TRANSCRIPT_CACHE_TTL and not (Path(surface_root) / 'brain' / conversation_id).is_symlink():
                self._transcript_cache.move_to_end(key)
                return _copy_json_container(cached[1])
        result = self._read_transcript_page(surface_root, conversation_id, limit=limit,
                                            before=before, session_active=session_active,
                                            reuse_compact=reuse_compact, boundary=boundary)
        if stamp[0] is not None and stamp == signature():
            with self._cache_lock:
                self._transcript_cache[key] = (stamp, _copy_json_container(result), started)
                self._transcript_cache.move_to_end(key)
                while len(self._transcript_cache) > 16:
                    self._transcript_cache.popitem(last=False)
        return result

    def _sweep_expired_caches_locked(self, now):
        for old_key in [k for k, v in self._transcript_cache.items() if (now - v[2]) >= _TRANSCRIPT_CACHE_TTL]:
            self._transcript_cache.pop(old_key, None)
        for old_key in [k for k, v in self._compact_cache.items() if (now - v['cached_at']) >= _TRANSCRIPT_CACHE_TTL]:
            self._compact_cache.pop(old_key, None)
        for old_key in [k for k, v in self._full_index_cache.items() if (now - v['cached_at']) >= _TRANSCRIPT_CACHE_TTL]:
            self._full_index_cache.pop(old_key, None)

    def _load_cached_compact(self, compact_path, *, session_active=False):
        """Cache reconciled compact steps & turn fork points by strict file stat stamp."""
        stamp = _stat_sig(compact_path)
        if stamp is None:
            return [], {}
        key = str(compact_path)
        active_flag = bool(session_active)
        started = time.monotonic()
        with self._cache_lock:
            self._sweep_expired_caches_locked(started)
            entry = self._compact_cache.get(key)
            if entry is not None and entry['stamp'] == stamp and (started - entry['cached_at']) < _TRANSCRIPT_CACHE_TTL:
                self._compact_cache.move_to_end(key)
                forks = entry['forks'].get(active_flag)
                if forks is not None:
                    return entry['steps'], forks
                entry_steps = entry['steps']
            else:
                if entry is not None:
                    self._compact_cache.pop(key, None)
                entry_steps = None
        if entry_steps is not None:
            forks = compute_turn_fork_points(entry_steps, session_active=active_flag)
            with self._cache_lock:
                cur = self._compact_cache.get(key)
                if cur is not None and cur['stamp'] == stamp:
                    cur['forks'][active_flag] = forks
            return entry_steps, forks

        # Oversized compact files used to require a complete parse on every
        # older page. Retain only the reconciled headers and byte positions.
        indexed = stamp[2] > _MAX_COMPACT_CACHE_BYTES
        try:
            all_steps = self._load_reconciled_steps(compact_path, index_stamp=stamp if indexed else None)
        except OSError:
            return [], {}
        forks = compute_turn_fork_points(all_steps, session_active=active_flag)
        size = stamp[2]
        if indexed:
            size = sys.getsizeof(all_steps)
            for step in all_steps:
                size += sys.getsizeof(step) + sys.getsizeof(step.location)
                size += sum(sys.getsizeof(value) for value in (*step.values(), *step.location[1:]))
                if size > _MAX_COMPACT_CACHE_BYTES:
                    break
        if size <= _MAX_COMPACT_CACHE_BYTES and _stat_sig(compact_path) == stamp:
            with self._cache_lock:
                self._compact_cache[key] = {
                    'stamp': stamp,
                    'cached_at': started,
                    'steps': all_steps,
                    'forks': {active_flag: forks},
                }
                self._compact_cache.move_to_end(key)
                while len(self._compact_cache) > _MAX_COMPACT_CACHE:
                    self._compact_cache.popitem(last=False)
        return all_steps, forks

    def _hydrate_truncated_steps(self, full_path, truncated_indices):
        """Hydrate truncated step dicts using a stat-validated step->(offset, length) index."""
        if not truncated_indices:
            return {}
        stamp = _stat_sig(full_path)
        if stamp is None:
            return {}
        key = str(full_path)
        started = time.monotonic()
        cached_offsets = None
        with self._cache_lock:
            self._sweep_expired_caches_locked(started)
            entry = self._full_index_cache.get(key)
            if entry is not None and entry['stamp'] == stamp and (started - entry['cached_at']) < _TRANSCRIPT_CACHE_TTL:
                self._full_index_cache.move_to_end(key)
                cached_offsets = entry['offsets']
            elif entry is not None:
                self._full_index_cache.pop(key, None)
        if cached_offsets is not None:
            targets = [
                (cached_offsets[idx][0], cached_offsets[idx][1], idx)
                for idx in truncated_indices
                if idx in cached_offsets
            ]
            if not targets:
                if _stat_sig(full_path) == stamp:
                    return {}
            else:
                targets.sort(key=lambda item: item[0])
                try:
                    with full_path.open('rb') as stream:
                        if not full_path.is_symlink() and _fstat_sig(stream.fileno()) == stamp:
                            hydrated = {}
                            for off, length, step_idx in targets:
                                stream.seek(off)
                                raw = stream.read(length)
                                if len(raw) != length:
                                    raise ValueError('short read')
                                obj = json.loads(raw.decode('utf-8', errors='replace'))
                                if isinstance(obj, dict):
                                    hydrated[step_idx] = _cap_large_fields(obj)
                            if _fstat_sig(stream.fileno()) == stamp:
                                return hydrated
                except (OSError, ValueError):
                    pass
            with self._cache_lock:
                entry = self._full_index_cache.get(key)
                if entry is not None and entry['stamp'] == stamp:
                    self._full_index_cache.pop(key, None)

        reconciled = []
        try:
            with full_path.open('rb') as stream:
                if full_path.is_symlink():
                    return {}
                start_sig = _fstat_sig(stream.fileno())
                idx = 0
                offset = 0
                while True:
                    raw = stream.readline()
                    if not raw:
                        break
                    line_offset = offset
                    line_len = len(raw)
                    offset += line_len
                    line_idx = idx
                    idx += 1
                    line = raw.decode('utf-8', errors='replace').strip()
                    if not line:
                        continue
                    try:
                        obj = json.loads(line)
                    except ValueError:
                        continue
                    if not isinstance(obj, dict):
                        continue
                    step_idx = obj.get('step_index')
                    if not isinstance(step_idx, int):
                        step_idx = line_idx
                    # Branch reconciliation matching _load_reconciled_steps:
                    # prune abandoned-branch steps so stale content never hydrates a rewound step.
                    while reconciled and reconciled[-1][0] >= step_idx:
                        reconciled.pop()
                    reconciled.append((
                        step_idx,
                        line_offset,
                        line_len,
                        _cap_large_fields(obj) if step_idx in truncated_indices else None,
                    ))
                end_sig = _fstat_sig(stream.fileno())
        except OSError:
            return {}
        hydrated = {step_idx: entry for step_idx, _, _, entry in reconciled if entry is not None}
        if start_sig == stamp and end_sig == stamp and not full_path.is_symlink():
            offsets = {step_idx: (line_offset, line_len) for step_idx, line_offset, line_len, _ in reconciled}
            with self._cache_lock:
                self._full_index_cache[key] = {'stamp': stamp, 'cached_at': started, 'offsets': offsets}
                self._full_index_cache.move_to_end(key)
                while len(self._full_index_cache) > _MAX_FULL_INDEX_CACHE:
                    self._full_index_cache.popitem(last=False)
        return hydrated

    @staticmethod
    def _extract_recorded_models(steps):
        """Return newest-first distinct model IDs seen on reconciled planner steps."""
        seen = set()
        models = []
        for step in reversed(steps or ()):
            if not isinstance(step, dict):
                continue
            stype = str(step.get('type') or '')
            if stype not in ('PLANNER_RESPONSE', 'CORTEX_STEP_TYPE_PLANNER_RESPONSE'):
                continue
            model_id = recorded_planner_model(step)
            if not model_id or model_id in seen:
                continue
            seen.add(model_id)
            models.append(model_id)
            if len(models) >= 16:
                break
        return models

    def read_recorded_models(self, surface_root, conversation_id):
        """Stat-cached reader returning newest-first planner model IDs for a session."""
        if (not isinstance(conversation_id, str)
                or not re.fullmatch(r'[0-9a-fA-F-]{36}', conversation_id)
                or (Path(surface_root) / 'brain' / conversation_id).is_symlink()):
            return []
        compact_path = Path(surface_root) / 'brain' / conversation_id / '.system_generated' / 'logs' / 'transcript.jsonl'
        try:
            if compact_path.is_symlink() or not compact_path.is_file():
                return []
            st = compact_path.stat()
            stamp = (st.st_dev, st.st_ino, st.st_size, st.st_mtime_ns, st.st_ctime_ns)
        except OSError:
            return []
        key = (str(surface_root), conversation_id)
        with self._cache_lock:
            cached = self._recorded_models_cache.get(key)
            if cached and cached[0] == stamp:
                self._recorded_models_cache.move_to_end(key)
                return list(cached[1])
        try:
            all_steps = self._load_reconciled_steps(compact_path)
        except OSError:
            return []
        models = self._extract_recorded_models(all_steps)
        with self._cache_lock:
            self._recorded_models_cache[key] = (stamp, tuple(models))
            self._recorded_models_cache.move_to_end(key)
            while len(self._recorded_models_cache) > 64:
                self._recorded_models_cache.popitem(last=False)
        return models

    def _read_transcript_page(self, surface_root, conversation_id, *, limit=40, before=None,
                              session_active=False, extra_tail_steps=None, reuse_compact=False, boundary=None):
        logs_dir = Path(surface_root) / 'brain' / conversation_id / '.system_generated' / 'logs'
        if not re.fullmatch(r'[0-9a-fA-F-]{36}', conversation_id) or (Path(surface_root)/'brain'/conversation_id).is_symlink():
            raise ValueError('原生会话路径无效')
        compact_path = logs_dir / 'transcript.jsonl'
        full_path = logs_dir / 'transcript_full.jsonl'
        before_index = None
        if before is not None and str(before).strip() != '':
            try:
                before_index = int(str(before).strip())
            except ValueError as exc:
                raise ValueError('历史游标格式无效') from exc

        if reuse_compact:
            all_steps, turn_fork_points = self._load_cached_compact(compact_path, session_active=session_active)
        else:
            if compact_path.is_file():
                try:
                    all_steps = self._load_reconciled_steps(compact_path)
                except OSError:
                    all_steps = []
            else:
                all_steps = []
            turn_fork_points = compute_turn_fork_points(all_steps, session_active=session_active)
        all_steps, at_input = self._visible_steps(all_steps, boundary)
        if at_input:
            turn_fork_points = compute_turn_fork_points(all_steps, session_active=False)
        last_step_index = all_steps[-1]['step_index'] if all_steps else None
        steps = [s for s in all_steps if before_index is None or s['step_index'] < before_index]

        # Prefer six complete turns within the page budget. A single long turn
        # must still paginate; its earlier prompt remains available in older pages.
        target_steps = max(int(limit or 40), 120)
        start_pos = max(0, len(steps) - target_steps)
        user_positions = [i for i, s in enumerate(steps) if is_user_turn_step(s)]
        if user_positions:
            min_turn_pos = user_positions[-min(6, len(user_positions))]
            start_pos = min(start_pos, min_turn_pos)
            # Snap backward to the nearest USER_INPUT boundary
            earlier_users = [pos for pos in user_positions if pos <= start_pos]
            if earlier_users:
                start_pos = earlier_users[-1]
        start_pos = max(0, len(steps) - 260, start_pos)
        if start_pos > 0:
            earlier_users = [pos for pos in user_positions if len(steps) - 260 <= pos <= start_pos]
            if earlier_users:
                start_pos = earlier_users[-1]

        # A bounded page may start inside a native turn. Its identity still
        # belongs to the original user boundary, not the moving page cursor.
        initial_turn_start = steps[0]['step_index'] if steps else None
        initial_turn_status = 'completed'
        initial_turn_completion_known = False
        for prior in steps[:start_pos]:
            if is_user_turn_step(prior):
                initial_turn_start = prior['step_index']
                initial_turn_status = 'completed'
                initial_turn_completion_known = False
            else:
                initial_turn_status = advance_turn_status(initial_turn_status, prior)
                initial_turn_completion_known = advance_turn_completion_known(initial_turn_completion_known, initial_turn_status, prior)
        has_more = start_pos > 0
        page = steps[start_pos:] if has_more else steps
        next_before = str(page[0]['step_index']) if has_more and page else None
        if page and isinstance(page[0], IndexedStep):
            try:
                page = self._read_indexed_page(compact_path, page)
            except OSError as exc:
                raise ValueError('历史读取期间发生变化') from exc

        truncated_indices = {
            step['step_index']
            for step in page
            if isinstance(step.get('truncated_fields'), list) and step['truncated_fields']
        }
        hydrated = self._hydrate_truncated_steps(full_path, truncated_indices)
        compact_anchors = {}
        if hydrated:
            compact_anchors = {step['step_index']: revert_message_id(step) for step in page
                               if step['step_index'] in hydrated and step.get('type') == 'USER_INPUT'}
            page = [hydrated.get(step['step_index'], step) for step in page]

        if before_index is None and extra_tail_steps:
            tail = [
                dict(step) for step in extra_tail_steps
                if isinstance(step, dict)
                and isinstance(step.get('step_index'), int)
                and (last_step_index is None or step['step_index'] > last_step_index)
            ]
            if tail:
                tail.sort(key=lambda item: item['step_index'])
                page = list(page) + tail

        messages, turns, usage = normalize_steps(
            page,
            session_active=session_active and before_index is None,
            turn_fork_points=turn_fork_points,
            initial_turn_start=initial_turn_start,
            initial_turn_status=initial_turn_status,
            initial_turn_completion_known=initial_turn_completion_known,
        )
        models = self._extract_recorded_models(all_steps) if before_index is None else []
        for message in messages:
            if message.get('revertStepIndex') in compact_anchors:
                message['revertMessageId'] = compact_anchors[message['revertStepIndex']]
        if at_input and messages and page[-1]['step_index'] == last_step_index:
            # The request remains in the native conversation. There is no later step to undo.
            if messages[-1].get('revertStepIndex') == last_step_index:
                messages[-1].pop('revertStepIndex')
                messages[-1].pop('revertMessageId', None)
        live_progress = turns[-1].pop('_liveProgress', None) if session_active and before_index is None and turns else None
        result = {
            'messages': messages,
            'turns': turns,
            'history': {'hasMore': has_more, 'before': next_before},
            'contextUsage': usage,
            '_lastStepIndex': last_step_index,
            '_recordedModels': models,
        }
        if live_progress is not None:
            result['liveProgress'] = live_progress
        return result

    @staticmethod
    def _extract_image_uri(jsonl_path, target_step, target_media):
        active = []
        with jsonl_path.open('r', encoding='utf-8', errors='replace') as stream:
            for idx, line in enumerate(stream):
                line = line.strip()
                if not line:
                    continue
                try:
                    obj = json.loads(line)
                except ValueError:
                    continue
                if not isinstance(obj, dict):
                    continue
                step_idx = obj.get('step_index', idx)
                while active and active[-1][0] >= step_idx:
                    active.pop()
                uri = None
                if step_idx == target_step:
                    media = obj.get('media')
                    if isinstance(media, list) and target_media < len(media) and isinstance(media[target_media], dict):
                        uri = str(media[target_media].get('uri') or '')
                active.append((step_idx, uri))
        for step_idx, uri in active:
            if step_idx == target_step and uri:
                return uri
        return None

    def read_image(self, surface_root, conversation_id, source):
        """Re-verify image membership in transcript.jsonl and return base64 bytes + MIME."""
        if not isinstance(source, dict):
            raise ValueError('图片引用格式无效')
        target_step = source.get('stepIndex')
        target_media = source.get('mediaIndex')
        if type(target_step) is not int or type(target_media) is not int or target_step < 0 or target_media < 0:
            raise ValueError('图片索引无效')
        if not re.fullmatch(r'[0-9a-fA-F-]{36}', str(conversation_id or '')):
            raise ValueError('原生会话路径无效')
        raw_session_dir = Path(surface_root) / 'brain' / conversation_id
        if raw_session_dir.is_symlink():
            raise ValueError('原生会话路径无效')
        logs_dir = raw_session_dir / '.system_generated' / 'logs'
        compact_path = logs_dir / 'transcript.jsonl'
        full_path = logs_dir / 'transcript_full.jsonl'
        compact_ok = compact_path.is_file() and not compact_path.is_symlink()
        full_ok = full_path.is_file() and not full_path.is_symlink()
        if not compact_ok and not full_ok:
            raise ValueError('找不到原始会话记录')

        uri = None
        if compact_ok:
            try:
                uri = self._extract_image_uri(compact_path, target_step, target_media)
            except OSError:
                uri = None
        if not uri and full_ok:
            try:
                uri = self._extract_image_uri(full_path, target_step, target_media)
            except OSError:
                uri = None

        if not uri:
            raise ValueError('图片不在该会话历史记录中')
        raw_path = local_file_path(uri) if uri[:5].lower() == 'file:' else uri
        raw_candidate = Path(raw_path)
        if not raw_candidate.is_absolute() or '..' in raw_candidate.parts:
            raise ValueError('原始图片不在当前会话或项目目录中')
        if raw_candidate.is_symlink():
            raise ValueError('不允许预览符号链接图片')
        image_path = raw_candidate.resolve()
        session_dir = raw_session_dir.resolve()
        surface_key = next((r['key'] for r in self.surfaces() if r['root'] == Path(surface_root)), 'app')
        owner = self.resolve_session(gateway_id(surface_key, conversation_id))
        allowed_pairs = [(raw_session_dir, session_dir)]
        if owner and owner.get('cwd'):
            cwd_path = Path(owner['cwd'])
            allowed_pairs.append((cwd_path, cwd_path.resolve()))
        matched = [(raw_root, resolved_root) for raw_root, resolved_root in allowed_pairs
                   if resolved_root == image_path or resolved_root in image_path.parents]
        if not matched:
            raise ValueError('原始图片不在当前会话或项目目录中')
        verified_lexical = False
        for raw_root, resolved_root in matched:
            for base in (raw_root, resolved_root):
                try:
                    rel = raw_candidate.relative_to(base)
                except ValueError:
                    continue
                cur = base
                for part in rel.parts:
                    cur = cur / part
                    if cur.is_symlink():
                        raise ValueError('不允许预览符号链接图片')
                verified_lexical = True
                break
            if verified_lexical:
                break
        if not verified_lexical:
            raise ValueError('不允许预览符号链接图片')
        if not image_path.is_file():
            raise ValueError('原始图片文件已移除或不可读')
        try:
            size = image_path.stat().st_size
            if not 0 < size <= MAX_FILE:
                raise ValueError('图片大小超出预览限制')
            raw = image_path.read_bytes()
        except OSError:
            raise ValueError('原始图片文件已移除或不可读') from None
        mime = image_type(raw)
        if not mime:
            raise ValueError('不支持的图片格式')
        return {
            'data': base64.b64encode(raw).decode('ascii'),
            'mediaType': mime,
        }

    def _projects_db_stamp(self):
        stamps = []
        for key, rel in SURFACE_DIRS:
            root = (self.home / rel).resolve()
            sigs = []
            for name in ('conversation_summaries.db', 'conversation_summaries.db-wal'):
                try:
                    st = (root / name).stat()
                    sigs.append((st.st_mtime_ns, st.st_size))
                except OSError:
                    sigs.append(None)
            stamps.append((key, str(root), tuple(sigs)))
        return (str(self.home), tuple(stamps))

    def discover_projects(self):
        """Aggregate distinct local workspace directories from recent conversations."""
        started = time.monotonic()
        stamp = self._projects_db_stamp()
        with self._cache_lock:
            cached = self._projects_cache
            if cached is not None and cached[0] == stamp and 0 <= started - cached[2] < _PROJECTS_CACHE_TTL:
                return [dict(item) for item in cached[1]]
        projects = []
        seen = set()
        for session in self.list_sessions():
            cwd = session.get('cwd') or ''
            surface = session.get('surfaceDirKey') or 'app'
            if not cwd or (surface, cwd) in seen:
                continue
            path = Path(cwd)
            try:
                is_dir = path.is_dir()
            except OSError:
                continue
            if not is_dir:
                continue
            seen.add((surface, cwd))
            projects.append({
                'key': f'{surface}:{cwd}',
                'name': path.name or cwd,
                'cwd': cwd,
                'host': 'local',
                'surface': surface,
            })
        if stamp == self._projects_db_stamp():
            with self._cache_lock:
                self._projects_cache = (stamp, [dict(item) for item in projects], started)
        return projects
