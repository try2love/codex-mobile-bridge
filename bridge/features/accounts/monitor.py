"""Opt-in account reminders and quota continuation, both disabled by default."""
import copy
import hashlib
import json
import math
from pathlib import Path
import threading
import time

from bridge.features.notifications.channels import channels, publish, publish_bark, publish_pushplus, publish_webhook, read_json, read_status_json, settings, write_json, webhook_channel_config
from bridge.features.sessions.quota_continue import QuotaContinuation


DEFAULTS = {'lowQuota':False, 'quotaReset':False, 'resetExpiry':False,
            'subscriptionExpiry':False, 'desktopUpdate':False,
            'globalReset':False, 'globalResetSignal':False, 'geminiReset':False, 'autoContinue':False}
GLOBAL_REMINDERS = ('globalReset', 'globalResetSignal')
PUBLIC_REMINDERS = (*GLOBAL_REMINDERS, 'geminiReset')


def account_identity(owner, fallback):
    # Credential ownership survives importing or replacing a local profile and separates workspaces.
    return 'account:' + hashlib.sha256(json.dumps(owner, separators=(',', ':')).encode()).hexdigest() if owner else fallback


def subscription_reminder(days, online, language):
    if language == 'en':
        duration = '1 day' if days == 1 else f'{days} days'
        if online:
            return ('Subscription period reminder',
                    f'Your current subscription period ends within {duration}. Check your renewal status in ChatGPT.')
        return ('Subscription reminder from sign-in record',
                f'Your sign-in record suggests your subscription period will end within {duration}. Check your current subscription status in ChatGPT.')
    if online:
        return '订阅周期提醒', f'当前订阅周期将在 {days} 天内结束。可前往 ChatGPT 查看续订状态。'
    return '订阅登录记录提醒', f'根据登录记录，订阅周期预计将在 {days} 天内结束。请前往 ChatGPT 查看最新订阅状态。'


def events(account, previous, now, preferences, *, language='zh'):
    result = []
    provider = str(account.get('providerLabel') or 'Codex').strip() or 'Codex'
    for bucket in account.get('limits', []):
        bucket_name = str(bucket.get('name') or '').strip()
        for window in bucket.get('windows', []):
            key = bucket['id'] + ':' + window['kind']
            before = previous.get(key, {})
            remaining, reset = window.get('remainingPercent'), window.get('resetsAt')
            if remaining is None:
                continue
            pool_desc = f'{bucket_name} ({window["kind"]})' if bucket_name else window.get('kind', '')
            if preferences['lowQuota'] and remaining <= 10 and reset is not None and reset > now:
                body = (
                    f'{pool_desc} 剩余 {remaining:.1f}%（不超过 10%），请打开账号与额度查看。'
                    if account.get('providerLabel')
                    else '某个额度窗口剩余不超过 10%，请打开账号与额度查看。'
                )
                result.append(('lowQuota', f'{key}:{reset}', f'{provider} 额度不足', body))
            reset_body = (
                f'{pool_desc} 额度窗口已重置，可用额度已恢复至 {remaining:.1f}%。'
                if account.get('providerLabel')
                else '额度窗口已更新，查询已确认可用额度增加。'
            )
            if (preferences['quotaReset'] and before.get('resetsAt') and reset is not None
                    and reset > before['resetsAt'] and remaining > before.get('remainingPercent', 100)):
                result.append(('quotaReset', f'{key}:{reset}', f'{provider} 额度已恢复', reset_body))
            elif (preferences['quotaReset'] and account.get('providerLabel')
                  and before.get('resetsAt') and reset is None
                  and remaining >= 99.9 and before.get('remainingPercent', 100) < 99.9):
                result.append(('quotaReset', f"{key}:reset:{before['resetsAt']}", f'{provider} 额度已恢复', reset_body))
    if preferences['resetExpiry']:
        for card in (account.get('resetCredits') or {}).get('credits') or []:
            expiry = card.get('expiresAt')
            if card.get('status') == 'available' and isinstance(expiry, (int, float)) and 0 < expiry-now <= 86400:
                result.append(('resetExpiry', str(card['id'])+':'+str(expiry), 'Codex 重置卡即将到期', '有一张重置卡将在 24 小时内到期，请查看后决定是否使用。'))
    if preferences['subscriptionExpiry']:
        period = (account.get('subscription') or {}).get('periodEndsAt')
        if period and 0 < period-now <= 7*86400:
            days = math.ceil((period-now)/86400)
            stage = 1 if days <= 1 else 3 if days <= 3 else 7
            title, body = subscription_reminder(days, account['subscription'].get('source') == 'online', language)
            result.append(('subscriptionExpiry', f'{period}:{stage}', title, body))
    return result


class AccountMonitor:
    def __init__(self, manager):
        self.manager = manager
        self.notification_data_dir = manager.bridge.data_dir
        self.path = manager.root/'reminders.json'
        self.ledger_path = manager.root/'reminder-delivery.json'
        self.preferences = {**DEFAULTS, **read_json(self.path, {})}
        enabled = any(self.preferences[k] for k in GLOBAL_REMINDERS)
        self.preferences.update({k: enabled for k in GLOBAL_REMINDERS})
        self.ledger = read_json(self.ledger_path, {})
        self.previous = {}
        self.closed = threading.Event()
        self.worker = None
        self.last_error = ''
        self.current_value = None
        self.current_stamp = None
        self.current_checked = 0
        self.global_watch_path = manager.root/'global-reset-watch.json'
        self.global_watch = read_json(self.global_watch_path, {})
        self.desktop_quota_reader = None
        self.mobile_quota = None
        self.continuation = QuotaContinuation(self)

    def adopt_identity(self, identity, aliases):
        before = self.ledger.copy()
        for alias in set(aliases) - {identity}:
            if alias in self.previous:
                self.previous.setdefault(identity, self.previous.pop(alias))
            for key in [key for key in self.ledger if key.startswith(alias+'|')]:
                target = identity + key[len(alias):]
                record = self.ledger.pop(key)
                current = self.ledger.get(target)
                records = [record] if current is None else [current, record]
                self.ledger[target] = max(records, key=lambda row: (bool(row.get('sent')), row.get('time', 0)))
        if self.ledger != before:
            write_json(self.ledger_path, self.ledger)

    def observe(self, identity, value, aliases=()):
        if value.get('error') or not value.get('updatedAt') or time.time()-value['updatedAt'] > 360:
            return
        self.adopt_identity(identity, aliases)
        before = self.previous.get(identity, {})
        delivered = True
        language = 'zh'
        if self.preferences['subscriptionExpiry'] and value.get('subscription'):
            language = read_status_json(Path(self.notification_data_dir) / 'ui-language.json', {}).get('language', 'zh')
        for event in events(value, before, time.time(), self.preferences, language=language):
            delivered = self.deliver(identity, event) and delivered
        if delivered:
            self.previous[identity] = {b['id']+':'+w['kind']:w for b in value.get('limits', []) for w in b['windows']}

    def configure(self, value):
        if not isinstance(value, dict) or set(value)-set(DEFAULTS) or any(type(v) is not bool for v in value.values()):
            raise ValueError('提醒设置无效')
        if 'autoContinue' in value and getattr(self.manager.bridge, 'host', 'local') != 'local':
            raise ValueError('请在默认网关主页设置额度自动继续')
        if any(k in value for k in GLOBAL_REMINDERS):
            enabled = any(value.get(k, False) for k in GLOBAL_REMINDERS)
            value = {**value, **{k: enabled for k in GLOBAL_REMINDERS}}
        with self.manager.lock:
            for kind in PUBLIC_REMINDERS:
                if value.get(kind) is True and not self.preferences.get(kind):
                    self.global_watch[kind] = time.time()
            write_json(self.global_watch_path, self.global_watch)
            self.preferences = {**self.preferences, **value}
            write_json(self.path, self.preferences)
            if 'autoContinue' in value:
                self.continuation.generation += 1
                self.continuation.next_scan = 0
                self.continuation.next_discovery = 0
                if not value['autoContinue']:
                    # Re-enabling must observe a new depletion/recovery cycle.
                    self.continuation.records = {k: v for k, v in self.continuation.records.items()
                                                 if v.get('attempted') or v.get('state') in ('dispatching', 'unknown', 'accepted')}
                    self.continuation.save()

    def reset_global_watch(self, kinds=GLOBAL_REMINDERS):
        self.global_watch.update({kind: time.time() for kind in kinds})
        write_json(self.global_watch_path, self.global_watch)

    def _watch_current(self, kind, key):
        if kind not in PUBLIC_REMINDERS:
            return True
        enabled = self.manager.gemini_reset_enabled if kind == 'geminiReset' else self.manager.reset_dynamic_enabled
        return enabled and float(key) > self.global_watch.get(kind, 0)

    def _destinations(self, config, kind):
        targets = channels(config)
        if (kind in ('lowQuota', 'quotaReset') and config.get('mobileEnabled')
                and callable(getattr(self, 'mobile_quota', None))):
            targets['mobile'] = 'mobile-quota'
        return targets

    def deliver(self, identity, event):
        kind, key, title, body = event
        config = settings(self.notification_data_dir)
        now = time.time()
        delivered = True
        before = copy.deepcopy(self.ledger)
        for channel, destination in self._destinations(config, kind).items():
            ledger_key = '|'.join((identity, kind, key, destination))
            if self.ledger.get(ledger_key, {}).get('sent'):
                continue
            if now < self.ledger.get(ledger_key, {}).get('next', 0):
                delivered = False
                continue
            current = settings(self.notification_data_dir)
            if (self.closed.is_set() or not self.preferences[kind] or self._destinations(current, kind).get(channel) != destination or
                    not self._watch_current(kind, key)):
                continue
            try:
                if channel == 'mobile':
                    provider = 'antigravity' if identity.startswith('antigravity:') else 'codex'
                    self.mobile_quota(provider, kind, hashlib.sha256(ledger_key.encode()).hexdigest(), title, body)
                elif channel == 'webhook' or channel.startswith('webhook:'):
                    publish_webhook(webhook_channel_config(current, channel), title, body, current['clickBase'], event='account.' + kind,
                                    event_id=hashlib.sha256((identity + '|' + kind + '|' + key).encode()).hexdigest())
                else:
                    {'ntfy':publish, 'bark':publish_bark, 'pushplus':publish_pushplus}[channel](current, title, body, current['clickBase'])
                self.ledger[ledger_key] = {'sent':True, 'time':now}
                self.last_error = ''
            except Exception:
                delivered = False
                self.ledger[ledger_key] = {'sent':False, 'time':now, 'next':now+300}
                self.last_error = '账号提醒发送失败，请检查手机通知配置'
        self.ledger = {k:v for k,v in self.ledger.items() if v.get('time', 0) > now-35*86400}
        if self.ledger != before:
            write_json(self.ledger_path, self.ledger)
        return delivered

    def scan_global_reset(self):
        with self.manager.lock:
            if not self.manager.reset_dynamic_enabled:
                return
            forecast = self.manager.reset_forecast
            forecast.request()
        value = forecast.status()
        if value.get('state') != 'ready' or value.get('stale'):
            return
        now = time.time()
        pending = []
        with self.manager.lock:
            for kind in GLOBAL_REMINDERS:
                if self.preferences[kind] and kind not in self.global_watch:
                    self.global_watch[kind] = now
                    write_json(self.global_watch_path, self.global_watch)
            reset = value.get('lastResetAt')
            if self.preferences['globalReset'] and reset and reset > self.global_watch['globalReset']:
                pending.append(('globalReset', str(reset), 'Codex 重置动态',
                                '第三方来源报告了全局重置。个人剩余额度请查看账号卡片。\n数据：' + value['source']))
            signal = value.get('officialSignal')
            if (self.preferences['globalResetSignal'] and signal and signal.get('at') and
                    signal['at'] > self.global_watch['globalResetSignal']):
                pending.append(('globalResetSignal', str(signal['at']), 'Codex 重置预告动态',
                                '第三方来源收录了重置预告，尚未确认完成。\n数据：' + value['source']))
        for event in pending:
            self.deliver('global', event)

    def scan_gemini_reset(self):
        with self.manager.lock:
            if not self.manager.gemini_reset_enabled or not self.preferences['geminiReset']:
                return
            if 'geminiReset' not in self.global_watch:
                self.reset_global_watch(('geminiReset',))
            feed = self.manager.gemini_resets
            feed.request()
            value = feed.status()
            item = value.get('announcement')
            if (value.get('state') != 'ready' or value.get('stale') or not item
                    or not self._watch_current('geminiReset', item['at'])):
                return
        audience = {'paid': '付费方案', 'all': '所有方案'}.get(item['scope'], '范围见原帖')
        status = '，待核实' if item['provisional'] else ''
        body = f"Gemini Resets 收录了新公告（{audience}{status}）。个人额度请查看账号卡片。\n{value['source']}"
        self.deliver('global', ('geminiReset', str(item['at']), 'Gemini 重置动态', body))

    def _scan_desktop_quotas(self):
        reader = self.desktop_quota_reader
        if not callable(reader) or not (self.preferences.get('lowQuota') or self.preferences.get('quotaReset')):
            return
        try:
            snapshots = reader() or []
        except Exception:
            return
        for item in snapshots:
            if self.closed.is_set():
                return
            if not isinstance(item, dict):
                continue
            identity = str(item.get('id') or '').strip()
            usage = item.get('usage')
            if not identity or not isinstance(usage, dict) or usage.get('status') != 'ready':
                continue
            observed = {**usage, 'providerLabel': 'Antigravity'}
            self.observe(identity, observed)

    def scan(self):
        if self.closed.is_set() or not any(self.preferences.values()):
            return
        # Gateway-wide public announcements do not require a running Codex client.
        if self.preferences.get('geminiReset'):
            if channels(settings(self.notification_data_dir)):
                self.scan_gemini_reset()
            if not any(self.preferences[k] for k in DEFAULTS if k != 'geminiReset'):
                return
        quota = self.preferences.get('lowQuota') or self.preferences.get('quotaReset')
        if quota and self._destinations(settings(self.notification_data_dir), 'lowQuota'):
            self._scan_desktop_quotas()
        if not getattr(self.manager.bridge, 'observation_enabled', lambda: True)():
            return
        try:
            self.continuation.scan()
        except Exception:
            self.continuation.error = '额度自动继续检查暂不可用，将在下一次检查时重试。'
        # Reminder polling needs a channel; quota continuation above is independent.
        config = settings(self.notification_data_dir)
        if not channels(config) and not (quota and self._destinations(config, 'lowQuota')):
            return
        if any(self.preferences[k] for k in GLOBAL_REMINDERS):
            self.scan_global_reset()
        if self.preferences['desktopUpdate']:
            self.manager.updates.check(background=True)
            update = self.manager.updates.status()
            if update.get('state') == 'available':
                self.deliver('desktop', ('desktopUpdate', str(update['targetBuild']), 'Codex Desktop 有新版本',
                                        '官方更新渠道发布了新版本，请在客户端管理的 Codex 版本与更新中查看。'))
        if not any(self.preferences[k] for k in DEFAULTS if k not in (*PUBLIC_REMINDERS, 'desktopUpdate', 'autoContinue')):
            return
        with self.manager.lock:
            self.manager.check_ready()
            rows = [dict(row) for row in self.manager.index['accounts'] if row['kind'] == 'chatgpt']
            current = self.manager.info.current()
            current_owner = (self.manager.info.identity or {}).get('owner') if current.get('status') == 'ready' else None
            login = self.manager.info.current_login()
            if login and login.get('transient'):
                rows.append({**login, 'tokenOwner': self.manager.info.identity['login']['owner']})
        # Older runtimes may expose native account data without a verified login card.
        if not login and not current.get('id'):
            stamp = self.manager.info.source_stamp()
            if stamp != self.current_stamp or time.time()-self.current_checked >= 300:
                self.current_checked = time.time()
                self.current_value = None
                self.current_stamp = stamp
                self.current_value = self.manager.bridge.account.read(refresh=False)
            if self.current_value and self.current_value.get('visible'):
                key = self.current_value['accountKey']
                self.observe(account_identity(current_owner, key), self.current_value, aliases=(key,))
        for row in rows:
            if self.closed.is_set():
                return
            self.manager.info.request({'id':row['id'], 'section':'usage'})
            with self.manager.lock:
                value = copy.deepcopy(self.manager.info.entries.get(row['id'], {}).get('usage', {}))
                if row.get('transient'):
                    current_login = self.manager.info.current_login()
                    if (not current_login or current_login['accountKey'] != row['accountKey'] or
                            value.get('accountKey') != row['accountKey']):
                        continue
            if value.get('status') != 'ready' or time.time()-value.get('updatedAt', 0) > 360:
                continue
            aliases = [] if row.get('transient') else [row['id']]
            if login and login['id'] == row['id']:
                aliases.append(login['accountKey'])
            key = account_identity(row.get('tokenOwner'), row.get('accountKey') or row['id'])
            self.observe(key, value, aliases=aliases)

    def start(self):
        def run():
            while not self.closed.is_set():
                try:
                    self.scan()
                except Exception:
                    self.last_error = '账号提醒暂不可用，将在下一次检查时重试'
                self.closed.wait(30)
        self.worker = threading.Thread(target=run, name='account-reminders', daemon=True)
        self.worker.start()

    def close(self):
        self.closed.set()
        if self.worker:
            self.worker.join(timeout=2)
