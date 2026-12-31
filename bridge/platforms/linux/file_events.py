"""Directory-level inotify also covers replaced records and newly created WALs."""
from contextlib import contextmanager
import ctypes
import os
import select


@contextmanager
def changes(paths, reader, directories=()):
    libc = ctypes.CDLL(None, use_errno=True)
    init = libc.inotify_init1
    init.argtypes = (ctypes.c_int,)
    add = libc.inotify_add_watch
    add.argtypes = ctypes.c_int, ctypes.c_char_p, ctypes.c_uint32
    fd = init(os.O_NONBLOCK | os.O_CLOEXEC)
    if fd < 0:
        raise OSError(ctypes.get_errno(), 'inotify_init1')
    try:
        # IN_MODIFY | IN_ATTRIB | IN_MOVED_FROM | IN_MOVED_TO | IN_CREATE |
        # IN_DELETE | IN_ONLYDIR | IN_DONT_FOLLOW
        mask = 0x02 | 0x04 | 0x40 | 0x80 | 0x100 | 0x200 | 0x01000000 | 0x02000000
        for parent in {p.parent for p in paths}.union(directories):
            if add(fd, os.fsencode(parent), mask) < 0:
                raise OSError(ctypes.get_errno(), 'inotify_add_watch')
        poll = select.poll()
        poll.register(reader, select.POLLIN)
        poll.register(fd, select.POLLIN)

        def watch(timeout):
            ready = dict(poll.poll(timeout*1000))
            if fd in ready:
                os.read(fd, 65536)
            return reader in ready

        yield watch
    finally:
        os.close(fd)
