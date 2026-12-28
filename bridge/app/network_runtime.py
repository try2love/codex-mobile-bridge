"""Change individual direct-access entries without replacing the gateway owner."""
import logging
import threading
from copy import deepcopy
from urllib.parse import urlsplit

from bridge.app.network_settings import candidate, runtime_settings, update_config, write_network
from bridge.features.network.runtime import notify_route_rechecks
from bridge.features.network.tunnel import QuickTunnel

LOG = logging.getLogger(__name__)


class QuickConnection:
    def __init__(self, executable, port, directory, origin):
        self.tunnel = QuickTunnel(executable, port, directory, lambda value: origin(self, value))
        self.thread = None

    def start(self):
        def connect():
            try:
                self.tunnel.start()
            except (RuntimeError, OSError):
                if not self.tunnel.closed.is_set():
                    self.tunnel.status('failed', '临时 HTTPS 连接失败，请检查网络并查看 Cloudflare 日志；其他连接仍可使用。')
                    LOG.exception('Quick Tunnel startup failed')
        self.thread = threading.Thread(target=connect, daemon=True)
        self.thread.start()

    def close(self):
        self.tunnel.close()
        if self.thread:
            self.thread.join(timeout=5)

    def network_changed(self):
        self.tunnel.network_changed()

    def cancel_network_check(self):
        self.tunnel.cancel_network_check()


class NetworkRuntime:
    def __init__(self, server, config, directory, preferences, origins, monitor, create):
        self.server, self.config, self.directory = server, config, directory
        self.preferences, self.origins = deepcopy(preferences), set(origins)
        self.monitor, self.create = monitor, create
        self.entries, self.secrets = {}, {}
        self.lock = threading.RLock()
        self.origin_lock = threading.Lock()
        self.owned_origins = set(origins)
        self.quick_origin, self.quick_owner = None, None
        self.closed = False

    @property
    def quick(self):
        return self.quick_owner.tunnel if self.quick_owner else None

    def _publish_origins(self):
        desired = self.origins | ({self.quick_origin} if self.quick_origin else set())
        removed = self.owned_origins - desired
        self.server.origins.difference_update(removed)
        self.server.hosts.difference_update(urlsplit(origin).netloc for origin in removed)
        self.server.secure_hosts.difference_update(urlsplit(origin).netloc for origin in removed)
        self.server.origins.update(desired)
        self.server.hosts.update(urlsplit(origin).netloc for origin in desired)
        self.server.secure_hosts.update(urlsplit(origin).netloc for origin in desired)
        self.owned_origins = desired

    def _quick_origin(self, owner, origin):
        with self.origin_lock:
            if owner is not self.quick_owner or self.closed:
                return
            self.quick_origin = origin
            self._publish_origins()

    def _key(self, entry, prefs, secrets):
        if entry['accessMode'] == 'quick':
            # Editor-only fields for the other connection types do not affect this child.
            return ('quick', str(prefs['cloudflared']), prefs['port'])
        return ({key: value for key, value in entry.items() if key != 'name'},
                str(prefs['cloudflared']) if entry['accessMode'] in ('quick', 'cloudflare') else None,
                secrets.get(entry['id']))

    def _stop(self, identifier):
        _, owner = self.entries.pop(identifier)
        if owner is self.quick_owner:
            with self.origin_lock:
                self.quick_owner = self.quick_origin = None
                self._publish_origins()
        if owner:
            owner.close()

    def _reconcile(self, prefs, secrets):
        desired = {entry['id']: entry for entry in prefs['connections'] if entry['enabled']}
        for identifier, (key, _) in list(self.entries.items()):
            if identifier not in desired or key != self._key(desired[identifier], prefs, secrets):
                self._stop(identifier)
        for identifier, entry in desired.items():
            if identifier in self.entries:
                continue
            if entry['accessMode'] == 'quick':
                owner = QuickConnection(prefs['cloudflared'], prefs['port'], self.directory, self._quick_origin)
                with self.origin_lock:
                    self.quick_owner = owner
            else:
                owner = self.create(entry, prefs, secrets.get(identifier))
            self.entries[identifier] = (self._key(entry, prefs, secrets), owner)
            if owner:
                owner.start()

    def start(self, secrets):
        with self.lock:
            self.secrets = deepcopy(secrets)
            self._reconcile(self.preferences, self.secrets)

    def network_changed(self):
        # Monitor callbacks already hold its lock; never invert the control lock order.
        notify_route_rechecks([owner.network_changed for _, owner in list(self.entries.values())
                               if owner and hasattr(owner, 'network_changed')])

    def cancel_network_check(self):
        for _, owner in list(self.entries.values()):
            if owner and hasattr(owner, 'cancel_network_check'):
                owner.cancel_network_check()

    def control(self, value):
        from bridge.app.desktop import Desktop
        with self.lock:
            if self.closed or value.get('instanceId') != self.server.instance_id:
                raise ValueError('网关实例已变化，请刷新后重试')
            desktop = Desktop(self.directory)
            old, config = desktop.preferences(), desktop.config()
            prior_origins = config.get('origins', [])
            if runtime_settings(old, prior_origins) != runtime_settings(self.preferences, self.origins):
                raise ValueError('运行配置已变化，请刷新或重启后重试')
            edit = value['edit']
            new, origins = candidate(old, config, edit)
            if new['port'] != self.preferences['port']:
                raise ValueError('修改监听端口需要重新启动网关')
            temporary = {**self.secrets, **edit.get('connectionSecrets', {})}
            credential = edit.get('credential') if edit['setting'] == 'connection' else None
            if credential:
                temporary[edit['id']] = credential['secrets']
            changed = [entry for entry in new['connections'] if entry['enabled'] and
                       (entry['id'] not in self.entries or
                        self.entries[entry['id']][0] != self._key(entry, new, temporary))]
            desktop.check_startup({**new, 'connections': changed}, temporary)
            previous_secrets = self.secrets
            lan_changed = any(new[key] != self.preferences[key] for key in ('lan', 'lanInterfaces'))
            try:
                self._reconcile(new, temporary)
                if lan_changed:
                    self.monitor.apply_preferences(new)
                with self.origin_lock:
                    self.origins = set(origins)
                    self._publish_origins()
                self.server.local_access = new['localAccess']
                update_config(self.config, new, origins)
                write_network(desktop, new, origins)
                if credential and credential['remember']:
                    desktop.connection_credentials({'id': edit['id'], 'secrets': credential['secrets']})
            except Exception as error:
                try:
                    self._reconcile(self.preferences, previous_secrets)
                    if lan_changed:
                        self.monitor.apply_preferences(self.preferences)
                    with self.origin_lock:
                        self.origins = set(prior_origins)
                        self._publish_origins()
                    self.server.local_access = self.preferences['localAccess']
                    update_config(self.config, self.preferences, prior_origins)
                    write_network(desktop, old, prior_origins)
                except Exception as recovery:
                    raise ValueError(f'{error}。恢复失败：{recovery}') from error
                raise ValueError(f'{error}。已恢复原配置。') from error
            self.preferences = deepcopy(new)
            self.secrets = {entry['id']: temporary[entry['id']] for entry in new['connections']
                            if entry['id'] in temporary}
            return {'applied': True}

    def close(self):
        with self.lock:
            self.closed = True
            for identifier in list(self.entries):
                self._stop(identifier)
