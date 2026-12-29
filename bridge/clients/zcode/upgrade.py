"""Update only a verified private holder. Official remote has no retained local writer."""
import hashlib
import json
import sqlite3
import subprocess
import threading

from bridge.clients.component_update import CHANGED, activate_owned
from bridge.clients import lifecycle
from bridge.clients.zcode.pipe_rpc import PIPE_REVISION


def _target(manager, adapter, row):
    owner = adapter.application_owner
    revision = adapter.pipe_revision
    if (not row.get('installed') or row.get('officialRemote') or not row.get('pipeSupported')
            or not row.get('coldStartVerified', True) or row.get('pendingInstallation')
            or type(revision) is not int or not 0 <= revision < PIPE_REVISION
            or not owner or not adapter.pipe or adapter.pipe is not manager.zcode_pipe
            or adapter.pipe.owner() != owner):
        raise ValueError(CHANGED)
    state = lifecycle.inspect_client(row)
    if (state.get('running') is not True or state.get('unknown') is not False
            or state.get('mainPids') != [owner['pid']]):
        raise ValueError(CHANGED)
    digest = hashlib.sha256(json.dumps(owner, sort_keys=True).encode()).hexdigest()
    return (row['executable'], row.get('installationIdentity'), revision, digest), state


def activate(manager, adapter, row, *, force=None, current=lambda: True):
    identity, state = _target(manager, adapter, row)

    def validate():
        if _target(manager, adapter, row)[0] != identity:
            raise ValueError(CHANGED)

    def replace(stopped):
        stopped()
        adapter.release_window()
        adapter._adopt_process(None)
        # The old private pipe is paired to the old OS process. The standard
        # launch path checks the installation again and opens no debug port.
        manager._start_zcode_connection(row, initialize=False, acknowledge_unavailable=False)
        observe(manager)

    activate_owned(manager, 'zcode', adapter, row, identity, state, force=force, current=current,
                   validate=validate, inspect=lifecycle.inspect_client, replace=replace)


def observe(manager):
    """One bounded startup observer; keep it only while a known old holder lives."""
    adapter = manager.adapters['zcode']
    update = manager.component_updates['zcode']
    manager.client_cache = None
    if manager.zcode_upgrade_timer:
        manager.zcode_upgrade_timer.cancel()
    if not getattr(adapter, 'pipe', None) or adapter.pipe is not manager.zcode_pipe:
        return

    def current():
        return (not manager.closed.is_set() and manager.gateway_running and manager.native_enabled('zcode')
                and manager.adapters.get('zcode') is adapter and manager.zcode_pipe is adapter.pipe
                and manager.zcode_upgrade_timer is timer)

    def check():
        try:
            with manager.client_lock:
                if not current():
                    return
                if adapter.application_start:
                    progress = adapter.observe_application_start()
                    if progress:
                        if progress.get('connectionState') == 'connecting':
                            schedule(4)
                        else:
                            update.failed()
                        return
                owner, revision = adapter.application_owner, adapter.pipe_revision
                if not owner or adapter.pipe.owner() != owner:
                    if (update.view() or {}).get('state') == 'applying':
                        update.failed()
                    else:
                        update.clear()
                    return
                if type(revision) is not int or revision < 0:
                    update.failed()
                    return
                if revision >= PIPE_REVISION:
                    update.clear()
                    setup = manager.config.get('setup', {}).get('zcode', {})
                    if setup.pop('submittedUpdateEndpoint', None):
                        manager._save_client_settings(manager.config)
                    manager.client_cache = None
                    return
                if (update.view() or {}).get('state') == 'applying':
                    update.failed()
                    return
                row = manager._descriptor('zcode')
            activate(manager, adapter, row, current=current)
        except (OSError, EOFError, ValueError, subprocess.SubprocessError, sqlite3.Error):
            update.blocked()
        with manager.client_lock:
            if current() and (update.view() or {}).get('state') != 'failed':
                schedule(45)

    timer = None

    def schedule(seconds):
        nonlocal timer
        timer = manager.zcode_upgrade_timer = threading.Timer(seconds, check)
        timer.daemon = True
        timer.start()

    schedule(2)
