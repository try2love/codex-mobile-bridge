"""Watch local files, including WAL files created after a chat opens."""
from contextlib import contextmanager, closing, ExitStack
import os
import select


@contextmanager
def changes(paths, reader, extra=()):
    with closing(select.kqueue()) as queue, ExitStack() as handles:
        flags = select.KQ_EV_ADD | select.KQ_EV_CLEAR
        notes = select.KQ_NOTE_WRITE | select.KQ_NOTE_ATTRIB | select.KQ_NOTE_DELETE | select.KQ_NOTE_RENAME
        queue.control([select.kevent(reader, filter=select.KQ_FILTER_READ, flags=flags)], 0)
        directories = {path.parent for path in paths}.union(extra)
        observers = {}
        # Some Python builds omit O_EVTONLY. Keep nonblocking, no-follow
        # handles for the same kqueue events without reading file contents.
        mode = getattr(os, 'O_EVTONLY', os.O_RDONLY | os.O_NONBLOCK) | os.O_NOFOLLOW

        def arm():
            handles.close()
            observers.clear()
            for path in [*directories, *paths]:
                try:
                    fd = os.open(path, mode)
                except FileNotFoundError:
                    if path in directories:
                        raise
                    continue
                handles.callback(os.close, fd)
                observers[fd] = path
                queue.control([select.kevent(fd, filter=select.KQ_FILTER_VNODE,
                                              flags=flags, fflags=notes)], 0)

        def watch(timeout):
            events = queue.control(None, len(observers)+1, timeout)
            if any(observers.get(ev.ident) in directories or
                   ev.fflags & (select.KQ_NOTE_RENAME | select.KQ_NOTE_DELETE) for ev in events):
                arm()
            return any(ev.ident == reader for ev in events)

        arm()
        yield watch
