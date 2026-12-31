"""Project-scoped file operations; importing this module never starts a process."""
import base64
from contextlib import contextmanager
import difflib
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import tempfile
import threading
import uuid
import zipfile
import time
import atexit

MAX_TRANSFER = 20 * 1024 * 1024
UPLOAD_CHUNK = 1024 * 1024
MAX_PREVIEW = 512 * 1024
GIT_PAGE_SIZE = 200
DIRECTORY_VIEW_LIMIT = 1000
IMAGES = {'.png': 'image/png', '.jpg': 'image/jpeg', '.jpeg': 'image/jpeg', '.gif': 'image/gif', '.webp': 'image/webp'}


def _windows_reparse_point(path):
    # Keep this payload self-contained for SSH. Python 3.9-3.11 have no
    # Path.is_junction(), but lstat exposes Windows reparse attributes.
    if os.name != 'nt':
        return False
    try:
        return bool(path.lstat().st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT)
    except FileNotFoundError:
        return False  # An upload may be creating a new ordinary file.


def download_range(size, etag, range_header='', if_range=''):
    """Only one byte range is supported; unsupported syntax is ignored."""
    result = {'status': 200, 'offset': 0, 'length': size, 'size': size, 'etag': etag}
    # We do not advertise Last-Modified: only an exact strong validator resumes.
    if if_range and if_range != etag:
        return result
    match = re.fullmatch(r'bytes=(\d*)-(\d*)', range_header)
    if not match or not any(match.groups()):
        return result
    first, last = match.groups()
    # Limit integer parsing independently of the host Python version.
    if len(first) > 20 or len(last) > 20:
        return {**result, 'status': 416, 'length': 0, 'contentRange': 'bytes */' + str(size)}
    if first:
        start = int(first)
        end = min(int(last), size - 1) if last else size - 1
    else:
        start, end = max(0, size - int(last)), size - 1
    if start >= size or end < start:
        return {**result, 'status': 416, 'length': 0, 'contentRange': 'bytes */' + str(size)}
    return {**result, 'status': 206, 'offset': start, 'length': end - start + 1,
            'contentRange': 'bytes %d-%d/%d' % (start, end, size)}


# At most two large-file/directory snapshots; private temporary handles, never public paths.
# Keep an immutable ZIP across Range requests rather than repacking every chunk.
_ARCHIVES = {}
_ARCHIVE_LOCK = threading.RLock()


def _expire_archives(all_entries=False):
    with _ARCHIVE_LOCK:
        for key, entry in list(_ARCHIVES.items()):
            if all_entries or time.monotonic() - entry['used'] > 1800:
                with entry['lock']:
                    entry['context'].__exit__(None, None, None)
                del _ARCHIVES[key]
        if _ARCHIVES and not all_entries:
            timer = threading.Timer(1800, _expire_archives); timer.daemon = True; timer.start()


atexit.register(_expire_archives, True)


class _RangeReader:
    def __init__(self, stream, remaining):
        self.stream, self.remaining = stream, remaining

    def read(self, size=-1):
        value = self.stream.read(self.remaining if size < 0 else min(size, self.remaining))
        self.remaining -= len(value)
        return value


@contextmanager
def _cached_transfer(key, create, range_header, if_range):
    with _ARCHIVE_LOCK:
        entry = _ARCHIVES.get(key)
        if not if_range or entry is None:
            first = not _ARCHIVES
            context = create()
            metadata, stream = context.__enter__()
            entry = {'context': context, 'metadata': metadata, 'stream': stream,
                     'used': time.monotonic(), 'lock': threading.RLock()}
            old = _ARCHIVES.pop(key, None)
            if old:
                with old['lock']: old['context'].__exit__(None, None, None)
            while len(_ARCHIVES) >= 2:
                oldest = min(_ARCHIVES, key=lambda k: _ARCHIVES[k]['used'])
                old = _ARCHIVES.pop(oldest)
                with old['lock']: old['context'].__exit__(None, None, None)
            _ARCHIVES[key] = entry
            if first:
                timer = threading.Timer(1800, _expire_archives); timer.daemon = True; timer.start()
        entry['used'] = time.monotonic()
        entry['lock'].acquire()
    try:
        metadata = entry['metadata']
        result = {**download_range(metadata['size'], metadata['etag'], range_header, if_range), 'name': metadata['name']}
        entry['stream'].seek(result['offset'])
        yield result, _RangeReader(entry['stream'], result['length'])
    finally:
        entry['lock'].release()


def display_absolute_path(path):
    """Presentation only; filesystem access keeps the validated native path."""
    if path[:8].lower() == '\\\\?\\unc\\':
        return '\\\\' + path[8:]
    if path.startswith('\\\\?\\') and re.match(r'^[A-Za-z]:\\', path[4:]):
        return path[4:]
    return path


def metadata_stamp(info):
    return info.st_dev, info.st_ino, info.st_mode, info.st_size, info.st_mtime_ns, info.st_ctime_ns


def _snapshot_info(directory, fd, name, opened):
    if fd is not None:
        return opened
    # Windows may report different ctime values for a handle and a path.
    # Only use the path stamp if it still describes the file we opened.
    named = (directory / name).lstat()
    if (not os.path.samestat(opened, named) or not stat.S_ISREG(named.st_mode)
            or opened.st_size != named.st_size or opened.st_mtime_ns != named.st_mtime_ns):
        raise ValueError('文件已变化，请刷新后重试')
    return named


def _has_git_component(parts):
    """Reject .git segments regardless of filesystem case sensitivity."""
    return any(part.rstrip(' .').casefold() == '.git' for part in parts)


def _rename_version(directory, name, info):
    # A selection guard only. Reopen the parent and recheck the entry on write.
    identity = (str(directory), name, metadata_stamp(info))
    return hashlib.sha256(os.fsencode(repr(identity))).hexdigest()[:24]


def _rename_exclusive(directory, fd, source, target):
    if os.name == 'nt':
        # Windows os.rename already refuses an existing destination.
        os.rename(directory/source, directory/target)
        return
    import ctypes
    import sys
    libc = ctypes.CDLL(None, use_errno=True)
    # POSIX rename alone would overwrite a destination created after a check.
    if sys.platform == 'darwin':
        rename, flag = getattr(libc, 'renameatx_np', None), 0x4  # RENAME_EXCL
    else:
        rename, flag = getattr(libc, 'renameat2', None), 1  # RENAME_NOREPLACE
    if fd is None or rename is None:
        raise ValueError('当前文件系统不支持安全重命名')
    if rename(fd, os.fsencode(source), fd, os.fsencode(target), flag):
        code = ctypes.get_errno()
        raise OSError(code, os.strerror(code))


def _view_response(result, previous, identity, *, allow_match=True):
    # Validate on the target host, after access checks. A match only skips
    # serializing a display payload, never the underlying read or a write.
    stamp = hashlib.sha256(json.dumps(identity, separators=(',', ':')).encode()).hexdigest()[:24]
    if allow_match and stamp == previous:
        result = {key: result[key] for key in ('version', 'keptDiffs') if key in result}
        result['unchanged'] = True
    result['viewVersion'] = stamp
    return result


class Workspace:
    def __init__(self, root):
        if not root or not Path(root).is_absolute():
            raise ValueError('此聊天尚未关联项目目录')
        self.root = Path(root).resolve(strict=True)
        if not self.root.is_dir():
            raise ValueError('项目目录不可用')

    @staticmethod
    def parts(path):
        if not isinstance(path, str) or len(path) > 4096 or any(ord(c) < 32 for c in path) or '\\' in path or ':' in path:
            raise ValueError('文件路径无效')
        parts = path.split('/') if path else []
        if any(p in ('', '.', '..') for p in parts):
            raise PermissionError('只能访问当前项目内的文件')
        return parts

    @contextmanager
    def directory(self, parts):
        # On POSIX, walk using directory handles so a renamed/replaced symlink
        # cannot redirect an in-flight read or upload outside the project.
        if os.open in os.supports_dir_fd and hasattr(os, 'O_NOFOLLOW'):
            fd = os.open(self.root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
            try:
                for part in parts:
                    nxt = os.open(part, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=fd)
                    os.close(fd); fd = nxt
                yield self.root.joinpath(*parts), fd
            finally:
                os.close(fd)
        else:
            path = self.root
            for part in parts:
                path = path / part
                if path.is_symlink() or getattr(path, 'is_junction', lambda: False)() or _windows_reparse_point(path):
                    raise PermissionError('暂不支持通过符号链接访问文件')
                if not path.exists():
                    raise FileNotFoundError('目录不存在')
                if not path.is_dir():
                    raise NotADirectoryError('路径不是目录')
            yield path, None

    @staticmethod
    def open_file(directory, fd, name, flags, mode=0o600):
        if fd is not None:
            return os.open(name, flags | os.O_NOFOLLOW | os.O_NONBLOCK, mode, dir_fd=fd)
        path = directory / name
        if path.is_symlink() or _windows_reparse_point(path):
            raise PermissionError('暂不支持通过符号链接访问文件')
        return os.open(path, flags | getattr(os, 'O_BINARY', 0), mode)

    @staticmethod
    def _children(directory, fd, hidden, search, project, reader):
        # Only cache names. Directory mtimes do not account for edits to
        # existing children, so even hits must stat each match without following.
        def stamp():
            info = os.fstat(fd) if fd is not None else directory.stat()
            return metadata_stamp(info)

        key = project, directory, hidden
        before = stamp() if reader else None
        cached = reader.directory(key, before) if reader else None
        if cached is not None:
            for name in cached:
                if search and search not in name.casefold(): continue
                try:
                    info = (os.stat(name, dir_fd=fd, follow_symlinks=False) if fd is not None
                            else (directory / name).lstat())
                except OSError:
                    continue
                yield name, info
            return
        names = [] if reader and not search else None
        size = 0
        with os.scandir(fd if fd is not None else directory) as entries:
            for count, entry in enumerate(entries, 1):
                if reader and count == DIRECTORY_VIEW_LIMIT + 1:
                    # Even a very selective search must not place a huge
                    # parent directory on an automatic refresh cycle.
                    names = None
                    reader.large = True
                name = entry.name
                if name.startswith('.bridge-upload-') or not hidden and name.startswith('.'): continue
                if search and search not in name.casefold(): continue
                if names is not None:
                    size += len(os.fsencode(name))
                    if len(names) >= DIRECTORY_VIEW_LIMIT or size > 65536:
                        names = None
                    else:
                        names.append(name)
                try:
                    # On Windows DirEntry.stat omits file IDs. Use the same
                    # no-follow lookup as cached listings, watches and rename.
                    info = (entry.stat(follow_symlinks=False) if fd is not None
                            else (directory / name).lstat())
                except OSError:
                    continue
                yield name, info
        if names is not None and before == stamp():
            reader.directory(key, before, tuple(names))

    def listing(self, path='', hidden=False, search='', offset=0, sort='name-asc', view=None, project_key=None, reader=None):
        parts = self.parts(path)
        if (not isinstance(search, str) or len(search) > 200 or type(offset) is not int or offset < 0
                or sort not in ('name-asc', 'name-desc', 'modified-asc', 'modified-desc', 'size-asc', 'size-desc')):
            raise ValueError('目录查询无效')
        if reader and (_has_git_component(parts) or display_absolute_path(self.root.anchor).startswith('\\\\')):
            reader = None
        rows = []
        with self.directory(parts) as (directory, fd):
            can_rename = not _has_git_component(parts)
            for name, info in self._children(directory, fd, hidden, search.casefold(), project_key or str(self.root), reader):
                kind = 'directory' if stat.S_ISDIR(info.st_mode) else 'file' if stat.S_ISREG(info.st_mode) else 'blocked'
                if os.name == 'nt' and info.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
                    kind = 'blocked'
                if reader and kind != 'blocked': reader.entry(name, info)
                rows.append({'name': name, 'path': '/'.join(parts + [name]), 'kind': kind,
                             'size': info.st_size if kind == 'file' else None, 'modified': info.st_mtime})
                if can_rename and kind != 'blocked' and not _has_git_component([name]):
                    rows[-1]['renameVersion'] = _rename_version(directory, name, info)
        field = sort.split('-')[0]
        rows.sort(key=lambda item: (item['name'].casefold() if field == 'name' else item[field] or 0,
                                   item['name'].casefold(), item['name']), reverse=sort.endswith('-desc'))
        rows.sort(key=lambda item: item['kind'] != 'directory')
        result = {'project': self.root.name, 'path': path, 'entries': rows[offset:offset + 200],
                  'total': len(rows), 'nextOffset': offset + 200 if len(rows) > offset + 200 else None, 'sort': sort}
        if reader: reader.listing(directory, offset, result['entries'], (project_key, hidden, search, sort))
        if view is None: return result
        # One validator covers every page that can be restored together.
        # Navigation beyond that window remains ordinary 200-row pagination.
        return _view_response(result, view, (str(self.root), project_key, path, hidden, search, sort,
                                             len(rows), rows[:DIRECTORY_VIEW_LIMIT]), allow_match=not offset)

    def info(self, path, reader=None):
        parts = self.parts(path)
        if not parts: raise ValueError('请选择文件')
        with self.directory(parts[:-1]) as (directory, fd):
            info = os.stat(parts[-1], dir_fd=fd, follow_symlinks=False) if fd is not None else (directory / parts[-1]).lstat()
            if stat.S_ISDIR(info.st_mode):
                # Re-walk the full directory using the same no-link boundary.
                with self.directory(parts):
                    return {'name': parts[-1], 'path': path, 'size': None, 'kind': 'directory',
                            'absolutePath': display_absolute_path(str(self.root.joinpath(*parts)))}
            handle = self.open_file(directory, fd, parts[-1], os.O_RDONLY)
            with os.fdopen(handle, 'rb') as stream:
                info = os.fstat(stream.fileno())
                if not stat.S_ISREG(info.st_mode): raise ValueError('仅支持普通文件')
                if reader and not _has_git_component(parts):
                    reader.preview(directory, fd, parts[-1], _snapshot_info(directory, fd, parts[-1], info))
                return {'name': parts[-1], 'path': path, 'size': info.st_size, 'kind': 'file',
                        'absolutePath': display_absolute_path(str(self.root.joinpath(*parts)))}

    def references(self, references):
        return resolve_references(self.root, references)

    @contextmanager
    def archive(self, path, range_header='', if_range='', limit=None):
        parts = self.parts(path)
        with self.directory(parts): pass
        with _cached_transfer(('directory', str(self.root), path), lambda: self._archive_snapshot(path), range_header, if_range) as value:
            yield value

    @contextmanager
    def _archive_snapshot(self, path):
        """Snapshot ZIP64 members on disk, without following links."""
        parts = self.parts(path)
        if not parts: raise ValueError('请选择文件夹')
        with tempfile.TemporaryFile(prefix='bridge-archive-') as snapshot:
            with zipfile.ZipFile(snapshot, 'w', compression=zipfile.ZIP_STORED, allowZip64=True) as archive:
                def walk(current, archive_path):
                    with self.directory(current) as (directory, fd):
                        archive.writestr(archive_path + '/', b'')
                        with os.scandir(fd if fd is not None else directory) as entries:
                            names = sorted(entry.name for entry in entries)
                        for name in names:
                            if name.startswith('.bridge-upload-'): continue
                            self.parts('/'.join(current + [name]))
                            target = directory / name
                            info = os.stat(name, dir_fd=fd, follow_symlinks=False) if fd is not None else target.lstat()
                            if stat.S_ISLNK(info.st_mode) or getattr(info, 'st_file_attributes', 0) & getattr(stat, 'FILE_ATTRIBUTE_REPARSE_POINT', 0x400) or getattr(target, 'is_junction', lambda: False)():
                                raise PermissionError('文件夹含链接或特殊文件，无法下载')
                            if stat.S_ISDIR(info.st_mode):
                                walk(current + [name], archive_path + '/' + name)
                            elif stat.S_ISREG(info.st_mode):
                                handle = self.open_file(directory, fd, name, os.O_RDONLY)
                                with os.fdopen(handle, 'rb') as source:
                                    before = os.fstat(source.fileno())
                                    if not stat.S_ISREG(before.st_mode): raise PermissionError('文件类型已变化')
                                    with archive.open(archive_path + '/' + name, 'w', force_zip64=True) as destination:
                                        while True:
                                            chunk = source.read(65536)
                                            if not chunk: break
                                            destination.write(chunk)
                                    after = os.fstat(source.fileno())
                                    if (before.st_size, before.st_mtime_ns, before.st_ctime_ns) != (after.st_size, after.st_mtime_ns, after.st_ctime_ns):
                                        raise ValueError('源文件已变化，请重新下载。')
                            else: raise PermissionError('文件夹含链接或特殊文件，无法下载')
                walk(parts, parts[-1])
            size = snapshot.tell(); snapshot.seek(0)
            digest = hashlib.sha256()
            while True:
                chunk = snapshot.read(65536)
                if not chunk: break
                digest.update(chunk)
            snapshot.seek(0)
            yield {**download_range(size, '"' + digest.hexdigest() + '"'), 'name': parts[-1] + '.zip'}, snapshot

    def working(self, path):
        return self.working_snapshot(path)[0]

    def working_snapshot(self, path):
        parts = self.parts(path)
        with self.directory(parts[:-1]) as (directory, fd):
            handle = self.open_file(directory, fd, parts[-1], os.O_RDONLY)
            with os.fdopen(handle, 'rb') as stream:
                info = os.fstat(stream.fileno())
                if not stat.S_ISREG(info.st_mode): raise ValueError('此文件类型暂不支持差异预览')
                data = stream.read(MAX_PREVIEW + 1)
                return (data if len(data) <= MAX_PREVIEW else None), _snapshot_info(directory, fd, parts[-1], info)

    def review_snapshot(self, path, before, after):
        """Internal only. Even over SSH, never return unrelated working bytes."""
        parts = self.parts(path)
        if not parts or _has_git_component(parts) or any(p.endswith((' ', '.')) for p in parts):
            return None

        def match(data):
            if data is not None and b'\0' not in data:
                oid = hashlib.sha1(b'blob %d\0' % len(data) + data).hexdigest()
                if oid in (before, after):
                    return data.decode('utf-8')

        try:
            result = match(self.working(path))
            if result is not None:
                return result
        except FileNotFoundError:
            pass
        # A later edit may have replaced the working copy. Look only at
        # this exact repository path, never at arbitrary refs from a patch.
        git = GitWorkspace(self)
        if git.repository_context()['available']:
            for prefix in (':', 'HEAD:'):
                try:
                    result = match(git.blob(prefix + git.prefix + path))
                except ValueError:
                    continue
                if result is not None:
                    return result
        return None

    def read(self, path, download=False, reader=None):
        parts = self.parts(path)
        if not parts: raise ValueError('请选择文件')
        with self.directory(parts[:-1]) as (directory, fd):
            handle = self.open_file(directory, fd, parts[-1], os.O_RDONLY)
            with os.fdopen(handle, 'rb') as stream:
                info = os.fstat(stream.fileno())
                if not stat.S_ISREG(info.st_mode): raise ValueError('仅支持普通文件')
                if reader and not _has_git_component(parts):
                    reader.preview(directory, fd, parts[-1], _snapshot_info(directory, fd, parts[-1], info))
                if download and info.st_size > MAX_TRANSFER: raise ValueError('文件超过 20 MB 下载限制')
                limit = MAX_TRANSFER if download or Path(path).suffix.lower() in IMAGES else MAX_PREVIEW
                data = stream.read(limit + 1)
        result = {'name': parts[-1], 'path': path, 'size': info.st_size, 'modified': info.st_mtime, 'kind': 'binary'}
        if len(data) > limit:
            if download: raise ValueError('文件超过 20 MB 下载限制')
            return result
        if download:
            return {**result, 'data': base64.b64encode(data).decode()}
        if Path(path).suffix.lower() in IMAGES:
            return {**result, 'kind': 'image', 'mime': IMAGES[Path(path).suffix.lower()], 'data': base64.b64encode(data).decode()}
        try:
            text = data.decode('utf-8-sig')
            if '\x00' not in text: return {**result, 'kind': 'text', 'text': text}
        except UnicodeDecodeError:
            pass
        return result

    @contextmanager
    def download(self, path, range_header='', if_range='', limit=MAX_TRANSFER):
        try:
            # Large local files are hashed once, then served from their immutable
            # disk snapshot. Revalidate path/type/version before every range.
            parts = self.parts(path)
            if not parts: raise ValueError('请选择文件')
            with self.directory(parts[:-1]) as (directory, fd):
                handle = self.open_file(directory, fd, parts[-1], os.O_RDONLY)
                try: info = os.fstat(handle)
                finally: os.close(handle)
            if not stat.S_ISREG(info.st_mode): raise ValueError('仅支持普通文件')
            if limit is not None and info.st_size > limit: raise ValueError('文件超过 %d MB 下载限制' % (limit // 1024 // 1024))
            if info.st_size > MAX_TRANSFER:
                stamp = (info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns)
                with _cached_transfer(('file', str(self.root), path, stamp), lambda: self._download(path, '', '', limit), range_header, if_range) as value:
                    yield value
            else:
                with self._download(path, range_header, if_range, limit) as value:
                    yield value
        except PermissionError:
            raise
        except OSError as error:
            raise ValueError('文件不可访问，请刷新目录后重试') from error

    @contextmanager
    def _download(self, path, range_header, if_range, limit):
        parts = self.parts(path)
        if not parts: raise ValueError('请选择文件')
        # A private disk snapshot binds the validator to exactly the bytes sent,
        # even if an editor replaces or writes the source during the response.
        with tempfile.TemporaryFile(prefix='bridge-download-') as snapshot:
            with self.directory(parts[:-1]) as (directory, fd):
                handle = self.open_file(directory, fd, parts[-1], os.O_RDONLY)
                with os.fdopen(handle, 'rb') as stream:
                    before = os.fstat(stream.fileno())
                    if not stat.S_ISREG(before.st_mode): raise ValueError('仅支持普通文件')
                    if limit is not None and before.st_size > limit: raise ValueError('文件超过 %d MB 下载限制' % (limit // 1024 // 1024))
                    def copy_range(selection):
                        digest, size = hashlib.sha256(), 0
                        stream.seek(0); snapshot.seek(0); snapshot.truncate()
                        while True:
                            chunk = stream.read(65536)
                            if not chunk: break
                            end = size + len(chunk)
                            if limit is not None and end > limit: raise ValueError('文件超过 %d MB 下载限制' % (limit // 1024 // 1024))
                            digest.update(chunk)
                            left = max(size, selection['offset'])
                            right = min(end, selection['offset'] + selection['length'])
                            if right > left: snapshot.write(chunk[left - size:right - size])
                            size = end
                        after = os.fstat(stream.fileno())
                        if ((before.st_size, before.st_mtime_ns, before.st_ctime_ns) !=
                                (after.st_size, after.st_mtime_ns, after.st_ctime_ns) or size != before.st_size):
                            raise ValueError('文件正在变化，请稍后重新下载')
                        return '"sha256-' + digest.hexdigest() + '"'
                    # Hash all bytes, but normally retain only the requested
                    # chunk. No file-sized allocation or repeated full snapshot.
                    selection = download_range(before.st_size, '', range_header)
                    etag = copy_range(selection)
                    result = download_range(before.st_size, etag, range_header, if_range)
                    if result['length'] != selection['length'] or result['offset'] != selection['offset']:
                        result['etag'] = copy_range(result)
            result['name'] = parts[-1]
            snapshot.seek(0)
            yield result, snapshot

    def rename(self, path, name, version):
        parts = self.parts(path)
        if (not parts or not isinstance(name, str) or not name.strip() or self.parts(name) != [name]
                or name == parts[-1] or len('/'.join(parts[:-1]+[name])) > 4096
                or os.name == 'nt' and (name.endswith((' ', '.')) or Path(name).is_reserved())):
            raise ValueError('文件名无效')
        if _has_git_component(parts + [name]) or any(p.startswith('.bridge-upload-') for p in parts + [name]):
            raise PermissionError('此位置不支持重命名')
        with self.directory(parts[:-1]) as (directory, fd):
            source = parts[-1]
            info = (os.stat(source, dir_fd=fd, follow_symlinks=False) if fd is not None
                    else (directory/source).lstat())
            if not (stat.S_ISREG(info.st_mode) or stat.S_ISDIR(info.st_mode)) or _windows_reparse_point(directory/source):
                raise PermissionError('此位置不支持重命名')
            if version != _rename_version(directory, source, info):
                raise ValueError('文件或文件夹已变化，请刷新目录后重试')
            try:
                _rename_exclusive(directory, fd, source, name)
            except FileExistsError:
                raise ValueError('同名文件或文件夹已存在') from None
        return {'name': name, 'path': '/'.join(parts[:-1]+[name])}

    def upload(self, path, encoded, limit=MAX_TRANSFER, upload_id=None, action='', offset=0, total=0, digest='', owner=''):
        if upload_id is not None:
            return self.upload_chunk(path, encoded, limit, upload_id, action, offset, total, digest, owner)
        parts = self.parts(path)
        if not parts or _has_git_component(parts): raise PermissionError('请选择项目内的普通文件位置')
        try: data = base64.b64decode(encoded, validate=True)
        except (ValueError, TypeError): raise ValueError('上传内容无效') from None
        if len(data) > limit: raise ValueError('文件超过上传大小设置')
        with self.directory(parts[:-1]) as (directory, fd):
            temporary = '.bridge-upload-' + uuid.uuid4().hex
            handle = self.open_file(directory, fd, temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL)
            try:
                with os.fdopen(handle, 'wb') as stream:
                    stream.write(data); stream.flush(); os.fsync(stream.fileno())
                try:
                    # Publish only a complete file; link fails if the destination exists.
                    if fd is not None: os.link(temporary, parts[-1], src_dir_fd=fd, dst_dir_fd=fd, follow_symlinks=False)
                    else: os.link(directory / temporary, directory / parts[-1])
                except FileExistsError:
                    existing = self.open_file(directory, fd, parts[-1], os.O_RDONLY)
                    with os.fdopen(existing, 'rb') as stream:
                        same = stat.S_ISREG(os.fstat(stream.fileno()).st_mode)
                        for index in range(0, len(data), 65536):
                            if stream.read(65536) != data[index:index + 65536]: same = False; break
                        same = same and not stream.read(1)
                    if same:
                        return {'name': parts[-1], 'path': path, 'size': len(data), 'existing': True}
                    raise ValueError('同名文件已存在，请修改上传文件名') from None
            finally:
                if fd is not None: os.unlink(temporary, dir_fd=fd)
                else: (directory / temporary).unlink()
        return {'name': parts[-1], 'path': path, 'size': len(data), 'existing': False}

    def upload_chunk(self, path, encoded, limit, upload_id, action, offset, total, digest, owner):
        """Bounded transactions also run as this standalone payload over SSH/WSL."""
        parts = self.parts(path)
        if not parts or _has_git_component(parts): raise PermissionError('请选择项目内的普通文件位置')
        if (not isinstance(upload_id, str) or not re.fullmatch(r'[0-9a-f-]{36}', upload_id)
                or str(uuid.UUID(upload_id)) != upload_id or action not in ('start', 'append', 'finish', 'cancel')
                or type(total) is not int or not 0 <= total <= 1048576 * 1024 * 1024
                or type(offset) is not int or not 0 <= offset <= total
                or not isinstance(owner, str) or not re.fullmatch('[0-9a-f]{64}', owner)
                or not isinstance(digest, str) or not re.fullmatch('[0-9a-f]{64}', digest)):
            raise ValueError('分块上传参数无效')
        if action != 'cancel' and total > limit: raise ValueError('文件超过上传大小设置')
        if not isinstance(encoded, str) or len(encoded) > (UPLOAD_CHUNK + 2) // 3 * 4:
            raise ValueError('上传分块超过 1 MiB')
        try: data = base64.b64decode(encoded, validate=True)
        except (ValueError, TypeError): raise ValueError('上传内容无效') from None
        if len(data) > UPLOAD_CHUNK or action != 'append' and data:
            raise ValueError('上传分块无效')
        if action == 'append' and (offset % UPLOAD_CHUNK or not data
                or len(data) != min(UPLOAD_CHUNK, total - offset) or hashlib.sha256(data).hexdigest() != digest):
            raise ValueError('上传分块不完整或校验失败')
        stage = '.bridge-upload-' + upload_id
        with self.directory(parts[:-1]) as (directory, fd):
            def mkdir(name):
                if fd is not None: os.mkdir(name, 0o700, dir_fd=fd)
                else: (directory / name).mkdir(mode=0o700)
            def rmdir(name):
                if fd is not None: os.rmdir(name, dir_fd=fd)
                else: (directory / name).rmdir()
            try: mkdir(stage + '.lock')
            except FileExistsError: raise ValueError('此文件的上传操作尚未结束，请稍后重试') from None
            try:
                parent = os.fstat(fd) if fd is not None else directory.stat()
                manifest = {'version': 1, 'root': str(self.root), 'path': path,
                            'parent': [parent.st_dev, parent.st_ino], 'owner': owner, 'total': total}
                created = False
                if action == 'start':
                    try: mkdir(stage); created = True
                    except FileExistsError: pass
                elif not (directory / stage).exists():
                    if action == 'cancel': return {'cancelled': True}
                    raise ValueError('上传暂存不存在，请重新选择文件')
                stage_info = os.stat(stage, dir_fd=fd, follow_symlinks=False) if fd is not None else (directory / stage).lstat()
                if (not stat.S_ISDIR(stage_info.st_mode) or _windows_reparse_point(directory / stage)
                        or os.name != 'nt' and (stage_info.st_uid != os.getuid() or stage_info.st_mode & 0o077)):
                    raise PermissionError('上传暂存目录身份无效')
                @contextmanager
                def stage_directory():
                    if fd is None:
                        with self.directory(parts[:-1] + [stage]) as value: yield value
                    else:
                        handle = os.open(stage, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=fd)
                        try: yield directory / stage, handle
                        finally: os.close(handle)
                with stage_directory() as (staging, stage_fd):
                    opened = os.fstat(stage_fd) if stage_fd is not None else staging.lstat()
                    if (opened.st_dev, opened.st_ino) != (stage_info.st_dev, stage_info.st_ino):
                        raise PermissionError('上传暂存目录身份已变化')
                    if created:
                        handle = self.open_file(staging, stage_fd, 'manifest.json', os.O_WRONLY | os.O_CREAT | os.O_EXCL)
                        with os.fdopen(handle, 'w') as stream:
                            json.dump(manifest, stream); stream.flush(); os.fsync(stream.fileno())
                        os.close(self.open_file(staging, stage_fd, 'data', os.O_WRONLY | os.O_CREAT | os.O_EXCL))
                    handle = self.open_file(staging, stage_fd, 'manifest.json', os.O_RDONLY)
                    with os.fdopen(handle, 'r') as stream:
                        info = os.fstat(stream.fileno())
                        if (not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or os.name != 'nt' and
                                (info.st_uid != os.getuid() or info.st_mode & 0o077)):
                            raise PermissionError('上传暂存身份无效')
                        saved = json.loads(stream.read(16384))
                    if saved != manifest: raise PermissionError('上传目标、账号或目录已变化，请重新选择文件')
                    cleanup = action == 'cancel'
                    result = {'name': parts[-1], 'path': path, 'size': total}
                    if action != 'cancel':
                        handle = self.open_file(staging, stage_fd, 'data', os.O_RDWR)
                        with os.fdopen(handle, 'r+b') as stream:
                            info = os.fstat(stream.fileno())
                            if (not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or info.st_size > total or os.name != 'nt' and
                                    (info.st_uid != os.getuid() or info.st_mode & 0o077)):
                                raise PermissionError('上传暂存文件身份无效')
                            if action == 'append':
                                if offset < info.st_size:
                                    stream.seek(offset)
                                    if offset + len(data) > info.st_size or stream.read(len(data)) != data:
                                        raise ValueError('上传分块与已保存内容不一致')
                                elif offset == info.st_size:
                                    try:
                                        stream.seek(offset); stream.write(data); stream.flush(); os.fsync(stream.fileno())
                                    except BaseException:
                                        stream.truncate(offset); raise
                                else: raise ValueError('上传分块顺序无效')
                            if action == 'finish':
                                if offset != total or info.st_size != total: raise ValueError('上传尚未完整，未保存目标文件')
                                stream.seek(0); chain, sha = bytes(32), hashlib.sha256()
                                while True:
                                    block = stream.read(UPLOAD_CHUNK)
                                    if not block: break
                                    sha.update(block); chain = hashlib.sha256(chain + hashlib.sha256(block).digest()).digest()
                                after = os.fstat(stream.fileno())
                                stamp = lambda value: (value.st_dev, value.st_ino, value.st_size, value.st_mtime_ns, value.st_ctime_ns)
                                if stage_fd is not None:
                                    named = os.stat('data', dir_fd=stage_fd, follow_symlinks=False)
                                else:
                                    # Windows lstat may expose creation time where
                                    # fstat exposes change time. Compare like handles,
                                    # retaining identity, content and timestamp checks.
                                    named_handle = self.open_file(staging, None, 'data', os.O_RDONLY)
                                    try: named = os.fstat(named_handle)
                                    finally: os.close(named_handle)
                                if chain.hex() != digest or stamp(info) != stamp(after) or stamp(after) != stamp(named):
                                    raise ValueError('上传完整性校验失败，未保存目标文件')
                                result['sha256'] = sha.hexdigest()
                            result['offset'] = os.fstat(stream.fileno()).st_size
                        if action == 'finish':
                            try:
                                if fd is not None:
                                    os.link('data', parts[-1], src_dir_fd=stage_fd, dst_dir_fd=fd, follow_symlinks=False)
                                else: os.link(staging / 'data', directory / parts[-1])
                                result['existing'] = False
                            except FileExistsError:
                                handle = self.open_file(directory, fd, parts[-1], os.O_RDONLY)
                                with os.fdopen(handle, 'rb') as stream:
                                    before = os.fstat(stream.fileno())
                                    if not stat.S_ISREG(before.st_mode): raise PermissionError('仅支持普通文件')
                                    sha = hashlib.sha256()
                                    while True:
                                        block = stream.read(65536)
                                        if not block: break
                                        sha.update(block)
                                    after = os.fstat(stream.fileno())
                                if (before.st_size != total or sha.hexdigest() != result['sha256']
                                        or (before.st_size, before.st_mtime_ns, before.st_ctime_ns) !=
                                           (after.st_size, after.st_mtime_ns, after.st_ctime_ns)):
                                    raise ValueError('同名文件已存在，请修改上传文件名')
                                result['existing'] = True
                            cleanup = True
                    if cleanup:
                        for name in ('data', 'manifest.json'):
                            if stage_fd is not None: os.unlink(name, dir_fd=stage_fd)
                            else: (staging / name).unlink()
                if cleanup: rmdir(stage)
                return {'cancelled': True} if action == 'cancel' else result
            finally:
                rmdir(stage + '.lock')



class GitWorkspace:
    """Project Git inspection and explicitly requested local Git operations."""
    def __init__(self, workspace):
        self.workspace = workspace
        self.environment = {key: value for key, value in os.environ.items() if not key.startswith('GIT_')}
        self.environment.update(GIT_OPTIONAL_LOCKS='0', GIT_TERMINAL_PROMPT='0', GIT_NO_LAZY_FETCH='1', LC_ALL='C')
        self.command = ['git', '--no-pager', '--no-optional-locks', '--literal-pathspecs',
                        '-c', 'core.fsmonitor=false', '-c', 'core.untrackedCache=false', '-c', 'protocol.allow=never']
        self.write_command = ['git', '--no-pager', '--literal-pathspecs', '-c', 'core.fsmonitor=false',
                              '-c', 'protocol.allow=never', '-c', 'gc.auto=0']
        # Status may otherwise run a repository's clean/process filter on dirty files.
        code, keys, truncated = self.run(['config', '--name-only', '--get-regexp', r'^filter\..*\.(clean|process|required)$'])
        if code not in (0, 1) or truncated: raise ValueError('无法读取 Git 配置，请在电脑上检查仓库')
        for key in keys.decode('utf-8', 'replace').splitlines():
            self.command += ['-c', key + ('=false' if key.endswith('.required') else '=')]

    def run(self, args, limit=2 * 1024 * 1024, write=False, message=None):
        source = tempfile.TemporaryFile(dir=self.gitdir) if message is not None else None
        if source: source.write(message.encode('utf-8')); source.seek(0)
        try:
            process = subprocess.Popen((self.write_command if write else self.command) + args, cwd=self.workspace.root, env=self.environment,
                                       stdin=source if source else subprocess.DEVNULL, stdout=subprocess.DEVNULL if write else subprocess.PIPE, stderr=subprocess.DEVNULL)
        except FileNotFoundError:
            raise ValueError('此电脑或 SSH 服务器未安装 Git') from None
        finally:
            if source: source.close()
        expired = threading.Event()
        def timeout():
            expired.set()
            try: process.kill()
            except OSError: pass
        timer = threading.Timer(30 if write else 10, timeout); timer.start()
        try:
            data = b'' if write else process.stdout.read(limit + 1)
            truncated = len(data) > limit
            if truncated: process.kill()
            code = process.wait()
            if expired.is_set(): raise ValueError('Git 操作结果未确认，请刷新状态和历史后再决定是否重试' if write else 'Git 读取超时，请在电脑上检查仓库后重试')
            return code, data[:limit], truncated
        finally:
            timer.cancel()
            if process.stdout: process.stdout.close()
            if process.poll() is None: process.kill(); process.wait()

    def status_records(self, fingerprint=None, path='.'):
        # Status must be complete for mutation fingerprints. Spool Git's output
        # instead of interrupting a healthy command at the transport byte limit.
        with tempfile.TemporaryFile() as output:
            try:
                process = subprocess.Popen(self.command + ['status', '--porcelain=v2', '--branch', '-z',
                    '--untracked-files=all', '--renames', '--ignore-submodules=dirty', '--', path],
                    cwd=self.workspace.root, env=self.environment, stdin=subprocess.DEVNULL,
                    stdout=output, stderr=subprocess.DEVNULL)
            except FileNotFoundError:
                raise ValueError('此电脑或 SSH 服务器未安装 Git') from None
            try:
                try:
                    code = process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    raise ValueError('Git 状态读取超时，请稍后刷新或在电脑上检查仓库') from None
                if code:
                    raise ValueError('Git 状态无法读取，请检查仓库和目录访问权限')
                output.seek(0)
                pending = b''
                while True:
                    chunk = output.read(64 * 1024)
                    if not chunk: break
                    if fingerprint is not None: fingerprint.update(chunk)
                    records = (pending + chunk).split(b'\0')
                    pending = records.pop()
                    for record in records:
                        yield record.decode('utf-8', 'surrogateescape')
                if pending:
                    raise ValueError('Git 状态记录不完整，请刷新后重试')
            finally:
                if process.poll() is None:
                    process.kill(); process.wait()

    def _status_entries(self, headers, records):
        for record in records:
            if not record: continue
            if record.startswith('# '):
                key, _, value = record[2:].partition(' '); headers[key] = value; continue
            kind = record[0]; old = None; submodule = False
            if kind == '?': path, xy = record[2:], '??'
            elif kind in ('1', '2', 'u'):
                parts = record.split(' ', {'1': 8, '2': 9, 'u': 10}[kind]); path, xy = parts[-1], parts[1]
                submodule = parts[2].startswith('S')
                if kind == '2': old = next(records)
            else: continue
            if not path.startswith(self.prefix): continue
            relative = path[len(self.prefix):]
            yield {'path': relative, 'oldPath': old[len(self.prefix):] if old and old.startswith(self.prefix) else None,
                   'index': xy[0], 'worktree': xy[1], 'conflict': kind == 'u', 'untracked': kind == '?',
                   'submodule': submodule}, record

    @staticmethod
    def status_counts(entries):
        return {'total': len(entries), 'conflict': sum(e['conflict'] for e in entries),
                'staged': sum(not e['conflict'] and not e['untracked'] and e['index'] != '.' for e in entries),
                'unstaged': sum(not e['conflict'] and not e['untracked'] and e['worktree'] != '.' for e in entries),
                'untracked': sum(e['untracked'] for e in entries)}

    def scan_status(self, known):
        # A complete, read-only observation. Each consumer projects its own
        # filters and page. Mutations always run fresh scans under their lock.
        context = self._repository_scope(with_gitdir=True)
        if not context['available']: return context
        fingerprint = hashlib.sha256()
        headers, entries = {}, []
        kept = set()
        for entry, record in self._status_entries(headers, self.status_records(fingerprint)):
            if known: entry['_record'] = record
            entries.append(entry)
        entries.sort(key=lambda entry: entry['path'].casefold())
        ahead = headers.get('branch.ab', '').split()
        for name in ('index', 'HEAD', 'MERGE_HEAD', 'CHERRY_PICK_HEAD', 'REVERT_HEAD'):
            try: fingerprint.update((self.gitdir / name).read_bytes())
            except FileNotFoundError: pass
        for entry in entries:
            try:
                info = (self.workspace.root / entry['path']).lstat()
                fingerprint.update(str((entry['path'], info.st_mtime_ns, info.st_ctime_ns, info.st_size)).encode('utf-8', 'replace'))
            except FileNotFoundError:
                info = None
            if known:
                record = entry.pop('_record')
                if kept != known:
                    kept.update(known.intersection(self._diff_versions(entry, record, info).values()))
        snapshot = fingerprint.hexdigest()
        counts = self.status_counts(entries)
        operation = 'merge' if (self.gitdir / 'MERGE_HEAD').exists() else 'other' if any((self.gitdir / name).exists() for name in ('rebase-merge', 'rebase-apply', 'CHERRY_PICK_HEAD', 'REVERT_HEAD')) else None
        return {'available': True, 'project': self.workspace.root.name, 'repository': context['repository'], 'scope': context['scope'], 'branch': headers.get('branch.head', ''),
                'version': snapshot, 'operation': operation, 'commit': headers.get('branch.oid', ''),
                'upstream': headers.get('branch.upstream'), 'ahead': int(ahead[0]) if ahead else None,
                'behind': -int(ahead[1]) if ahead else None, 'entries': entries, 'counts': counts,
                **({'keptDiffs': sorted(kept)} if known else {})}

    def status(self, limit=None, offset=0, section='all', untracked_path='', collapse_untracked=False, version=None,
               known_diffs=(), reader=None):
        if (limit is not None and (type(limit) is not int or not 1 <= limit <= GIT_PAGE_SIZE)
                or type(offset) is not int or offset < 0
                or section not in ('all', 'staged', 'unstaged', 'untracked', 'conflict')
                or type(collapse_untracked) is not bool):
            raise ValueError('Git 列表分页参数无效')
        if not isinstance(untracked_path, str):
            raise ValueError('未跟踪目录无效')
        if untracked_path:
            untracked_path = '/'.join(self.workspace.parts(untracked_path.rstrip('/'))) + '/'
        known = set(known_diffs)
        state = reader.status(self, known) if reader else self.scan_status(known)
        if not state['available']: return state
        snapshot = state['version']
        if version is not None and version != snapshot:
            raise ValueError('仓库已发生变化，请刷新并核对后继续查看')
        entries = state['entries']
        if untracked_path:
            entries = [e for e in entries if e['untracked'] and e['path'].startswith(untracked_path)]
        if section == 'conflict':
            entries = [e for e in entries if e['conflict']]
        elif section == 'untracked':
            entries = [e for e in entries if e['untracked']]
        elif section in ('staged', 'unstaged'):
            entries = [e for e in entries if not e['conflict'] and not e['untracked']
                       and e['index' if section == 'staged' else 'worktree'] != '.']
        view_counts = self.status_counts(entries)
        if collapse_untracked and not untracked_path and len(entries) > GIT_PAGE_SIZE:
            grouped, visible = {}, []
            for entry in entries:
                if not entry['untracked'] or '/' not in entry['path']:
                    visible.append(entry); continue
                directory = entry['path'].split('/', 1)[0] + '/'
                if directory not in grouped:
                    grouped[directory] = {**entry, 'path': directory, 'directory': True, 'count': 0}
                    visible.append(grouped[directory])
                grouped[directory]['count'] += 1
            entries = sorted(visible, key=lambda e: e['path'].casefold())
        total = len(entries)
        if limit is not None and offset >= total:
            offset = ((total - 1) // limit) * limit if total else 0
        page = entries[offset:offset + limit] if limit is not None else entries
        return {**state, 'entries': [dict(item) for item in page] if reader else page,
                'viewCounts': view_counts, 'total': total, 'offset': offset,
                'nextOffset': offset + len(page) if limit is not None and offset + len(page) < total else None,
                'untrackedPath': untracked_path, 'section': section}

    def _repository_scope(self, *, with_gitdir=False):
        # Porcelain v2 already reports HEAD. Keep path discovery in one call
        # and reject ambiguous line boundaries before using either path.
        flags = ['--absolute-git-dir'] if with_gitdir else []
        code, top, truncated = self.run(['rev-parse', '--show-toplevel', *flags])
        if code: return {'available': False, 'message': '当前项目不是 Git 工作区，或仓库不可访问'}
        if truncated or top.count(b'\n') != 1 + len(flags) or not top.endswith(b'\n'):
            raise ValueError('无法读取 Git 仓库位置')
        if with_gitdir:
            top, gitdir = top[:-1].split(b'\n')
            self.gitdir = Path(os.fsdecode(gitdir))
        repository = Path(os.fsdecode(top.rstrip(b'\n'))).resolve()
        relative = self.workspace.root.relative_to(repository).as_posix()
        self.prefix = '' if relative == '.' else relative + '/'
        return {'available': True, 'repository': repository.name, 'scope': relative, 'path_prefix': self.prefix}

    def repository_context(self):
        """Prepare the repository boundary without enumerating working-tree changes."""
        scope = self._repository_scope()
        if not scope['available']: return scope
        code, gitdir, _ = self.run(['rev-parse', '--absolute-git-dir'])
        if code: raise ValueError('无法读取 Git 仓库位置')
        self.gitdir = Path(os.fsdecode(gitdir.rstrip(b'\n')))
        code, head, _ = self.run(['rev-parse', '--verify', 'HEAD'])
        commit = head.decode('ascii', 'ignore').strip() if code == 0 else '(initial)'
        return {**scope, 'commit': commit}

    def blob(self, spec):
        code, data, truncated = self.run(['cat-file', 'blob', spec], MAX_PREVIEW)
        if truncated: return None
        if code: raise ValueError('文件状态已变化或 Git 对象不可用，请刷新 Git 面板')
        return data

    def _diff_versions(self, entry, record, info):
        # Display hints only. The write path still fingerprints the entire
        # repository twice, including changes outside the visible page.
        if entry['submodule']: return {}
        context = (str(self.workspace.root), self.prefix, entry['path'], entry['oldPath'])
        def tag(section, source):
            return hashlib.sha256(repr((context, section, source)).encode()).hexdigest()[:24]
        file_id = None if info is None else (info.st_dev, info.st_ino, info.st_mode, info.st_size,
                                              info.st_mtime_ns, info.st_ctime_ns)
        if entry['untracked'] or entry['conflict']:
            section = 'untracked' if entry['untracked'] else 'conflict'
            return {section: tag(section, (record, file_id))}
        fields = record.split(' ', 8)
        versions = {}
        if entry['index'] != '.':
            versions['staged'] = tag('staged', (entry['index'], fields[3:5], fields[6:8]))
        if entry['worktree'] != '.':
            versions['unstaged'] = tag('unstaged', (entry['worktree'], fields[4:6], fields[7], file_id))
        return versions

    def _diff_entry(self, path):
        def lookup(target):
            records = self._status_entries({}, self.status_records(path=target))
            return next(((entry, row) for entry, row in records if entry['path'] == path), (None, None))
        if not self._repository_scope()['available']: return None, None
        entry, record = lookup(path)
        # A pathspec can hide the other half of a staged rename. Recheck
        # additions and deletions within the original project boundary.
        if entry and entry['index'] in ('A', 'D'): return lookup('.')
        return entry, record

    def diff(self, path, section, versioned=False):
        if not self.workspace.parts(path): raise ValueError('文件路径无效')
        if section not in ('staged', 'unstaged', 'untracked', 'conflict'): raise ValueError('Git 差异类型无效')
        entry, record = self._diff_entry(path)
        if not entry: raise ValueError('文件状态已变化，请刷新 Git 面板')
        valid = ('conflict' if entry['conflict'] else 'untracked' if entry['untracked'] else None)
        if (valid and section != valid) or (not valid and (section not in ('staged', 'unstaged') or entry['index' if section == 'staged' else 'worktree'] == '.')):
            raise ValueError('文件状态已变化，请刷新 Git 面板')
        result = {'path': path, 'section': section, 'oldPath': entry['oldPath'], 'kind': 'diff'}
        if entry['submodule']: return {**result, 'kind': 'submodule'}
        info = None
        if section in ('untracked', 'conflict'):
            before = b''
            after, info = self.workspace.working_snapshot(path)
        else:
            # Use the Git object IDs from the verified status row. HEAD and
            # the index may move between reading the row and opening a blob.
            head, index = record.split(' ', 8)[6:8]
            if section == 'staged':
                added = entry['index'] == 'A' or (entry['index'] in ('R', 'C') and not entry['oldPath'])
                before = b'' if added else self.blob(head)
                after = b'' if entry['index'] == 'D' else self.blob(index)
            else:
                before = b'' if entry['worktree'] == 'A' else self.blob(index)
                if entry['worktree'] == 'D': after = b''
                else: after, info = self.workspace.working_snapshot(path)
        if versioned:
            result['diffVersion'] = self._diff_versions(entry, record, info)[section]
        return self.text_diff(before, after, result)

    @staticmethod
    def text_diff(before, after, result):
        if before is None or after is None: return {**result, 'kind': 'large'}
        try:
            if b'\0' in before or b'\0' in after: return {**result, 'kind': 'binary'}
            old, new = before.decode('utf-8'), after.decode('utf-8')
        except UnicodeDecodeError: return {**result, 'kind': 'binary'}
        if result.get('section') == 'conflict': return {**result, 'kind': 'conflict', 'text': new}
        old_lines, new_lines = old.splitlines(keepends=True), new.splitlines(keepends=True)
        if len(old_lines) + len(new_lines) > 8000: return {**result, 'kind': 'large'}
        lines = difflib.unified_diff(old_lines, new_lines, fromfile=result.get('oldPath') or result['path'], tofile=result['path'], n=3)
        text = ''.join(line if line.endswith('\n') else line + '\n\\ No newline at end of file\n' for line in lines)
        return {**result, 'text': text, 'metadataOnly': not text}


    def require_repository(self):
        state = self.status()
        if not state['available']: raise ValueError(state['message'])
        return state

    @staticmethod
    def revision(value):
        if not isinstance(value, str) or not re.fullmatch(r'[0-9a-f]{40}|[0-9a-f]{64}', value):
            raise ValueError('提交标识无效，请刷新历史')
        return value

    def history(self, limit=40, ref='all'):
        state = self.repository_context()
        if not state['available']: raise ValueError(state['message'])
        if not isinstance(limit, int) or not 1 <= limit <= 1000 or ref not in ('all', 'current'):
            raise ValueError('历史查询无效')
        revisions = ['--all'] if ref == 'all' else []
        if state['commit'] != '(initial)': revisions.append('HEAD')
        elif ref == 'current': return {'commits': [], 'hasMore': False}
        code, raw, truncated = self.run(['log', '--topo-order', '-n', str(limit + 1),
            '--format=%H%x00%P%x00%an%x00%aI%x00%s%x00%D', '-z', *revisions, '--'])
        if code or truncated: raise ValueError('历史记录不可读取或过大，请在电脑上检查仓库')
        fields = raw.decode('utf-8', 'replace').split('\0')
        if fields[-1] == '': fields.pop()
        commits = []
        for start in range(0, len(fields), 6):
            oid, parents, author, date, subject, refs = fields[start:start + 6]
            commits.append({'id': oid, 'parents': parents.split(), 'author': author, 'date': date,
                            'subject': subject, 'refs': refs})
        return {'commits': commits[:limit], 'hasMore': len(commits) > limit, 'scope': state['scope']}

    def commit_detail(self, revision, first_diff=False):
        self.revision(revision)
        context = self.repository_context()
        if not context['available']: raise ValueError(context['message'])
        code, raw, truncated = self.run(['show', '-s', '--format=%H%x00%P%x00%an%x00%aI%x00%B', revision, '--'], MAX_PREVIEW)
        if code or truncated: raise ValueError('提交详情不可读取')
        oid, parents, author, date, message = raw.decode('utf-8', 'replace').split('\0', 4)
        parents = parents.split()
        comparison = [parents[0], oid] if parents else ['--root', oid]
        code, raw, truncated = self.run(['diff-tree', '--no-commit-id', '--raw', '--no-abbrev', '-z', '-r', '-M', *comparison, '--', '.'])
        if code or truncated: raise ValueError('此提交的文件列表过大或不可读取')
        tokens = iter(raw.decode('utf-8', 'replace').split('\0')); entries = []
        for header in tokens:
            if not header: continue
            old_mode, mode, old_id, new_id, change = header[1:].split(' ')
            path = next(tokens); old = None
            if change.startswith(('R', 'C')): old, path = path, next(tokens)
            if not path.startswith(self.prefix): continue
            entries.append({'path': path[len(self.prefix):], 'oldPath': old[len(self.prefix):] if old and old.startswith(self.prefix) else None,
                            'change': change[0], 'oldId': old_id if not old or old.startswith(self.prefix) else '0' * len(old_id),
                            'newId': new_id, 'submodule': old_mode == '160000' or mode == '160000'})
        detail = {'id': oid, 'parents': parents, 'author': author, 'date': date, 'message': message.rstrip(), 'entries': entries}
        if first_diff and entries:
            try:
                detail['firstDiff'] = self._entry_diff(entries[0])
            except (ValueError, PermissionError) as error:
                # A missing blob must not hide the rest of a readable commit.
                detail['firstDiffError'] = str(error)
        return detail

    def historical_diff(self, revision, path):
        self.workspace.parts(path)
        detail = self.commit_detail(revision)
        entry = next((entry for entry in detail['entries'] if entry['path'] == path), None)
        if not entry: raise ValueError('文件不属于此提交的项目变更')
        return self._entry_diff(entry)

    def _entry_diff(self, entry):
        # Both callers select from the server's project-scoped diff-tree. No
        # client-supplied object ID can authorize reading a blob.
        path = entry['path']
        self.workspace.parts(path)
        result = {'path': path, 'oldPath': entry['oldPath'], 'kind': 'diff'}
        if entry['submodule']: return {**result, 'kind': 'submodule'}
        before = b'' if set(entry['oldId']) == {'0'} else self.blob(entry['oldId'])
        after = b'' if set(entry['newId']) == {'0'} else self.blob(entry['newId'])
        return self.text_diff(before, after, result)

    def branches(self, *, state=None):
        if state is None: state = self.require_repository()
        code, raw, truncated = self.run(['for-each-ref', '--sort=refname', '--format=%(refname:short)%00%(objectname)%00%(upstream:short)', 'refs/heads/'])
        if code or truncated: raise ValueError('无法读取分支列表')
        entries = []
        for line in raw.decode('utf-8', 'replace').splitlines():
            name, oid, upstream = line.split('\0')
            entries.append({'name': name, 'id': oid, 'upstream': upstream, 'current': name == state['branch']})
        return {'branches': entries}

    @contextmanager
    def mutation_lock(self):
        # Shared across HTTP workers and separate SSH Python processes.
        with (self.gitdir / 'codex-mobile-workbench.lock').open('a+b') as lock:
            if os.name == 'nt':
                import msvcrt
                lock.seek(0); lock.write(b'0'); lock.flush(); lock.seek(0)
                try: msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
                except OSError: raise ValueError('另一个 Git 操作正在执行，请稍后刷新') from None
            else:
                import fcntl
                try: fcntl.flock(lock.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
                except OSError: raise ValueError('另一个 Git 操作正在执行，请稍后刷新') from None
            try: yield
            finally:
                if os.name == 'nt': lock.seek(0); msvcrt.locking(lock.fileno(), msvcrt.LK_UNLCK, 1)
                else: fcntl.flock(lock.fileno(), fcntl.LOCK_UN)

    def mutate(self, action, version, path='', branch='', message='', limit=None, known_diffs=(), reader=None):
        if limit is not None and (type(limit) is not int or not 1 <= limit <= GIT_PAGE_SIZE):
            raise ValueError('Git 列表分页参数无效')
        allowed = ('stage', 'unstage', 'stage-all', 'unstage-all', 'commit', 'create-branch', 'switch-branch', 'merge', 'abort-merge')
        if action not in allowed: raise ValueError('不支持此 Git 操作')
        self.require_repository()
        with self.mutation_lock():
            state = self.require_repository()
            if not isinstance(version, str) or version != state['version']:
                raise ValueError('仓库已发生变化，请刷新并核对后重新操作')
            if state['operation'] == 'other': raise ValueError('仓库正在变基或拣选，请先在电脑上完成该操作')
            if action in ('commit', 'create-branch', 'switch-branch', 'merge', 'abort-merge') and state['scope'] != '.':
                raise ValueError('此操作影响整个仓库，请在仓库根目录对应的聊天中操作')
            if action in ('stage', 'unstage'):
                parts = self.workspace.parts(path)
                if not parts or _has_git_component(parts): raise ValueError('请选择项目中的变更文件')
                entry = next((e for e in state['entries'] if e['path'] == path), None)
                if not entry or entry['submodule']: raise ValueError('文件状态已变化或为子模块，请刷新后在电脑上处理')
                # Existing parent components must not redirect staging outside the project.
                if action == 'stage':
                    try:
                        with self.workspace.directory(parts[:-1]): pass
                    except FileNotFoundError:
                        if entry['worktree'] != 'D': raise
                paths = [path]
                if action == 'unstage' and entry['oldPath']: paths.append(entry['oldPath'])
            else: paths = ['.']
            if action.startswith('stage'):
                command = ['add', '-A', '--', *paths]
            elif action.startswith('unstage'):
                # In an unborn repository, remove only index entries; preserve even
                # worktree files edited again after their first staging.
                command = ['restore', '--staged', '--source=HEAD', '--', *paths] if state['commit'] != '(initial)' else ['rm', '-r', '-f', '--cached', '--ignore-unmatch', '--', *paths]
            elif action == 'commit':
                if state['branch'] == '(detached)': raise ValueError('当前为分离 HEAD，请先创建分支再提交')
                if any(e['conflict'] for e in state['entries']): raise ValueError('请先解决冲突并暂存文件')
                if state['operation'] != 'merge' and not any(not e['untracked'] and e['index'] != '.' for e in state['entries']): raise ValueError('请先暂存需要提交的文件')
                if not isinstance(message, str) or not message.strip() or len(message.encode('utf-8')) > 16000 or '\0' in message:
                    raise ValueError('请填写提交说明（最多 16 KB）')
                command = ['commit', '--file=-']
            elif action == 'abort-merge':
                if state['operation'] != 'merge': raise ValueError('当前没有可中止的合并')
                command = ['merge', '--abort']
            else:
                if state['operation']: raise ValueError('请先完成或中止当前合并')
                if state['entries']: raise ValueError('请先提交或在电脑上保存未提交的改动，再操作分支')
                if not isinstance(branch, str) or not branch or len(branch) > 200 or branch.startswith('-'):
                    raise ValueError('分支名称无效')
                code, normalized, _ = self.run(['check-ref-format', '--branch', branch])
                if code or normalized.decode('utf-8', 'replace').strip() != branch: raise ValueError('分支名称无效')
                names = {entry['name'] for entry in self.branches()['branches']}
                if action == 'create-branch':
                    if branch in names: raise ValueError('同名分支已存在')
                    command = ['switch', '-c', branch]
                else:
                    if branch not in names or branch == state['branch']: raise ValueError('请选择另一个已存在的本地分支')
                    command = ['switch', '--no-guess', branch] if action == 'switch-branch' else ['merge', '--no-edit', '--no-stat', '--no-autostash', 'refs/heads/' + branch]
            code, _, truncated = self.run(command, write=True, message=message if action == 'commit' else None)
            if reader and not code and not truncated:
                reader.git(self.workspace.root)
            result = self.status(limit=limit, collapse_untracked=limit is not None, known_diffs=known_diffs)
            if code or truncated:
                if action == 'merge' and result.get('operation') == 'merge':
                    return {'outcome': 'conflict' if any(e['conflict'] for e in result['entries']) else 'merge-pending',
                            'message': '合并尚未完成，请检查变更；可解决冲突后提交，或中止本次合并。', 'state': result}
                raise ValueError('Git 操作未完成或结果未确认。请刷新状态和历史；如无变化，请在电脑上检查 Git 身份、签名、hooks 或仓库锁后重试。')
            labels = {'stage': '已暂存文件', 'unstage': '已取消暂存', 'stage-all': '已暂存项目变更', 'unstage-all': '已取消项目暂存',
                      'commit': '已提交到本地分支', 'create-branch': '已创建并切换分支', 'switch-branch': '已切换分支', 'merge': '分支已合并', 'abort-merge': '已中止合并'}
            return {'outcome': 'success', 'message': labels[action], 'state': result}


def host_operation(root, action, params, history_path=None, reader=None):
    """Explicit host file browsing, upload and rename. Other writes keep their project root."""
    if action not in ('list', 'info', 'preview', 'download', 'download-stream', 'archive-stream', 'upload', 'rename'):
        raise PermissionError('宿主机文件浏览仅支持读取')
    params = dict(params)
    params.pop('scope')
    value = params.pop('path', '')
    if not isinstance(value, str) or len(value) > 4096 or any(ord(c) < 32 for c in value):
        raise ValueError('文件路径无效')
    project = Path(root).resolve() if root and Path(root).is_absolute() else None
    start = project or (Path(history_path).parent.resolve() if history_path and Path(history_path).is_absolute() else None)
    path = Path(value) if value else start
    if path is None:
        raise ValueError('此聊天的记录目录暂不可用')
    if not path.is_absolute():
        if start is None or path.drive:
            raise ValueError('请输入完整目录路径')
        path = start/path
    if (os.name == 'nt' and display_absolute_path(path.anchor).startswith('\\\\')
            and (project is None or display_absolute_path(path.anchor).casefold() != display_absolute_path(project.anchor).casefold())):
        raise PermissionError('只能浏览本机磁盘或当前项目的共享目录')
    anchor = Path(path.anchor)
    if action == 'rename' and (not value or path == anchor or start and start.is_relative_to(path)):
        raise PermissionError('此位置不支持重命名')
    relative = path.relative_to(anchor).as_posix() if path != anchor else ''
    Workspace.parts(relative)  # Do not normalize away traversal or follow links.
    params['path'] = relative
    if action == 'list' and 'view' in params:
        params['project_key'] = str(project) if project else ''
    if action == 'info' and not relative:
        result = {'name': path.anchor, 'path': '', 'size': None, 'kind': 'directory'}
    else:
        if reader and (project is None or project == anchor or not path.is_relative_to(project)):
            reader = None
        result = operate(str(anchor), action, params, reader=reader)
    if not isinstance(result, dict) or result.get('unchanged'):
        return result  # Keep the existing streaming context manager intact.
    if action == 'rename':
        path = path.with_name(result['name'])
    absolute = display_absolute_path(str(path)).replace(os.sep, '/')
    result.update(path=absolute, absolutePath=absolute)
    if action in ('list', 'info'):
        result['hostReferences'] = True
    try:
        result['projectPath'] = path.relative_to(project).as_posix() if project else None
        if result['projectPath'] == '.': result['projectPath'] = ''
    except ValueError:
        result['projectPath'] = None
    if action == 'list':
        result['project'] = display_absolute_path(str(project)).replace(os.sep, '/') if project else ''
        result['parentPath'] = display_absolute_path(str(path.parent)).replace(os.sep, '/') if path != anchor else None
        for entry in result['entries']:
            if start and start.is_relative_to(anchor/entry['path']):
                entry.pop('renameVersion', None)
            entry['path'] = display_absolute_path(str(anchor/entry['path'])).replace(os.sep, '/')
            entry['projectPath'] = ((result['projectPath'] + '/' if result['projectPath'] else '') + entry['name']) if result['projectPath'] is not None else None
    return result


def resolve_references(root, references, history_path=None):
    """Revalidate explicit host references using the existing host browser boundary."""
    if not isinstance(references, list) or len(references) > 10:
        raise ValueError('每条消息最多添加 10 个不同附件')
    result, seen = [], set()
    for reference in references:
        if not isinstance(reference, dict) or set(reference) not in (
                {'path', 'absolutePath'}, {'path', 'absolutePath', 'scope'}):
            raise ValueError('文件引用无效，请重新选择')
        scope = reference.get('scope', 'project')
        if scope == 'host':
            if not isinstance(reference['path'], str) or not Path(reference['path']).is_absolute():
                raise ValueError('宿主机文件引用需要完整路径')
            info = host_operation(root, 'info', {'scope': 'host', 'path': reference['path']}, history_path)
        elif scope == 'project':
            info = Workspace(root).info(reference['path'])
        else:
            raise ValueError('文件引用范围无效，请重新选择')
        if info['absolutePath'] != reference['absolutePath']:
            raise ValueError('文件位置已变化，请重新选择引用文件')
        if info['absolutePath'] in seen:
            raise ValueError('不能重复引用同一文件或目录')
        seen.add(info['absolutePath'])
        result.append({'name': info['name'], 'path': info['absolutePath'],
                       'kind': info['kind'], 'size': info['size'], 'image': None})
    return result


def operate(root, action, params, history_path=None, *, reader=None):
    try:
        if action == 'references':
            return resolve_references(root, params['references'], history_path)
        if params.get('scope') == 'host':
            return host_operation(root, action, params, history_path, reader)
        workspace = Workspace(root)
        if action == 'review-snapshot': return workspace.review_snapshot(**params)
        if action in ('git-status', 'git-history', 'git-branches'):
            options = dict(params)
            view = options.pop('view', None)
            git = GitWorkspace(workspace)
            if action == 'git-status':
                include_branches = options.pop('include_branches', False)
                result = git.status(**options, reader=reader)
                if reader: reader.git_page(workspace.root, result)
                if include_branches and result['available']:
                    result.update(git.branches(state=result))
            elif action == 'git-history':
                if reader: reader.git(workspace.root, history=True)
                result = git.history(**options)
            else: result = git.branches()
            if view is None or result.get('available') is False: return result
            # A second edit can leave the visible rows identical. Always
            # return the newly checked write version and applicable patches.
            snapshot = {key: value for key, value in result.items() if key not in ('version', 'keptDiffs')}
            page = _view_response(result, view, (str(workspace.root), action, snapshot))
            if reader and action == 'git-status' and 'branches' in snapshot:
                snapshot.pop('branches')
                page['changesView'] = _view_response({}, None, (str(workspace.root), action, snapshot))['viewVersion']
            return page
        if action == 'git-diff': return GitWorkspace(workspace).diff(**params)
        if action == 'git-commit': return GitWorkspace(workspace).commit_detail(**params)
        if action == 'git-history-diff': return GitWorkspace(workspace).historical_diff(**params)
        if action == 'git-action':
            # Observe the confirmed page only. Neither of the write checks
            # nor the resulting state may join another viewer's read.
            result = GitWorkspace(workspace).mutate(**params, reader=reader)
            if reader: reader.git_page(workspace.root, result.get('state', {}))
            return result
        if action == 'list': return workspace.listing(**params, reader=reader)
        if action == 'info': return workspace.info(params['path'], reader)
        if action == 'archive-stream': return workspace.archive(**params)
        if action == 'preview': return workspace.read(params['path'], reader=reader)
        if action == 'download': return workspace.read(params['path'], download=True)
        if action == 'download-stream': return workspace.download(**params)
        if action == 'upload': return workspace.upload(**params)
        if action == 'rename': return workspace.rename(**params)
        raise ValueError('不支持的文件操作')
    except PermissionError:
        raise
    except OSError as error:
        raise ValueError('文件不可访问，请刷新目录后重试') from error
