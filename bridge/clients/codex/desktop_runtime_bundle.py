"""Retain complete frozen bundles while their App-owned adapters run."""
from functools import lru_cache
import hashlib
import os
from pathlib import Path
import shutil
import stat
import uuid


def _signature(root):
    rows = []
    for path in sorted(root.rglob('*')):
        info = path.lstat()
        link = ''
        if (getattr(info, 'st_file_attributes', 0) & getattr(stat, 'FILE_ATTRIBUTE_REPARSE_POINT', 0)
                and not stat.S_ISLNK(info.st_mode)):
            raise ValueError('共享运行时包含不支持的重解析路径')
        if stat.S_ISLNK(info.st_mode):
            link = os.readlink(path)
            if os.path.isabs(link) or not path.resolve(strict=True).is_relative_to(root):
                raise ValueError('共享运行时依赖路径超出程序目录')
        elif not (stat.S_ISREG(info.st_mode) or stat.S_ISDIR(info.st_mode)):
            raise ValueError('共享运行时包含不支持的文件路径')
        rows.append((str(path.relative_to(root)), info.st_mode, info.st_dev, info.st_ino,
                     info.st_size, info.st_mtime_ns, info.st_ctime_ns, link))
    return tuple(rows)


@lru_cache(maxsize=8)
def _digest(root, signature):
    digest = hashlib.sha256()
    for name, mode, _, _, _, _, _, link in signature:
        digest.update(os.fsencode(name) + b'\0' + str(mode).encode() + b'\0')
        if stat.S_ISLNK(mode):
            digest.update(os.fsencode(link))
        elif stat.S_ISREG(mode):
            content = hashlib.sha256()
            with (root / name).open('rb') as stream:
                for block in iter(lambda: stream.read(1024 * 1024), b''):
                    content.update(block)
            digest.update(content.digest())
        digest.update(b'\0')
    if _signature(root) != signature:
        raise ValueError('共享运行时程序正在变化，请重试')
    return digest.hexdigest()


def verify(root, executable, private_directory):
    """Verify a recorded generation without copying or selecting a newer one."""
    executable = Path(executable)
    target = executable.parent
    if (target.parent != root or len(target.name) != 64 or not target.is_dir()
            or executable.is_symlink() or not executable.is_file()):
        raise ValueError('共享运行时副本路径无法确认')
    private_directory(root)
    private_directory(target)
    if _digest(target, _signature(target)) != target.name:
        raise ValueError('共享运行时副本已变化，请检查接入目录')
    return executable


def require_matching_bundle(adapter, peer):
    """The adapter's private retained bundle has already been verified."""
    adapter, peer = Path(adapter), Path(peer)
    if (peer.name.casefold() != adapter.name.casefold() or
            not (peer.parent / '_internal').is_dir() or
            (peer.parent / '_internal').is_symlink() or
            _digest(peer.parent, _signature(peer.parent)) != adapter.parent.name):
        raise ValueError('网关程序与已核验的完整运行时副本不匹配')


def install(root, executable, private_directory):
    """Caller holds the per-home bundle lock and verifies the private root."""
    executable = Path(executable).resolve()
    source = executable.parent
    if not (source / '_internal').is_dir() or (source / '_internal').is_symlink():
        raise ValueError('共享运行时程序布局无法确认')
    digest = _digest(source, _signature(source))
    target = root / digest
    if target.exists() or target.is_symlink():
        return verify(root, target / executable.name, private_directory)
    stage = private_directory(root / ('.stage-' + uuid.uuid4().hex))
    try:
        # PyInstaller onedir needs the executable, its support tree and relative
        # symlinks together. Never hardlink to a replaceable application bundle.
        # Keep the destination root's private POSIX mode / protected Windows
        # DACL; copying the source directory metadata would replace its mode.
        for path in source.iterdir():
            if path.is_dir() and not path.is_symlink():
                shutil.copytree(path, stage / path.name, symlinks=True)
            else:
                shutil.copy2(path, stage / path.name, follow_symlinks=False)
        private_directory(stage)
        if _digest(stage, _signature(stage)) != digest or _digest(source, _signature(source)) != digest:
            raise ValueError('共享运行时程序正在变化，请重试')
        stage.rename(target)
    finally:
        if stage.exists():
            shutil.rmtree(stage)
    # Prior generations remain intact: this function never stops their owners
    # or removes archives that a running adapter can still load lazily.
    return target / executable.name
