"""Activation policy for gateway-owned connectors. Native adapters supply the evidence."""
from contextlib import nullcontext
import secrets
import threading
import time


CHANGED = '接入组件或应用状态已变化，请刷新后重试'


class ComponentUpdate:
    """One slot per client/profile. Never retain a task snapshot or a force request."""

    def __init__(self, automatic=True):
        self.lock = threading.RLock()
        self.automatic = automatic is True
        self.clear()

    def clear(self):
        with self.lock:
            self.identity = self.token = self.phase = self.idle_since = None
            self.force_supported = False

    def offer(self, identity, *, force_supported=True, submitted=False):
        # A confirmation for an old process, profile or bundle cannot be replayed.
        with self.lock:
            if identity != self.identity:
                self.identity = identity
                self.phase = 'failed' if submitted else 'waiting'
                self.idle_since = None
                self.token = None if submitted else secrets.token_hex(16)
            self.force_supported = force_supported

    def view(self):
        with self.lock:
            if self.identity is None:
                return None
            return {'state': self.phase, 'automatic': self.automatic,
                    'canForce': self.force_supported and self.phase == 'waiting',
                    'target': self.token}

    def policy(self, token, enabled, save):
        with self.lock:
            if not self.token or self.token != token or self.phase != 'waiting' or type(enabled) is not bool:
                raise ValueError(CHANGED)
            save()
            self.automatic = enabled
            self.token = secrets.token_hex(16)
            self.idle_since = None

    def blocked(self):
        with self.lock:
            self.idle_since = None

    def should_check(self, force=None):
        with self.lock:
            if force is not None:
                if not self.force_supported or not force or force != self.token or self.phase != 'waiting':
                    raise ValueError(CHANGED)
                return True
            return self.automatic and self.phase == 'waiting'

    def ready(self, identity, force=None):
        """Record an idle observation without consuming the activation."""
        with self.lock:
            if identity is None or identity != self.identity:
                raise ValueError(CHANGED)
            if not self.should_check(force):
                return False
            if force is None:
                # A gap between adjacent turns is not permission to close the App.
                now = time.monotonic()
                if self.idle_since is None or now - self.idle_since > 90:
                    self.idle_since = now
                if now - self.idle_since < 10:
                    return False
            return True

    def begin(self, identity, force=None):
        """Consume under the native write gate immediately before shutdown."""
        with self.lock:
            if not self.ready(identity, force):
                return False
            self.phase = 'applying'
            self.token = None
            self.idle_since = None
            return True

    def failed(self):
        # Once shutdown may have been submitted, observation can verify success,
        # but must never schedule a second shutdown for this same generation.
        with self.lock:
            self.idle_since = None
            if self.phase == 'applying':
                self.phase = 'failed'


def activate_owned(manager, provider, adapter, row, identity, state, *, force, current, validate, inspect, replace):
    """Coordinate owned desktop processes. Adapters supply their own proofs and relaunch."""
    update = manager.component_updates[provider]

    def check(*, offer=False):
        if (not current() or manager.closed.is_set() or not manager.gateway_running or manager.settings_unavailable
                or not manager.native_enabled(provider) or manager.adapters.get(provider) is not adapter
                or manager._descriptor(provider) != row or provider in manager.account_operations
                or manager.pending_resumes[provider]):
            raise ValueError(CHANGED)
        manager._require_login_idle(provider)
        if offer:
            setup = manager.config.get('setup', {}).get(provider, {})
            update.offer(identity, force_supported=not (row.get('nativeProfile') or row.get('excludeProfiles')),
                         submitted=setup.get('submittedUpdateEndpoint') == identity[-1])
        # Receipts survive a lost reply. Keep the manual action available, but
        # never bypass the live write and interrupt locks below.
        if force is None:
            with manager.db_lock:
                if manager._has_blocking_receipts(manager._receipts(adapter), provider, adapter):
                    update.blocked()
                    raise ValueError('有待核对的操作，请先在原客户端处理')

    def stopped():
        check()
        observed = inspect(row)
        if (observed.get('running') is not False or observed.get('unknown') is not False
                or any(observed.get(k) for k in ('pids', 'mainPids', 'runtimePids'))):
            raise ValueError(CHANGED)

    def before_stop():
        check()
        validate()
        if not update.begin(identity, force):
            raise ValueError(CHANGED)
        # Commit an opaque receipt before submitting quit. Do not repeat a
        # shutdown on the same endpoint, even after a gateway crash.
        setup = manager.config.setdefault('setup', {}).setdefault(provider, {})
        setup['submittedUpdateEndpoint'] = identity[-1]
        manager._save_client_settings(manager.config)
        return nullcontext()

    with manager.client_lock:
        check(offer=True)
        if not update.should_check(force):
            return
    if force is None:
        manager._assert_idle(provider, state)
    with manager.client_lock:
        gate, interrupt = manager.locks[provider], manager.interrupt_locks[provider]
        if not gate.acquire(False):
            raise ValueError(CHANGED)
        try:
            if not interrupt.acquire(False):
                raise ValueError(CHANGED)
            try:
                check()
                if not update.ready(identity, force):
                    return
                with manager._changing(provider, rebind=False):
                    # Check the whole lifecycle list again inside the write gate.
                    # A late task can still cancel before consuming the activation.
                    manager._stop_client(provider, row, state, force=force is not None, before_stop=before_stop)
                    stopped()
                    replace(stopped)
            except Exception:
                update.failed()
                raise
            finally:
                interrupt.release()
        finally:
            gate.release()
