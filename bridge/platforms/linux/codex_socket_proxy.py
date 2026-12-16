"""Relay stdin/stdout to one verified existing native Unix socket."""
import os
from pathlib import Path
import socket
import struct
import threading
from contextlib import contextmanager, ExitStack

from bridge.platforms.linux import codex_cli_control as control


def _independent(root, pid, endpoint):
    """Prove the already connected listener. This grants no lifecycle control."""
    identity = control._identity(pid)
    ticks, uids, image = identity
    binary = Path(image)
    if (uids[:2] != (os.getuid(), os.geteuid()) or binary.name != 'codex' or not binary.is_file()):
        raise control.ControlError('Unexpected App Server identity')
    args = [os.fsdecode(arg) for arg in (control.PROC / str(pid) / 'cmdline').read_bytes().split(b'\0') if arg]
    if (not args or not Path(args[0]).is_absolute() or Path(args[0]).resolve(strict=True) != binary
            or args.count('app-server') != 1 or '--managed-daemon' in args):
        raise control.ControlError('Expected an independent Codex App Server')
    listeners = [(i, arg) for i, arg in enumerate(args) if arg == '--listen' or arg.startswith('--listen=')]
    if len(listeners) != 1 or listeners[0][0] <= args.index('app-server'):
        raise control.ControlError('Expected exactly one App Server listener')
    index, flag = listeners[0]
    address = (args[index + 1:index + 2] or [''])[0] if flag == '--listen' else flag.partition('=')[2]
    if address not in ('unix://' + str(endpoint), 'unix://' + str(root/'app-server-control/app-server-control.sock')):
        raise control.ControlError('App Server listener mismatch')
    birth = {'processIdentity': {'bootId': control._boot(), 'startTicks': ticks}}
    values, _ = control.read_process_environment(pid, birth, binary, {'CODEX_HOME', 'HOME'})
    home = values.get('CODEX_HOME') or (values.get('HOME') and str(Path(values['HOME'])/'.codex'))
    if not home or not Path(home).is_absolute() or Path(home).resolve(strict=True) != root:
        raise control.ControlError('App Server home mismatch')
    if control._identity(pid) != identity:
        raise control.ControlError('App Server changed during validation')
    return identity


@contextmanager
def _verified_socket(root):
    try:
        record, _ = control._native_record(root)
    except FileNotFoundError:
        endpoint = root/'app-server-control/app-server-control.sock'
        with ExitStack() as handles:
            path, before, alias = control._socket(root, endpoint, handles)
            peer = handles.enter_context(socket.socket(socket.AF_UNIX, socket.SOCK_STREAM))
            peer.settimeout(5)
            peer.connect(str(path))
            pid, uid, _ = struct.unpack('3i', peer.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
            if pid <= 0 or uid != os.getuid():
                raise control.ControlError('App Server peer mismatch')
            identity = _independent(root, pid, path)
            current, after, link = control._socket(root, endpoint, handles)
            if (current != path or link != alias or not os.path.samestat(before, after)
                    or control._identity(pid) != identity):
                raise control.ControlError('App Server listener changed')
            yield peer
        return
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
        yield peer


def relay():
    root, _ = control._home(os.environ.get('CODEX_HOME') or str(Path.home()/'.codex'))
    with _verified_socket(root) as peer:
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
