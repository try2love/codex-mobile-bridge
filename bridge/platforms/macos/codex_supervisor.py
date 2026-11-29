"""Preserve the official native tools' signed process ancestry and byte pipes."""
import json
import os
from pathlib import Path
import select
import subprocess


def node_runtime(application):
    application = Path(application).resolve()
    bundle = next((path for path in application.parents if path.suffix == '.app'), None)
    if bundle is None:
        raise ValueError('无法核验 Codex App 的原生 Node 运行时')
    node = bundle/'Contents/Resources/cua_node/bin/node'
    if not node.is_file() or not node.resolve().is_relative_to(bundle) or not os.access(node, os.X_OK):
        raise ValueError('Codex App 缺少原生 Node 运行时，请更新 App 后重新准备连接')
    requirement = 'anchor apple generic and certificate leaf[subject.OU] = "2DC432GLL2" and identifier "node"'
    try:
        subprocess.run(['/usr/bin/codesign', '--verify', '--strict', '-R='+requirement, str(node)],
                       check=True, capture_output=True, timeout=10)
    except (OSError, subprocess.SubprocessError) as exc:
        raise ValueError('Codex App 的原生 Node 签名无法核验；保留原生工具安全检查') from exc
    return str(node.resolve())


class NativeChild:
    """Popen byte-pipe surface with the actual CLI PID and supervisor lifetime."""
    def __init__(self, process, pid):
        self.process, self.pid = process, pid
        self.supervisor_pid = process.pid
        self.stdin, self.stdout, self.stderr = process.stdin, process.stdout, process.stderr

    @property
    def returncode(self):
        return self.process.returncode

    def poll(self):
        return self.process.poll()

    def wait(self, timeout=None):
        return self.process.wait(timeout=timeout)

    def terminate(self):
        return self.process.terminate()


def spawn(application, cli, arguments, script, **options):
    node = node_runtime(application)
    read, write = os.pipe()
    process = None
    try:
        process = subprocess.Popen([node, str(script), str(write), str(cli), *arguments],
                                   pass_fds=(write,), **options)
        os.close(write); write = None
        if not select.select([read], [], [], 10)[0]:
            raise ValueError('Codex 原生监督进程未返回启动回执')
        packet = json.loads(os.read(read, 4096))
        pid = packet.get('pid')
        if type(pid) is not int or pid <= 1:
            raise ValueError('Codex 原生启动回执无效')
        return NativeChild(process, pid)
    except BaseException:
        if process is not None:
            if process.stdin is not None:
                process.stdin.close()
            if process.poll() is None:
                process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                pass  # The reserved active record still prevents another writer.
        raise
    finally:
        os.close(read)
        if write is not None:
            os.close(write)
