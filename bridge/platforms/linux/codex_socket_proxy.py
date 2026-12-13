"""Relay stdin/stdout to one verified existing native Unix socket."""
import os
from pathlib import Path
import socket
import struct
import threading

from bridge.platforms.linux import codex_cli_control as control


def relay():
    root, _ = control._home(os.environ.get('CODEX_HOME') or str(Path.home()/'.codex'))
    record, _ = control._native_record(root)
    pid = record.get('pid')
    if type(pid) is not int or pid <= 0:
        raise control.ControlError('Native PID record is invalid')
    executable = str((Path('/proc')/str(pid)/'exe').resolve(strict=True))
    endpoint = str(root/'app-server-control/app-server-control.sock')
    before = control.inspect(root, executable, endpoint, None)
    generation = before['generation']
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as peer:
        peer.settimeout(5)
        peer.connect(generation['socket'])
        if struct.unpack('3i', peer.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))[:2] != (pid, generation['uid']):
            raise control.ControlError('Native proxy peer changed')
        if control.inspect(root, executable, endpoint, None) != before:
            raise control.ControlError('Native proxy generation changed')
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
