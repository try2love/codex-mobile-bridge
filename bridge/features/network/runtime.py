"""Runtime adaptation for LAN listeners, published entries, and Quick Tunnel."""
import json
import logging
import os
import ipaddress
import socket
import threading
import time
from pathlib import Path
from urllib.parse import urlsplit

from bridge.features.network.interfaces import (
    eligible_lan_addresses,
    enumerate_interfaces,
    network_signature,
    watch_changes,
)


LOGGER = logging.getLogger(__name__)


def notify_route_rechecks(callbacks):
    """Wake every enabled route even when another route's callback fails."""
    for callback in callbacks:
        try:
            callback()
        except Exception:
            LOGGER.exception('Network route check failed')


def probe_listener(address, port, timeout=2.0):
    """True when a listener completes an HTTP exchange on its own address.

    Any status counts: access rules may refuse the request, but an answer
    proves the accept loop and a worker thread are alive. A direct socket keeps
    system proxies out of a check that targets this machine.
    """
    host = f'[{address}]' if ':' in address else address
    try:
        with socket.create_connection((address, port), timeout=timeout) as connection:
            connection.sendall((f'GET /api/auth HTTP/1.0\r\nHost: {host}:{port}\r\n'
                                'Connection: close\r\n\r\n').encode('ascii'))
            return connection.recv(16).startswith(b'HTTP/')
    except OSError:
        return False


def _write_status(path, value):
    path = Path(path)
    if os.name == 'nt':
        from bridge.platforms.windows.local_service import write_private
        write_private(path, (json.dumps(value, ensure_ascii=False, sort_keys=True) + '\n').encode('utf-8'))
        return
    temp = path.with_suffix(path.suffix + '.tmp')
    temp.write_text(json.dumps(value, ensure_ascii=False, sort_keys=True) + '\n', encoding='utf-8')
    temp.chmod(0o600)
    temp.replace(path)


class DynamicListenerManager:
    """Own dynamic LAN listeners and keep their HTTP origins in sync."""

    HEALTH_INTERVAL = 30.0
    HEALTH_FAILURES = 2
    SHUTDOWN_TIMEOUT = 3.0

    def __init__(self, root, port, bridge, config, web_dir, server_factory, probe=None):
        self.root = root
        self.port = port
        self.bridge = bridge
        self.config = config
        self.web_dir = web_dir
        self.server_factory = server_factory
        self.configure = lambda listener: None
        self.lock = threading.RLock()
        self.listeners = {}
        self.active = []
        self.error = ''
        self._owned_origins = set()
        self.probe = probe or probe_listener
        self._probe_failures = {}
        self._lost = set()
        self._recovery_errors = {}
        self._watch_notify = None
        self._closing = threading.Event()
        self._watchdog = None
        self._clean_legacy_http_origins()

    def _clean_legacy_http_origins(self):
        # Manual additional origins are HTTPS. Numeric HTTP sources belong to
        # this dynamic owner, so previous-run LAN entries never stay trusted.
        for origin in list(self.root.origins):
            parsed = urlsplit(origin)
            if parsed.scheme != 'http':
                continue
            try:
                host = ipaddress.IPv4Address(parsed.hostname)
            except (ValueError, TypeError):
                continue
            if host.is_loopback or parsed.port != self.port:
                continue
            self.root.origins.discard(origin)
            self.root.hosts.discard(parsed.netloc)

    def _set_origins(self, addresses):
        new_origins = {f'http://{address}:{self.port}' for address in addresses}
        if new_origins == self._owned_origins:
            return
        # Change only this manager's LAN entries, preserving concurrent fixed,
        # Quick Tunnel and loopback entries. Never temporarily clear shared sets.
        removed = self._owned_origins - new_origins
        self.root.origins.difference_update(removed)
        self.root.origins.update(new_origins)
        self.root.hosts.difference_update(urlsplit(origin).netloc for origin in removed)
        self.root.hosts.update(urlsplit(origin).netloc for origin in new_origins)
        self._owned_origins = new_origins

    def _start(self, address):
        listener = self.server_factory((address, self.port), self.bridge, self.config,
                                       self.web_dir, shared=self.root)
        thread = threading.Thread(target=self._serve, args=(listener, address),
                                  name='gateway-lan-' + address, daemon=True)
        thread.start()
        return listener, thread

    @staticmethod
    def _serve(listener, address):
        # The default thread hook is silent for SystemExit; record every way an
        # accept loop can end so a dead LAN entry never disappears unlogged.
        try:
            listener.serve_forever(poll_interval=0.5)
        except BaseException:
            LOGGER.exception('LAN listener crashed address=%s', address)
        finally:
            LOGGER.info('LAN listener stopped address=%s', address)

    @staticmethod
    def _wake_accept(listener):
        address = getattr(listener, 'server_address', None)
        if not address:
            return
        host, port = address[0], address[1]
        if host in ('0.0.0.0', ''):
            host = '127.0.0.1'
        elif host == '::':
            host = '::1'
        try:
            family = socket.AF_INET6 if ':' in host else socket.AF_INET
            with socket.socket(family, socket.SOCK_STREAM) as wake:
                wake.settimeout(0.5)
                wake.connect((host, port))
        except OSError:
            pass

    @classmethod
    def _interrupt_accept(cls, listener):
        # On Linux closing a listening descriptor from another thread does not
        # release an in-flight accept(). A short loopback connection wakes the
        # accept so the old thread exits and the port can be rebound.
        cls._wake_accept(listener)
        sock = getattr(listener, 'socket', None)
        if sock is not None:
            try:
                sock.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass

    def _close(self, entry):
        listener, thread = entry
        if thread.is_alive():
            # shutdown() waits for serve_forever to notice; a wedged accept loop
            # would hold the manager lock forever. Bound the wait, then wake the
            # accept loop and free the socket so the address can be bound again.
            failure = []

            def stop():
                try:
                    listener.shutdown()
                except BaseException as exc:
                    failure.append(exc)

            helper = threading.Thread(target=stop, name='lan-listener-shutdown', daemon=True)
            helper.start()
            helper.join(self.SHUTDOWN_TIMEOUT)
            if failure:
                raise failure[0]
            if helper.is_alive():
                LOGGER.warning('LAN listener did not stop within %.1fs thread=%s; interrupting accept',
                               self.SHUTDOWN_TIMEOUT, thread.name)
                self._interrupt_accept(listener)
                thread.join(timeout=self.SHUTDOWN_TIMEOUT)
                if thread.is_alive():
                    listener.server_close()
                    self._interrupt_accept(listener)
                    thread.join(timeout=self.SHUTDOWN_TIMEOUT)
                    if thread.is_alive():
                        raise OSError(f'LAN listener did not stop thread={thread.name}')
                    if failure:
                        raise failure[0]
                    return
            else:
                thread.join(timeout=self.SHUTDOWN_TIMEOUT)
            if failure:
                raise failure[0]
        # An ended (or never started) accept loop cannot acknowledge shutdown().
        listener.server_close()

    def _discard(self, address, reason):
        entry = self.listeners.pop(address)
        self._probe_failures.pop(address, None)
        LOGGER.warning('LAN listener unhealthy address=%s reason=%s', address, reason)
        try:
            self._close(entry)
        except OSError:
            LOGGER.warning('Could not stop unhealthy LAN listener address=%s', address, exc_info=True)
            try:
                entry[0].server_close()
            except OSError:
                pass

    def apply(self, addresses):
        desired = list(dict.fromkeys(addresses))
        with self.lock:
            previous = list(self.active)
            previous_lost = set(self._lost)
            previous_recovery = dict(self._recovery_errors)
            dead = [address for address, entry in self.listeners.items()
                    if not entry[1].is_alive()]
            if set(desired) == set(self.active) and not self.error and not self._recovery_errors and not dead:
                return list(self.active), ''
            # The address set never changes when an accept loop dies, so a dead
            # thread must be reopened explicitly.
            for address in dead:
                self._discard(address, 'listener thread stopped')
            errors = []
            started = []
            for address in desired:
                if address in self.listeners:
                    continue
                self._recovery_errors.pop(address, None)
                try:
                    entry = self._start(address)
                    self.listeners[address] = entry
                    started.append(address)
                    self.configure(entry[0])
                except OSError as exc:
                    errors.append(f'{address}: {exc}')
            if errors:
                # Never publish a partial replacement. Roll back listeners that
                # were newly opened, and keep the previous working listeners.
                for address in list(started):
                    if address in previous:
                        continue
                    entry = self.listeners[address]
                    try:
                        self._close(entry)
                        del self.listeners[address]
                    except OSError:
                        pass
                # A failed replacement must not forget addresses the watchdog
                # still has to retry; the caller may roll back to them.
                self._lost = previous_lost
                self._recovery_errors = previous_recovery
                self.active = sorted(self.listeners)
                self.error = '; '.join(errors)
                self._set_origins(self.active)
                return list(self.active), self.error
            for address in list(self.listeners):
                if address in desired:
                    continue
                entry = self.listeners[address]
                try:
                    self._close(entry)
                    del self.listeners[address]
                except OSError as exc:
                    errors.append(f'{address}: {exc}')
            # Prune lost addresses only after the desired replacement is in place.
            self._lost.intersection_update(desired)
            self._lost.difference_update(self.listeners)
            self._recovery_errors = {address: message for address, message in self._recovery_errors.items()
                                     if address in self._lost}
            self.active = sorted(self.listeners)
            self.error = '; '.join(errors)
            self._set_origins(self.active)
            return list(self.active), self.error

    def check_health(self):
        """Reopen LAN listeners whose accept loop ended or stopped answering."""
        with self.lock:
            if self._closing.is_set():
                return
            entries = dict(self.listeners)
        # Probe outside the lock: each probe may wait for its full timeout.
        unanswered = {address for address, entry in entries.items()
                      if entry[1].is_alive() and not self.probe(address, self.port)}
        with self.lock:
            if self._closing.is_set():
                return
            self._probe_failures = {address: count for address, count in self._probe_failures.items()
                                    if address in self.listeners}
            for address, entry in entries.items():
                if self.listeners.get(address) is not entry:
                    continue
                alive = entry[1].is_alive()
                if alive and address not in unanswered:
                    self._probe_failures.pop(address, None)
                    continue
                if alive:
                    count = self._probe_failures.get(address, 0) + 1
                    self._probe_failures[address] = count
                    LOGGER.warning('LAN listener probe failed address=%s count=%d', address, count)
                    if count < self.HEALTH_FAILURES:
                        continue
                self._discard(address, 'no HTTP answer' if alive else 'listener thread stopped')
                self._lost.add(address)
            errors = {}
            for address in sorted(self._lost - set(self.listeners)):
                try:
                    entry = self._start(address)
                except OSError as exc:
                    errors[address] = f'{address}: {exc}'
                    continue
                self.listeners[address] = entry
                self.configure(entry[0])
                LOGGER.warning('LAN listener reopened address=%s', address)
            self._lost.difference_update(self.listeners)
            self._recovery_errors.update(errors)
            self._recovery_errors = {address: message for address, message in self._recovery_errors.items()
                                     if address in self._lost}
            self.active = sorted(self.listeners)
            self._set_origins(self.active)
        self._notify_change()

    def set_watch_notify(self, callback):
        with self.lock:
            self._watch_notify = callback

    def _notify_change(self):
        with self.lock:
            callback = self._watch_notify
        if callback is None:
            return
        try:
            callback()
        except Exception:
            LOGGER.exception('LAN listener change notification failed')

    def start_watchdog(self):
        # Independent of network adaptation: it also runs when adaptation is off
        # and is never delayed by a slow interface enumeration.
        with self.lock:
            if self._watchdog is not None or self._closing.is_set():
                return
            self._watchdog = threading.Thread(target=self._watch, name='lan-listener-watchdog',
                                              daemon=True)
            self._watchdog.start()

    def _watch(self):
        while not self._closing.wait(self.HEALTH_INTERVAL):
            try:
                self.check_health()
            except Exception:
                LOGGER.exception('LAN listener health check failed')

    def addresses(self):
        with self.lock:
            return list(self.active)

    def error_message(self):
        with self.lock:
            parts = [self.error] + [self._recovery_errors[address] for address in sorted(self._recovery_errors)]
            return '; '.join(part for part in parts if part)

    def close(self):
        self._closing.set()
        failures = []
        with self.lock:
            for address in list(self.listeners):
                entry = self.listeners[address]
                try:
                    self._close(entry)
                    del self.listeners[address]
                except OSError as exc:
                    failures.append(f'{address}: {exc}')
            self.active = sorted(self.listeners)
            self.error = '; '.join(failures)
            self._recovery_errors = {}
            self._set_origins(self.active)


class RuntimeNetworkMonitor:
    """Opt-in adaptation: native change events, with a slow polling fallback."""

    RETRY_MIN = 2.0
    RETRY_MAX = 60.0

    def __init__(self, data_dir, preferences, port, manager, instance_id,
                 enumerator=None, interval=30.0, stability=3.0,
                 route_enumerator=None, clock=time.monotonic, pid=None,
                 enabled=False, watcher_factory=None):
        self.data_dir = Path(data_dir)
        self.path = self.data_dir/'network-status.json'
        self.preferences = preferences
        self.port = port
        self.manager = manager
        self.instance_id = str(instance_id or '')
        self.enumerator = enumerator or enumerate_interfaces
        self.route_enumerator = route_enumerator or network_signature
        self.watcher_factory = watcher_factory or watch_changes
        self.interval = interval
        self.stability = stability
        self.clock = clock
        self.pid = pid
        self.enabled = bool(enabled)
        self.closed = threading.Event()
        self.worker = None
        self.watcher = None
        self._stop = threading.Event()
        self._wake = threading.Event()
        self.lifecycle_lock = threading.Lock()
        self.lock = threading.RLock()
        if hasattr(self.manager, 'set_watch_notify'):
            self.manager.set_watch_notify(self._listener_changed)
        self.pending = None
        self.pending_since = None
        self.pending_route = None
        self.pending_route_since = None
        self.route_signature = None
        self.interfaces = []
        self.active = []
        self.network_changed = None
        self.network_cancelled = None
        self.last_status_key = None
        self._initialized = False
        self._generation = 0
        self._retry_at = 0.0
        self._retry_delay = self.RETRY_MIN
        self._scan_error = ''
        self._fast_until = None

    def _desired(self):
        selected = self.preferences.get('lanInterfaces')
        if not self.preferences.get('lan'):
            return []
        if selected is None:
            return sorted(eligible_lan_addresses(self.interfaces))
        wanted = set(selected)
        return sorted({address for row in self.interfaces if row['id'] in wanted
                       for address in row.get('addresses', [])})

    def _route_signature(self):
        value = self.route_enumerator(self.interfaces)
        return json.loads(json.dumps(value, sort_keys=True)) if value is not None else {}

    def _status(self):
        selected = self.preferences.get('lanInterfaces')
        error = str(self.manager.error_message() or self._scan_error)
        pending = self.enabled and self.pending is not None and self.pending != self.active
        route_pending = self.enabled and self.pending_route != self.route_signature
        return {
            'pid': self.pid,
            'instanceId': self.instance_id,
            'enabled': self.enabled,
            'mode': 'off' if not self.preferences.get('lan') else
                    'all' if selected is None else 'selected',
            'selectedInterfaces': [] if selected is None else [str(item) for item in selected],
            'interfaces': self.interfaces,
            'addresses': list(self.active),
            'pendingAddresses': list(self.pending) if pending else [],
            'stable': self._initialized and not pending and not route_pending and not error,
            'error': error,
        }

    def status(self):
        with self.lock:
            return self._status()

    def _publish(self):
        status = self._status()
        key = json.dumps(status, separators=(',', ':'), sort_keys=True)
        if key != self.last_status_key:
            status['updatedAt'] = int(time.time())
            try:
                _write_status(self.path, status)
            except OSError:
                LOGGER.warning('Could not write network adaptation status', exc_info=True)
            else:
                self.last_status_key = key

    def scan(self, initial=False):
        # The disabled mode initializes LAN once; subsequent calls do no work.
        with self.lock:
            if self.closed.is_set() or (not self.enabled and
                    (not initial or self._initialized)):
                return list(self.active)
            generation = self._generation
        rows = self.enumerator()
        with self.lock:
            if generation != self._generation or self.closed.is_set():
                return list(self.active)
            self.interfaces = rows
            self._scan_error = ''
            desired = self._desired()
            now = self.clock()
            if desired != self.active and self._fast_until is None:
                self._fast_until = now + 12.0
            if self.pending != desired:
                self.pending = desired
                self.pending_since = now
                self._retry_at = 0.0
                self._retry_delay = self.RETRY_MIN
            lan_ready = initial or now - self.pending_since >= self.stability
            if lan_ready and (not self._initialized or desired != self.active or
                              self.manager.error_message()) and now >= self._retry_at:
                self.active, error = self.manager.apply(desired)
                if error:
                    self._retry_at = now + self._retry_delay
                    self._retry_delay = min(self.RETRY_MAX, self._retry_delay * 2)
                else:
                    self._retry_at = 0.0
                    self._retry_delay = self.RETRY_MIN
            self.active = self.manager.addresses()
            route_changed = False
            if self.enabled:
                next_route = self._route_signature()
                if self.pending_route != next_route:
                    self.pending_route = next_route
                    self.pending_route_since = now
                    if self._fast_until is None:
                        self._fast_until = now + 12.0
                if self.route_signature is None or initial:
                    self.route_signature = next_route
                elif (next_route != self.route_signature and
                      now - self.pending_route_since >= self.stability):
                    self.route_signature = next_route
                    route_changed = True
            self._initialized = True
            if self.pending == self.active and self.pending_route == self.route_signature:
                self._fast_until = None
            self._publish()
            if route_changed and self.network_changed:
                try:
                    self.network_changed()
                except Exception:
                    LOGGER.exception('Network route check failed')
            return list(self.active)

    def apply_preferences(self, preferences):
        """An explicit edit applies immediately even when automatic adaptation is off."""
        rows = self.enumerator()
        with self.lock:
            old = self.preferences
            self.preferences = dict(preferences)
            self.interfaces = rows
            self.active, error = self.manager.apply(self._desired())
            if error:
                self.preferences = old
                self.active, _ = self.manager.apply(self._desired())
                self._publish()
                raise ValueError(error)
            self._generation += 1
            self.pending = list(self.active)
            self.pending_since = self.clock()
            self._retry_at = 0.0
            self._retry_delay = self.RETRY_MIN
            self._publish()

    def _wait_interval(self):
        with self.lock:
            now = self.clock()
            if self._retry_at > now:
                return min(self.interval, self._retry_at - now)
            if (self.pending != self.active or self.pending_route != self.route_signature):
                if self._fast_until is not None and now < self._fast_until:
                    return min(2.0, self.interval)
                return self.interval
            return self.interval

    def _run(self, stop):
        last_scan = 0.0
        while not stop.is_set() and not self.closed.is_set():
            # Coalesce bursty OS events; callbacks never enumerate or bind.
            with self.lock:
                spacing = self.interval if (self._fast_until is not None and
                           self.clock() >= self._fast_until) else 2.0
            if stop.wait(max(0.0, spacing - (time.monotonic() - last_scan))):
                break
            self._wake.clear()
            try:
                self.scan()
            except Exception as exc:
                with self.lock:
                    self._scan_error = str(exc)
                    self._retry_at = self.clock() + self._retry_delay
                    self._retry_delay = min(self.RETRY_MAX, self._retry_delay * 2)
                    try:
                        self._publish()
                    except OSError:
                        pass
                LOGGER.exception('Network adaptation scan failed')
            last_scan = time.monotonic()
            self._wake.wait(self._wait_interval())

    def start(self):
        self.set_enabled(self.enabled)

    def set_enabled(self, enabled):
        with self.lifecycle_lock:
            if enabled and self.worker and self.worker.is_alive() and self._stop.is_set():
                raise ValueError('Previous network monitor is still stopping')
            with self.lock:
                if self.closed.is_set():
                    return self._status()
                changed = self.enabled != bool(enabled)
                self.enabled = bool(enabled)
                if changed:
                    self._generation += 1
                    self.pending = None
                    self.pending_route = self.route_signature
                    self._retry_at = 0.0
                    self._retry_delay = self.RETRY_MIN
                    self._fast_until = None
                if self._initialized:
                    self._publish()
            if self.enabled:
                if not self.worker or not self.worker.is_alive():
                    self._stop = threading.Event()
                    self._wake.clear()
                    try:
                        self.watcher = self.watcher_factory(self._wake.set)
                    except Exception:
                        LOGGER.exception('Network event watcher unavailable; using fallback checks')
                    self.worker = threading.Thread(target=self._run, args=(self._stop,),
                                                   name='network-adaptation', daemon=True)
                    self.worker.start()
            else:
                self._stop.set()
                self._wake.set()
                if self.network_cancelled:
                    self.network_cancelled()
                if self.watcher:
                    self.watcher.close()
                    self.watcher = None
                if self.worker and self.worker is not threading.current_thread():
                    self.worker.join(timeout=5)
                    if not self.worker.is_alive():
                        self.worker = None
            return self.status()

    def _listener_changed(self):
        with self.lock:
            if self.closed.is_set():
                return
            self.active = self.manager.addresses()
            self._publish()

    def addresses(self):
        with self.lock:
            return list(self.active)

    def close(self):
        self.set_enabled(False)
        self.closed.set()
        self.manager.close()
        try:
            self.path.unlink()
        except FileNotFoundError:
            pass
