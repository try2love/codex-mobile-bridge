"""Exact-origin cloud accounts and device keys in the gateway's private vault."""
import base64
import hashlib
import json
import math
import socket
import sys
import time
import urllib.error
import urllib.request
import uuid
from datetime import datetime, timezone
from pathlib import Path

from bridge.features.accounts.secrets import backend, service
from bridge.features.auth.auth import session_file_lock
from bridge.features.auth.tls import client_context
from bridge.features.network.cloud_crypto import exact_origin, new_key, public_key
from bridge.features.network.cloud_access import BindingAccess, WebAccess
from bridge.features.notifications.channels import read_json, read_status_json, write_json
from bridge.features.notifications.cloud import CloudNotifications


class CloudError(ValueError):
    def __init__(self, code, status=0):
        self.code, self.status = code, status
        super().__init__("Cloud service: " + code)


class ProfileCloudVault:
    """Reuse the Mac profile container without reading legacy Keychain on startup."""
    def __init__(self, directory):
        self.directory = Path(directory)
        self.index_path = self.directory / 'cloud-vault.json'

    def values(self, vault):
        vault.bind(self.index_path)
        try:
            index = json.loads(vault.private_read(self.index_path))
        except FileNotFoundError:
            index = {}
        if not isinstance(index, dict) or any(value != 'gateway-v1' for value in index.values()):
            raise ValueError('invalid cloud vault index')
        raw = vault.read()
        values = json.loads(raw) if raw is not None else {}
        if (not isinstance(values, dict) or any(not isinstance(value, str) for value in values.values())
                or set(index) - set(values)):
            raise ValueError('incomplete cloud credentials')
        return values

    def get_password(self, name, key):
        from bridge.features.accounts.local_vault import LocalVault
        return self.values(LocalVault(self.directory, 'cloud')).get(key)

    def set_password(self, name, key, value):
        from bridge.features.accounts.local_vault import LocalVault
        vault = LocalVault(self.directory, 'cloud')
        with vault.locked():
            values = self.values(vault)
            values[key] = value
            self.write(vault, values)

    def write(self, vault, values):
        vault.write(json.dumps(values).encode())
        index = {key: 'gateway-v1' for key in values}
        vault.replace(self.index_path, json.dumps(index).encode(), before_replace=vault.verify)


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def scope(origin, account_id):
    exact_origin(origin)
    uuid.UUID(account_id)
    return hashlib.sha256((origin + "\0" + account_id).encode("ascii")).hexdigest()


def account_config(value):
    if value:
        if (not isinstance(value, dict)
                or set(value) != {'origin', 'account_id', 'gateway_id', 'login', 'enabled'}
                or not isinstance(value['login'], str) or len(value['login']) > 320
                or type(value['enabled']) is not bool):
            raise CloudError('invalid_local_configuration')
        scope(value['origin'], value['account_id'])
        uuid.UUID(value['gateway_id'])
    return value


def gateway_name(gateway_id):
    try:
        name = socket.gethostname().strip()
    except OSError:
        name = ''
    name = ''.join(char for char in name if char.isprintable()).encode('utf-8')[:100].decode('utf-8', 'ignore')
    return name.strip() or 'Computer-' + gateway_id[:8]


def device_name(record, proof):
    # Older cloud registrations name the platform, even when the phone supplies
    # its model in the verified pairing exchange. Never use a label as identity.
    registered = record['device_name'].strip()
    paired = proof.get('device_name', '').strip()
    if registered.casefold() in ('', 'phone', 'iphone', 'android phone') and paired:
        return paired if paired.casefold() not in ('ios codex bridge', 'android codex bridge', 'android bridge', 'harmonyos codex bridge', 'bridge mobile') else registered
    return registered


def cloud_time(value):
    if not isinstance(value, str) or len(value) > 64:
        raise CloudError('invalid_entitlement_response')
    try:
        parsed = datetime.fromisoformat(value.replace('Z', '+00:00'))
        if parsed.tzinfo is None:
            raise ValueError('timezone required')
        return parsed.astimezone(timezone.utc)
    except (OverflowError, ValueError):
        raise CloudError('invalid_entitlement_response') from None


def entitlement_seconds(value):
    if value['active'] is not True:
        return 0
    if value['required'] is False:
        return None
    return max(0, (cloud_time(value['expires_at']) - cloud_time(value['server_time'])).total_seconds())


def verified_entitlement(value):
    if (not isinstance(value, dict) or type(value.get('required')) is not bool
            or type(value.get('active')) is not bool):
        raise CloudError('invalid_entitlement_response')
    server_time = cloud_time(value.get('server_time')).isoformat()
    expires_at = value.get('expires_at')
    if expires_at is not None:
        expires_at = cloud_time(expires_at).isoformat()
    if value['required'] and value['active'] and expires_at is None:
        raise CloudError('invalid_entitlement_response')
    result = {'required': value['required'], 'active': value['active'],
              'expires_at': expires_at, 'server_time': server_time}
    if result['required'] and result['active'] and not entitlement_seconds(result):
        result['active'] = False
    return result


class Controller:
    def __init__(self, directory, profile_id=None, *, profiles=False):
        self.directory = Path(directory)
        self.path = self.directory / 'cloud-account.json'
        self.lock_path = self.directory / 'cloud-account.lock'
        self.profile_id = profile_id
        self.http_request = None
        self.profiles = profiles
        self.access = BindingAccess(directory)
        self.web_access = WebAccess(directory)

    def profile_store(self):
        from bridge.features.network.cloud_profiles import ProfileStore
        return ProfileStore(self.directory)

    def profile_mode(self):
        path = self.directory / 'cloud-profiles.json'
        return self.profiles or self.profile_id is not None or path.exists() or path.is_symlink()

    def metadata_path(self, name, config=None, *, read=False):
        if not self.profile_mode():
            return self.directory / name
        config = self.config() if config is None else config
        return self.profile_store().metadata_path(config, name, read=read)

    def _write_config(self, config):
        if self.profile_mode():
            self.profile_id = self.profile_store().save_config(config, self.profile_id)
        else:
            write_json(self.path, config)

    def web_access_state(self, config=None):
        config = self.config() if config is None else config
        if not config:
            return {'allowed': False, 'revision': 0, 'error': ''}
        return self.web_access.state(scope(config['origin'], config['account_id']), config['gateway_id'])

    def set_web_access(self, value, block=None):
        if (set(value) != {'action', 'origin', 'account_id', 'gateway_id', 'allowed', 'expected_revision'}
                or type(value['allowed']) is not bool or type(value['expected_revision']) is not int
                or not 0 <= value['expected_revision'] < 2**53 - 1):
            raise ValueError('invalid cloud operation')
        with session_file_lock(self.lock_path):
            config = self.config()
            if not config or any(value[key] != config[key] for key in ('origin', 'account_id', 'gateway_id')):
                raise CloudError('credential_scope_mismatch')
            current = self.web_access_state(config)
            if current['error']:
                raise CloudError(current['error'])
            if current['revision'] != value['expected_revision']:
                raise CloudError('web_access_conflict')
            if block is not None:
                block()
            try:
                self.web_access.save(scope(config['origin'], config['account_id']), config['gateway_id'],
                                     value['allowed'], current['revision'] + 1)
            except (OSError, ValueError):
                raise CloudError('web_access_storage_error') from None
            return self.status()

    def config(self):
        if self.profile_mode():
            return self.profile_store().config(self.profile_id)
        return account_config(read_json(self.path, {}))

    def _vault(self):
        vault = ProfileCloudVault(self.directory) if sys.platform == 'darwin' else backend()
        return vault, service(self.directory) + '.cloud.v1'

    def secret(self, config=None):
        config = self.config() if config is None else config
        if not config:
            raise CloudError('login_required', 401)
        vault, name = self._vault()
        try:
            raw = vault.get_password(name, scope(config['origin'], config['account_id']))
            value = json.loads(raw or '{}')
        except Exception:
            raise CloudError('local_vault_unavailable' if isinstance(vault, ProfileCloudVault)
                             else 'native_vault_unavailable') from None
        if raw is None and isinstance(vault, ProfileCloudVault):
            current = self.config()
            if current and all(current[key] == config[key] for key in ('origin', 'account_id')):
                raise CloudError('credential_migration_required')
        if value.get('origin') != config['origin'] or value.get('account_id') != config['account_id']:
            raise CloudError('login_required', 401)
        return value

    def save_secret(self, config, value):
        if value.get('origin') != config['origin'] or value.get('account_id') != config['account_id']:
            raise CloudError('credential_scope_mismatch')
        vault, name = self._vault()
        try:
            vault.set_password(name, scope(config['origin'], config['account_id']), json.dumps(value))
        except Exception:
            raise CloudError('local_vault_unavailable' if isinstance(vault, ProfileCloudVault)
                             else 'native_vault_unavailable') from None

    def migrate_credentials(self):
        if sys.platform != 'darwin':
            raise ValueError('cloud credential migration is only needed on macOS')
        with session_file_lock(self.lock_path):
            config = self.config()
            if not config:
                raise CloudError('login_required', 401)
            vault, name = self._vault()
            key = scope(config['origin'], config['account_id'])
            from bridge.features.accounts.local_vault import LocalVault
            local = LocalVault(self.directory, 'cloud')
            try:
                with local.locked():
                    values = vault.values(local)
                    if key not in values:
                        try:
                            value = json.loads(backend().get_password(name, key) or '{}')
                        except Exception:
                            raise CloudError('native_vault_unavailable') from None
                        if (not isinstance(value, dict)
                                or any(value.get(key) != config[key] for key in ('origin', 'account_id', 'gateway_id'))):
                            raise CloudError('credential_scope_mismatch')
                        try:
                            for field in ('control_private', 'preview_private'):
                                public_key(base64.b64decode(value[field], validate=True))
                        except (KeyError, TypeError, ValueError):
                            raise CloudError('device_identity_mismatch') from None
                        # Preserve every field, including an unresolved refresh request ID.
                        values[key] = json.dumps(value)
                        vault.write(local, values)
                        if self.secret(config) != value:
                            raise CloudError('local_vault_unavailable')
                        # Legacy items remain untouched, including after an unknown write.
                    else:
                        self.secret(config)
            except CloudError:
                raise
            except Exception:
                raise CloudError('local_vault_unavailable') from None
        return self.status()

    def credentials_migration_required(self, config):
        if not config or sys.platform != 'darwin':
            return False
        try:
            self.secret(config)
        except CloudError as exc:
            return exc.code == 'credential_migration_required'
        return False

    def request(self, origin, path, method='GET', value=None, token=''):
        exact_origin(origin)
        if not path.startswith('/v1/') or any(c in path for c in ('?', '#', '..', '\\')):
            raise ValueError('invalid cloud API path')
        data = json.dumps(value, separators=(',', ':')).encode('utf-8') if value is not None else None
        headers = {'Accept': 'application/json', 'Content-Type': 'application/json',
                   'User-Agent': 'BridgeDesktop/1'}
        if token:
            headers['Authorization'] = 'Bearer ' + token
        req = urllib.request.Request(origin + path, data=data, headers=headers, method=method)
        if self.http_request is not None:
            return self.http_request(req)
        opener = urllib.request.build_opener(NoRedirect(), urllib.request.HTTPSHandler(context=client_context()))
        try:
            with opener.open(req, timeout=20) as response:
                raw = response.read(65537)
                if len(raw) > 65536:
                    raise CloudError('response_too_large')
                return json.loads(raw)
        except urllib.error.HTTPError as exc:
            try:
                if 300 <= exc.code < 400:
                    raise CloudError('redirect_forbidden', exc.code) from None
                try:
                    code = json.loads(exc.read(65536)).get('code', 'unavailable')
                except (ValueError, OSError):
                    code = 'unavailable'
                if not isinstance(code, str) or not code.replace('_', '').isalnum() or len(code) > 80:
                    code = 'unavailable'
                raise CloudError(code, exc.code) from None
            finally:
                if getattr(exc, 'fp', None) is not None:
                    exc.close()
        except (urllib.error.URLError, OSError):
            raise CloudError('network_or_certificate_error') from None

    def account_request(self, path, method='GET', value=None):
        # Rotation is serialized across the management worker and gateway process.
        with session_file_lock(self.lock_path):
            return self._account_request_locked(path, method, value)

    def _account_request_locked(self, path, method='GET', value=None):
        config = self.config()
        secret = self.secret(config)
        if secret.get('access_deadline', 0) <= time.time() + 30:
            token = secret.get('refresh_token', '')
            if not token:
                raise CloudError('login_required', 401)
            # Persist the same attempt before networking, including across process restarts.
            request_id = secret.get('refresh_request_id') or str(uuid.uuid4())
            secret['refresh_request_id'] = request_id
            self.save_secret(config, secret)
            started = time.time()
            result = self.request(config['origin'], '/v1/auth/refresh', 'POST',
                                  {'refresh_token': token, 'request_id': request_id})
            if result['account']['id'] != config['account_id']:
                raise CloudError('credential_scope_mismatch')
            secret.update(access_token=result['access_token'], refresh_token=result['refresh_token'],
                          access_deadline=started + result['expires_in'])
            secret.pop('refresh_request_id', None)
            self.save_secret(config, secret)
        if not secret.get('access_token'):
            raise CloudError('login_required', 401)
        return self.request(config['origin'], path, method, value, secret['access_token'])

    def device_request(self, path, method='GET', value=None):
        config = self.config()
        if 'connection_generation' in config and not config['enabled']:
            raise CloudError('connection_disabled')
        return self.request(config['origin'], path, method, value, self.secret(config)['device_token'])

    def _save_entitlement_locked(self, config, value, code=''):
        # This file is display metadata, not an offline authorization or credential.
        write_json(self.metadata_path('cloud-entitlement.json', config), {
            'scope': scope(config['origin'], config['account_id']), 'gateway_id': config['gateway_id'],
            'entitlement': value, 'code': code, 'checked_at': time.time()})

    def _refresh_entitlement_locked(self):
        config = self.config()
        if not config:
            raise CloudError('login_required', 401)
        try:
            if not self.secret(config).get('device_token'):
                raise CloudError('login_required', 401)
            value = verified_entitlement(self._account_request_locked('/v1/account/entitlement'))
        except (CloudError, KeyError, TypeError, ValueError) as exc:
            error = exc if isinstance(exc, CloudError) else CloudError('invalid_entitlement_response')
            self._save_entitlement_locked(config, None, error.code)
            raise error from None
        self._save_entitlement_locked(config, value)
        return value

    def refresh_entitlement(self):
        with session_file_lock(self.lock_path):
            return self._refresh_entitlement_locked()

    def _cached_entitlement(self, config):
        if not config:
            return None, ''
        cached = read_json(self.metadata_path('cloud-entitlement.json', config, read=True), {})
        if (not isinstance(cached, dict) or cached.get('scope') != scope(config['origin'], config['account_id'])
                or cached.get('gateway_id') != config['gateway_id']):
            return None, ''
        code = cached.get('code', '')
        if not isinstance(code, str) or len(code) > 80 or (code and not code.replace('_', '').isalnum()):
            code = 'invalid_entitlement_response'
        try:
            value = verified_entitlement(cached.get('entitlement'))
            remaining = entitlement_seconds(value)
            checked_at = cached['checked_at']
            if type(checked_at) not in (float, int) or not math.isfinite(checked_at):
                raise ValueError('invalid cache time')
            elapsed = max(0, time.time() - checked_at)
            if remaining is not None and remaining <= elapsed:
                value['active'] = False
            return value, code
        except (CloudError, KeyError, TypeError, ValueError):
            return None, code or 'invalid_entitlement_response'

    def login(self, value):
        with session_file_lock(self.lock_path):
            return self._login_locked(value)

    def _login_locked(self, value):
        origin = exact_origin(value['origin'])
        login, password = value.get('login', ''), value.get('password', '')
        if not isinstance(login, str) or not isinstance(password, str) or len(password) > 1024:
            raise ValueError('invalid cloud login')
        capabilities = self.request(origin, '/v1/capabilities')
        result = self.request(origin, '/v1/auth/login', 'POST', {'login': login, 'password': password})
        account = result['account']
        if self.profile_mode():
            self.profile_id = scope(origin, account['id'])
        config = {'origin': origin, 'account_id': account['id'], 'login': account['login'], 'enabled': True}
        try:
            old = self.secret(config)
        except CloudError as exc:
            if exc.code != 'login_required':
                raise
            old = {}
        # Lost control keys never inherit old bindings or a cloud-record authorization.
        if not old.get('control_private') or not old.get('preview_private'):
            old = {'origin': origin, 'account_id': account['id'], 'gateway_id': str(uuid.uuid4()),
                   'control_private': base64.b64encode(new_key()).decode('ascii'),
                   'preview_private': base64.b64encode(new_key()).decode('ascii')}
        config['gateway_id'] = old['gateway_id']
        key = public_key(base64.b64decode(old['control_private'], validate=True))
        device = self.request(origin, '/v1/gateways/enroll', 'POST',
                              {'id': old['gateway_id'], 'name': value.get('name') or gateway_name(old['gateway_id']),
                               'control_public_key': base64.b64encode(key).decode('ascii')}, result['access_token'])
        if device['account_id'] != account['id'] or device['control_public_key'] != base64.b64encode(key).decode('ascii'):
            raise CloudError('device_identity_mismatch')
        old.update(access_token=result['access_token'], refresh_token=result['refresh_token'],
                   access_deadline=time.time() + result['expires_in'], device_token=device['device_token'])
        old.pop('refresh_request_id', None)
        self.save_secret(config, old)
        self._write_config(config)
        web = capabilities.get('web_client') if isinstance(capabilities, dict) else None
        if isinstance(web, dict) and web.get('enabled') is True:
            try:
                self.web_access.save(scope(origin, config['account_id']), config['gateway_id'], True, 1, if_missing=True)
            except (OSError, ValueError):
                pass  # An unsaved default cannot grant access or invalidate a confirmed sign-in.
        try:
            self._refresh_entitlement_locked()
        except (CloudError, OSError):
            pass  # Login was confirmed; a failed service read is not a failed login.
        return self.status()

    def logout(self):
        confirmed, error, clear_error = False, '', ''
        with session_file_lock(self.lock_path):
            config = self.config()
            if config:
                # Fence local relay authority before any vault or network operation.
                self._write_config({})
                try:
                    secret = self.secret(config)
                except (CloudError, OSError, ValueError) as exc:
                    error = exc.code if isinstance(exc, CloudError) else 'native_vault_unavailable'
                    if error != 'login_required':
                        clear_error = error
                    secret = None
                if secret is not None:
                    token = secret.get('access_token', '')
                    for name in ('access_token', 'refresh_token', 'device_token'):
                        secret[name] = ''
                    try:
                        self.save_secret(config, secret)
                    except (CloudError, OSError, ValueError) as exc:
                        clear_error = exc.code if isinstance(exc, CloudError) else 'native_vault_unavailable'
                    if token:
                        # Logout never spends a refresh token or requires a valid login.
                        try:
                            result = self.request(config['origin'], '/v1/auth/logout', 'POST', {}, token)
                            confirmed = isinstance(result, dict) and result.get('logged_out') is True
                            if not confirmed:
                                error = 'logout_result_unconfirmed'
                        except CloudError as exc:
                            error = exc.code
                        except (OSError, TypeError, ValueError):
                            error = 'logout_result_unconfirmed'
                    else:
                        error = 'login_required'
        return {**self.status(), 'logged_out': True, 'remote_logout_confirmed': confirmed,
                'logout_error': error, 'credential_clear_error': clear_error}

    def status(self, config=None, *, profiles_generation=None):
        config = self.config() if config is None else config
        pins = read_json(self.directory / 'cloud-bindings.json', {})
        bindings = pins.get(scope(config['origin'], config['account_id']), {}) if config and isinstance(pins, dict) else {}
        if not isinstance(bindings, dict):
            bindings = {}
        runtime = read_json(self.metadata_path('cloud-status.json', config, read=True), {})
        entitlement, error = self._cached_entitlement(config)
        current_scope = scope(config['origin'], config['account_id']) if config else ''
        if not isinstance(runtime, dict) or runtime.get('scope') != current_scope or runtime.get('gateway_id') != config.get('gateway_id'):
            runtime = {'state': 'stopped'}
        if (config.get('connection_generation') is not None
                and runtime.get('connection_generation', 1) != config['connection_generation']):
            runtime = {'state': 'stopped'}
        enabled = bool(config)
        if self.profile_mode() and config.get('enabled') is False:
            enabled = False
        if self.profile_mode() and profiles_generation is None:
            profiles_generation = self.profile_store().load()['generation']
        if config and not enabled:
            runtime = {'state': 'disabled'}
        return {'configured': bool(config), **config,
                'enabled': enabled,
                **({'profile_id': self.profile_id or current_scope,
                    'connection_generation': config.get('connection_generation', 0),
                    'profiles_generation': profiles_generation}
                   if self.profile_mode() else {}),
                'credentials_migration_required': self.credentials_migration_required(config),
                'web_access': self.web_access_state(config),
                'entitlement': entitlement, 'entitlement_error': error,
                'runtime': {k: runtime[k] for k in ('state', 'code', 'pid') if k in runtime},
                'bindings': [{'binding_id': k, **{name: pin[name] for name in ('gateway_id', 'mobile_public_key', 'preview_public_key', 'device_name', 'safety_code') if name in pin},
                              **self.access.state(current_scope, config['gateway_id'], k)}
                             for k, pin in bindings.items() if isinstance(pin, dict) and pin.get('gateway_id') == config['gateway_id']]}

    def trusted_pin(self, config, binding):
        pins = read_json(self.directory / 'cloud-bindings.json', {})
        pin = pins.get(scope(config['origin'], config['account_id']), {}).get(binding)
        return pin if isinstance(pin, dict) and pin.get('gateway_id') == config['gateway_id'] else None

    def retire_local_binding(self, config, binding):
        key = scope(config['origin'], config['account_id'])
        pins_path = self.directory / 'cloud-bindings.json'
        pins = read_json(pins_path, {})
        entries = pins.get(key, {})
        if self.trusted_pin(config, binding):
            del entries[binding]
            write_json(pins_path, pins)
        self.access.forget(key, config['gateway_id'], binding)
        try:
            self.save_device_alias(config, binding, '')
        except (OSError, ValueError):
            pass  # Local display preferences must never interrupt revocation.

    def binding_target(self, value):
        if set(value) != {'action', 'origin', 'account_id', 'gateway_id', 'binding_id'} or not isinstance(value['binding_id'], str):
            raise ValueError('invalid cloud operation')
        binding = str(uuid.UUID(value['binding_id']))
        if binding != value['binding_id']:
            raise ValueError('invalid cloud binding')
        config = self.config()
        if not config or any(value[key] != config[key] for key in ('origin', 'account_id', 'gateway_id')):
            raise CloudError('credential_scope_mismatch')
        return config, binding

    def save_device_alias(self, config, binding, alias):
        path = self.directory / 'cloud-device-aliases.json'
        aliases = read_json(path, {})
        if not isinstance(aliases, dict):
            raise CloudError('device_alias_unavailable')
        key = ':'.join((scope(config['origin'], config['account_id']), config['gateway_id'], binding))
        if alias:
            aliases[key] = alias
        elif aliases.pop(key, None) is None:
            return
        write_json(path, aliases)

    def rename_binding(self, value):
        target = dict(value)
        alias = target.pop('device_alias', None)
        if not isinstance(alias, str) or len(alias) > 80 or not all(c.isprintable() for c in alias):
            raise CloudError('invalid_device_alias')
        alias = alias.strip()
        with session_file_lock(self.lock_path):
            config, binding = self.binding_target(target)
            if not self.trusted_pin(config, binding):
                raise CloudError('device_proof_unavailable')
            try:
                self.save_device_alias(config, binding, alias)
            except (OSError, ValueError):
                raise CloudError('device_alias_unavailable') from None
        return {'binding_id': binding, 'device_alias': alias}

    def delete_binding(self, value):
        with session_file_lock(self.lock_path):
            config, binding = self.binding_target(value)
            key, gateway = scope(config['origin'], config['account_id']), config['gateway_id']
            revision = self.access.state(key, gateway, binding)['remote_revision']
            generation = self.access.begin(key, gateway, binding, False, revision)
        try:
            self._disable_binding_notifications(config, binding)
            token = self.secret(config)['device_token']
            record = self.request(config['origin'], '/v1/gateway/bindings/' + binding, token=token)
            if (not isinstance(record, dict) or record.get('id') != binding or record.get('gateway_id') != gateway
                    or record.get('status') not in ('active', 'disabled', 'revoked')):
                raise CloudError('device_access_unavailable')
            with session_file_lock(self.lock_path):
                if self.config() != config or self.secret(config).get('device_token') != token:
                    raise CloudError('credential_scope_mismatch')
                if record['status'] != 'revoked':
                    if self.access.state(key, gateway, binding)['generation'] != generation:
                        raise CloudError('device_access_superseded')
                    result = self._account_request_locked('/v1/bindings/' + binding, 'DELETE')
                    if not isinstance(result, dict) or result.get('revoked') is not True:
                        raise CloudError('device_delete_unconfirmed')
                self.retire_local_binding(config, binding)
        except (OSError, KeyError, TypeError, ValueError):
            with session_file_lock(self.lock_path):
                self.access.finish(key, gateway, binding, generation)
            raise
        return {'deleted_binding_id': binding}

    def device_directory(self):
        config = self.config()
        if 'connection_generation' in config and not config['enabled']:
            raise CloudError('connection_disabled')
        secret = self.secret(config)
        caps = self.request(config['origin'], '/v1/capabilities')
        if caps.get('device_discovery') != 'account_directory_v2' or caps.get('pairing_method') != 'desktop_qr_v1':
            raise CloudError('automatic_discovery_unsupported')
        result = self.request(config['origin'], '/v1/gateway/bindings', token=secret['device_token'])
        records = result.get('bindings') if isinstance(result, dict) else None
        if not isinstance(records, list) or len(records) > 200:
            raise CloudError('invalid_device_directory')
        desktop = base64.b64encode(public_key(base64.b64decode(secret['control_private'], validate=True))).decode('ascii')
        key = scope(config['origin'], config['account_id'])
        with session_file_lock(self.lock_path):
            if self.config() != config or self.secret(config).get('device_token') != secret['device_token']:
                raise CloudError('credential_scope_mismatch')
            proofs = read_json(self.directory / 'cloud-device-proofs.json', {}).get(key + ':' + config['gateway_id'], {})
            aliases = read_status_json(self.directory / 'cloud-device-aliases.json')
            devices = []
            seen = set()
            for record in records:
                binding = str(uuid.UUID(record['id']))
                installation = str(uuid.UUID(record['installation_id']))
                if (binding in seen or record.get('gateway_id') != config['gateway_id']
                        or record.get('gateway_public_key') != desktop
                        or record.get('status') not in ('pending', 'active', 'disabled', 'revoked')
                        or type(record.get('access_revision')) is not int or not 0 <= record['access_revision'] < 2**63
                        or not isinstance(record.get('device_name'), str) or not 1 <= len(record['device_name'].encode('utf-8')) <= 100):
                    raise CloudError('invalid_device_directory')
                seen.add(binding)
                mobile = base64.b64decode(record['mobile_public_key'], validate=True)
                if len(mobile) != 32 or not any(mobile):
                    raise CloudError('invalid_device_directory')
                if record['status'] == 'revoked' or record.get('device_revoked') is True:
                    self.retire_local_binding(config, binding)
                    continue
                pin = self.trusted_pin(config, binding)
                pending = record['status'] == 'pending'
                proof = proofs.get(binding, {}) if pending else pin or {}
                matches = not pin or pin.get('mobile_public_key') == record['mobile_public_key']
                verified = bool(proof.get('mobile_public_key') == record['mobile_public_key']
                                and (not pending or proof.get('installation_id') == installation and proof.get('expires_at', 0) > time.time())
                                and (not pending or proof.get('replaces_binding_id', '') == (record.get('replaces_binding_id') or ''))
                                and proof.get('safety_code') and proof.get('preview_public_key'))
                if pending and not verified:
                    continue
                access = (self.access.state(key, config['gateway_id'], binding) if pending else
                          self.access.observe(key, config['gateway_id'], binding, record, matches))
                scanned = pending and verified and proof.get('scan_verified') is True
                challenge = (f"bridge-pair:v1:{binding}:{proof['safety_code'].replace(' ', '')}:{proof['scan_token']}"
                             if pending and verified and not scanned else '')
                devices.append({'binding_id': binding, 'installation_id': installation,
                                'device_name': device_name(record, proof if verified else {}),
                                'device_alias': aliases.get(':'.join((key, config['gateway_id'], binding)), '') if pin and matches and not pending else '',
                                'mobile_public_key': record['mobile_public_key'],
                                'preview_public_key': proof.get('preview_public_key', '') if verified else '',
                                'safety_code': proof.get('safety_code', '') if verified else '', 'proof_verified': verified,
                                'pairing_code': challenge, 'scan_verified': scanned,
                                'replaces_binding_id': record.get('replaces_binding_id', ''),
                                'trusted': bool(pin) and matches, 'online': record.get('mobile_online') is True,
                                'device_revoked': record.get('device_revoked') is True, **access})
            return {'devices': devices, **{key: config[key] for key in ('origin', 'account_id', 'gateway_id')}}

    def set_binding_access(self, value, block=None, *, expected_authority=None):
        binding = str(uuid.UUID(value['binding_id']))
        allowed, expected = value.get('allowed'), value.get('expected_revision')
        confirm = value.get('confirm_pairing', False)
        replace = str(uuid.UUID(value['replace_binding_id'])) if value.get('replace_binding_id') else ''
        if (type(allowed) is not bool or type(expected) is not int or not 0 <= expected < 2**63
                or type(confirm) is not bool or confirm and not allowed or replace and not confirm):
            raise ValueError('invalid cloud access revision')
        with session_file_lock(self.lock_path):
            config = self.config()
            if not config:
                raise CloudError('login_required', 401)
            if expected_authority is not None and (config != expected_authority[0]
                    or self.secret(config).get('device_token') != expected_authority[1]):
                raise CloudError('credential_scope_mismatch')
            key = scope(config['origin'], config['account_id'])
            pin = self.trusted_pin(config, binding)
            generation = self.access.begin(key, config['gateway_id'], binding, allowed, expected)
        # Fence disk authority and running channels before waiting on cloud I/O.
        if block is not None:
            block(binding)
        self._disable_binding_notifications(config, binding)
        error, confirmed = '', False
        try:
            secret = self.secret(config)
            record = self.request(config['origin'], '/v1/gateway/bindings/' + binding, token=secret['device_token'])
            if (record.get('gateway_id') != config['gateway_id'] or record.get('id') != binding
                    or record.get('status') == 'revoked' or record.get('device_revoked')):
                raise CloudError('device_access_unavailable')
            if (record.get('status') == 'pending') != confirm:
                raise CloudError('device_proof_unavailable')
            required = record.get('replaces_binding_id') if confirm else None
            if required and required != replace:
                raise CloudError('device_identity_mismatch')
            mobile = record['mobile_public_key']
            if allowed:
                proof = (read_json(self.directory / 'cloud-device-proofs.json', {}).get(key + ':' + config['gateway_id'], {}).get(binding)
                         if confirm else pin)
                if (not proof or proof.get('mobile_public_key') != mobile
                        or confirm and (proof.get('installation_id') != record.get('installation_id')
                                       or proof.get('replaces_binding_id', '') != replace
                                       or proof.get('scan_verified') is not True or proof.get('expires_at', 0) <= time.time()
                                       or not proof.get('safety_code') or not proof.get('preview_public_key'))):
                    raise CloudError('device_proof_unavailable')
                with session_file_lock(self.lock_path):
                    if self.config() != config or self.access.state(key, config['gateway_id'], binding)['generation'] != generation:
                        raise CloudError('device_access_superseded')
                    pins_path = self.directory / 'cloud-bindings.json'
                    pins = read_json(pins_path, {})
                    trusted = {name: proof[name] for name in ('mobile_public_key', 'preview_public_key', 'device_name', 'safety_code')}
                    trusted['gateway_id'] = config['gateway_id']
                    if pin and any(pin.get(name) != trusted[name] for name in ('mobile_public_key', 'preview_public_key', 'gateway_id')):
                        raise CloudError('device_identity_mismatch')
                    pins.setdefault(key, {})[binding] = trusted
                    write_json(pins_path, pins)
            elif pin and pin.get('mobile_public_key') != mobile:
                raise CloudError('device_identity_mismatch')
            result = self.request(config['origin'], '/v1/gateway/bindings/' + binding + '/access', 'POST', {
                'allowed': allowed, 'expected_revision': expected, 'mobile_public_key': mobile,
                **({'confirm_pairing': True, 'replace_binding_id': replace} if confirm else {})}, secret['device_token'])
            if (result.get('id') != binding or result.get('gateway_id') != config['gateway_id']
                    or result.get('mobile_public_key') != mobile or result.get('status') != ('active' if allowed else 'disabled')
                    or type(result.get('access_revision')) is not int or result['access_revision'] <= expected
                    or confirm and result.get('replaces_binding_id', '') != replace):
                raise CloudError('device_access_unconfirmed')
            with session_file_lock(self.lock_path):
                if self.config() == config and self.secret(config).get('device_token') == secret['device_token']:
                    if replace:
                        self.retire_local_binding(config, replace)
                    confirmed = self.access.finish(key, config['gateway_id'], binding, generation, result)
            if not confirmed:
                error = 'device_access_superseded'
                with session_file_lock(self.lock_path):
                    self.access.finish(key, config['gateway_id'], binding, generation)
        except (CloudError, OSError, KeyError, TypeError, ValueError) as exc:
            error = exc.code if isinstance(exc, CloudError) else 'device_access_unconfirmed'
            with session_file_lock(self.lock_path):
                self.access.finish(key, config['gateway_id'], binding, generation)
        return {'allowed': allowed and confirmed, 'remote_access_confirmed': confirmed, 'access_error': error,
                **({'replaced_binding_id': replace} if confirmed and replace else {})}

    def _disable_binding_notifications(self, config, binding):
        notifications = CloudNotifications(self.directory)
        try:
            notifications.disable(config, binding)
        finally:
            notifications.close()

    def control(self, value):
        if not isinstance(value, dict):
            raise ValueError('invalid cloud operation')
        action = value.get('action', 'status')
        if action == 'status':
            return self.status()
        if action == 'devices':
            return self.device_directory()
        if action == 'access':
            return self.set_binding_access(value)
        if action == 'rename-device':
            return self.rename_binding(value)
        if action == 'delete-device':
            return self.delete_binding(value)
        if action == 'web-access':
            return self.set_web_access(value)
        if action == 'login':
            return self.login(value)
        if action == 'migrate-credentials':
            if set(value) != {'action'}:
                raise ValueError('invalid cloud operation')
            return self.migrate_credentials()
        if action in ('capabilities', 'sponsorship', 'register', 'signup-code', 'signup-verify', 'forgot'):
            origin = exact_origin(value['origin'])
            if action == 'sponsorship':
                result = self.request(origin, '/v1/sponsorship')
                image = result.get('image') if isinstance(result, dict) else None
                prefix = 'data:image/png;base64,'
                if not isinstance(image, str) or not image.startswith(prefix) or len(image) > 65536:
                    raise CloudError('invalid_sponsorship_response')
                try:
                    raw = base64.b64decode(image[len(prefix):], validate=True)
                    if (len(raw) < 33 or raw[:8] != b'\x89PNG\r\n\x1a\n' or raw[12:16] != b'IHDR'
                            or not 64 <= int.from_bytes(raw[16:20], 'big') <= 1024
                            or not 64 <= int.from_bytes(raw[20:24], 'big') <= 1024):
                        raise ValueError('invalid PNG')
                except (ValueError, TypeError):
                    raise CloudError('invalid_sponsorship_response') from None
                return {'image': image}
            if action == 'capabilities':
                return self.request(origin, '/v1/capabilities')
            payload = {'login': value.get('login', '')}
            if action in ('register', 'signup-code', 'signup-verify'):
                if action == 'signup-verify':
                    code = value.get('verification_code', '')
                    if not isinstance(code, str) or len(code) != 6 or not code.isascii() or not code.isdigit():
                        raise ValueError('Enter the six-digit email verification code.')
                    payload['code'] = code
                capabilities = self.request(origin, '/v1/capabilities')
                if capabilities.get('mode') == 'selfhost':
                    raise CloudError('registration_disabled')
                methods = capabilities.get('email_verification_methods', [])
                if not isinstance(methods, list) or 'code' not in methods:
                    raise CloudError('email_code_unsupported')
                if capabilities.get('registration_flow') != 'email_code_password':
                    raise CloudError('email_first_registration_unsupported')
            if action == 'register':
                token = value.get('registration_token', '')
                if not isinstance(token, str) or len(token) != 43 or not all(c in 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_-' for c in token):
                    raise CloudError('invalid_registration_token')
                payload['password'] = value.get('password', '')
                payload['registration_token'] = token
            endpoint = {'signup-code': 'registration-code', 'signup-verify': 'registration-verify'}.get(action, action)
            return self.request(origin, '/v1/auth/' + endpoint, 'POST', payload)
        if action == 'entitlement':
            return self.refresh_entitlement()
        if action == 'redeem':
            code = value.get('code', '')
            if not isinstance(code, str) or not 1 <= len(code) <= 128:
                raise ValueError('invalid redemption code')
            with session_file_lock(self.lock_path):
                config = self.config()
                self.secret(config)
                digest = hashlib.sha256(code.encode('utf-8')).hexdigest()
                path = self.metadata_path('cloud-redemption.json', config)
                prior = read_json(self.metadata_path('cloud-redemption.json', config, read=True), {})
                if prior.get('scope') != scope(config['origin'], config['account_id']) or prior.get('digest') != digest:
                    prior = {'scope': scope(config['origin'], config['account_id']), 'digest': digest,
                             'request_id': str(uuid.uuid4())}
                    write_json(path, prior)
                result = self._account_request_locked('/v1/account/redeem', 'POST', {'code': code, 'request_id': prior['request_id']})
                try:
                    if not isinstance(result, dict) or not isinstance(result.get('id'), str):
                        raise ValueError('invalid redemption receipt')
                    uuid.UUID(result['id'])
                    if type(result['days']) is not int or not 1 <= result['days'] <= 3650:
                        raise ValueError('invalid service days')
                    cloud_time(result['expires_at'])
                    cloud_time(result['created_at'])
                except (CloudError, KeyError, TypeError, ValueError):
                    raise CloudError('redemption_result_unconfirmed') from None
                error = ''
                try:
                    entitlement = self._refresh_entitlement_locked()
                except (CloudError, OSError) as exc:
                    entitlement = None
                    error = exc.code if isinstance(exc, CloudError) else 'service_status_unavailable'
                try:
                    current = self.status()
                except (CloudError, OSError, ValueError):
                    current = None
                    error = error or 'service_status_unavailable'
                receipt = {key: result[key] for key in ('id', 'days', 'expires_at', 'created_at')}
                return {**receipt, 'redeemed': True, 'entitlement': entitlement,
                        'refresh_error': error, 'cloud': current}
        if action == 'logout':
            return self.logout()
        raise ValueError('unsupported cloud operation')
