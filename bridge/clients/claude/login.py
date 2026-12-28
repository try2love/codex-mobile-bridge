"""Enroll an official desktop login in a new native profile, never the active one."""
import os
from pathlib import Path
import shutil
import sys
import tempfile
import threading

from bridge.clients.lifecycle import inspect_client
from bridge.clients.profile_process import launch_profile, require_owned
from bridge.clients.profiles import resolve_profile
from bridge.features.accounts.desktop_login import LoginUnavailable


def _stopped(descriptor):
    state = inspect_client(descriptor)
    return not state.get('unknown') and state.get('running') is False


def _cleanup(root, descriptor):
    """A window left open after cancellation still owns its files. Never quit it."""
    try:
        descriptor['profileGuard']()
        if _stopped(descriptor):
            descriptor['profileGuard']()
            shutil.rmtree(root)
            return
    except (OSError, ValueError):
        return
    timer = threading.Timer(30, _cleanup, args=(root, descriptor))
    timer.daemon = True
    timer.start()


def authorize(attempt, descriptor, directory):
    if sys.platform not in ('darwin', 'win32'):
        raise LoginUnavailable('此系统暂不支持独立 Claude 登录窗口')
    if sys.platform == 'darwin':
        from bridge.platforms.macos.discovery import candidate
        found = candidate(Path(descriptor['executable']), 'com.anthropic.claudefordesktop')
        if not found or found['executable'] != descriptor['executable']:
            raise LoginUnavailable('未找到已配置的桌面应用，请重新扫描')
    base = directory/'sign-in'
    if any(path.is_symlink() for path in (base, *base.parents)):
        raise ValueError()
    base.mkdir(mode=0o700, parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(dir=base, prefix='claude-'))
    profile = resolve_profile('claude', root/'Claude')
    selected = {'id': 'claude', 'installed': True, 'executable': descriptor['executable'],
                'dataDirectory': str(profile.home), 'dataDirectoryExplicit': True,
                'profileLaunchReceipt': root/'window.json', 'nativeProfile': profile}
    origin = root.stat()
    def guard():
        if root.is_symlink() or not os.path.samestat(origin, root.stat()) or profile.home.is_symlink():
            raise ValueError()
    selected['profileGuard'] = guard
    attempt.resources.callback(_cleanup, root, selected)
    profile.home.mkdir(mode=0o700)
    def closed_profile():
        guard()
        if not _stopped(selected):
            raise LoginUnavailable('请正常退出独立登录窗口后重试')
        return profile

    attempt.check()
    result = launch_profile(selected, cancelled=attempt.cancelled)
    if not result.get('launched') or not result.get('running'):
        raise LoginUnavailable('未能打开独立登录窗口，请重试')
    attempt.waiting()
    while True:
        attempt.wait(1.5)
        guard()
        state = inspect_client(selected)
        if state.get('unknown'):
            continue
        if state['running']:
            if state.get('mainPids'):
                require_owned(selected, state)
            continue
        # Let helpers drain and refuse a relaunch or a temporary process gap.
        attempt.wait(.6)
        if _stopped(selected):
            guard()
            return closed_profile
