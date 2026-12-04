"""Retain complete macOS frozen bundles while their App-owned adapters run."""
from functools import lru_cache
import hashlib
import os
from pathlib import Path
import shutil
import stat
import tempfile


def _signature(root):
    rows = []
    for path in sorted(root.rglob('*')):
        info = path.lstat()
        link = ''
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


def install(root, executable):
    """Caller holds the per-home bundle lock and verifies the private root."""
    executable = Path(executable).resolve()
    source = executable.parent
    if not (source / '_internal').is_dir() or (source / '_internal').is_symlink():
        raise ValueError('共享运行时程序布局无法确认')
    digest = _digest(source, _signature(source))
    target = root / digest
    if target.exists() or target.is_symlink():
        info = target.lstat()
        if (not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o077
                or _digest(target, _signature(target)) != digest):
            raise ValueError('共享运行时副本已变化，请检查接入目录')
        return target / executable.name
    stage = Path(tempfile.mkdtemp(prefix='.stage-', dir=root))
    try:
        # PyInstaller onedir needs the executable, its support tree and relative
        # symlinks together. Never hardlink to a replaceable application bundle.
        shutil.copytree(source, stage, symlinks=True, dirs_exist_ok=True)
        stage.chmod(0o700)
        if _digest(stage, _signature(stage)) != digest or _digest(source, _signature(source)) != digest:
            raise ValueError('共享运行时程序正在变化，请重试')
        stage.rename(target)
    finally:
        if stage.exists():
            shutil.rmtree(stage)
    # Prior generations remain intact: this function never stops their owners
    # or removes archives that a running adapter can still load lazily.
    return target / executable.name
