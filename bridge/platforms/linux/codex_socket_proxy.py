"""Relay stdin/stdout to one verified existing native App Server socket."""
from contextlib import ExitStack
import os
from pathlib import Path
import socket
import struct
import threading

from bridge.platforms.linux import codex_cli_control as control
from bridge.platforms.linux.codex_daemon_env import read_process_environment


def _verify_app_server(home, pid):
    identity = control._identity(pid)
    if identity[1][0] != os.getuid() or identity[1][1] != os.geteuid():
        raise control.ControlError('Native App Server belongs to another user')
    executable = Path(identity[2])
    if executable.name != 'codex' or not executable.is_file():
        raise control.ControlError('Native App Server executable is invalid')
    arguments = [os.fsdecode(value) for value in (control.PROC/str(pid)/'cmdline').read_bytes().split(b'\0') if value]
    if not arguments or Path(arguments[0]).resolve(strict=True) != executable.resolve(strict=True):
        raise control.ControlError('Native App Server command identity changed')
    app_servers = [index for index, value in enumerate(arguments) if value == 'app-server']
    if len(app_servers) != 1:
        raise control.ControlError('Native App Server listener is invalid')
    app_server = app_servers[0]
    listeners, listener_positions = [], []
    for index, value in enumerate(arguments):
        if value == '--listen' and index + 1 < len(arguments):
            listeners.append(arguments[index + 1])
            listener_positions.append(index)
        elif value.startswith('--listen='):
            listeners.append(value.split('=', 1)[1])
            listener_positions.append(index)
    if len(listeners) != 1 or listener_positions[0] < app_server:
        raise control.ControlError('Native App Server listener is invalid')
    if not listeners[0].startswith('unix://'):
        raise control.ControlError('Native App Server is not using a Unix socket')
    boot = control._boot()
    record = {'processIdentity': {'bootId': boot, 'startTicks': identity[0]}}
    environment, _ = read_process_environment(pid, record, executable, {'CODEX_HOME', 'HOME'})
    selected = environment.get('CODEX_HOME')
    if not selected:
        parent = environment.get('HOME')
        if not parent:
            raise control.ControlError('Native App Server home is unavailable')
        selected = str(Path(parent)/'.codex')
    if Path(selected).resolve(strict=True) != home.resolve(strict=True):
        raise control.ControlError('Native App Server home changed')
    if control._identity(pid) != identity:
        raise control.ControlError('Native App Server identity changed')
    return identity


def _peer_pid(peer):
    pid, uid, _ = struct.unpack('3i', peer.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
    if pid <= 0 or uid != os.getuid() or uid != os.geteuid():
        raise control.ControlError('Native control socket belongs to another user')
    return pid


def relay():
    root, _ = control._home(os.environ.get('CODEX_HOME') or str(Path.home()/'.codex'))
    endpoint = root/'app-server-control/app-server-control.sock'
    with ExitStack() as handles:
        path, before, alias = control._socket(root, endpoint, handles)
        peer = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        handles.callback(peer.close)
        peer.settimeout(5)
        peer.connect(str(path))
        pid = _peer_pid(peer)
        process = _verify_app_server(root, pid)
        current_path, after, current_alias = control._socket(root, endpoint, handles)
        if (current_path != path or alias != current_alias or
                (before.st_dev, before.st_ino) != (after.st_dev, after.st_ino) or
                control._identity(pid) != process):
            raise control.ControlError('Native App Server or control socket changed during inspection')
        peer.settimeout(None)

        def send():
            try:
                while data := os.read(0, 65536):
                    peer.sendall(data)
            except OSError:
                pass
            finally:
                try:
                    peer.shutdown(socket.SHUT_WR)
                except OSError:
                    pass

        # Raw reads never retain CPython buffered stdin locks at shutdown.
        threading.Thread(target=send, daemon=True).start()
        while data := peer.recv(65536):
            view = memoryview(data)
            while view:
                count = os.write(1, view)
                if count <= 0:
                    raise OSError('Native proxy output closed')
                view = view[count:]
