"""Shared public reset outlook; account credentials never leave the account service."""
import copy
import json
import math
import re
import threading
import time
import uuid
from datetime import datetime
from email.utils import parsedate_to_datetime
from urllib.error import HTTPError
from urllib.parse import urlsplit
from urllib.request import HTTPSHandler, Request, build_opener

from bridge.features.auth.tls import client_context
from bridge.features.notifications.channels import NoRedirect


SOURCE = 'https://codex-reset.com/'
URL = SOURCE + 'api/forecast'
USER_AGENT = 'codex-mobile-bridge (+https://github.com/heiqiu47/codex-mobile-bridge)'
INTERVAL = 1800
MAX_AGE = 5400
OPEN_COOLDOWN = 60


def timestamp(value):
    if not isinstance(value, str):
        return None
    try:
        date = datetime.fromisoformat(value.replace('Z', '+00:00'))
        return date.timestamp() if date.tzinfo is not None else None
    except (ValueError, OverflowError, OSError):
        return None


def probability(value):
    return value if type(value) in (int, float) and math.isfinite(value) and 0 <= value <= 100 else None


def post_url(value):
    if not isinstance(value, str):
        return None
    try:
        url = urlsplit(value)
        parts = url.path.strip('/').split('/')
        if (url.scheme == 'https' and url.netloc in ('x.com', 'twitter.com') and
                len(parts) == 3 and parts[0].lower() == 'thsottiaux' and parts[1] == 'status' and parts[2].isdigit()):
            return value
    except ValueError:
        pass
    return None


def _post_text(value):
    if isinstance(value, str) and not re.search(r'[\ud800-\udfff]', value):
        return value.strip()
    return ''


def _add_post_text(announcement, post):
    """Both public feeds are requested in Chinese. Pair only fields on the same post."""
    text = _post_text(post.get('text'))
    if not text:
        return
    announcement['text'] = text
    if post.get('translation_status') == 'translated':
        translated = _post_text(post.get('localized_text'))
        if translated and translated != text:
            announcement['translation'] = {'locale': 'zh', 'text': translated}


def normalize(value, now):
    if not isinstance(value, dict) or not timestamp(value.get('updated_at')):
        raise ValueError('Invalid forecast')
    updated = timestamp(value['updated_at'])
    if updated > now + 60:
        raise ValueError('Future forecast')
    odds = value.get('probabilities')
    odds = odds if isinstance(odds, dict) else {}
    reset = timestamp(value.get('last_reset_at'))
    if reset and reset > now + 60:
        reset = None
    signal = value.get('official_signal')
    official = None
    if isinstance(signal, dict) and signal:
        at = timestamp(signal.get('at'))
        window = signal.get('window')
        ends = timestamp(window.get('end_at')) if isinstance(window, dict) else None
        # Optional signal fields may disappear; the documented presence still renders a generic preannouncement.
        observed = at or updated
        if observed <= now and (reset is None or observed > reset) and (ends is None or ends > now):
            official = {'at': at, 'endsAt': ends}
            summary = signal.get('summary')
            if isinstance(summary, str) and summary.strip():
                official['summary'] = summary.strip()[:20000]
            url = post_url(signal.get('url'))
            if url:
                official['url'] = url
    return {'state': 'ready', 'source': SOURCE, 'updatedAt': updated, 'checkedAt': now,
            'lastResetAt': reset, 'officialSignal': official,
            'probabilities': {'h24': probability(odds.get('rounded_24h')),
                              'h48': probability(odds.get('rounded_48h'))},
            'confidence': value.get('confidence') if value.get('confidence') in ('low', 'medium', 'high') else None}


def retry_after(value, now):
    try:
        seconds = float(value)
        if math.isfinite(seconds):
            return max(INTERVAL, seconds)
    except (TypeError, ValueError):
        pass
    try:
        return max(INTERVAL, parsedate_to_datetime(value).timestamp() - now)
    except (TypeError, ValueError, OverflowError):
        return INTERVAL


class ResetForecast:
    url = URL
    source = SOURCE
    normalize = staticmethod(normalize)
    change_fields = ('lastResetAt', 'officialSignal', 'probabilities', 'confidence')

    def __init__(self):
        self.instance_id = uuid.uuid4().hex
        self.lock = threading.Lock()
        self.closed = threading.Event()
        self.worker = None
        self.next_check = 0
        self.last_request = 0
        self.retry_until = 0
        self.request_id = 0
        self.finished_at = 0
        self.changed = False
        self.value = {'state': 'idle', 'source': self.source}

    def status(self):
        with self.lock:
            value = copy.deepcopy(self.value)
            value['refresh'] = {'instanceId': self.instance_id, 'id': self.request_id, 'checking': bool(self.worker and self.worker.is_alive()),
                                'finishedAt': self.finished_at, 'changed': self.changed,
                                'cooldownUntil': self.last_request + OPEN_COOLDOWN if self.last_request else 0,
                                'retryAt': self.retry_until}
        now = time.time()
        signal = value.get('officialSignal')
        if signal and signal.get('endsAt') is not None and signal['endsAt'] <= now:
            value['officialSignal'] = None
        if value.get('updatedAt'):
            value['stale'] = (value['state'] == 'error' or
                              now - value.get('publishedAt', value['updatedAt']) > MAX_AGE)
        return value

    def request(self, refresh=False):
        with self.lock:
            now = time.time()
            if (self.closed.is_set() or now < self.retry_until or now-self.last_request < OPEN_COOLDOWN or
                    not refresh and now < self.next_check or self.worker and self.worker.is_alive()):
                return
            self.last_request = now
            self.request_id += 1
            self.next_check = now + INTERVAL
            if not self.value.get('updatedAt'):
                self.value['state'] = 'loading'
            self.worker = threading.Thread(target=self._read, name='reset-forecast', daemon=True)
            self.worker.start()

    def _read(self):
        try:
            opener = build_opener(NoRedirect, HTTPSHandler(context=client_context()))
            request = Request(self.url, headers={'User-Agent': USER_AGENT, 'Accept': 'application/json'})
            with opener.open(request, timeout=10) as response:
                raw = response.read(262145)
                if len(raw) > 262144:
                    raise ValueError('Forecast too large')
                now = time.time()
                value = self.normalize(json.loads(raw), now)
                published = timestamp(response.headers.get('x-published-checked-at'))
                if 'publishedAt' not in value and published is not None and published <= now + 60:
                    value['publishedAt'] = published
            signal = value.get('officialSignal')
            if signal and signal.get('url'):
                self._read_announcement(opener, signal)
            with self.lock:
                if not self.closed.is_set():
                    self.changed = any(self.value.get(key) != value.get(key) for key in self.change_fields)
                    value['checkedAt'] = time.time()
                    self.value = value
        except Exception as error:
            try:
                limited = isinstance(error, HTTPError) and error.code == 429
                now = time.time()
                delay = retry_after(error.headers.get('Retry-After'), now) if limited else OPEN_COOLDOWN
                with self.lock:
                    self.next_check = max(self.next_check, now + delay) if limited else now + delay
                    if limited:
                        self.retry_until = self.next_check
                    self.value.update(state='error')
            finally:
                if isinstance(error, HTTPError) and getattr(error, 'fp', None) is not None:
                    error.close()
        finally:
            with self.lock:
                self.finished_at = time.time()

    def _read_announcement(self, opener, signal):
        try:
            request = Request(SOURCE + 'api/feed?locale=zh', headers={'User-Agent': USER_AGENT, 'Accept': 'application/json'})
            with opener.open(request, timeout=10) as response:
                raw = response.read(262145)
                if len(raw) > 262144:
                    return
                feed = json.loads(raw)
            fetched = timestamp(feed.get('fetched_at')) if isinstance(feed, dict) else None
            now = time.time()
            if not fetched or not now - MAX_AGE <= fetched <= now + 60 or feed.get('stale') is not False:
                return
            tweets = feed.get('tweets')
            if not isinstance(tweets, list):
                return
            identity = urlsplit(signal['url']).path.rstrip('/').split('/')[-1]
            for tweet in tweets:
                if not isinstance(tweet, dict) or str(tweet.get('id')) != identity:
                    continue
                _add_post_text(signal, tweet)
                return
        except Exception as error:
            # An optional post read must preserve the valid forecast and its labelled source summary.
            try:
                if isinstance(error, HTTPError) and error.code == 429:
                    with self.lock:
                        self.retry_until = max(self.retry_until, time.time() + retry_after(error.headers.get('Retry-After'), time.time()))
                        self.next_check = max(self.next_check, self.retry_until)
            finally:
                if isinstance(error, HTTPError) and getattr(error, 'fp', None) is not None:
                    error.close()

    def close(self):
        self.closed.set()
        if self.worker:
            self.worker.join(timeout=2)


class GeminiResets(ResetForecast):
    """Public announcements only. Neither inferred resets nor predictions establish account recovery."""
    url = 'https://gemini-resets.com/api/v1/status?locale=zh&ref=gh-codex-mobile-bridge'
    source = 'https://gemini-resets.com/zh-CN?ref=gh-codex-mobile-bridge'
    change_fields = ('announcement',)

    @staticmethod
    def normalize(value, now):
        data = value.get('data') if isinstance(value, dict) else None
        checked = timestamp(data.get('checked_at')) if isinstance(data, dict) else None
        if not checked or checked > now + 60 or 'latest_reset' not in data:
            raise ValueError('Invalid reset status')
        result = {'state': 'ready', 'source': GeminiResets.source, 'updatedAt': checked,
                  'publishedAt': checked, 'announcement': None}
        item = data['latest_reset']
        if item is None:
            return result
        if (not isinstance(item, dict) or item.get('kind') != 'reset' or item.get('announced') is not True
                or item.get('verification') not in ('provisional', 'curated')):
            raise ValueError('Not a published announcement')
        at = timestamp(item.get('announced_at'))
        source = item.get('source')
        if (not at or at <= 0 or at > min(now, checked + 60) or not isinstance(source, dict)
                or source.get('type') != 'x_post'):
            raise ValueError('Invalid announcement')
        author, post = source.get('author'), item.get('id')
        if (not isinstance(author, str) or not re.fullmatch(r'[a-zA-Z0-9_]{1,15}', author)
                or not isinstance(post, str) or not re.fullmatch(r'[0-9]{1,20}', post)
                or source.get('url') != f'https://x.com/{author}/status/{post}'):
            raise ValueError('Invalid announcement source')
        scope = item.get('scope')
        audience = ('all' if scope in ('all', 'everyone', 'all plans, paid and free') else
                    'paid' if scope in ('all paid tiers', 'all paid plans') else 'other')
        result['announcement'] = {'at': at, 'url': source['url'], 'scope': audience,
                                  'provisional': item['verification'] == 'provisional'}
        # The status response already includes the post. Never follow links in its text.
        _add_post_text(result['announcement'], item)
        return result
