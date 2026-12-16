"""Local, explicitly confirmed sign-in to the original ZCode desktop."""
import re
import time
import uuid
from pathlib import Path

from bridge.clients import lifecycle
from bridge.clients.local_rpc import LocalService

UNVERIFIED = '无法核验 ZCode 的本机连接，请检查安装后重试'
UNKNOWN = '未能核验桌面登录，请在 ZCode 中检查当前账号'
CHANGED = 'ZCode 登录状态有变化，请刷新后重试'
BUSY = 'ZCode 有任务运行或任务状态尚未确认，请稍后重试'
UNSUPPORTED = '此 ZCode 暂不支持桌面登录切换'


def _original(manager, pipe, descriptor):
    state = lifecycle.inspect_client(descriptor)
    owner = pipe.owner()
    if state.get('unknown') or len(state.get('mainPids', [])) > 1:
        raise ValueError(UNVERIFIED)
    if state.get('running') and not owner:
        raise ValueError('请先正常退出 ZCode，再切换桌面账号')
    if not owner:
        if state.get('running') is not False or state.get('pids') or state.get('runtimePids'):
            raise ValueError(UNVERIFIED)
        if descriptor.get('packageType') == 'appimage' and not descriptor.get('coldStartVerified'):
            raise ValueError(UNVERIFIED)
        owner = pipe.start()
    _check_owner(manager, pipe, owner, descriptor)
    return owner


def _check_owner(manager, pipe, owner, descriptor):
    fresh = manager._descriptor('zcode')
    if (not owner or pipe is not manager.zcode_pipe or manager.closed.is_set() or
            any(fresh.get(k) != descriptor.get(k) for k in
                ('executable', 'application', 'dataDirectory', 'installationIdentity', 'pipeSupported'))):
        raise ValueError(UNVERIFIED)
    state = lifecycle.inspect_client(fresh)
    if (state.get('unknown') or state.get('running') is not True or
            state.get('mainPids') != [owner.get('pid')] or pipe.owner() != owner):
        raise ValueError(UNVERIFIED)
    return state


def activate(manager, ticket):
    if not manager.gateway_running:
        raise ValueError('请先启动网关，再切换 ZCode 桌面账号')
    if not isinstance(ticket, str) or not re.fullmatch('[0-9a-f]{64}', ticket):
        raise ValueError('登录方式未通过验证')
    descriptor = manager._descriptor('zcode')
    pipe = manager.zcode_pipe
    if (not pipe or not descriptor.get('installed') or not descriptor.get('pipeSupported') or
            Path(descriptor['application']).resolve() != Path(pipe.application).resolve()):
        raise ValueError(UNVERIFIED)
    # Redeem before launching. A stale or fabricated management request must
    # never start an app or select an account.
    grant = LocalService(manager.directory.parent, 'zcode-desktop').redeem_desktop_login(ticket)
    if (not isinstance(grant, dict) or set(grant) != {'provider', 'user', 'jwt', 'desktop'} or
            grant.get('provider') not in ('zai', 'bigmodel') or not isinstance(grant.get('desktop'), dict) or
            not all(isinstance(v, str) and v.strip() for v in (grant['jwt'], grant['user'], grant['desktop'].get('access')))):
        raise ValueError('请重新授权此账号以用于桌面端')
    owner = _original(manager, pipe, descriptor)
    identity = {'provider': grant['provider'], 'user': grant['user'], 'revision': str(uuid.uuid4())}

    def invoke(action, body):
        result = pipe.call({'expectedProcess': owner, 'action': action, 'body': body})
        return result if isinstance(result, dict) else {}

    target = {**identity, 'pluginWorkspace': str(Path(descriptor['dataDirectory']).parent/'plugin-workspace')}
    prepare = invoke('login-prepare', target)
    if prepare.get('state') == 'busy':
        raise ValueError(BUSY)
    if prepare.get('state') != 'prepared' or type(prepare.get('hasRuntime')) is not bool:
        raise ValueError(UNSUPPORTED)
    state = _check_owner(manager, pipe, owner, descriptor)
    if (prepare['hasRuntime'] and prepare.get('audited') is not True) or state.get('runtimePids'):
        adapter = manager.adapters['zcode']
        if getattr(adapter, 'pipe', None) is not pipe:
            raise ValueError(BUSY)
        try:
            manager._assert_idle('zcode', state)
        except (OSError, ValueError, RuntimeError):
            raise ValueError(BUSY) from None
        _check_owner(manager, pipe, owner, descriptor)
    try:
        # Unknown delivery is read-only from here. Never replay a mutation.
        try:
            result = invoke('login-commit', {**grant, **target})
        except (ValueError, OSError, EOFError, RuntimeError):
            result = {}
        error = {'changed': CHANGED, 'busy': BUSY, 'unsupported': UNSUPPORTED,
                 'restored': '切换未完成，已恢复原桌面登录'}.get(result.get('state'))
        if error:
            raise ValueError(error)
        deadline = time.monotonic()+15
        while time.monotonic() < deadline and not manager.closed.wait(0.25):
            try:
                _check_owner(manager, pipe, owner, descriptor)
                proof = invoke('login-verify', identity)
            except (ValueError, OSError, EOFError, RuntimeError):
                continue  # The original renderer is reloading.
            if proof.get('state') == 'verified':
                _check_owner(manager, pipe, owner, descriptor)
                adapter = manager.adapters['zcode']
                if getattr(adapter, 'pipe', None) is pipe:
                    adapter.desktop_reloaded(owner, can_create=proof.get('canCreate') is True)
                return {'verified': True}
            if proof.get('state') in ('changed', 'unsupported'):
                break
        raise ValueError(UNKNOWN)
    finally:
        manager.client_cache = None
        manager.account_stores.pop(('zcode', descriptor['dataDirectory']), None)
