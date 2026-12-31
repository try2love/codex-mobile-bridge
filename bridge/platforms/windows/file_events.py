"""Wait for local record changes or a native session callback on Windows."""
from contextlib import contextmanager, ExitStack
import ctypes
from ctypes.wintypes import BOOL, DWORD, HANDLE, LPCWSTR


@contextmanager
def observe(paths, directories=()):
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    first = kernel.FindFirstChangeNotificationW
    first.argtypes, first.restype = (LPCWSTR, BOOL, DWORD), HANDLE
    create = kernel.CreateEventW
    create.argtypes, create.restype = (ctypes.c_void_p, BOOL, BOOL, LPCWSTR), HANDLE
    wait_many = kernel.WaitForMultipleObjects
    wait_many.argtypes, wait_many.restype = (DWORD, ctypes.POINTER(HANDLE), BOOL, DWORD), DWORD
    for fn in (kernel.FindNextChangeNotification, kernel.FindCloseChangeNotification,
               kernel.SetEvent, kernel.CloseHandle):
        fn.argtypes, fn.restype = (HANDLE,), BOOL
    with ExitStack() as resources:
        wake = create(None, False, False, None)
        if not wake:
            raise ctypes.WinError(ctypes.get_last_error())
        resources.callback(kernel.CloseHandle, wake)
        handles = [wake]
        for parent in {p.parent for p in paths}.union(directories):
            if parent.drive.startswith('\\\\'):
                raise OSError('Non-local record path')
            # FILE_NOTIFY_CHANGE_FILE_NAME | SIZE | LAST_WRITE, plus DIR_NAME for folder views.
            handle = first(str(parent), False, 1 | 8 | 16 | (2 if directories else 0))
            if handle == HANDLE(-1).value:
                raise ctypes.WinError(ctypes.get_last_error())
            resources.callback(kernel.FindCloseChangeNotification, handle)
            handles.append(handle)
        array = (HANDLE * len(handles))(*handles)

        def wait(timeout):
            index = wait_many(len(handles), array, False, int(timeout*1000))
            if index in (0, 258):  # The auto-reset event or WAIT_TIMEOUT.
                return
            if index >= len(handles) or not kernel.FindNextChangeNotification(handles[index]):
                raise ctypes.WinError(ctypes.get_last_error())

        yield wait, lambda: kernel.SetEvent(wake)
