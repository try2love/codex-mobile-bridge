"""Keep a running Codex adapter's frozen archive at its original path."""
import errno
import os
from pathlib import Path

from .desktop import processes
from .force_exit import Native
from .codex_daemon_env import process_arguments


def update_launch_command(target, transaction):
    # The copied, currently working runtime survives the swap. A destination
    # from an older release may contain a supervisor built for a newer OS.
    helper = Path(transaction)/'helper/_internal/client-helpers/update-launcher'
    if not helper.is_file() or helper.resolve() != helper.absolute():
        raise ValueError('未找到更新事务中的有效启动助手。')
    return [str(helper), str(target), str(transaction)]


def require_update_ready(worker):
    worker = Path(worker).resolve()
    native = None
    for pid in processes(lambda image: Path(image).resolve() == worker):
        try:
            native = native or Native()
            before = native.identity(pid)
            if (before['image'] != str(worker) or before['zombie'] or
                    before['uid'] != os.getuid() or before['ruid'] != os.getuid()):
                continue
            arguments = process_arguments(pid)
            if native.identity(pid) != before:
                raise ValueError('网关运行实例已变化，请重试更新。')
            if len(arguments) > 1 and arguments[1] == 'codex-desktop-runtime':
                raise ValueError('请先结束任务并正常退出 Codex，再更新网关。')
        except OSError as exc:
            if exc.errno == errno.ESRCH:
                continue
            raise ValueError('无法核验 Codex 接入组件占用，请稍后重试更新。') from exc
