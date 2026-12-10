"""Independent cloud accounts sharing the gateway's existing scoped credentials."""
import json
import logging
import re
import threading
import time
from pathlib import Path

from bridge.features.auth.auth import session_file_lock
from bridge.features.network.cloud_account import Controller, CloudError, account_config, scope
from bridge.features.notifications.channels import read_json, write_json


class ProfileStore:
    def __init__(self, directory):
        self.directory = Path(directory)
        self.path = self.directory / 'cloud-profiles.json'
        self.lock_path = self.directory / 'cloud-account.lock'

    @staticmethod
    def valid_id(value):
        return isinstance(value, str) and re.fullmatch(r'[0-9a-f]{64}', value) is not None

    def load(self):
        if self.path.is_symlink():
            raise CloudError('invalid_local_configuration')
        try:
            value = json.loads(self.path.read_text(encoding='utf-8'))
        except FileNotFoundError:
            config = account_config(read_json(self.directory / 'cloud-account.json', {}))
            profiles = {}
            if config:
                profiles[scope(config['origin'], config['account_id'])] = {
                    'config': config, 'connection_enabled': True, 'connection_generation': 1}
            return {'version': 1, 'generation': int(bool(config)), 'profiles': profiles}
        except (UnicodeError, ValueError):
            raise CloudError('invalid_local_configuration') from None
        if (not isinstance(value, dict) or set(value) != {'version', 'generation', 'profiles'}
                or type(value['version']) is not int or value['version'] != 1 or type(value['generation']) is not int
                or not 0 <= value['generation'] < 2**53 - 1 or not isinstance(value['profiles'], dict)):
            raise CloudError('invalid_local_configuration')
        for identifier, row in value['profiles'].items():
            if (not self.valid_id(identifier) or not isinstance(row, dict)
                    or set(row) != {'config', 'connection_enabled', 'connection_generation'}
                    or not account_config(row['config'])
                    or identifier != scope(row['config']['origin'], row['config']['account_id'])
                    or type(row['connection_enabled']) is not bool
                    or type(row['connection_generation']) is not int
                    or not 1 <= row['connection_generation'] <= value['generation']):
                raise CloudError('invalid_local_configuration')
        return value

    def select(self, profile_id=None, *, value=None):
        profiles = (self.load() if value is None else value)['profiles']
        if profile_id is not None:
            if not self.valid_id(profile_id):
                raise ValueError('invalid cloud profile')
            if profile_id not in profiles:
                raise CloudError('profile_not_found')
            return profile_id
        if len(profiles) > 1:
            raise CloudError('profile_required')
        return next(iter(profiles), '')

    @staticmethod
    def row_config(row):
        return {**row['config'], 'enabled': row['connection_enabled'],
                'connection_generation': row['connection_generation']}

    def config(self, profile_id=None):
        value = self.load()
        if profile_id is not None and self.valid_id(profile_id) and profile_id not in value['profiles']:
            return {}
        identifier = self.select(profile_id, value=value)
        return self.row_config(value['profiles'][identifier]) if identifier else {}

    def metadata_path(self, config, name, *, read=False):
        if not config:
            return self.directory / name
        identifier = scope(config['origin'], config['account_id'])
        parent = self.directory / 'cloud-profiles'
        directory = parent / identifier
        path = directory / name
        if parent.is_symlink() or directory.is_symlink() or path.is_symlink():
            raise CloudError('invalid_local_configuration')
        if read and not path.exists() and not self.path.exists():
            legacy = account_config(read_json(self.directory / 'cloud-account.json', {}))
            if legacy and all(legacy[key] == config[key] for key in ('origin', 'account_id', 'gateway_id')):
                return self.directory / name
        return path

    def migrate_metadata(self, value):
        if self.path.exists():
            return
        for identifier, row in value['profiles'].items():
            config = row['config']
            for name in ('cloud-status.json', 'cloud-entitlement.json', 'cloud-redemption.json'):
                prior = read_json(self.directory / name, {})
                if (not isinstance(prior, dict) or prior.get('scope') != identifier
                        or name != 'cloud-redemption.json' and prior.get('gateway_id') != config['gateway_id']):
                    continue
                path = self.metadata_path(config, name)
                if not path.exists():
                    if name == 'cloud-status.json':
                        prior = {**prior, 'connection_generation': row['connection_generation']}
                    write_json(path, prior)

    def save_config(self, config, profile_id=None):
        """The caller holds the shared account lock, including during login/logout."""
        value = self.load()
        self.migrate_metadata(value)
        value['generation'] += 1
        if config:
            account_config(config)
            identifier = scope(config['origin'], config['account_id'])
            value['profiles'][identifier] = {
                'config': config, 'connection_enabled': True,
                'connection_generation': value['generation']}
        else:
            identifier = self.select(profile_id, value=value)
            value['profiles'].pop(identifier, None)
        write_json(self.path, value)
        return identifier or profile_id

    def set_enabled(self, profile_id, enabled):
        if type(enabled) is not bool:
            raise ValueError('invalid cloud connection state')
        with session_file_lock(self.lock_path):
            value = self.load()
            identifier = self.select(profile_id, value=value)
            if not identifier:
                raise CloudError('login_required', 401)
            self.migrate_metadata(value)
            row = value['profiles'][identifier]
            if row['connection_enabled'] != enabled:
                value['generation'] += 1
                row.update(connection_enabled=enabled, connection_generation=value['generation'])
            write_json(self.path, value)
        return identifier


class CloudProfiles:
    PUBLIC_ACTIONS = {'capabilities', 'sponsorship', 'register', 'signup-code', 'signup-verify', 'forgot', 'login'}

    def __init__(self, directory):
        self.directory = Path(directory)
        self.store = ProfileStore(directory)

    @staticmethod
    def aggregate(profiles, profiles_generation=0):
        empty = {'configured': False, 'enabled': any(row['enabled'] for row in profiles),
                 'profile_id': '', 'connection_generation': 0,
                 'credentials_migration_required': False,
                 'web_access': {'allowed': False, 'revision': 0, 'error': ''},
                 'entitlement': None, 'entitlement_error': '',
                 'runtime': {'state': 'stopped'}, 'bindings': []}
        return {**(profiles[0] if len(profiles) == 1 else empty),
                'profiles': profiles, 'profiles_generation': profiles_generation}

    def status(self, profile_id=None):
        value = self.store.load()
        if profile_id is not None:
            identifier = self.store.select(profile_id, value=value)
            return self.profile_status(identifier, value['profiles'][identifier], value['generation'])
        return self.aggregate([self.profile_status(identifier, row, value['generation'])
                               for identifier, row in value['profiles'].items()], value['generation'])

    def profile_status(self, identifier, row, profiles_generation):
        config = self.store.row_config(row)
        try:
            return Controller(self.directory, identifier, profiles=True).status(
                config, profiles_generation=profiles_generation)
        except (OSError, ValueError):
            empty = self.aggregate([])
            empty.pop('profiles')
            return {**empty, **config, 'profile_id': identifier, 'configured': True,
                    'profiles_generation': profiles_generation,
                    'runtime': ({'state': 'unavailable', 'code': 'local_status_unavailable'}
                                if config['enabled'] else {'state': 'disabled'}),
                    'web_access': {'allowed': False, 'revision': 0, 'error': 'web_access_unavailable'}}

    def control(self, value):
        if not isinstance(value, dict):
            raise ValueError('invalid cloud operation')
        action = value.get('action', 'status')
        if action == 'status':
            if set(value) - {'action', 'profile_id'}:
                raise ValueError('invalid cloud operation')
            return self.status(value.get('profile_id'))
        if action in self.PUBLIC_ACTIONS:
            if 'profile_id' in value:
                raise ValueError('invalid cloud operation')
            return Controller(self.directory, profiles=True).control(value)
        identifier = self.store.select(value.get('profile_id'))
        if action == 'set-enabled':
            if set(value) - {'action', 'profile_id', 'enabled'} or 'enabled' not in value:
                raise ValueError('invalid cloud operation')
            identifier = self.store.set_enabled(identifier or None, value['enabled'])
            return self.status(identifier)
        controller = Controller(self.directory, identifier or None, profiles=True)
        config = controller.config()
        if action == 'devices' and config and not config['enabled']:
            raise CloudError('connection_disabled')
        payload = {key: item for key, item in value.items() if key != 'profile_id'}
        result = controller.control(payload)
        generation = result.get('profiles_generation')
        if generation is None:
            generation = self.store.load()['generation']
        return {**result, 'profile_id': identifier,
                'profiles_generation': generation,
                'connection_generation': result.get('connection_generation', config.get('connection_generation', 0))}


class CloudConnectors:
    """One listener and relay owner per enabled account, with no shared sessions."""
    def __init__(self, directory, gateway):
        self.directory, self.gateway = Path(directory), gateway
        self.profiles = CloudProfiles(directory)
        self.children = {}
        self.generations = {}
        self.retry_at = {}
        self.lock = threading.RLock()
        self.closed = threading.Event()
        self.wake = threading.Event()
        self.thread = None
        self.server_factory = None
        self.configuration_error = False

    def failed(self, identifier, row):
        generation = row['connection_generation']
        prior = self.retry_at.get(identifier)
        attempts = prior[2] + 1 if prior and prior[0] == generation else 1
        self.retry_at[identifier] = generation, time.monotonic() + min(60, 5 * 2**min(attempts - 1, 4)), attempts
        config = self.profiles.store.row_config(row)
        try:
            self.write_status(config, 'unavailable', 'connection_failed')
        except (OSError, ValueError):
            pass
        logging.getLogger(__name__).warning('Cloud profile runtime could not start')

    def reconcile(self):
        from bridge.features.network.cloud_connector import Connector
        with self.lock:
            if self.closed.is_set() or self.server_factory is None:
                return
            profiles = self.profiles.store.load()['profiles']
            active = {identifier: row for identifier, row in profiles.items() if row['connection_enabled']}
            for identifier in list(self.children):
                if identifier not in active or self.generations[identifier] != active[identifier]['connection_generation']:
                    child = self.children.pop(identifier)
                    self.generations.pop(identifier, None)
                    try:
                        child.close()
                    except (OSError, ValueError, RuntimeError):
                        logging.getLogger(__name__).warning('Cloud profile runtime could not finish closing')
            for identifier, row in active.items():
                if identifier in self.children:
                    continue
                retry = self.retry_at.get(identifier)
                if retry and retry[0] == row['connection_generation'] and time.monotonic() < retry[1]:
                    continue
                child = None
                try:
                    child = Connector(self.directory, self.gateway, profile_id=identifier)
                    child.start(self.server_factory)
                except Exception:
                    if child is not None:
                        try:
                            child.close()
                        except (OSError, ValueError, RuntimeError):
                            pass
                    self.failed(identifier, row)
                    continue
                self.children[identifier] = child
                self.generations[identifier] = row['connection_generation']
                self.retry_at.pop(identifier, None)
            self.retry_at = {identifier: retry for identifier, retry in self.retry_at.items() if identifier in active}

    def start(self, server_factory):
        import aiohttp
        import noise.connection
        self.server_factory = server_factory
        self.refresh()
        def worker():
            while not self.closed.is_set():
                self.wake.wait(1)
                self.wake.clear()
                if self.closed.is_set():
                    break
                self.refresh()
        self.thread = threading.Thread(target=worker, daemon=True)
        self.thread.start()

    def refresh(self):
        try:
            self.reconcile()
            self.configuration_error = False
        except (OSError, ValueError):
            if not self.configuration_error:
                logging.getLogger(__name__).warning('Cloud profile configuration is unavailable')
            self.configuration_error = True

    def control(self, value):
        if not isinstance(value, dict):
            raise ValueError('invalid cloud operation')
        action = value.get('action', 'status')
        self.reconcile()
        if action == 'status':
            result = self.profiles.control(value)
            profiles = result.get('profiles', [result])
            with self.lock:
                for profile in profiles:
                    child = self.children.get(profile['profile_id'])
                    if child is not None:
                        try:
                            profile.update(child.control({'action': 'status'}))
                        except (OSError, ValueError):
                            profile['web_access'] = {'allowed': False, 'revision': 0, 'error': 'web_access_unavailable'}
            return (self.profiles.aggregate(profiles, result['profiles_generation'])
                    if 'profiles' in result else profiles[0])
        if action in CloudProfiles.PUBLIC_ACTIONS or action == 'set-enabled':
            try:
                return self.profiles.control(value)
            finally:
                self.reconcile()
        identifier = self.profiles.store.select(value.get('profile_id'))
        with self.lock:
            child = self.children.get(identifier)
        if child is None:
            return self.profiles.control(value)
        config = child.accounts.config()
        payload = {key: item for key, item in value.items() if key != 'profile_id'}
        try:
            result = child.control(payload)
            generation = result.get('profiles_generation')
            if generation is None:
                generation = self.profiles.store.load()['generation']
            return {**result, 'profile_id': identifier,
                    'profiles_generation': generation,
                    'connection_generation': result.get('connection_generation', config.get('connection_generation', 0))}
        finally:
            self.reconcile()

    def write_status(self, config, state, code=''):
        import os
        identifier = scope(config['origin'], config['account_id'])
        if self.profiles.store.config(identifier) != config:
            return
        write_json(self.profiles.store.metadata_path(config, 'cloud-status.json'), {
            'state': state if config['enabled'] else 'disabled', 'code': code, 'pid': os.getpid(),
            'scope': identifier, 'gateway_id': config['gateway_id'],
            'connection_generation': config['connection_generation']})

    def status(self, state, code=''):
        for row in self.profiles.store.load()['profiles'].values():
            self.write_status(self.profiles.store.row_config(row), state, code)

    def close(self):
        self.closed.set()
        self.wake.set()
        if self.thread:
            self.thread.join(timeout=3)
        with self.lock:
            for child in self.children.values():
                try:
                    child.close()
                except (OSError, ValueError, RuntimeError):
                    logging.getLogger(__name__).warning('Cloud profile runtime could not finish closing')
            self.children.clear()
            self.generations.clear()
