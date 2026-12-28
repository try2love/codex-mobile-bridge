"""HarmonyOS Push Kit V3 adapter. Credentials never travel to the phone."""
import hashlib
import importlib.util
import json
import re
import time
from pathlib import Path


def credentials(config):
    if not isinstance(config, dict) or not re.fullmatch(r'[A-Z_]{2,32}', config.get('category', '')):
        raise ValueError('华为推送场景未配置')
    value = json.loads(Path(config['credentialsFile']).read_text(encoding='utf-8'))
    if not isinstance(value, dict):
        raise ValueError('华为推送服务账号格式无效')
    if not re.fullmatch(r'[0-9]{1,64}', value.get('project_id', '')):
        raise ValueError('华为推送项目标识无效')
    for name in ('key_id', 'sub_account', 'private_key'):
        if not isinstance(value.get(name), str) or not value[name].strip():
            raise ValueError('华为推送服务账号不完整')
    return value


def configured(config):
    if not config:
        return False
    try:
        credentials(config)
        return all(importlib.util.find_spec(name) is not None for name in ('httpx', 'jwt', 'cryptography'))
    except (ValueError, OSError, KeyError, TypeError, ImportError):
        return False


def payload(config, device, event):
    # Runtime source identity, not a pinned application/signature fingerprint.
    route, stream, sequence = device['route'], event['streamId'], str(event['sequence'])
    key = hashlib.sha256((route + ':' + stream + ':' + sequence).encode()).hexdigest()
    body = ('运行遇到问题，需要你处理' if event['kind'] == 'attention' else
            '本轮已结束' if event['kind'] == 'completion' else '有任务等待你确认')
    if event['kind'] in ('lowQuota', 'quotaReset'):
        body = '额度不足' if event['kind'] == 'lowQuota' else '额度已恢复'
    return {'payload': {'notification': {
        'category': config['category'], 'title': 'Codex Bridge', 'body': body,
        'notifyId': int(key[:7], 16), 'appMessageId': key, 'foregroundShow': False,
        'clickAction': {'actionType': 0, 'data': {
            'bridgePushRoute': route, 'bridgePushStream': stream, 'bridgePushSequence': sequence}}}},
        'target': {'token': [device['token']]},
        'pushOptions': {'testMessage': config.get('testMessage') is True, 'ttl': 3600}}


def send(config, device, event):
    import httpx
    import jwt
    account = credentials(config)
    now = int(time.time())
    token = jwt.encode({'iss': account['sub_account'], 'aud': 'https://oauth-login.cloud.huawei.com/oauth2/v3/token',
                        'iat': now, 'exp': now + 3600}, account['private_key'], algorithm='PS256',
                       headers={'kid': account['key_id'], 'typ': 'JWT'})
    url = 'https://push-api.cloud.huawei.com/v3/' + account['project_id'] + '/messages:send'
    with httpx.Client(timeout=10, follow_redirects=False) as client:
        response = client.post(url, headers={'Authorization': 'Bearer ' + token, 'push-type': '0'},
                               json=payload(config, device, event))
    # HTTP 200 alone does not acknowledge delivery. Provider error descriptions
    # may contain the token; never copy them to logs, state, or the phone.
    if response.status_code != 200 or response.json().get('code') != '80000000':
        raise RuntimeError('华为推送服务未接受请求')
