"""Read model/skill metadata using the desktop's bundled runtime.

This short-lived helper only reads models, skills, login and configuration capabilities.
All thread mutations and all turns remain on the existing desktop IPC owner.
"""
import hashlib
import copy
import json
import logging
import os
import queue
import shutil
import sqlite3
import subprocess
import sys
import threading
import time
from pathlib import Path
from urllib.parse import urlsplit

from bridge.features.accounts.models import model_catalog
from bridge.clients.codex.configuration import magpie_managed

logger = logging.getLogger(__name__)
SKILL_CACHE = 'skill-cache.json'
SKILL_DB = 'skills-v2.sqlite3'
SKILL_PAGE_LIMIT = 200
SKILL_MAX_PAGE_LIMIT = 500
MODEL_REFRESH_SECONDS = 12 * 60 * 60


class CatalogError(RuntimeError):
    pass


class CatalogIdentityChanged(CatalogError):
    code = 'model_identity_changed'


class SkillPathChanged(ValueError):
    pass


def _copy_json_value(value):
    """Copy JSON containers recursively while returning immutable scalars directly."""
    if isinstance(value, dict):
        return {key: _copy_json_value(item) for key, item in value.items()}
    if isinstance(value, list):
        return [_copy_json_value(item) for item in value]
    return value


class ModelStore:
    """Durable catalog keyed by a digest of the execution identity."""

    def __init__(self, home):
        self.path = Path(home).resolve() / '.codex-mobile-bridge' / 'models-v1.sqlite3'

    @staticmethod
    def key(*parts):
        return hashlib.sha256(json.dumps(parts, sort_keys=True, default=str).encode()).hexdigest()

    @staticmethod
    def directory(value):
        """Share discovery metadata, never a conversation's current state."""
        result = {}
        for key in ('models', 'groups', 'modelSource', 'source', 'modelSourcesVersion', 'fastMode', 'usageSummary'):
            if key not in value:
                continue
            if key == 'groups' and isinstance(value[key], list):
                result['groups'] = [
                    {
                        item_key: _copy_json_value(item)
                        for item_key, item in group.items()
                        if item_key in ('id', 'name', 'label', 'surface', 'source', 'models', 'modelSourcesVersion', 'usageSummary')
                    }
                    for group in value[key]
                    if isinstance(group, dict)
                ]
            else:
                result[key] = _copy_json_value(value[key])
        return result

    def _connect(self):
        self.path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
        db = sqlite3.connect(str(self.path), timeout=3)
        db.execute('PRAGMA busy_timeout=3000')
        db.execute('CREATE TABLE IF NOT EXISTS catalogs (identity TEXT PRIMARY KEY, updated_at REAL NOT NULL, value TEXT NOT NULL)')
        self.path.chmod(0o600)
        return db

    def read(self, identity):
        db = self._connect()
        try:
            row = db.execute('SELECT updated_at,value FROM catalogs WHERE identity=?', (identity,)).fetchone()
        finally:
            db.close()
        if row:
            return row[0], json.loads(row[1])
        return None

    def write(self, identity, value):
        updated_at = time.time()
        db = self._connect()
        try:
            db.execute('INSERT INTO catalogs VALUES (?,?,?) ON CONFLICT(identity) DO UPDATE SET updated_at=excluded.updated_at,value=excluded.value',
                       (identity, updated_at, json.dumps(value, ensure_ascii=False)))
            db.commit()
        finally:
            db.close()
        return updated_at

    def clear(self):
        db = self._connect()
        try:
            db.execute('DELETE FROM catalogs')
            db.commit()
        finally:
            db.close()


class SkillStore:
    """Small per-CODEX_HOME durable cache; no credentials or API metadata are stored."""

    def __init__(self, home):
        self.home = Path(home).resolve()
        self.root = self.home / '.codex-mobile-bridge'
        self.path = self.root / SKILL_DB
        self.legacy_path = self.root / SKILL_CACHE

    def bucket(self, cwd):
        value = (str(self.home) + '\0' + str(Path(cwd).resolve())).encode()
        return hashlib.sha256(value).hexdigest()

    def _connect(self):
        self.root.mkdir(parents=True, exist_ok=True, mode=0o700)
        db = None
        try:
            db = sqlite3.connect(str(self.path), timeout=3)
            db.row_factory = sqlite3.Row
            db.execute('PRAGMA journal_mode=WAL')
            db.execute('PRAGMA busy_timeout=3000')
            db.execute('PRAGMA foreign_keys=ON')
            db.executescript('''
                CREATE TABLE IF NOT EXISTS skill_records(
                  skill_id TEXT PRIMARY KEY,
                  path TEXT UNIQUE NOT NULL,
                  name TEXT NOT NULL,
                  display_name TEXT,
                  description TEXT,
                  scope TEXT,
                  search_text TEXT NOT NULL,
                  size INTEGER,
                  mtime_ns INTEGER,
                  content_hash TEXT,
                  updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS skill_buckets(
                  bucket_id TEXT PRIMARY KEY,
                  cwd TEXT NOT NULL,
                  refreshed_at INTEGER NOT NULL,
                  runtime_version TEXT,
                  errors_json TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS bucket_skills(
                  bucket_id TEXT NOT NULL REFERENCES skill_buckets(bucket_id) ON DELETE CASCADE,
                  skill_id TEXT NOT NULL REFERENCES skill_records(skill_id) ON DELETE CASCADE,
                  position INTEGER NOT NULL,
                  PRIMARY KEY(bucket_id, skill_id)
                );
                CREATE INDEX IF NOT EXISTS bucket_skills_position ON bucket_skills(bucket_id, position);
            ''')
            if 'resolved_path' not in {row[1] for row in db.execute('PRAGMA table_info(skill_records)')}:
                db.execute('ALTER TABLE skill_records ADD COLUMN resolved_path TEXT')
            self.path.chmod(0o600)
            return db
        except sqlite3.DatabaseError:
            if db is not None:
                try:
                    db.close()
                except Exception:
                    pass
            for suffix in ('', '-wal', '-shm'):
                Path(str(self.path) + suffix).unlink(missing_ok=True)
            db = sqlite3.connect(str(self.path), timeout=3)
            db.row_factory = sqlite3.Row
            db.execute('PRAGMA journal_mode=WAL')
            db.execute('PRAGMA busy_timeout=3000')
            db.execute('PRAGMA foreign_keys=ON')
            db.executescript('''CREATE TABLE skill_records(skill_id TEXT PRIMARY KEY,path TEXT UNIQUE NOT NULL,name TEXT NOT NULL,display_name TEXT,description TEXT,scope TEXT,search_text TEXT NOT NULL,size INTEGER,mtime_ns INTEGER,content_hash TEXT,updated_at INTEGER NOT NULL);CREATE TABLE skill_buckets(bucket_id TEXT PRIMARY KEY,cwd TEXT NOT NULL,refreshed_at INTEGER NOT NULL,runtime_version TEXT,errors_json TEXT NOT NULL);CREATE TABLE bucket_skills(bucket_id TEXT NOT NULL REFERENCES skill_buckets(bucket_id) ON DELETE CASCADE,skill_id TEXT NOT NULL REFERENCES skill_records(skill_id) ON DELETE CASCADE,position INTEGER NOT NULL,PRIMARY KEY(bucket_id,skill_id));CREATE INDEX bucket_skills_position ON bucket_skills(bucket_id,position);''')
            db.execute('ALTER TABLE skill_records ADD COLUMN resolved_path TEXT')
            self.path.chmod(0o600)
            return db

    @staticmethod
    def _public(row):
        source = dict(row) if not isinstance(row, dict) else row
        value = source.get('skill') if isinstance(source.get('skill'), dict) else source
        return {
            'id': value.get('skill_id') or value.get('id'),
            'path': value.get('path'),
            'name': value.get('name'),
            'description': value.get('description', ''),
            'scope': value.get('scope'),
            'displayName': value.get('display_name') or value.get('displayName') or value.get('name'),
        }

    def read(self, cwd, query='', offset=0, limit=SKILL_PAGE_LIMIT, ids=None):
        bucket = self.bucket(cwd)
        query = (query or '').strip().casefold()
        ids = list(dict.fromkeys(ids or []))[:8]
        db = self._connect()
        try:
            meta = db.execute('SELECT * FROM skill_buckets WHERE bucket_id=?', (bucket,)).fetchone()
            if meta is None:
                return None
            sql = '''SELECT r.* FROM bucket_skills b
                     JOIN skill_records r ON r.skill_id=b.skill_id
                     WHERE b.bucket_id=? AND instr(r.search_text, ?)>0
                     ORDER BY b.position,r.skill_id LIMIT ? OFFSET ?'''
            rows = db.execute(sql, (bucket, query, limit, offset)).fetchall()
            selected = []
            if ids:
                marks = ','.join('?' for _ in ids)
                selected = db.execute(f'''SELECT r.* FROM bucket_skills b
                    JOIN skill_records r ON r.skill_id=b.skill_id
                    WHERE b.bucket_id=? AND b.skill_id IN ({marks}) ORDER BY b.position''',
                    [bucket, *ids]).fetchall()
            total = db.execute('''SELECT count(*) FROM bucket_skills b
                JOIN skill_records r ON r.skill_id=b.skill_id
                WHERE b.bucket_id=? AND instr(r.search_text, ?)>0''', (bucket, query)).fetchone()[0]
            errors = json.loads(meta['errors_json'] or '[]')
            return {
                'rows': [dict(row) for row in rows],
                'selected': [dict(row) for row in selected],
                'total': total, 'offset': offset, 'limit': limit,
                'refreshed_at': meta['refreshed_at'], 'bucket_id': bucket,
                'runtime_version': meta['runtime_version'], 'errors': errors,
            }
        finally:
            db.close()

    def write(self, cwd, skills, errors=None, runtime_version=None):
        bucket = self.bucket(cwd)
        now = int(time.time())
        records = []
        seen = set()
        for skill in skills:
            path = Path(skill['path'])
            if not path.is_absolute():
                path = Path(cwd) / path
            path = Path(os.path.abspath(path))
            identifier = hashlib.sha256(str(path).encode()).hexdigest()
            if identifier in seen:
                continue
            seen.add(identifier)
            size = mtime = content_hash = resolved_path = None
            try:
                resolved = path.resolve(strict=True)
                resolved_path = str(resolved)
                stat = resolved.stat()
                size, mtime = stat.st_size, stat.st_mtime_ns
                content_hash = hashlib.sha256(resolved.read_bytes()).hexdigest()
            except (OSError, RuntimeError):
                pass
            text = ' '.join(str(skill.get(key) or '') for key in ('name', 'displayName', 'description')).casefold()
            records.append((identifier, str(path), skill['name'], skill.get('displayName') or skill['name'],
                            skill.get('description', ''), skill.get('scope'), text, size, mtime, content_hash, now, resolved_path))
        db = self._connect()
        try:
            with db:
                db.executemany('''INSERT INTO skill_records(skill_id,path,name,display_name,description,scope,search_text,size,mtime_ns,content_hash,updated_at,resolved_path)
                    VALUES(?,?,?,?,?,?,?,?,?,?,?,?)
                    ON CONFLICT(skill_id) DO UPDATE SET path=excluded.path,name=excluded.name,display_name=excluded.display_name,
                      description=excluded.description,scope=excluded.scope,search_text=excluded.search_text,size=excluded.size,
                      mtime_ns=excluded.mtime_ns,content_hash=excluded.content_hash,updated_at=excluded.updated_at,resolved_path=excluded.resolved_path''', records)
                db.execute('''INSERT INTO skill_buckets(bucket_id,cwd,refreshed_at,runtime_version,errors_json)
                    VALUES(?,?,?,?,?) ON CONFLICT(bucket_id) DO UPDATE SET cwd=excluded.cwd,refreshed_at=excluded.refreshed_at,
                      runtime_version=excluded.runtime_version,errors_json=excluded.errors_json''',
                    (bucket, str(Path(cwd).resolve()), now, runtime_version, json.dumps(errors or [], ensure_ascii=False)))
                db.execute('DELETE FROM bucket_skills WHERE bucket_id=?', (bucket,))
                db.executemany('INSERT INTO bucket_skills(bucket_id,skill_id,position) VALUES(?,?,?)',
                               [(bucket, row[0], position) for position, row in enumerate(records)])
                db.execute('''DELETE FROM skill_records WHERE NOT EXISTS
                    (SELECT 1 FROM bucket_skills WHERE bucket_skills.skill_id=skill_records.skill_id)''')
            return bucket
        finally:
            db.close()

    def legacy(self):
        try:
            value = json.loads(self.legacy_path.read_text(encoding='utf-8'))
            return value if isinstance(value, list) and all(isinstance(item, dict) for item in value) else []
        except (OSError, ValueError):
            return []

    def validate(self, cwd, ids):
        ids = list(dict.fromkeys(ids))[:8]
        if not ids:
            return []
        bucket = self.bucket(cwd)
        db = self._connect()
        try:
            marks = ','.join('?' for _ in ids)
            rows = db.execute(f'''SELECT r.* FROM bucket_skills b JOIN skill_records r ON r.skill_id=b.skill_id
                WHERE b.bucket_id=? AND r.skill_id IN ({marks})''', [bucket, *ids]).fetchall()
            by_id = {row['skill_id']: dict(row) for row in rows}
            result = []
            for identifier in ids:
                row = by_id.get(identifier)
                if not row:
                    raise ValueError('Skill 不可用，请刷新列表')
                try:
                    path = Path(row['path']).resolve(strict=True)
                except (OSError, RuntimeError):
                    raise ValueError('Skill 不可用，请刷新列表') from None
                # Trust the exact file discovered by native skills/list, including
                # installed links and plugins outside CODEX_HOME. Do not silently
                # authorize a changed target during send-time cache refresh.
                if row['resolved_path'] is None:
                    raise ValueError('Skill 不可用，请刷新列表')
                if str(path) != row['resolved_path']:
                    raise SkillPathChanged('Skill 链接目标已变化，请刷新列表后重新选择')
                try:
                    stat = path.stat()
                    data = path.read_bytes()
                except OSError:
                    raise ValueError('Skill 不可用，请刷新列表') from None
                if row['size'] != stat.st_size or row['mtime_ns'] != stat.st_mtime_ns or row['content_hash'] != hashlib.sha256(data).hexdigest():
                    raise ValueError('Skill 已修改，请刷新列表')
                result.append(self._public({**row, 'path': str(path)}))
            return result
        finally:
            db.close()


class Catalog:
    @classmethod
    def normalize_models(cls, rows):
        """Public model schema shared by desktop and existing WSL runtimes."""
        result = []
        for row in rows:
            if not isinstance(row, dict) or row.get('hidden'):
                continue
            identifier = row.get('model') or row.get('id')
            if not isinstance(identifier, str) or not identifier.strip():
                continue
            result.append({'id': identifier, 'name': row.get('displayName') or identifier,
                           'description': row.get('description') or '',
                           'efforts': [e['reasoningEffort'] for e in row.get('supportedReasoningEfforts') or []
                                       if isinstance(e, dict) and e.get('reasoningEffort')],
                           'defaultEffort': row.get('defaultReasoningEffort'),
                           'isDefault': row.get('isDefault', False), 'fastTier': cls.fast_tier(row),
                           'defaultServiceTier': row.get('defaultServiceTier')})
        return result

    METHODS = {"initialize", "model/list", "skills/list", "config/read", "account/read", "getAuthStatus", "configRequirements/read"}

    def __init__(self, codex_home, executable=None, allow_background_refresh=True, auth_status_only=False,
                 observation_enabled=None, executable_getter=None):
        self.home = Path(codex_home)
        self.executable_getter = executable_getter
        self._automatic_runtime = not executable and executable_getter is None
        self._executable = Path(executable) if executable else None
        if self._automatic_runtime:
            self._executable = self._discover_runtime()
        self._runtime_source_stamp = self._desktop_runtime_stamp()
        self._runtime_directory_stamp = self._windows_runtime_stamp()
        self.cache = {}
        self.lock = threading.Lock()
        self.kind_locks = {'models': threading.Lock(), 'skills': threading.Lock()}
        self.kind_caches = {'models': {}, 'skills': {}}
        self.model_store = ModelStore(self.home)
        self.model_provider_aliases = {}
        self.model_refreshing = set()
        self.model_retry_at = {}
        self.model_refresh_lock = threading.Lock()
        self.model_timers = {}
        self.skill_store = SkillStore(self.home)
        self.skill_refreshing = set()
        self.allow_background_refresh = allow_background_refresh
        self.observation_enabled = observation_enabled or (lambda: True)
        self.auth_status_only = auth_status_only

    @property
    def executable(self):
        if self.executable_getter is not None:
            value = self.executable_getter()
            return Path(value) if value else None
        # A Windows updater can retain the old version while adding a new one.
        if self._automatic_runtime:
            stamp = self._windows_runtime_stamp()
            source_stamp = self._desktop_runtime_stamp()
            try:
                available = self._executable and self._executable.is_file()
            except OSError:
                return self._executable
            if not available or stamp != self._runtime_directory_stamp or source_stamp != self._runtime_source_stamp:
                discovered = self._discover_runtime()
                # A previously usable native download may now be incompatible
                # with a changed installation or a partially replaced group.
                if discovered or not available or (os.name == 'nt' and self._native_download()):
                    self._executable = discovered
                self._runtime_directory_stamp = self._windows_runtime_stamp()
                self._runtime_source_stamp = source_stamp
        return self._executable

    @executable.setter
    def executable(self, value):
        self.executable_getter = None
        self._automatic_runtime = not value
        self._executable = Path(value) if value else None
        self._runtime_directory_stamp = self._windows_runtime_stamp()
        self._runtime_source_stamp = self._desktop_runtime_stamp()

    def follow_runtime(self, previous, current):
        """Adopt a known installation update without replacing an explicit path."""
        previous = Path(previous) if previous else None
        if not self._automatic_runtime or self._executable != previous:
            return False
        from .desktop_runtime_selection import active_cli
        if not current:
            # Replacing an installed App can invalidate an executable mirror
            # without changing that file. Never retire a verified live owner.
            if not self._native_download() or active_cli(self.home) is not None:
                return False
            self._executable = self._runtime_directory_stamp = None
            return True
        current = active_cli(self.home) or Path(current)
        try:
            available = current.is_file()
        except OSError:
            return False
        if not available or current == self._executable:
            return False
        self._executable = current
        self._runtime_directory_stamp = self._windows_runtime_stamp()
        self._runtime_source_stamp = self._desktop_runtime_stamp()
        return True

    def _native_download(self):
        if os.name != 'nt' or not self._executable:
            return False
        from bridge.platforms.windows.discovery import is_cached_runtime
        return is_cached_runtime(self._executable, env=os.environ)

    def _discover_runtime(self):
        from .desktop_runtime_selection import active_cli
        return active_cli(self.home) or self.find_runtime()

    def _desktop_runtime_stamp(self):
        if not self._automatic_runtime:
            return None
        from .desktop_runtime_selection import record_stamp
        try:
            return record_stamp(self.home)
        except OSError:
            return getattr(self, '_runtime_source_stamp', None)

    def _windows_runtime_stamp(self):
        if os.name != 'nt' or not self._automatic_runtime or not self._executable:
            return None
        from bridge.platforms.windows.discovery import codex_runtime_stamp
        return codex_runtime_stamp(self._executable, getattr(self, '_runtime_directory_stamp', None), env=os.environ)

    def invalidate_models(self):
        with self.lock:
            self.cache.clear()
        with self.kind_locks['models']:
            self.kind_caches['models'].clear()
            self.model_provider_aliases.clear()
        with self.model_refresh_lock:
            for timer in self.model_timers.values():
                timer.cancel()
            self.model_timers.clear()
        try:
            self.model_store.clear()
        except (OSError, sqlite3.DatabaseError):
            logger.warning('Could not invalidate persisted model cache', exc_info=True)

    def stop_model_refresh(self):
        self.allow_background_refresh = False
        with self.model_refresh_lock:
            for timer in self.model_timers.values():
                timer.cancel()
            self.model_timers.clear()

    def _model_scope(self, cwd):
        """Fingerprint account and project configuration without guessing its provider."""
        files = []
        for name in ('auth.json', 'config.toml'):
            try:
                files.append(hashlib.sha256((self.home / name).read_bytes()).hexdigest())
            except OSError:
                files.append(None)
        project_files = []
        directory = Path(cwd).resolve()
        # Project layers can override model_provider and its auth/base URL.
        # Hash ancestor candidates conservatively; never cache another route
        # merely because CODEX_HOME and the project directory stayed the same.
        for parent in (directory, *directory.parents):
            path = parent/'.codex/config.toml'
            try:
                digest = hashlib.sha256(path.read_bytes()).hexdigest()
            except OSError:
                digest = None
            project_files.append((str(path), digest))
        variables = {name: hashlib.sha256(value.encode()).hexdigest()
                     for name, value in os.environ.items()
                     if name in ('CODEX_HOME', 'OPENAI_API_KEY', 'OPENAI_BASE_URL')
                     or name.endswith(('_API_KEY', '_AUTH_TOKEN', '_BEARER_TOKEN', '_BASE_URL'))}
        # Do not reuse catalogs cached before desktop requests stopped borrowing
        # gateway environment credentials.
        return ModelStore.key('codex-desktop-scope-v3', str(self.home.resolve()), str(directory), files, variables, project_files)

    def _model_provider(self, scope, provider):
        if provider:
            return provider
        if scope not in self.model_provider_aliases:
            record = None
            if self.model_store.path.is_file():
                try:
                    record = self.model_store.read(ModelStore.key('native-default-provider-v1', scope))
                except (OSError, sqlite3.DatabaseError, ValueError):
                    pass
            value = record[1].get('provider') if record and isinstance(record[1], dict) else None
            self.model_provider_aliases[scope] = value if isinstance(value, str) and value else None
        return self.model_provider_aliases[scope]

    def model_identity(self, cwd, provider, *, require_verified=False):
        scope = self._model_scope(cwd)
        resolved = self._model_provider(scope, provider)
        if require_verified and resolved is None:
            return None
        return ModelStore.key('codex-desktop-v3', scope, resolved)

    def _remember_model_provider(self, scope, raw):
        # Only the existing native config/read may resolve the default route.
        # No helper or network request is allowed merely to render an identity.
        provider = raw.get('_defaultProvider')
        if not isinstance(provider, str) or not provider:
            return
        self.model_provider_aliases[scope] = provider
        try:
            self.model_store.write(ModelStore.key('native-default-provider-v1', scope), {'provider': provider})
        except (OSError, sqlite3.DatabaseError):
            logger.warning('Could not persist native model provider identity', exc_info=True)

    def _start_model_refresh(self, cwd, provider, identity):
        if not self.allow_background_refresh or not self.observation_enabled():
            return
        with self.model_refresh_lock:
            if identity in self.model_refreshing or time.time() < self.model_retry_at.get(identity, 0):
                return
            self.model_refreshing.add(identity)
        def run():
            try:
                if self.allow_background_refresh and self.observation_enabled():
                    self.get_kind('models', cwd, refresh=True, provider=provider)
            except (CatalogError, OSError, ValueError):
                logger.warning('Background model refresh failed', exc_info=True)
            finally:
                with self.model_refresh_lock:
                    self.model_retry_at[identity] = time.time() + 60
                    self.model_refreshing.discard(identity)
                if self.allow_background_refresh and self.observation_enabled() and self.model_identity(cwd, provider) == identity:
                    try:
                        record = self.model_store.read(identity)
                    except (OSError, sqlite3.DatabaseError, ValueError):
                        record = None
                    self._schedule_model_refresh(cwd, provider, identity, record[0] if record else time.time(), retry=True)
        threading.Thread(target=run, daemon=True, name='codex-model-refresh').start()

    def _schedule_model_refresh(self, cwd, provider, identity, updated_at, retry=False, replace=False):
        if not self.allow_background_refresh or not self.observation_enabled():
            return
        with self.model_refresh_lock:
            if replace and identity in self.model_timers:
                self.model_timers.pop(identity).cancel()
            if identity in self.model_timers:
                return
            delay = max(60 if retry else 1, updated_at + MODEL_REFRESH_SECONDS - time.time())
            def due():
                with self.model_refresh_lock:
                    self.model_timers.pop(identity, None)
                if self.allow_background_refresh and self.observation_enabled() and self.model_identity(cwd, provider) == identity:
                    self._start_model_refresh(cwd, provider, identity)
            timer = threading.Timer(delay, due)
            timer.daemon = True
            self.model_timers[identity] = timer
            timer.start()

    @staticmethod
    def find_runtime():
        if sys.platform == 'linux':
            return Catalog.find_linux_runtime()
        if os.name == 'nt':
            from bridge.platforms.windows.discovery import cached_runtime_candidates, installed_runtime, can_execute
            local = Path(os.environ.get('LOCALAPPDATA', str(Path.home() / 'AppData/Local')))
            candidates = [local / 'Programs/Codex/resources/codex.exe',
                          local / 'Programs/ChatGPT/resources/codex.exe']
            for candidate in candidates:
                if candidate.is_file():
                    return installed_runtime(candidate, env=os.environ)
            try:
                result = subprocess.run(
                    ['powershell.exe', '-NoProfile', '-NonInteractive', '-Command',
                     '[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new(); '
                     'Get-AppxPackage OpenAI.Codex | Select-Object -ExpandProperty InstallLocation'],
                    capture_output=True, text=True, encoding='utf-8', timeout=10,
                    creationflags=subprocess.CREATE_NO_WINDOW)
                for folder in result.stdout.splitlines():
                    candidate = Path(folder.strip()) / 'app/resources/codex.exe'
                    if candidate.is_file():
                        return installed_runtime(candidate, env=os.environ)
            except (OSError, subprocess.TimeoutExpired):
                pass
            for candidate in cached_runtime_candidates():
                if candidate.is_file() and can_execute(candidate):
                    return candidate
            executable = shutil.which('codex.exe')
            return Path(executable) if executable else None
        for app in ("ChatGPT", "Codex"):
            candidate = Path('/Applications') / (app + '.app') / 'Contents/Resources/codex-cli/bin/codex'
            if candidate.is_file():
                return candidate
        executable = shutil.which('codex')
        return Path(executable) if executable else None

    @staticmethod
    def find_linux_runtime():
        # Prefer a desktop-bundled runtime; resolve symlinked launchers first.
        roots = []
        for name in ('chatgpt', 'codex'):
            launcher = shutil.which(name)
            if launcher:
                roots.append(Path(launcher).resolve().parent)
        roots.extend(Path(folder) for folder in
                     ('/opt/ChatGPT', '/opt/chatgpt', '/opt/Codex', '/opt/codex',
                      '/usr/lib/chatgpt', '/usr/lib/codex'))
        for root in roots:
            for relative in ('resources/codex-cli/bin/codex', 'resources/codex'):
                candidate = root / relative
                if candidate.is_file() and os.access(candidate, os.X_OK):
                    return candidate
        # Nonstandard packages can still use the explicit codexBin setting.
        executable = shutil.which('codex')
        return Path(executable) if executable else None

    @staticmethod
    def find_ssh_runtime(home):
        """Locate the App-managed SSH runtime without installing or starting a daemon."""
        home = Path(home)
        state = home / 'app-server-daemon'
        dedicated = home / 'packages/app-server-daemon'
        if os.path.lexists(dedicated / 'current') or any(os.path.lexists(state / name) for name in
                ('daemon.pid', 'daemon.stderr.log', 'daemon-updater.pid', 'daemon-updater.stderr.log')):
            root = dedicated
        elif any(os.path.lexists(state / name) for name in
                 ('app-server.pid', 'app-server.stderr.log', 'app-server-updater.pid', 'app-server-updater.stderr.log')):
            root = home / 'packages/standalone'
        else:
            root = dedicated
        for candidate in (root / 'current/bin/codex', root / 'current/codex'):
            if candidate.is_file() and os.access(candidate, os.X_OK):
                return str(candidate)
        fallback = shutil.which('codex') or str(Path.home() / '.local/bin/codex')
        if Path(fallback).is_file() and os.access(fallback, os.X_OK):
            return fallback
        return None

    def linux_permission_capabilities(self, cwd, reader):
        if sys.platform != 'linux':
            raise ValueError('Linux permission discovery is unavailable on this host')
        return self._fetch(cwd, kind='linux-permissions', request_timeout=5, permission_reader=reader)

    def _fetch(self, cwd, provider=None, kind='catalog', request_timeout=90, permission_reader=None):
        executable = self.executable
        if not executable:
            raise CatalogError("找不到桌面 App 的 Codex 运行时")
        env = dict(os.environ)
        env['CODEX_HOME'] = str(self.home)
        options = {'creationflags': subprocess.CREATE_NO_WINDOW} if os.name == 'nt' else {}
        try:
            # History can outlive its project directory. Only move the read-only
            # helper's launch directory; RPCs and cache keys retain the original cwd.
            launch_cwd = Path(cwd)
            while not launch_cwd.is_dir() and launch_cwd != launch_cwd.parent:
                launch_cwd = launch_cwd.parent
            process = subprocess.Popen([str(executable), 'app-server', '--listen', 'stdio://'], cwd=launch_cwd, env=env,
                                       stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                       text=True, encoding='utf-8', **options)
        except OSError as exc:
            raise CatalogError('无法启动 Codex 运行时，请检查运行配置中的程序路径、项目目录和访问权限') from exc
        messages = queue.Queue()
        def read():
            try:
                for line in process.stdout:
                    try:
                        messages.put(json.loads(line))
                    except ValueError:
                        continue
            finally:
                messages.put(None)
                process.stdout.close()
        reader = threading.Thread(target=read, daemon=True)
        reader.start()
        counter = 0
        def request(method, params, timeout=request_timeout):
            nonlocal counter
            if self.auth_status_only and method == 'account/read':
                # These callers need auth mode, not workspace routing discovery.
                # The native runtime remains authoritative and never exports tokens.
                return self.account_from_auth_status(request('getAuthStatus', {
                    'includeToken': False, 'refreshToken': False}, timeout=timeout))
            linux_permission_read = (sys.platform == 'linux' and kind == 'linux-permissions' and
                                     method in ('permissionProfile/list', 'experimentalFeature/list'))
            if method not in self.METHODS and not linux_permission_read:
                raise ValueError("目录接口只允许读取模型、Skill 与能力配置")
            counter += 1
            process.stdin.write(json.dumps({'id': counter, 'method': method, 'params': params}) + '\n')
            process.stdin.flush()
            deadline = time.monotonic() + timeout
            while True:
                try:
                    value = messages.get(timeout=max(.01, deadline - time.monotonic()))
                except queue.Empty as exc:
                    raise CatalogError("桌面模型/Skill 目录读取超时") from exc
                if value is None:
                    raise CatalogError("桌面目录查询已断开")
                if value.get('id') != counter:
                    if time.monotonic() >= deadline:
                        raise CatalogError("桌面目录读取超时")
                    continue
                if 'error' in value:
                    raise CatalogError(value['error'].get('message', '目录读取失败'))
                return value['result']
        started = time.monotonic()
        logger.info('catalog fetch start kind=%s executable=%s cwd=%s provider=%s', kind, executable, cwd, provider)
        try:
            request('initialize', {'clientInfo': {'name': 'codex_mobile_catalog', 'title': 'Mobile catalog', 'version': '0.2'},
                                   'capabilities': {'experimentalApi': True}})
            process.stdin.write('{"method":"initialized"}\n')
            process.stdin.flush()
            if kind == 'linux-permissions':
                return permission_reader(request, cwd)
            if kind == 'models':
                phase = time.monotonic();catalog = self.read_models(request, cwd, provider,
                    metadata_request=lambda method, params: request(method, params, timeout=2))
                logger.info('catalog models elapsed=%.3fs source=%s count=%d error=%r',
                            time.monotonic()-phase, catalog.get('modelSource'), len(catalog.get('models', [])), catalog.get('modelError'))
                logger.info('catalog fetch complete elapsed=%.3fs', time.monotonic()-started)
                return {**catalog, 'skillEntries': [],
                        'fastMode': self.fast_mode(request, cwd, provider) if catalog['modelSource'] == 'codex' else {'allowed': False}}
            if kind == 'skills':
                phase = time.monotonic()
                # A runtime busy with an active task can stall a Skill scan. Run
                # this request independently from models so the model picker is
                # never blocked by it.
                skills = self._dict(request('skills/list', {'cwds': [cwd], 'forceReload': False}, timeout=request_timeout))
                skill_entries = self._list(skills.get('data'))
                logger.info('catalog skills elapsed=%.3fs count=%d', time.monotonic()-phase, len(skill_entries))
                logger.info('catalog fetch complete elapsed=%.3fs', time.monotonic()-started)
                return {'models': [], 'kind': 'skills', 'skillEntries': skill_entries, 'fastMode': {'allowed': False},
                        'modelSource': 'codex'}
            phase = time.monotonic();catalog = self.read_models(request, cwd, provider,
                metadata_request=lambda method, params: request(method, params, timeout=2))
            logger.info('catalog models elapsed=%.3fs source=%s count=%d error=%r',
                        time.monotonic()-phase, catalog.get('modelSource'), len(catalog.get('models', [])), catalog.get('modelError'))
            phase = time.monotonic();skills = self._dict(request('skills/list', {'cwds': [cwd], 'forceReload': False}, timeout=request_timeout))
            skill_entries = self._list(skills.get('data'))
            logger.info('catalog skills elapsed=%.3fs count=%d', time.monotonic()-phase, len(skill_entries))
            phase = time.monotonic();fast = self.fast_mode(request, cwd, provider) if catalog['modelSource'] == 'codex' else {'allowed': False}
            logger.info('catalog fast-mode elapsed=%.3fs allowed=%s', time.monotonic()-phase, fast.get('allowed'))
            logger.info('catalog fetch complete elapsed=%.3fs', time.monotonic()-started)
            return {**catalog, 'kind': kind, 'skillEntries': skill_entries, 'fastMode': fast}
        except Exception:
            logger.exception('catalog fetch failed elapsed=%.3fs', time.monotonic()-started)
            raise
        finally:
            process.stdin.close()
            try:
                process.wait(timeout=2)
            except subprocess.TimeoutExpired:
                process.terminate()
                try:
                    process.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
            reader.join(timeout=1)

    @staticmethod
    def _dict(value):
        # 运行时配置与响应体里的可选子对象可能显式为 JSON null，不能只靠 .get(k, {}) 兜底。
        return value if isinstance(value, dict) else {}

    @staticmethod
    def _list(value):
        return value if isinstance(value, list) else []

    @staticmethod
    def _config(request, cwd):
        response = request('config/read', {'includeLayers': False, 'cwd': cwd})
        if not isinstance(response, dict) or not isinstance(response.get('config'), dict):
            raise CatalogError('无法确认模型接入配置，请重试')
        config = response['config']
        profiles = config.get('profiles')
        if profiles is not None and not isinstance(profiles, dict):
            raise CatalogError('无法确认模型接入配置，请重试')
        profile = Catalog._dict(profiles).get(config.get('profile'))
        if profile is not None and not isinstance(profile, dict):
            raise CatalogError('无法确认模型接入配置，请重试')
        return config, Catalog._dict(profile)

    @staticmethod
    def custom_provider(effective, provider=None):
        effective = Catalog._dict(effective)
        provider = provider or effective.get('model_provider') or 'openai'
        definition = Catalog._dict(Catalog._dict(effective.get('model_providers')).get(provider))
        # openai_base_url (and OPENAI_BASE_URL) only overrides routing. The
        # native account still decides whether that route uses ChatGPT or a key.
        return provider != 'openai' or any(definition.get(key) for key in
            ('base_url', 'env_key', 'experimental_bearer_token', 'http_headers',
             'env_http_headers', 'auth', 'gateway_oauth', 'query_params', 'aws'))

    @staticmethod
    def account_from_auth_status(status):
        # Preserve the distinction used by upstream model discovery and Fast mode.
        mode = status.get('authMethod')
        if 'authMethod' not in status or mode not in (None, 'apikey', 'chatgpt', 'chatgptAuthTokens'):
            raise CatalogError('无法确认 SSH 模型目录的认证类型')
        account = None if mode is None else {'type': 'apiKey' if mode == 'apikey' else 'chatgpt'}
        return {'account': account, 'requiresOpenaiAuth': status.get('requiresOpenaiAuth')}

    def read_models(self, request, cwd, provider=None, metadata_request=None, environment=None):
        # Desktop catalog reads have no verified owner environment. Only the
        # native CLI path supplies a verified environment explicitly.
        environment = {} if environment is None else environment
        config, profile = self._config(request, cwd)
        effective = {**config, **profile}
        default_provider = effective.get('model_provider') or 'openai'
        provider = provider or default_provider
        definition = self._dict(self._dict(effective.get('model_providers')).get(provider))
        if magpie_managed(config=effective) and provider == (effective.get('model_provider') or 'openai'):
            models, cursor = [], None
            for _ in range(10):
                response = request('model/list', {'cursor': cursor, 'limit': 100, 'includeHidden': False})
                if not isinstance(response, dict) or not isinstance(response.get('data'), list):
                    raise CatalogError('模型目录响应无效，请重试或手动填写模型')
                models.extend(self._list(response.get('data')))
                cursor = response.get('nextCursor')
                if not cursor:
                    break
            return {'models': models, 'modelSource': 'magpie', '_defaultProvider': default_provider,
                    'currentEffort': effective.get('model_reasoning_effort'), 'fastMode': {'allowed': False}}
        base = definition.get('base_url') or (effective.get('openai_base_url') or environment.get('OPENAI_BASE_URL') if provider == 'openai' else None)
        custom = self.custom_provider(effective, provider)
        # The runtime resolves explicit catalog paths and applies model visibility rules.
        configured_catalog = bool(effective.get('model_catalog_json')) and provider == (effective.get('model_provider') or 'openai')
        auth = {} if custom or configured_catalog else self._dict(self._dict(request('account/read', {'refreshToken': False})).get('account'))
        if not configured_catalog and (custom or auth.get('type') == 'apiKey'):
            result = {'models': [], 'modelSource': 'api', '_defaultProvider': default_provider,
                      'currentEffort': effective.get('model_reasoning_effort')}
            try:
                if any(definition.get(k) for k in ('auth', 'gateway_oauth', 'aws')):
                    raise ValueError('此 API 接入使用额外认证配置，请手动填写模型 ID')
                if not base and custom:
                    raise ValueError('未找到当前 API 地址，请检查接入配置')
                headers = {name.lower(): value for name, value in self._dict(definition.get('http_headers')).items()}
                for name, variable in self._dict(definition.get('env_http_headers')).items():
                    value = environment.get(variable)
                    if not value:
                        raise ValueError('未找到当前 API 认证请求头，请检查接入环境变量')
                    headers[name.lower()] = value
                key = (environment.get(definition['env_key'], '') if definition.get('env_key')
                       else definition.get('experimental_bearer_token') or '')
                if definition.get('env_key') and not key:
                    raise ValueError('未找到当前 API Key，请检查接入配置')
                if not key and (definition.get('requires_openai_auth') or (provider == 'openai' and not headers)):
                    try:
                        saved = json.loads((self.home/'auth.json').read_text(encoding='utf-8'))
                    except (OSError, ValueError):
                        saved = {}
                    key = saved.get('OPENAI_API_KEY') or environment.get('OPENAI_API_KEY', '')
                    if not key:
                        raise ValueError('未找到当前 API Key，请检查接入配置')
                base = base or 'https://api.openai.com/v1'
                endpoint = urlsplit(base)
                if (endpoint.scheme not in ('https', 'http') or not endpoint.hostname or
                        endpoint.username or endpoint.password or endpoint.query or endpoint.fragment):
                    raise ValueError('未找到当前 API 地址，请检查接入配置')
                if key and headers:
                    headers['authorization'] = 'Bearer ' + key
                options = {}
                if headers:
                    options['headers'] = headers
                if definition.get('query_params'):
                    options['query_params'] = definition.get('query_params')
                models = model_catalog(base, key, **options)
                # The upstream remains the authority for availability. Native
                # capabilities may fill missing metadata only for exact IDs;
                # never replace a failed upstream list with bundled models.
                if any(not row['efforts'] for row in models):
                    try:
                        response = self._dict((metadata_request or request)('model/list', {
                            'cursor': None, 'limit': 100, 'includeHidden': False}))
                        # model 字段显式为 null 时需回退到 id，且跳过 null 条目避免写入 None 键。
                        native = {model_id: row for row in self._list(response.get('data'))
                                  if isinstance(row, dict)
                                  for model_id in (row.get('model') or row.get('id'),) if model_id}
                        for row in models:
                            info = self._dict(native.get(row['id']))
                            if not row['efforts']:
                                row['efforts'] = [level['reasoningEffort']
                                                  for level in self._list(info.get('supportedReasoningEfforts'))
                                                  if isinstance(level, dict) and level.get('reasoningEffort')]
                                row['defaultEffort'] = info.get('defaultReasoningEffort')
                    except CatalogError:
                        pass  # Optional metadata must not discard a valid upstream list.
                result['models'] = [{'model': row['id'], 'displayName': row['name'],
                    'supportedReasoningEfforts': [{'reasoningEffort': effort} for effort in row['efforts']],
                    'defaultReasoningEffort': row.get('defaultEffort')} for row in models]
            except ValueError as exc:
                result['modelError'] = str(exc)
            return result
        models, cursor = [], None
        for _ in range(10):
            response = request('model/list', {'cursor': cursor, 'limit': 100, 'includeHidden': False})
            if not isinstance(response, dict) or not isinstance(response.get('data'), list):
                raise CatalogError('模型目录响应无效，请重试或手动填写模型')
            models.extend(self._list(response.get('data')))
            cursor = response.get('nextCursor')
            if not cursor:
                break
        return {'models': models, 'modelSource': 'codex', '_defaultProvider': default_provider,
                'currentEffort': effective.get('model_reasoning_effort')}

    @staticmethod
    def fast_mode(request, cwd, provider=None):
        # Return capability metadata only; credentials/config contents stay in the runtime.
        unavailable = {'allowed': False}
        try:
            config, profile = Catalog._config(request, cwd)
            effective = {**config, **profile}
            configured_provider = effective.get('model_provider') or 'openai'
            provider = provider or configured_provider
            configured_catalog = bool(effective.get('model_catalog_json')) and provider == configured_provider
            if not configured_catalog:
                if Catalog.custom_provider(effective, provider):
                    return unavailable
                auth = Catalog._dict(request('account/read', {'refreshToken': False}))
                if Catalog._dict(auth.get('account')).get('type') != 'chatgpt' or auth.get('requiresOpenaiAuth') is not True:
                    return unavailable
            response = request('configRequirements/read', {})
            if not isinstance(response, dict) or 'requirements' not in response:
                return unavailable
            requirements = response['requirements']
            if requirements is not None and not isinstance(requirements, dict):
                return unavailable
            requirements = Catalog._dict(requirements)
            if any(value is not None and not isinstance(value, dict) for value in (
                    config.get('features'), profile.get('features'), requirements.get('featureRequirements'))):
                return unavailable
            features = {**Catalog._dict(config.get('features')), **Catalog._dict(profile.get('features'))}
            allowed = (features.get('fast_mode') is not False and
                       Catalog._dict(requirements.get('featureRequirements')).get('fast_mode') is not False)
            return {'allowed': allowed, 'provider': provider, 'defaultServiceTier': effective.get('service_tier')}
        except CatalogError:
            # Older/offline runtimes still expose their existing model and Skill list.
            return unavailable

    @staticmethod
    def fast_tier(model):
        model = Catalog._dict(model)
        return next((tier['id'] for tier in Catalog._list(model.get('serviceTiers'))
                     if isinstance(tier, dict) and isinstance(tier.get('id'), str) and (tier['id'] in ('fast', 'priority') or
                         str(tier.get('name') or '').strip().lower() in ('fast', 'priority'))), None)

    def _runtime_version(self):
        try:
            stat = self.executable.stat()
            return f'{stat.st_size}:{stat.st_mtime_ns}'
        except OSError:
            return ''

    @staticmethod
    def _public_skill(row):
        return SkillStore._public(row)

    def _skill_output(self, rows, *, total, offset, limit, refreshed_at, bucket_id,
                      errors=None, state='fresh', selected=None, background=False, refresh_error=None):
        value = {
            'skills': [self._public_skill(row) for row in rows],
            'selectedSkills': [self._public_skill(row) for row in selected or []],
            'kind': 'skills', 'errors': list(errors or []), 'total': total,
            'offset': offset, 'limit': limit,
            'cache': {'state': state, 'updatedAt': refreshed_at, 'bucketId': bucket_id, 'backgroundRefresh': background},
        }
        if refresh_error:
            value['refreshError'] = refresh_error
        return value

    def _legacy_output(self, rows, bucket, ids=None):
        identifiers=set(ids or [])
        selected=[row for row in rows if row.get('id') in identifiers or row.get('skill_id') in identifiers]
        return self._skill_output(rows, total=len(rows), offset=0, limit=SKILL_PAGE_LIMIT,
                                  refreshed_at=0, bucket_id=bucket, state='legacy', selected=selected)

    def _start_skill_refresh(self, cwd, provider, bucket):
        if not self.allow_background_refresh or not self.observation_enabled() or bucket in self.skill_refreshing:
            return bucket in self.skill_refreshing
        self.skill_refreshing.add(bucket)
        def run():
            try:
                if not self.allow_background_refresh or not self.observation_enabled():
                    return
                raw = self._fetch(cwd, provider, 'skills', 90)
                skills, errors = self._skill_rows(raw, cwd)
                try:
                    self.skill_store.write(cwd, skills, errors, self._runtime_version())
                except (OSError, sqlite3.DatabaseError):
                    logger.warning('Could not persist background Skill bucket', exc_info=True)
                self.kind_caches['skills'][bucket] = (time.monotonic(), {'skills': skills, 'errors': errors})
            except Exception as exc:
                logger.warning('background Skill refresh failed: %s', exc)
            finally:
                self.skill_refreshing.discard(bucket)
        threading.Thread(target=run, daemon=True).start()
        return True

    @staticmethod
    def _skill_rows(raw, cwd):
        skills, errors = [], []
        for entry in raw.get('skillEntries', []):
            errors.extend(entry.get('errors', []))
            for skill in entry.get('skills', []):
                if not skill.get('enabled', True) or not skill.get('path'):
                    continue
                path = Path(skill['path'])
                if not path.is_absolute(): path = Path(cwd)/path
                path = Path(os.path.abspath(path))
                skills.append({'id': hashlib.sha256(str(path).encode()).hexdigest(), 'name': skill['name'],
                               'description': skill.get('description', ''), 'path': str(path),
                               'scope': skill.get('scope'), 'displayName': (skill.get('interface') or {}).get('displayName') or skill['name']})
        return skills, errors

    def get_kind(self, kind, cwd, refresh=False, provider=None, query='', offset=0,
                 limit=SKILL_PAGE_LIMIT, ids=None):
        if kind not in self.kind_locks:
            raise ValueError('未知目录类型')
        cwd = str(Path(cwd).resolve())
        offset = max(0, int(offset))
        limit = min(SKILL_MAX_PAGE_LIMIT, max(1, int(limit)))
        if kind == 'models':
            scope = self._model_scope(cwd)
            identity = self.model_identity(cwd, provider)
            try:
                persisted = self.model_store.read(identity)
            except (OSError, sqlite3.DatabaseError, ValueError):
                persisted = None
                logger.warning('Could not read model cache', exc_info=True)
            if persisted and not refresh:
                stale = time.time() - persisted[0] >= MODEL_REFRESH_SECONDS
                if stale:
                    self._start_model_refresh(cwd, provider, identity)
                else:
                    self._schedule_model_refresh(cwd, provider, identity, persisted[0])
                return {**ModelStore.directory(persisted[1]), 'kind': 'models', 'cache': {'state': 'stale' if stale else 'fresh', 'updatedAt': persisted[0], 'identity': identity}}
            with self.kind_locks[kind]:
                # A second request may have learned the native provider while this one waited.
                scope = self._model_scope(cwd)
                identity = self.model_identity(cwd, provider)
                if not refresh:
                    try:
                        persisted = self.model_store.read(identity)
                    except (OSError, sqlite3.DatabaseError, ValueError):
                        persisted = None
                    if persisted:
                        return {**ModelStore.directory(persisted[1]), 'kind': 'models', 'cache': {'state': 'fresh', 'updatedAt': persisted[0], 'identity': identity}}
                try:
                    raw = self._fetch(cwd, provider, kind)
                except CatalogError as exc:
                    if self._model_scope(cwd) != scope:
                        raise CatalogIdentityChanged('模型接入已变化，请重试') from exc
                    if persisted:
                        return {**ModelStore.directory(persisted[1]), 'kind': 'models', 'modelError': str(exc),
                                'cache': {'state': 'stale', 'updatedAt': persisted[0], 'identity': identity}}
                    return {'models': [], 'kind': 'models', 'modelError': str(exc),
                            'fastMode': {'allowed': False}, 'cache': {'state': 'unavailable', 'identity': identity}}
                if self._model_scope(cwd) != scope:
                    raise CatalogIdentityChanged('模型接入已变化，请重试')
                self._remember_model_provider(scope, raw)
                identity = self.model_identity(cwd, provider)
                models = self.normalize_models(raw['models'])
                value = {'models': models, 'kind': 'models', 'modelSource': raw.get('modelSource', 'codex'),
                         'fastMode': raw.get('fastMode', {'allowed': False}),
                         'modelError': raw.get('modelError'), 'currentModel': raw.get('currentModel'),
                         'currentEffort': raw.get('currentEffort')}
                if self.model_identity(cwd, provider) != identity:
                    raise CatalogIdentityChanged('模型接入已变化，请重试')
                if value.get('modelError') or not models:
                    value['modelError'] = value.get('modelError') or '模型目录暂不可用，可手动填写模型'
                    return ({**ModelStore.directory(persisted[1]), 'kind': 'models', 'modelError': value['modelError'],
                             'cache': {'state': 'stale', 'updatedAt': persisted[0], 'identity': identity}} if persisted else
                            {**value, 'cache': {'state': 'unavailable', 'identity': identity}})
                try:
                    updated_at = self.model_store.write(identity, ModelStore.directory(value))
                except (OSError, sqlite3.DatabaseError):
                    logger.warning('Could not persist model catalog', exc_info=True)
                    updated_at = time.time()
                self._schedule_model_refresh(cwd, provider, identity, updated_at, replace=True)
                return {**ModelStore.directory(value), 'kind': 'models',
                        'cache': {'state': 'fresh', 'updatedAt': updated_at, 'identity': identity}}

        bucket = self.skill_store.bucket(cwd)
        with self.kind_locks['skills']:
            cached = self.kind_caches['skills'].get(bucket)
            if cached and not refresh and time.monotonic() - cached[0] < 300:
                rows, errors = cached[1]['skills'], cached[1]['errors']
                text = (query or '').strip().casefold()
                filtered = [row for row in rows if text in ' '.join(str(row.get(key) or '') for key in ('name','displayName','description')).casefold()]
                page = filtered[offset:offset+limit]
                selected = [row for row in rows if row.get('id') in set(ids or [])]
                return self._skill_output(page, total=len(filtered), offset=offset, limit=limit,
                                          refreshed_at=int(time.time()), bucket_id=bucket, errors=errors,
                                          selected=selected)

            persisted = self.skill_store.read(cwd, query, offset, limit, ids)
            legacy = self.skill_store.legacy() if persisted is None else []
            if legacy and not refresh:
                self._start_skill_refresh(cwd, provider, bucket)
                return self._legacy_output(legacy, bucket, ids)
            if persisted is not None and not refresh:
                fresh = time.time() - persisted['refreshed_at'] < 300
                state = 'fresh' if fresh else 'stale'
                background = False if fresh else self._start_skill_refresh(cwd, provider, bucket)
                return self._skill_output(persisted['rows'], total=persisted['total'], offset=offset,
                                          limit=limit, refreshed_at=persisted['refreshed_at'], bucket_id=bucket,
                                          errors=persisted['errors'], state=state, selected=persisted['selected'],
                                          background=background)

            try:
                raw = self._fetch(cwd, provider, 'skills', 90)
            except CatalogError as exc:
                if refresh and persisted is not None:
                    return self._skill_output(persisted['rows'], total=persisted['total'], offset=offset,
                                              limit=limit, refreshed_at=persisted['refreshed_at'], bucket_id=bucket,
                                              errors=persisted['errors'], state='stale', selected=persisted['selected'],
                                              refresh_error=str(exc))
                if legacy:
                    return self._legacy_output(legacy, bucket, ids)
                raise
            skills, errors = self._skill_rows(raw, cwd)
            try:
                self.skill_store.write(cwd, skills, errors, self._runtime_version())
            except (OSError, sqlite3.DatabaseError):
                logger.warning('Could not persist Skill bucket', exc_info=True)
            self.kind_caches['skills'][bucket] = (time.monotonic(), {'skills': skills, 'errors': errors})
            text = (query or '').strip().casefold()
            filtered = [row for row in skills if text in ' '.join(str(row.get(key) or '') for key in ('name','displayName','description')).casefold()]
            page = filtered[offset:offset+limit]
            selected = [row for row in skills if row.get('id') in set(ids or [])]
            return self._skill_output(page, total=len(filtered), offset=offset, limit=limit,
                                      refreshed_at=int(time.time()), bucket_id=bucket, errors=errors, selected=selected)

    def validate_skills(self, cwd, ids, refresh=False):
        cwd = str(Path(cwd).resolve())
        ids = list(dict.fromkeys(ids))[:8]
        if not refresh:
            try:
                return self.skill_store.validate(cwd, ids)
            except SkillPathChanged:
                raise
            except ValueError:
                return self.validate_skills(cwd, ids, refresh=True)
        raw = self._fetch(cwd, None, 'skills', 90)
        skills, errors = self._skill_rows(raw, cwd)
        self.skill_store.write(cwd, skills, errors, self._runtime_version())
        self.kind_caches['skills'][self.skill_store.bucket(cwd)] = (time.monotonic(), {'skills': skills, 'errors': errors})
        return self.skill_store.validate(cwd, ids)

    def get(self, cwd, refresh=False, provider=None):
        cwd = str(Path(cwd).resolve())
        with self.lock:
            scope = self._model_scope(cwd)
            identity = self.model_identity(cwd, provider)
            key = (cwd, identity)
            cached = self.cache.get(key)
            if cached and not refresh and time.monotonic() - cached[0] < 300:
                value = copy.deepcopy(cached[1])
                try:
                    persisted = self.model_store.read(identity)
                except (OSError, sqlite3.DatabaseError, ValueError):
                    persisted = None
                if persisted:
                    value.update(ModelStore.directory(persisted[1]))
                    value['cache'] = {'state': 'stale' if time.time()-persisted[0] >= MODEL_REFRESH_SECONDS else 'fresh',
                                      'updatedAt': persisted[0], 'identity': identity}
                return value
            try:
                raw = self._fetch(cwd, provider)
            except CatalogError:
                self.cache.pop(key, None)
                raise
            if self._model_scope(cwd) != scope:
                raise CatalogIdentityChanged('模型接入已变化，请重试')
            self._remember_model_provider(scope, raw)
            identity = self.model_identity(cwd, provider)
            key = (cwd, identity)
            models = self.normalize_models(raw['models'])
            skills, errors = [], []
            for entry in raw['skillEntries']:
                errors.extend(entry.get('errors', []))
                for skill in entry.get('skills', []):
                    if not skill.get('enabled', True) or not skill.get('path'):
                        continue
                    path = skill['path']
                    skills.append({'id': hashlib.sha256(path.encode()).hexdigest(), 'name': skill['name'],
                                   'description': skill.get('description', ''), 'path': path,
                                   'scope': skill.get('scope'), 'displayName': (skill.get('interface') or {}).get('displayName') or skill['name']})
            value = {'models': models, 'skills': skills, 'errors': errors, 'fastMode': raw.get('fastMode', {'allowed': False}),
                     'modelSource': raw.get('modelSource', 'codex'), 'modelError': raw.get('modelError'),
                     'currentModel': raw.get('currentModel'), 'currentEffort': raw.get('currentEffort')}
            # The legacy combined endpoint uses the same directory as the picker;
            # only Skill results retain its short in-memory lifetime.
            value = {key: item for key, item in value.items() if item is not None}
            if value.get('modelError'):
                self.cache.pop(key, None)
            else:
                directory = ModelStore.directory(value)
                try:
                    updated_at = self.model_store.write(identity, directory)
                except (OSError, sqlite3.DatabaseError):
                    updated_at = time.time()
                value['cache'] = {'state': 'fresh', 'updatedAt': updated_at, 'identity': identity}
                self.cache[key] = (time.monotonic(), {**directory, 'skills': skills, 'errors': errors,
                                                     'cache': value['cache']})
            return value


def normalize_native_skills(raw, cwd):
    """Normalize enabled skills from the selected execution environment only."""
    rows, errors = [], []
    for entry in raw.get('data', []):
        if entry.get('cwd') != cwd:
            continue
        errors.extend(entry.get('errors') or [])
        for skill in entry.get('skills') or []:
            if not skill.get('enabled', True) or not skill.get('path') or not skill.get('name'):
                continue
            path = skill['path']
            rows.append({'id': hashlib.sha256(path.encode()).hexdigest(),
                         'path': path, 'name': skill['name'],
                         'description': skill.get('description', ''),
                         'scope': skill.get('scope'),
                         'displayName': (skill.get('interface') or {}).get('displayName') or skill['name']})
    return rows, errors
