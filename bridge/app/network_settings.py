"""Apply one desktop network edit and verify any required gateway restart."""
import hashlib
import json
import socket
import time

from bridge.api.validation import FieldError
from bridge.app.lifecycle import read_record, request_pairing
from bridge.features.accounts.secrets import validate_changes
from bridge.features.auth.auth import session_file_lock
from bridge.features.network import access, addresses, interfaces
from bridge.features.notifications.channels import write_json


def normalize_connections(preferences):
    rows = access.validate_connections(preferences)
    preferences.update(connections=rows, tunnel=any(row['enabled'] and row['accessMode'] == 'quick' for row in rows))


def validate_funnel_auth(auth, rows):
    if auth['mode'] == 'none' and any(row['enabled'] and row['accessMode'] == 'tailscale'
                                     and row['tailscaleMode'] == 'funnel' for row in rows):
        raise FieldError('Funnel 公网入口需要启用网关登录验证；手机仍可扫码配对。', 'auth-mode')


def update_config(config, prefs, origins):
    config.update({key: prefs[key] for key in ('connections', 'lanInterfaces', 'lanAddresses', 'localAccess')})
    config.update(origins=origins, publicUrl=access.public_url(prefs))


def candidate(old, config, edit):
    if not isinstance(edit, dict) or 'value' not in edit:
        raise ValueError('网络设置无效')
    key, value = edit.get('setting'), edit['value']
    new = dict(old)
    fixed = set(access.public_urls(old))
    extra = [url for url in config.get('origins', []) if url not in fixed]
    if key == 'connection':
        identifier = edit.get('id')
        if not isinstance(identifier, str) or not identifier:
            raise ValueError('连接配置 ID 不正确')
        rows = list(old['connections'])
        previous = next((row for row in rows if row['id'] == identifier), None)
        if previous != edit.get('previous'):
            raise ValueError('连接已变化，请重新打开设置')
        if value is None:
            rows = [row for row in rows if row['id'] != identifier]
        elif isinstance(value, dict) and value.get('id') == identifier:
            if previous is None:
                rows.append(value)
            else:
                rows[rows.index(previous)] = value
        else:
            raise ValueError('连接配置 ID 不正确')
        new['connections'] = rows
    elif key in ('localAccess', 'lan') and type(value) is bool:
        new[key] = value
    elif key == 'port' and type(value) is int and 1 <= value <= 65535:
        new[key] = value
    elif key == 'lanInterfaces':
        new[key] = interfaces.selected_interfaces(value)
        if new[key] == []:
            raise ValueError('请至少选择一张网卡')
        new['lanAddresses'] = None if value is None else interfaces.addresses_for_interfaces(
            interfaces.enumerate_interfaces(), new[key])
    elif key == 'cloudflared' and isinstance(value, str) and len(value) <= 4096 and '\x00' not in value:
        new[key] = value
    elif key == 'origins' and isinstance(value, list):
        extra = [access.origin(url) for url in value]
    else:
        raise ValueError('网络设置无效')
    normalize_connections(new)
    validate_funnel_auth(config['auth'], new['connections'])
    return new, list(dict.fromkeys(extra + access.public_urls(new)))


def runtime_settings(prefs, origins):
    rows = [{k: v for k, v in row.items() if k != 'name'} for row in prefs['connections'] if row['enabled']]
    return (prefs['port'], prefs['localAccess'], prefs['lan'], prefs['lanInterfaces'] if prefs['lan'] else None,
            rows, set(origins), prefs['cloudflared'] if any(row['accessMode'] in ('quick','cloudflare') for row in rows) else None)


def write_network(desktop, prefs, origins):
    with session_file_lock(desktop.config_path):
        config = desktop.config()
        update_config(config, prefs, origins)
        write_json(desktop.config_path, config)
        write_json(desktop.data_dir/'desktop.json', prefs)


def apply(desktop, edit):
    with session_file_lock(desktop.data_dir/'network-settings'):
        return _apply(desktop, edit)


def prepare_restart(desktop, old, new, origins, temporary, record, runtime, confirmation):
    desktop.check_startup(new, dict(temporary))
    adapters = interfaces.enumerate_interfaces()
    old_listeners = {(ip, old['port']) for ip in addresses.bindings(old, adapters)}
    for ip in addresses.bindings(new, adapters):
        if (ip, new['port']) not in old_listeners:
            try:
                with socket.socket() as probe:
                    probe.bind((ip, new['port']))
            except OSError as exc:
                raise FieldError('端口已被占用或网卡不可用', 'port') from exc
    if not record or not record.get('restartImpact') or record.get('instanceId') != runtime['instanceId']:
        raise ValueError('当前网关无法检查运行任务，请手动重启一次新版网关')
    impact = request_pairing(desktop.data_dir, {'action': 'restart-impact'})
    token = hashlib.sha256(json.dumps([runtime['instanceId'], impact, new, origins], sort_keys=True).encode()).hexdigest()
    if impact and confirmation != token:
        return {'impact': list(impact), 'confirmation': token}
    request_pairing(desktop.data_dir, {'action': 'restart-for-settings',
                    'instanceId': record['instanceId'], 'impact': impact})
    deadline = time.monotonic() + 20
    while read_record(desktop.data_dir/'gateway-control.json') == record:
        if time.monotonic() >= deadline:
            raise ValueError('网关尚未完成停止，请刷新后确认状态')
        time.sleep(.1)
    if read_record(desktop.data_dir/'gateway-control.json'):
        raise ValueError('网关实例已变化，请重试')
    desktop.starting_until = 0


def _apply(desktop, edit):
    old, config = desktop.preferences(), desktop.config()
    new, origins = candidate(old, config, edit)
    prior_origins = config.get('origins', [])
    runtime = desktop.status()
    record = read_record(desktop.data_dir/'gateway-control.json')
    if not runtime['running'] and (record or time.monotonic() < desktop.starting_until):
        raise ValueError('网关状态正在变化，请稍后重试')
    secrets = edit.get('connectionSecrets', {})
    changed_secret = edit.get('credential') if edit['setting'] == 'connection' else None
    temporary = dict(secrets)
    if changed_secret:
        if not isinstance(changed_secret, dict) or not isinstance(edit.get('value'), dict):
            raise ValueError('连接凭据格式不正确')
        if type(changed_secret.get('remember')) is not bool:
            raise ValueError('连接凭据格式不正确')
        validate_changes(changed_secret.get('secrets'))
        temporary[edit['id']] = changed_secret['secrets']
    restart = runtime['running'] and (runtime_settings(old, prior_origins) != runtime_settings(new, origins)
               or bool(changed_secret and edit.get('value', {}).get('enabled')))
    if runtime['running'] and record and record.get('networkSettingsManagement') and old['port'] == new['port']:
        # The running owner commits or rolls back its own runtime and files.
        # A timed-out reply is not permission to replay or undo a possibly completed edit.
        return request_pairing(desktop.data_dir, {'action': 'network-settings', 'value': {
            'instanceId': runtime['instanceId'], 'edit': edit}}, timeout=120)
    if restart:
        pending = prepare_restart(desktop, old, new, origins, temporary, record, runtime, edit.get('confirmation'))
        if pending:
            return pending
    replacement_pid = None
    try:
        write_network(desktop, new, origins)
        if restart:
            replacement_pid = desktop.start({'connectionSecrets': temporary}, wait_ready=True)['pid']
        if changed_secret and changed_secret['remember']:
            desktop.connection_credentials({'id': edit['id'], 'secrets': changed_secret['secrets']})
    except Exception as error:
        try:
            if restart and desktop.status()['running']:
                replacement = read_record(desktop.data_dir/'gateway-control.json')
                if not replacement or replacement.get('pid') != replacement_pid:
                    raise ValueError('网关实例已变化')
                desktop.stop(expected=replacement)
            write_network(desktop, old, prior_origins)
            if restart:
                desktop.start({'connectionSecrets': dict(secrets)}, wait_ready=True)
        except Exception as recovery:
            raise ValueError(f'{error}。恢复失败：{recovery}') from error
        raise ValueError(f'{error}。已恢复原配置。') from error
    return {'applied': True}
