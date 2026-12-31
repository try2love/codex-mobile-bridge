"""Shared notification routing for native desktop providers."""
import re

PROVIDERS = ('codex', 'claude', 'deepseek', 'zcode', 'antigravity')
QUOTA_KINDS = ('lowQuota', 'quotaReset', 'globalReset', 'globalResetSignal', 'geminiReset')


def quota_alert(event):
    if event['kind'] not in QUOTA_KINDS:
        return None
    # Only the dedicated, opt-in projection may appear outside the authenticated inbox.
    return event.get('alertTitle') or '额度提醒', event.get('alertBody') or '打开账号查看详情。'


def desktop_client(host):
    prefix = 'desktop:'
    provider = host[len(prefix):] if isinstance(host, str) and host.startswith(prefix) else None
    return provider if provider in PROVIDERS[1:] or isinstance(provider, str) and re.fullmatch(r'(claude|deepseek):[0-9a-f]{32}', provider) else None


def desktop_provider(host):
    client = desktop_client(host)
    return client.split(':', 1)[0] if client else None
