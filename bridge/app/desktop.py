"""Local desktop controller. No management API is exposed to the network."""
import errno
import hashlib
import http.client
import json
import os
import secrets
import shutil
import socket
import stat
import subprocess
import sys
import threading
import time
from contextlib import closing
from pathlib import Path
from urllib.parse import urlsplit, parse_qsl

from bridge.resources import project_root

from bridge.features.auth.auth import Auth, password_matches, password_record, session_hours, session_file_lock
from bridge.app.lifecycle import read_record, request_stop, request_pairing
from bridge.features.notifications.channels import Notifications, read_json, read_status_json, write_json, settings, save_settings, save_webhook_endpoint, webhook_config, publish, publish_bark, publish_pushplus, publish_webhook, visible_webhook, destination, WebhookDeliveryError, resolved_webhook_provider
import bridge.features.network.access as access
import bridge.features.network.addresses as network
import bridge.features.network.interfaces as interfaces
from bridge.features.network.adaptation import settings as adaptation_settings, migrate_legacy_interfaces
from bridge.api.validation import FieldError, at_field


def password_revision(auth):
    # A fresh random salt accompanies each password change. No password verifier leaves the worker.
    identity = [auth.get(key) for key in ('mode', 'username', 'salt')]
    return hashlib.sha256(json.dumps(identity).encode()).hexdigest()


class Desktop:
    def __init__(self, data_dir):
        self.data_dir = Path(data_dir).expanduser().resolve()
        self.data_dir.mkdir(parents=True, exist_ok=True, mode=0o700)
        self.config_path = self.data_dir/'config.json'
        self.local_bridge = None
        self.local_sessions = None
        self.starting_until = 0
        self.watch_hosts = None
        self.password_retry = None

    def close_local(self, check_busy=False):
        if self.local_bridge:
            accounts = self.local_bridge.accounts
            if check_busy:
                accounts.assert_editable()
                if self.local_bridge.cli_access and self.local_bridge.cli_access.login.pending:
                    raise ValueError('请先完成或取消正在进行的登录')
                if self.local_sessions and self.local_sessions.login_pending():
                    raise ValueError('请先完成或取消正在进行的登录')
                if accounts.thread and accounts.thread.is_alive():
                    raise ValueError('请等待账号操作完成后再启动网关')
            # Finish in-flight account reads before transferring ownership.
            with self.local_bridge.account.lock:
                if self.local_sessions:
                    self.local_sessions.close()
                self.local_bridge.close()
            self.local_bridge = self.local_sessions = None

    def local_services(self):
        if time.monotonic() < self.starting_until:
            raise ValueError('网关正在启动，请稍后重试')
        if self.local_bridge is None:
            from bridge.app.service import Bridge
            from bridge.clients.manager import DesktopSessions, read_client_settings, settings_path
            from bridge.clients.discovery import discover_clients, inventory_current
            p = self.preferences()
            saved = read_client_settings(settings_path(self.data_dir/'desktop-sessions')) or {}
            inputs = {**p, **{key: value for key, value in saved.items()
                               if key.endswith(('Home', 'Application', 'Applications'))}}
            for key in ('desktopExecutable', 'desktopExecutableSource', 'desktopInstallation', 'claudeInstallation'):
                if saved.get('discoveryPreferences', {}).get(key):
                    inputs[key] = saved['discoveryPreferences'][key]
            discovered = saved['discovered'] if inventory_current(saved, inputs) else discover_clients(inputs)
            runtime = p.get('codexBin')
            self.local_bridge = Bridge(Path(p['codexHome']).expanduser(), self.data_dir,
                                       ipc_path=p.get('ipcPath') or None, codex_bin=runtime or None,
                                       desktop_account_events=True)
            if not runtime:
                reader = self.local_bridge.catalog_reader
                current = reader.executable
                # The selected installation wins over a default-path discovery;
                # follow_runtime still preserves explicit and live App sources.
                reader.follow_runtime(current, discovered['codex'].get('runtime'))
            self.local_sessions = DesktopSessions(self.data_dir, self.local_bridge)
        return self.local_bridge, self.local_sessions

    def local_control(self, action, capability, value):
        record = read_record(self.data_dir/'gateway-control.json')
        if record:
            if not self.status()['running']:
                raise ValueError('网关状态暂不可用，请稍后刷新')
            if not record.get(capability):
                raise ValueError('请重新启动网关以启用客户端管理')
            self.close_local(check_busy=True)
            self.starting_until = 0
            # Claude's normal exit can spend 75 seconds saving after menu dispatch.
            return request_pairing(self.data_dir, {'action': action, 'value': value}, timeout=140)
        bridge, sessions = self.local_services()
        if action == 'desktop-sessions':
            return sessions.control(value)
        if action == 'cli-access':
            return bridge.cli_access_control(value)
        return bridge.accounts_control(value) if action == 'accounts' else bridge.accounts.account(value)

    def cloud(self, value):
        from bridge.features.network.cloud_profiles import CloudProfiles
        if not isinstance(value, dict):
            raise ValueError('Invalid cloud operation')
        record = read_record(self.data_dir/'gateway-control.json')
        if record:
            if not self.status()['running'] or not record.get('cloudManagement'):
                raise ValueError('Restart the gateway to enable cloud management')
            return request_pairing(self.data_dir, {'action': 'cloud', 'value': value}, timeout=90)
        # Cloud account management must never initialize an agent/runtime service.
        return CloudProfiles(self.data_dir).control(value)

    def config(self):
        if not self.config_path.exists():
            password = secrets.token_urlsafe(18)
            write_json(self.config_path, {'auth': {'mode': 'password', 'username': 'admin', **password_record(password)}, 'origins': []})
            credentials = self.data_dir/'首次登录.txt'
            credentials.write_text('Codex App 手机网关\n账号：admin\n密码：'+password+'\n', encoding='utf-8')
            credentials.chmod(0o600)
        return read_json(self.config_path, {})

    def preferences(self):
        name = 'cloudflared.exe' if os.name == 'nt' else 'cloudflared'
        executable = self.data_dir/'bin'/name
        bundled = Path(getattr(sys, '_MEIPASS', project_root()/'dist'))/'cloudflared'/name
        detected = str(bundled) if bundled.is_file() else str(executable) if executable.is_file() else shutil.which(name) or ''
        if not detected and sys.platform == 'darwin':
            detected = next((value for value in ('/opt/homebrew/bin/cloudflared', '/usr/local/bin/cloudflared') if Path(value).is_file()), '')
        defaults = {'autoStart': False, 'port': 8787, 'lan': True, 'lanAddresses': None, 'lanInterfaces': None,
                    'localAccess': True, 'tunnel': (self.data_dir/'外网地址.txt').exists(),
                    'cloudflared': detected,
                    'codexHome': os.environ.get('CODEX_HOME', str(Path.home()/'.codex')),
                    'ipcPath': '', 'codexBin': ''}
        saved = read_json(self.data_dir/'desktop.json', {})
        if not saved.get('cloudflared') or not Path(saved['cloudflared']).is_file():
            saved['cloudflared'] = defaults['cloudflared']
        if 'lanInterfaces' not in saved:
            if saved.get('lanAddresses') is not None:
                rows = interfaces.enumerate_interfaces()
                saved['lanInterfaces'] = interfaces.migrate_addresses_to_interfaces(
                    rows, network.selected_addresses(saved.get('lanAddresses')))
            else:
                saved['lanInterfaces'] = None
        rows = access.connections({**defaults, **saved})
        return {**defaults, **{k: v for k, v in saved.items() if k not in access.DEFAULTS},
                'connections': rows, 'tunnel': any(c['enabled'] and c['accessMode'] == 'quick' for c in rows)}

    def status(self, *, require_listener=False):
        preferences = self.preferences()
        connected, supports, instance = False, False, None
        try:
            connection = http.client.HTTPConnection('127.0.0.1', preferences['port'], timeout=1)
            try:
                connection.request('GET', '/api/health')
                response = connection.getresponse()
                payload = json.loads(response.read(65536))
                if response.status != 200 or payload.get('service') != 'codex-mobile-bridge':
                    connection.request('GET', '/api/auth')
                    response = connection.getresponse()
                    payload = json.loads(response.read(65536))
                connected = response.status == 200 and (payload.get('service') == 'codex-mobile-bridge' or ('authenticated' in payload and 'passwordless' in payload))
                supports = bool(payload.get('notifications'))
                instance = payload.get('instanceId')
            finally:
                connection.close()
        except (OSError, ValueError, http.client.HTTPException):
            pass
        record = read_record(self.data_dir/'gateway-control.json')
        managed = connected and bool(record) and (not record.get('instanceId') or record['instanceId'] == instance)
        if not require_listener and not managed and record and record.get('instanceId'):
            # A specific loopback listener (for example an SSH forward) can
            # shadow a LAN listener. Verify the live owner through its
            # existing authenticated local channel, never merely a saved PID.
            try:
                reply = request_pairing(self.data_dir, {'action': 'status', 'ids': []}, timeout=1)
                if reply == {'states': {}} and read_record(self.data_dir/'gateway-control.json') == record:
                    managed = True
                    instance = record['instanceId']
                    supports = bool(record.get('notificationManagement'))
            except (OSError, ValueError):
                pass
        return {'running': managed, 'portOccupied': connected and not managed, 'supportsNotifications': supports,
                'pid': record.get('pid') if managed else None, 'instanceId': instance if managed else None}

    def snapshot(self):
        config = self.config()
        preferences = self.preferences()
        runtime = self.status()
        selected = interfaces.selected_interfaces(preferences.get('lanInterfaces'))
        network_status = {}
        if runtime['running']:
            value = read_status_json(self.data_dir/'network-status.json', {})
            if (value.get('pid') == runtime.get('pid') and
                    value.get('instanceId') == runtime.get('instanceId') and
                    value.get('mode') == ('off' if not preferences['lan'] else
                                          'all' if selected is None else 'selected')):
                network_status = {key: item for key, item in value.items() if key != 'updatedAt'}
        # The owned runtime publishes successfully bound addresses. A detected
        # address can still be settling or have failed to bind; never advertise it.
        rows = network_status.get('interfaces') if network_status else interfaces.enumerate_interfaces()
        if runtime['running']:
            static_addresses = network.selected_addresses(network_status.get('addresses', [])) or []
        else:
            static_addresses = (interfaces.eligible_lan_addresses(rows) if selected is None else
                                interfaces.addresses_for_interfaces(rows, selected))
        hosts = ['127.0.0.1', 'localhost'] + static_addresses if preferences['lan'] else ['127.0.0.1', 'localhost']
        if not preferences['localAccess']:
            hosts = [host for host in hosts if host not in ('127.0.0.1', 'localhost')]
        quick = read_status_json(self.data_dir/'cloudflare-status.json', {})
        if not runtime['running'] or quick.get('pid') != runtime.get('pid'):
            quick = {}
        quick_url = ''
        public = self.data_dir/'外网地址.txt'
        # Never offer a Quick Tunnel URL unless cloudflared says it is still ready.
        # A lost tunnel keeps its old text for a moment but its DNS record is gone.
        if runtime['running'] and preferences['tunnel'] and public.exists() and quick.get('state') == 'ready':
            value = public.read_text(encoding='utf-8').splitlines()[0]
            if value.startswith('https://'):
                quick_url = value
        urls = [url if url == quick_url else url+'/' for url in access.phone_urls(preferences, hosts, quick_url)]
        lan_urls = [f'https://{ip}:{preferences["port"]}/' for ip in static_addresses] if preferences['lan'] else []
        external = {}
        for entry in preferences['connections']:
            status = read_status_json(self.data_dir/('ssh-status-'+entry['id']+'.json'), {})
            if runtime['running'] and status.get('pid') == runtime.get('pid'):
                external[entry['id']] = status
        executable = preferences['cloudflared']
        cloudflared = {'path': executable, 'available': bool(executable and Path(executable).is_file() and os.access(executable, os.X_OK))}
        from bridge.features.notifications.addresses import entry_urls
        notification_urls = entry_urls(preferences, hosts, quick_url, external,
                                       lan_addresses=static_addresses) if runtime['running'] else []
        notifications = settings(self.data_dir)
        from bridge.features.accounts.secrets import pending_migrations
        return {'preferences': preferences, 'auth': self.visible_auth(config['auth']),
                'passwordRevision': password_revision(config['auth']),
                'origins': config.get('origins', []), 'notifications': self.visible_notifications(notifications),
                'notificationUrls': notification_urls,
                'securityNotificationStatus': read_status_json(self.data_dir/'security-notifications.json', {}),
                'addressNotificationStatus': read_status_json(self.data_dir/'address-notifications.json', {}),
                'notificationStatus': read_status_json(self.data_dir/'notification-status.json', {}),
                'dataDir': str(self.data_dir), 'credentialsAvailable': (self.data_dir/'首次登录.txt').exists(),
                'credentialMigrations': pending_migrations(self.data_dir, preferences['connections']),
                'networkInterfaces': rows, 'networkStatus': network_status,
                'networkAdaptation': {**adaptation_settings(self.data_dir),
                                      'running': runtime['running']},
                'runtime': runtime, 'urls': urls, 'lanUrls': lan_urls, 'externalStatus': external, 'cloudflared': cloudflared, 'quickTunnel': quick}

    def snapshot_stream(self, source, output):
        from concurrent.futures import ThreadPoolExecutor

        output_lock = threading.Lock()
        readers = {
            'snapshot': self.snapshot,
            'devices': lambda: self.devices({'action': 'list'}, live_only=True),
        }

        def publish(action, result):
            line = json.dumps({'action': action, **result}, ensure_ascii=False)
            with output_lock:
                print(line, file=output, flush=True)

        def read(action):
            try:
                result = {'ok': True, 'result': readers[action]()}
            except Exception as exc:
                result = {'ok': False, 'error': str(exc), 'validation': getattr(exc, 'validation', None)}
            publish(action, result)

        # Port and process changes must remain visible while the device request waits on the gateway.
        with ThreadPoolExecutor(max_workers=1) as devices:
            for line in source:
                try:
                    value = json.loads(line)
                    action = value.get('action') if isinstance(value, dict) else None
                    if not isinstance(action, str) or action not in readers or value != {'action': action}:
                        raise ValueError('不支持的状态查询')
                except ValueError as exc:
                    publish(None, {'ok': False, 'error': str(exc)})
                    continue
                if action == 'devices':
                    devices.submit(read, action)
                else:
                    read(action)

    def cloud_status(self, runtime=None):
        from bridge.features.network.cloud_profiles import CloudProfiles
        if runtime is None:
            runtime = self.status()
        value = CloudProfiles(self.data_dir).status()
        profiles = value.get('profiles', [])
        pid = runtime.get('pid')
        running = runtime['running'] and type(pid) is int and pid > 0
        unavailable = {'allowed': False, 'revision': 0, 'error': 'web_access_unavailable'}
        for profile in profiles:
            if profile.get('enabled') is False:
                profile['runtime'] = {'state': 'disabled'}
            elif not running or profile['runtime'].get('pid') != pid:
                profile['runtime'] = {'state': 'stopped'}
            if runtime['running']:
                profile['web_access'] = dict(unavailable)
        if running and profiles:
            try:
                current = request_pairing(self.data_dir, {'action': 'cloud', 'value': {'action': 'status'}}, timeout=2)
            except (OSError, ValueError, TimeoutError):
                current = {}
            observed_profiles = current.get('profiles') if isinstance(current, dict) else None
            if isinstance(observed_profiles, list):
                live = {profile['profile_id']: profile for profile in observed_profiles
                        if isinstance(profile, dict) and isinstance(profile.get('profile_id'), str)}
                for profile in profiles:
                    observed = live.get(profile['profile_id'], {})
                    observed_runtime = observed.get('runtime')
                    web = observed.get('web_access')
                    if (profile.get('enabled') is True and observed.get('enabled') is True
                            and profile['runtime'].get('pid') == pid
                            and isinstance(observed_runtime, dict) and observed_runtime.get('pid') == pid
                            and all(profile.get(key) and observed.get(key) == profile[key]
                                    for key in ('origin', 'account_id', 'gateway_id'))
                            and profile.get('connection_generation') is not None
                            and observed.get('connection_generation') == profile['connection_generation']
                            and isinstance(web, dict) and type(web.get('allowed')) is bool
                            and type(web.get('revision')) is int and 0 <= web['revision'] <= 2**53 - 1):
                        profile['web_access'] = web
                        requests = observed.get('pairing_requests')
                        if isinstance(requests, list) and len(requests) <= 200:
                            profile['pairing_requests'] = [
                                {key: row[key] for key in ('binding_id', 'requested_at_ms', 'expires_at_ms')}
                                for row in requests if isinstance(row, dict)
                                and isinstance(row.get('binding_id'), str) and len(row['binding_id']) == 36
                                and type(row.get('requested_at_ms')) is int and type(row.get('expires_at_ms')) is int]
        if len(profiles) == 1:
            value.update(profiles[0])
        return value

    def network_adaptation(self, value):
        if not isinstance(value, dict) or not (value == {'action': 'status'} or
                (set(value) == {'action', 'enabled'} and value['action'] == 'set'
                 and type(value['enabled']) is bool)):
            raise ValueError('网络变化自动恢复请求无效')
        record = read_record(self.data_dir/'gateway-control.json')
        runtime = self.status()
        if record:
            if not runtime['running']:
                raise ValueError('网关状态暂不可用，请稍后刷新')
            if not record.get('networkAdaptationManagement'):
                raise ValueError('请重新启动新版网关以调整网络变化自动恢复')
            return request_pairing(self.data_dir, {'action': 'network-adaptation', 'value': value}, timeout=10)
        if runtime['running'] or runtime.get('portOccupied') or time.monotonic() < self.starting_until:
            raise ValueError('网关正在启动或端口被占用，请稍后刷新')
        saved = adaptation_settings(self.data_dir,
                                    {'enabled': value['enabled']} if value['action'] == 'set' else None)
        return {**saved, 'running': False}

    @staticmethod
    def visible_auth(auth):
        return {'username': auth.get('username', 'admin'), 'mode': auth['mode'],
                **{key: auth.get(key, default) for key, default in Auth.LIFETIMES.items()}}

    @staticmethod
    def _validate_login(auth, connections, revoke):
        from bridge.app.network_settings import validate_funnel_auth
        username = auth.get('username')
        if auth.get('mode') not in ('password', 'none') or not isinstance(username, str) or not username.strip() or len(username) > 200:
            raise FieldError('请填写有效的登录账号和登录方式', 'username')
        validate_funnel_auth(auth, connections)
        if type(revoke) is not bool:
            raise FieldError('设备撤销选项格式不正确', 'revoke-bound-devices')
        return {key: at_field(key.replace('Hours', '-hours'), session_hours, auth[key])
                for key in Auth.LIFETIMES if key in auth}

    def _publish_auth(self, config, old_auth, preserve):
        if preserve:
            Auth.preserve_trusted_on_password_change(old_auth, config['auth'], self.data_dir,
                                                     lambda: write_json(self.config_path, config))
        else:
            write_json(self.config_path, config)

    def _password_context(self, value):
        config = read_json(self.config_path, {})
        if (not isinstance(value, dict) or value.get('dataDir') != str(self.data_dir) or not config.get('auth')
                or value.get('passwordRevision') != password_revision(config['auth'])):
            raise ValueError('设置已变化，请关闭后重新打开。')
        return config, self.preferences()

    def _prepare_password_restart(self, value, config, preferences, temporary):
        from bridge.app.network_settings import prepare_restart

        runtime = self.status()
        record = read_record(self.data_dir/'gateway-control.json')
        if runtime['portOccupied'] or (not runtime['running'] and time.monotonic() < self.starting_until):
            raise ValueError('网关状态正在变化，请稍后重试')
        if runtime['instanceId'] != value['instanceId'] or (not runtime['running'] and record):
            raise ValueError('网关实例已变化，请重试')
        if not runtime['running']:
            return
        if not value['instanceId']:
            raise ValueError('网关实例已变化，请重试')
        return prepare_restart(self, preferences, preferences, config.get('origins', []),
                               temporary, record, runtime, value.get('confirmation'))

    def change_password(self, value):
        allowed = {'dataDir', 'passwordRevision', 'instanceId', 'password', 'revokeBoundDevices',
                   'confirmation', 'connectionSecrets'}
        if not isinstance(value, dict) or set(value) - allowed or 'instanceId' not in value:
            raise ValueError('改密请求格式不正确')
        password, revoke = value.get('password'), value.get('revokeBoundDevices', True)
        if not isinstance(password, str) or not 12 <= len(password) <= 1000:
            raise FieldError('密码长度应为 12～1000 个字符', 'password')
        temporary = value.get('connectionSecrets', {})
        stopped = False
        with session_file_lock(self.data_dir/'network-settings'):
            try:
                with session_file_lock(self.config_path):
                    config, preferences = self._password_context(value)
                    old = config['auth']
                    self._validate_login(old, preferences['connections'], revoke)
                    if not revoke and old['mode'] != 'password':
                        raise ValueError('保留手机绑定需保持原账号和账号密码登录方式。')
                    if old.get('hash') and password_matches(old, password):
                        raise FieldError('请输入不同的新密码。', 'password')
                    config['auth'] = {**old, **password_record(password)}
                    pending = self._prepare_password_restart(value, config, preferences, temporary)
                    if pending:
                        return pending
                    stopped = value['instanceId'] is not None
                    if stopped:
                        state = self.status()
                        if state['running'] or state['portOccupied']:
                            raise ValueError('网关实例已变化，请重试')
                    self._publish_auth(config, old, not revoke)
            except Exception as error:
                if stopped:
                    try:
                        self.start({'connectionSecrets': temporary}, wait_ready=True)
                    except Exception as recovery:
                        raise ValueError(f'{error}。恢复网关失败：{recovery}') from error
                raise
            # The config write committed. Neither cleanup nor launch may turn it into a failed save.
            result = {'saved': True, 'passwordRevision': password_revision(config['auth'])}
            self.password_retry = None
            try:
                (self.data_dir/'首次登录.txt').unlink(missing_ok=True)
            except OSError:
                result['cleanupError'] = '首次登录凭据文件未能删除，文件内的旧密码已失效。'
            if stopped:
                try:
                    self.start({'connectionSecrets': temporary}, wait_ready=True)
                except Exception as error:
                    self.password_retry = (result['passwordRevision'], preferences['port'])
                    result['restartError'] = str(error) or '网关未能在新配置上启动，请查看网关日志'
            return result

    def retry_password_start(self, value):
        with session_file_lock(self.data_dir/'network-settings'):
            _, preferences = self._password_context(value)
            if (set(value) - {'dataDir', 'passwordRevision', 'port', 'connectionSecrets'}
                    or self.password_retry != (value['passwordRevision'], value.get('port'))
                    or preferences['port'] != value['port'] or read_record(self.data_dir/'gateway-control.json')):
                raise ValueError('网关状态已变化，请关闭后重新打开。')
            return self.start({'connectionSecrets': value.get('connectionSecrets', {})}, wait_ready=True)

    def save(self, value):
        with session_file_lock(self.data_dir/'network-settings'), session_file_lock(self.config_path):
            return self._save(value)

    def _save(self, value):
        from bridge.app import network_settings
        old_preferences = self.preferences()
        preferences = {**old_preferences, **{k: v for k, v in value['preferences'].items() if k in old_preferences}}
        incoming_preferences = value.get('preferences', {})
        incoming_interfaces = incoming_preferences.get('lanInterfaces')
        if 'lanAddresses' in incoming_preferences and incoming_interfaces is None:
            preferences['lanInterfaces'] = interfaces.migrate_addresses_to_interfaces(
                interfaces.enumerate_interfaces(), incoming_preferences.get('lanAddresses',
                                                                          preferences.get('lanAddresses')))
        network_settings.normalize_connections(preferences)
        port = preferences['port']
        if not isinstance(port, int) or isinstance(port, bool) or not 1 <= port <= 65535:
            raise FieldError('端口必须为 1–65535', 'port')
        preferences['lanAddresses'] = at_field('lan-scope', network.selected_addresses, preferences['lanAddresses'])
        preferences['lanInterfaces'] = at_field('lan-scope', interfaces.selected_interfaces,
                                                preferences['lanInterfaces'])
        for key in ('lan', 'tunnel', 'autoStart', 'localAccess'):
            if not isinstance(preferences[key], bool):
                raise ValueError('网络开关格式不正确')
        for key in ('codexHome', 'codexBin', 'ipcPath', 'cloudflared'):
            if not isinstance(preferences[key], str) or '\x00' in preferences[key] or len(preferences[key]) > 4096:
                raise FieldError('路径格式不正确', {'codexHome': 'codex-home', 'codexBin': 'codex-bin', 'ipcPath': 'ipc-path', 'cloudflared': 'cloudflared'}[key])
        if not Path(preferences['codexHome']).expanduser().is_dir():
            raise FieldError('Codex 数据目录不存在', 'codex-home')
        if self.status()['running'] and any(preferences[k] != old_preferences[k] for k in preferences if k != 'autoStart'):
            raise ValueError('请先停止网关再更改网络或运行路径，以免正在使用的地址失效')
        config = self.config()
        old_auth = dict(config['auth'])
        auth = value.get('auth')
        password, revoke = (auth.get('password', ''), auth.get('revokeBoundDevices', True)) if auth is not None else ('', True)
        if auth is not None:
            lifetimes = self._validate_login(auth, preferences['connections'], revoke)
            if not isinstance(password, str) or (password and not 12 <= len(password) <= 1000):
                raise FieldError('新密码至少需要 12 个字符', 'password')
            preserve_bound_devices = (bool(password) and not revoke and old_auth.get('mode') == 'password'
                                      and auth['mode'] == 'password' and old_auth.get('username') == auth['username'].strip())
            if preserve_bound_devices and (self.status()['running'] or self.status()['portOccupied']):
                raise ValueError('请先停止网关再更改密码并保留手机绑定')
        else:
            preserve_bound_devices = False
        origins = value.get('origins', config.get('origins', []))
        if not isinstance(origins, list):
            raise FieldError('额外 HTTPS 源格式不正确', 'origins')
        origins = [at_field('origins', access.origin, origin) for origin in origins]
        old_fixed = set()
        for old_origin in access.public_urls(old_preferences):
            try:
                old_fixed.add(access.origin(old_origin))
            except ValueError:
                continue
        extra = [origin for origin in origins if origin not in old_fixed]
        origins = list(dict.fromkeys(extra + access.public_urls(preferences)))
        if self.status()['running'] and origins != config.get('origins', []):
            raise ValueError('请先停止网关再更改 HTTPS 地址，保存后重新启动')
        if any(preferences[k] != old_preferences[k] for k in ('codexHome', 'codexBin', 'ipcPath')):
            self.close_local(check_busy=True)
        if 'notifications' in value:
            save_settings(self.data_dir, value['notifications'])
        if auth is not None:
            config['auth'].update(mode=auth['mode'], username=auth['username'].strip(), **lifetimes)
            if password:
                config['auth'].update(password_record(password))
        network_settings.update_config(config, preferences, origins)
        self._publish_auth(config, old_auth, preserve_bound_devices)
        write_json(self.data_dir/'desktop.json', preferences)
        if password:
            (self.data_dir/'首次登录.txt').unlink(missing_ok=True)
        return self.snapshot()

    def argv(self):
        p = self.preferences()
        args = ['--config', str(self.config_path), '--port', str(p['port']), '--codex-home', str(Path(p['codexHome']).expanduser())]
        for flag, key in [('--lan', 'lan'), ('--tunnel', 'tunnel')]:
            if p[key]:
                args.append(flag)
        for flag, key in [('--cloudflared', 'cloudflared'), ('--ipc-path', 'ipcPath'), ('--codex-bin', 'codexBin')]:
            if p[key]:
                args.extend([flag, p[key]])
        return args

    def network_settings(self, value):
        from bridge.app.network_settings import apply
        return apply(self, value)

    def check_startup(self, preferences, temporary, defer_legacy=False):
        if not Path(preferences['codexHome']).expanduser().is_dir():
            raise ValueError('请先选择存在的 Codex 数据目录')
        if any(c['enabled'] and c['accessMode'] in ('quick', 'cloudflare') for c in preferences['connections']):
            executable = preferences['cloudflared']
            if not executable or not Path(executable).is_file() or not os.access(executable, os.X_OK):
                raise ValueError('未找到可运行的 cloudflared，请在「其他网络设置」中检查 Cloudflare 组件。')
        access.validate_connections(preferences)
        from bridge.features.network.server_connection import managed
        if any(c['enabled'] and c['accessMode'] == 'server' and not managed(c, self.data_dir) for c in preferences['connections']) and not shutil.which('ssh'):
            raise ValueError('未找到 OpenSSH 客户端；请先安装或启用系统 SSH 客户端')
        from bridge.features.network.server_connection import credentials
        from bridge.features.accounts.secrets import LegacyCredentialsRequired
        for entry in preferences['connections']:
            if not entry['enabled']:
                continue
            if entry['accessMode'] == 'tailscale':
                from bridge.features.network.tailscale import require_identity
                require_identity(entry)
            if entry['accessMode'] == 'cloudflare' or (entry['accessMode'] == 'server' and entry.get('sshAuth', 'config') != 'config'):
                try:
                    secret = credentials(entry, self.data_dir, temporary.get(entry['id']))
                except LegacyCredentialsRequired:
                    if not defer_legacy:
                        raise
                    continue
                if entry['accessMode'] == 'cloudflare' and not secret.get('tunnelToken'):
                    raise FieldError('请先填写并保存 Cloudflare Tunnel Token。', 'tunnelToken', entry['id'])
                if entry['accessMode'] == 'server' and entry.get('sshAuth') == 'password' and not secret.get('password'):
                    raise FieldError('请先填写并保存 SSH 密码。', 'password', entry['id'])
                temporary[entry['id']] = secret

    def start(self, value=None, *, wait_ready=False):
        temporary = (value or {}).get('connectionSecrets', {})
        defer_legacy = sys.platform == 'darwin' and (value or {}).get('deferLegacyCredentials') is True
        self.config()
        state = self.status()
        if state['running']:
            if wait_ready:
                raise ValueError('网关实例已变化，请重试')
            return {'started': False, 'message': '已连接正在运行的网关'}
        self.close_local(check_busy=True)
        migrate_legacy_interfaces(self.config_path)
        preferences = self.preferences()
        self.check_startup(preferences, temporary, defer_legacy)
        rows = interfaces.enumerate_interfaces() if preferences['lan'] else []
        for address in network.bindings(preferences, rows):
            with socket.socket() as probe:
                if os.name != "nt":
                    probe.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
                try:
                    probe.bind((address, preferences['port']))
                except OSError as exc:
                    if exc.errno == errno.EADDRINUSE or getattr(exc, 'winerror', None) == 10048:
                        raise FieldError('端口已被占用，请更换监听端口后重试', 'port') from exc
                    raise ValueError('所选网卡地址不可用或端口已被占用，请检查网卡与端口；不会自动开放其他网卡') from exc
        command = [sys.executable] if getattr(sys, 'frozen', False) else [sys.executable, str(project_root()/'desktop.py')]
        command += ['serve', '--data-dir', str(self.data_dir), '--connection-secrets-stdin']
        if defer_legacy:
            command.append('--defer-legacy-credentials')
        kwargs = {'creationflags': subprocess.CREATE_NO_WINDOW | subprocess.CREATE_NEW_PROCESS_GROUP} if os.name == 'nt' else {'start_new_session': True}
        # Frozen children run as independent applications, not multiprocessing workers.
        environment = {**os.environ, 'PYINSTALLER_RESET_ENVIRONMENT': '1'}
        with (self.data_dir/'gateway.log').open('ab') as log:
            process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=log, stderr=log, env=environment, **kwargs)
            process.stdin.write(json.dumps(temporary).encode('utf-8'))
            process.stdin.close()
        self.starting_until = time.monotonic() + 30
        if wait_ready:
            deadline = time.monotonic() + 20
            while process.poll() is None and time.monotonic() < deadline:
                status = self.status(require_listener=True)
                if status['running'] and status['pid'] == process.pid:
                    threading.Thread(target=process.wait, daemon=True).start()
                    self.password_retry = None
                    return {'started': True, 'pid': process.pid}
                time.sleep(.1)
            if process.poll() is None:
                process.terminate()
                process.wait(timeout=5)
            self.starting_until = 0
            raise ValueError('网关未能在新配置上启动，请查看网关日志')
        self.password_retry = None
        return {'started': True, 'pid': process.pid, 'message': '正在启动网关'}

    def stop(self, expected=None):
        record = read_record(self.data_dir/'gateway-control.json') or {}
        if record.get('accountsManagement'):
            state = request_pairing(self.data_dir, {'action': 'accounts', 'value': {'action': 'list'}}, timeout=5)
            if state.get('switch', {}).get('phase') in ('preparing', 'stopping', 'applying', 'starting', 'verifying', 'restoring'):
                raise ValueError('请等待账号切换完成后再停止网关')
        if expected is None:
            request_stop(self.data_dir)
        else:
            request_stop(self.data_dir, expected=expected)
        self.starting_until = 0
        return {'message': '网关已停止'}

    def accounts(self, value):
        return self.local_control('accounts', 'accountsManagement', value)

    def cli_access(self, value):
        return self.local_control('cli-access', 'cliAccessManagement', value)

    def desktop_sessions(self, value):
        return self.local_control('desktop-sessions', 'desktopSessionsManagement', value)

    def harness(self, value):
        from bridge.clients.deepseek.legacy_gateway import configuration, detect, save
        record = read_record(self.data_dir/'gateway-control.json') or {}
        if self.status()['running']:
            if not record.get('harnessManagement'):
                raise ValueError('请重新启动网关以启用 Harness')
            return request_pairing(self.data_dir, {'action': 'harness', 'value': value}, timeout=80)
        if record:
            raise ValueError('网关状态暂不可用，请稍后刷新')
        action = value.get('action', 'status')
        if action == 'save':
            save(self.data_dir, value.get('config', {}))
        elif action not in ('status', 'detect'):
            raise ValueError('请先启动网关')
        result = {'state': 'stopped', 'running': False, 'config': configuration(self.data_dir), 'logs': [], 'url': '/harness/'}
        if action == 'detect':
            result['detected'] = detect()
        return result

    def account(self, value):
        return self.local_control('account', 'accountManagement', value)

    def devices(self, value, *, live_only=False):
        if self.status()['running']:
            record = read_record(self.data_dir/'gateway-control.json') or {}
            if not record.get('deviceManagement'):
                raise ValueError('请重新启动网关以启用设备管理')
            return request_pairing(self.data_dir, {'action': 'devices', 'value': value})
        if live_only:
            return None
        if read_record(self.data_dir/'gateway-control.json'):
            raise ValueError('网关状态暂不可用，请稍后刷新设备列表')
        with closing(Auth(self.config()['auth'], self.data_dir)) as auth:
            return auth.manage(value)

    def notification_watches(self, value, *, preferences=None):
        if value.get('action') != 'list':
            record = read_record(self.data_dir/'gateway-control.json')
            if self.status()['running']:
                if not record or not record.get('notificationManagement'):
                    raise ValueError('请重新启动网关以管理会话通知')
                request_pairing(self.data_dir, {'action': 'notification-watches', 'value': value}, timeout=35)
            elif record:
                raise ValueError('网关状态暂不可用，请稍后刷新')
            else:
                Notifications(None, self.data_dir).control(value)
        rows = read_json(self.data_dir/'notification-watches.json', [])
        if not rows:
            return {'watches': rows}
        home = Path((preferences or self.preferences())['codexHome']).expanduser()
        store = None
        if any(row['host'] == 'local' for row in rows):
            from bridge.features.sessions.store import SessionStore, StoreUnavailable
            store = SessionStore(home)
        hosts = {}
        if any(row['host'] != 'local' for row in rows):
            if self.watch_hosts is None or self.watch_hosts.home != home:
                from bridge.clients.codex.remote import AppHosts
                self.watch_hosts = AppHosts(home)
            hosts = self.watch_hosts.hosts(cached=True)
        for row in rows:
            row['hostLabel'] = '此电脑' if row['host'] == 'local' else hosts.get(row['host'], {}).get('displayName') or hosts.get(row['host'], {}).get('alias') or row['host']
            if row['host'] == 'local':
                try:
                    meta = store.get(row['id'])
                    row.update(title=meta.get('name') or meta.get('title') or '未命名聊天', cwd=meta.get('cwd', ''))
                except (KeyError, StoreUnavailable):
                    pass
            row['notifyOnCompletion'] = bool(row.get('notifyOnCompletion'))
        return {'watches': rows}

    def test_notification(self, value=None):
        if (value or {}).get('channel') == 'address':
            from bridge.features.notifications.addresses import send_address
            from bridge.features.notifications.channels import channels
            config = settings(self.data_dir)
            snapshot = self.snapshot()
            urls = snapshot['notificationUrls']
            targets = channels(config)
            if not config['addressEnabled'] or not targets:
                raise ValueError('请先开启入口通知及至少一个通知通道，并保存配置。')
            if not urls:
                raise ValueError('请先启动网关，并启用局域网或等待外网入口就绪。')
            failed = []
            for channel in targets:
                try:
                    send_address(config, channel, urls, test=True)
                except Exception:
                    failed.append(channel)
            if failed:
                raise ValueError('部分通道发送失败：' + ', '.join(failed) + '；请在手机确认其他通道是否收到。')
            return {'message': '已向启用通道发送当前入口，请在手机确认是否收到。'}
        channel = (value or {}).get('channel', 'ntfy')
        webhook_id = (value or {}).get('webhookId', 'legacy')
        if channel not in ('ntfy', 'bark', 'pushplus', 'webhook'):
            raise ValueError('未知通知通道')
        name = {'bark': 'Bark', 'ntfy': 'ntfy', 'pushplus': 'PushPlus', 'webhook': 'Webhook'}[channel]
        sender = {'bark': publish_bark, 'ntfy': publish, 'pushplus': publish_pushplus, 'webhook': publish_webhook}[channel]
        config = settings(self.data_dir)
        if channel == 'webhook':
            config = webhook_config(config, webhook_id)
        elif 'webhookId' in (value or {}):
            raise ValueError('Webhook 标识只适用于 Webhook 测试')
        try:
            sender(config, 'Codex 手机通知测试', f'收到这条消息表示 {name} 通道已连通。')
        except WebhookDeliveryError as error:
            raise ValueError(str(error)) from None
        except Exception:
            raise ValueError(f'{name} 测试失败，请检查服务地址、认证和网络') from None
        provider = resolved_webhook_provider(config) if channel == 'webhook' else 'generic'
        accepted = {'feishu': '飞书', 'dingtalk': '钉钉', 'discord': 'Discord', 'telegram': 'Telegram'}.get(provider, name) + ' 已接受测试通知'
        return {'message': f'{accepted}，请在手机确认是否收到'}

    def deployment(self, value):
        entry = access.select_connection(self.preferences(), value)
        files = access.deployment(entry)
        return {'files': files, 'accessMode': entry['accessMode']}

    def export_deployment(self, value):
        import zipfile
        files = access.deployment(access.select_connection(self.preferences(), value))
        path = self.data_dir/'固定入口部署.zip'
        with zipfile.ZipFile(path, 'w', compression=zipfile.ZIP_DEFLATED) as archive:
            for name, content in files.items():
                archive.writestr(name, content)
        path.chmod(0o600)
        return {'path': str(path)}

    def _initial_password(self, value):
        unavailable = '当前密码未保留，无法查看。可设置新密码。'
        if set(value) != {'channel', 'dataDir', 'passwordRevision'}:
            raise ValueError(unavailable)
        with session_file_lock(self.config_path):
            config, _ = self._password_context(value)
            auth = config['auth']
            if auth.get('mode') != 'password' or not auth.get('hash'):
                raise ValueError(unavailable)
            path = self.data_dir/'首次登录.txt'
            try:
                before = path.lstat()
                if not stat.S_ISREG(before.st_mode) or before.st_size > 4096:
                    raise ValueError(unavailable)
                if os.name != 'nt' and before.st_mode & 0o077:
                    raise ValueError(unavailable)
                with open(path, 'rb', opener=lambda p, flags: os.open(p, flags | getattr(os, 'O_NOFOLLOW', 0))) as file:
                    if not os.path.samestat(before, os.fstat(file.fileno())):
                        raise ValueError(unavailable)
                    lines = file.read(4097).decode('utf-8').splitlines()
            except (OSError, UnicodeError):
                raise ValueError(unavailable) from None
            candidates = [line[3:] for line in lines if line.startswith('密码：')]
            if len(candidates) != 1 or not password_matches(auth, candidates[0]):
                raise ValueError(unavailable)
            return {'password': candidates[0]}

    def read_credentials(self, value):
        # Explicit private IPC only. Never include plaintext in polled snapshots.
        if isinstance(value, dict) and value.get('channel') == 'login':
            return self._initial_password(value)
        if isinstance(value, dict) and value.get('channel') == 'webhook':
            if set(value) - {'channel', 'webhookId'}:
                raise ValueError('Webhook 地址读取请求格式不正确')
            return {'webhookUrl': webhook_config(settings(self.data_dir), value.get('webhookId', 'legacy')).get('webhookUrl', '')}
        if value.get('id'):
            from bridge.features.accounts.secrets import read, LegacyCredentialsRequired
            if not any(c['id'] == value['id'] for c in self.preferences()['connections']):
                raise ValueError('请先保存连接配置。')
            try:
                return read(self.data_dir, value['id'])
            except LegacyCredentialsRequired:
                return {'migrationRequired': True}
        notification = settings(self.data_dir)
        return {key: notification[key] for key in ('token', 'barkKey', 'pushplusToken')}

    @staticmethod
    def delivery_targets(config):
        # Disabled channels can still be tested in the desktop editor.
        keys = ['ntfy', 'bark', 'pushplus', 'webhook']
        keys.extend('webhook:' + row['webhookId'] for row in config['webhookEndpoints'])
        return {key: destination(config, key) for key in keys}

    @staticmethod
    def visible_notifications(notifications):
        return {**notifications, 'token': '', 'hasToken': bool(notifications['token']), 'barkKey': '', 'hasBarkKey': bool(notifications['barkKey']), 'pushplusToken': '', 'hasPushplusToken': bool(notifications['pushplusToken']), **visible_webhook(notifications),
                'deliveryTargets': Desktop.delivery_targets(notifications)}

    def auth_settings(self, changes):
        allowed = {'mode', 'username', *Auth.LIFETIMES}
        if not isinstance(changes, dict) or not changes or set(changes) - allowed:
            raise ValueError('登录设置格式不正确')
        with session_file_lock(self.data_dir/'network-settings'), session_file_lock(self.config_path):
            preferences = self.preferences()
            config = self.config()
            old_auth = dict(config['auth'])
            merged = {**self.visible_auth(old_auth), **changes}
            lifetimes = self._validate_login(merged, preferences['connections'], True)
            config['auth'].update(mode=merged['mode'], username=merged['username'].strip(), **lifetimes)
            self._publish_auth(config, old_auth, False)
            return {
                'auth': self.visible_auth(config['auth']),
                'passwordRevision': password_revision(config['auth']),
            }

    def startup_settings(self, changes):
        if (not isinstance(changes, dict) or set(changes) - {'autoStart', 'loginStartup'}
                or not isinstance(changes.get('autoStart'), bool)
                or not isinstance(changes.get('loginStartup', False), bool)):
            raise ValueError('启动设置格式不正确')
        with session_file_lock(self.data_dir/'network-settings'):
            path = self.data_dir/'desktop.json'
            preferences = read_json(path, {})
            preferences['autoStart'] = changes.get('loginStartup', False) or changes['autoStart']
            write_json(path, preferences)
            return {'autoStart': preferences['autoStart']}

    def notification_settings(self, changes):
        allowed = {'enabled', 'topic', 'server', 'token', 'clearToken', 'barkEnabled', 'barkServer',
                   'barkKey', 'clearBarkKey', 'pushplusEnabled', 'pushplusToken', 'clearPushplusToken',
                   'mobileEnabled', 'mobileAppLinks', 'addressEnabled', 'addressName', 'securityEnabled',
                   'clickBase', 'includeTitle', 'includeAnswer'}
        if not isinstance(changes, dict):
            raise ValueError('通知配置格式不正确')
        changes = changes.copy()
        create_channel = changes.pop('createChannel', None)
        if not changes or changes.keys() - allowed:
            raise ValueError('通知配置格式不正确')
        return self.visible_notifications(save_settings(self.data_dir, changes, create_channel=create_channel))

    def webhook_endpoint(self, value):
        config, selected = save_webhook_endpoint(self.data_dir, value)
        return {**visible_webhook(config), 'selectedWebhookId': selected, 'deliveryTargets': self.delivery_targets(config)}

    def connection_credentials(self, value):
        entry = next((c for c in self.preferences()['connections'] if c['id'] == value.get('id')), None)
        if not entry:
            raise ValueError('请先保存连接配置。')
        from bridge.features.accounts.secrets import save, migrate
        if value.get('migrate') is True:
            migrate(self.data_dir, entry['id'])
        else:
            save(self.data_dir, entry['id'], value.get('secrets', {}))
        return {'message': '连接凭据已保存。'}

    def server_setup(self, value):
        entry = access.select_connection(self.preferences(), value, allow_disabled=True)
        if entry['accessMode'] != 'server':
            raise ValueError('请选择自有服务器连接。')
        import bridge.features.network.server_connection as server_connection
        action = value.get('action')
        if action == 'diagnostics':
            return {'prompt': server_connection.diagnostic_prompt(entry, value.get('language'))}
        if action == 'host':
            return server_connection.host_probe(entry, self.data_dir)
        if action == 'trust':
            return server_connection.trust(entry, self.data_dir, value.get('fingerprint'))
        if action == 'inspect':
            return server_connection.inspect(entry, self.data_dir, value.get('secrets'))
        raise ValueError('App 仅支持 SSH 连接检查；服务器安装与权限配置请手动完成。')

    def check_entry(self, value):
        status = self.status()
        if not status['running']:
            raise ValueError('请先启动网关，再检测固定入口')
        return access.check_entry(access.select_connection(self.preferences(), value), instance_id=status.get('instanceId'))

    def tailscale_setup(self, value):
        from bridge.features.network.tailscale import inspect
        if isinstance(value, dict) and 'draftPort' in value:
            return inspect(access.validate({'accessMode': 'tailscale', 'tailscalePort': value['draftPort']}))
        entry = access.select_connection(self.preferences(), value, allow_disabled=True)
        if entry['accessMode'] != 'tailscale':
            raise ValueError('请选择 Tailscale 连接。')
        return inspect(entry)

    def pairing(self, value):
        if value.get('action') == 'create':
            from bridge.features.auth.pairing import phone_origin
            snapshot = self.snapshot()
            url = value.get('url')
            if not snapshot['runtime']['running'] or url not in snapshot['urls']:
                raise ValueError('请先启动网关，再生成二维码')
            origin = phone_origin(url)
            # Probe the actual entry, without credentials or redirects, before granting access.
            if url in snapshot.get('lanUrls', ()):
                from bridge.features.network.lan_tls import local_probe
                remote = access.read_auth(origin, context=local_probe(self.data_dir))
            else:
                remote = access.read_auth(origin)
            if remote.get('instanceId') != snapshot['runtime']['instanceId']:
                raise ValueError('此地址未指向当前网关，请检查连接配置')
        return request_pairing(self.data_dir, value)

    def transfer_settings(self, value=None):
        from bridge.features.workspace.preferences import transfer_settings
        return transfer_settings(self.data_dir, value or None)

    def logs(self):
        # Reverse complete timestamped records, keeping traceback lines readable.
        import re
        paths = [('Gateway', self.data_dir/'gateway.log'), ('Cloudflare', self.data_dir/'tunnel.log')]
        for entry in self.preferences()['connections']:
            if entry['accessMode'] == 'server':
                paths.append((entry['name'] or entry['id'], self.data_dir/('ssh-tunnel-'+entry['id']+'.log')))
        sections = []
        for label, path in paths:
            if not path.exists():
                continue
            with path.open('rb') as handle:
                offset = max(0, path.stat().st_size - 18000)
                handle.seek(offset)
                if offset:
                    handle.readline()
                text = handle.read().decode('utf-8', errors='replace')
            records = []
            for line in text.splitlines():
                continuation = line.startswith((' ', '\t', 'Traceback', 'During handling', 'The above')) or re.match(r'^[\w.]*(?:Error|Exception|Interrupt|Exit|Warning):', line)
                if not records or (line and not continuation):
                    records.append([line])
                else:
                    records[-1].append(line)
            sections.append({'name': label, 'text': '\n'.join('\n'.join(record) for record in reversed(records))})
        notifications = settings(self.data_dir)
        secrets = [notifications.get('token'), notifications.get('barkKey'), notifications.get('pushplusToken'),
                   notifications.get('webhookSignSecret')]
        for entry in [notifications, *notifications.get('webhookEndpoints', [])]:
            webhook = entry.get('webhookUrl') or ''
            parsed_webhook = urlsplit(webhook) if webhook else None
            secrets.append(webhook)
            if parsed_webhook:
                secrets.extend((parsed_webhook.path if parsed_webhook.path not in ('', '/') else '', parsed_webhook.query))
                secrets.extend(segment for segment in parsed_webhook.path.split('/') if len(segment) >= 8)
                secrets.extend(value for _, value in parse_qsl(parsed_webhook.query) if value)
            for header in (entry.get('webhookHeaders') or {}).values():
                secrets.extend((header, header.rsplit(' ', 1)[-1]))
            secrets.append(entry.get('webhookSignSecret'))
        for secret in sorted({value for value in secrets if isinstance(value, str) and value}, key=len, reverse=True):
            if secret:
                for section in sections:
                    section['text'] = section['text'].replace(secret, '[REDACTED]')
        return {'sections': sections, 'text': '\n\n'.join('--- '+s['name']+' ---\n'+s['text'] for s in sections)}
