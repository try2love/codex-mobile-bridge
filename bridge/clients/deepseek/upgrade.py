"""Activate a verified, gateway-installed Harness host without changing its binding."""
import hashlib
import json
import time

from bridge.clients.component_update import CHANGED, activate_owned
from bridge.clients.deepseek import recovery
from bridge.clients.deepseek.adapter import BRIDGE_REVISION, DeepSeek
from bridge.clients.errors import BridgeUnavailable
from bridge.clients.lifecycle import inspect_client, launch_deepseek


def _running(row, adapter, expected):
    if not expected or row.get('pendingInstallation'):
        raise ValueError(CHANGED)
    snapshot = recovery._snapshot(row)
    state = snapshot['state']
    if (state.get('unknown') is not False or snapshot['unrecognized'] or not state.get('running')
            or len(state['mainPids']) != 1 or len(state['runtimePids']) != 1):
        raise ValueError(CHANGED)
    # A background inventory must never switch the live adapter's directory.
    probe = DeepSeek(adapter.directory, adapter.home)
    probe.use_existing(adapter.directory)
    if probe.pending_upgrade() != expected:
        raise ValueError(CHANGED)
    endpoint = (adapter.directory/'endpoint.json').read_bytes()
    value = json.loads(endpoint)
    if not isinstance(value, dict) or value.get('pid') != state['runtimePids'][0]:
        raise ValueError(CHANGED)
    # Renderer helpers can come and go. Pin both native owners, including
    # process births and command digests, and the authenticated endpoint.
    owners = [(pid, snapshot['identities'][pid]) for pid in state['mainPids'] + state['runtimePids']]
    return (expected, snapshot['executable'], snapshot['home'], owners, hashlib.sha256(endpoint).hexdigest()), state


def activate(manager, adapter, row, expected, *, force=None, current=lambda: True):
    """Probe outside the client lock. Never queue a restart behind a native write."""
    identity, state = _running(row, adapter, expected)

    def validate():
        if manager.config.get('deepseekManualBinding') or _running(row, adapter, expected)[0] != identity:
            raise ValueError(CHANGED)

    def replace(stopped):
        adapter.update_existing(expected=expected, check_stopped=stopped)
        stopped()
        manager._begin_deepseek_connection()
        manager._deepseek_launched(launch_deepseek(row))

    activate_owned(manager, 'deepseek', adapter, row, identity, state, force=force,
                   current=lambda: current() and not manager.config.get('deepseekManualBinding'),
                   validate=validate, inspect=inspect_client, replace=replace)


def verify(manager, adapter):
    """Do not infer loaded code from the on-disk receipt or a successful launch."""
    update = manager.component_updates['deepseek']
    try:
        status = adapter.call('status')
    except BridgeUnavailable:
        status = {}
    if (status.get('connected') is True and type(status.get('bridgeRevision')) is int
            and status['bridgeRevision'] == BRIDGE_REVISION and not status.get('updateRequired')):
        update.clear()
        setup = manager.config['setup']['deepseek']
        if setup.pop('submittedUpdateEndpoint', None):
            manager._save_client_settings(manager.config)
        manager.client_cache = None
        return True
    if time.time() >= manager.config['setup']['deepseek'].get('connectionDeadline', 0):
        update.failed()
        return True
    return False
