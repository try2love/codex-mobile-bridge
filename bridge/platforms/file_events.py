"""Native write hints only. Callers recheck their own file identities and revisions."""
from contextlib import contextmanager
import os
import sys


@contextmanager
def file_events(paths, *, directories=()):
    if not paths and not directories:
        raise ValueError('No local files to observe')
    if sys.platform == 'win32':
        from .windows.file_events import observe
        with observe(paths, directories) as result:
            yield result
        return

    if sys.platform == 'darwin':
        from .macos.file_events import changes
    elif sys.platform.startswith('linux'):
        from .linux.file_events import changes
    else:
        raise OSError('No native file notifications')

    reader, writer = os.pipe()
    try:
        os.set_blocking(writer, False)
        os.set_blocking(reader, False)

        def signal():
            try:
                os.write(writer, b'1')
            except BlockingIOError:
                pass  # A wake is already pending.

        with changes(paths, reader, directories) as watch:
            def wait(timeout):
                if watch(timeout):
                    try:
                        os.read(reader, 65536)
                    except BlockingIOError:
                        pass

            yield wait, signal
    finally:
        os.close(reader)
        os.close(writer)
