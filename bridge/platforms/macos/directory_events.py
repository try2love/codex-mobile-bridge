"""Wait for changes to a local directory without scanning it."""
import os
import select
from contextlib import ExitStack, contextmanager


@contextmanager
def directory_wait(directory, fallback):
    with ExitStack() as stack:
        try:
            fd = os.open(directory, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
            stack.callback(os.close, fd)
            queue = select.kqueue()
            stack.callback(queue.close)
            event = select.kevent(fd, filter=select.KQ_FILTER_VNODE,
                                  flags=select.KQ_EV_ADD | select.KQ_EV_CLEAR,
                                  fflags=select.KQ_NOTE_WRITE)
            queue.control([event], 0)
        except OSError:
            yield fallback
            return

        def wait(timeout):
            try:
                return bool(queue.control(None, 1, timeout))
            except OSError:
                return fallback(timeout)

        yield wait
