"""One cancellable interactive sign-in per desktop profile. No network-facing API."""
from contextlib import ExitStack
import threading
import time
import uuid


PENDING = ('starting', 'waiting', 'checking')


class LoginUnavailable(ValueError):
    """Only constant, translatable errors may be shared with the desktop."""


class Attempt:
    def __init__(self, provider, name, method):
        self.id = uuid.uuid4().hex
        self.provider, self.name, self.method = provider, name, method
        self.lock = threading.RLock()
        self.cancelled = threading.Event()
        self.deadline = time.monotonic()+600
        self.phase, self.url, self.error, self.saved = 'starting', '', '', ''
        self.resources = ExitStack()
        self.thread = None

    def active(self):
        return not self.cancelled.is_set() and time.monotonic() < self.deadline

    def check(self):
        if not self.active():
            raise LoginUnavailable('登录已过期，请重新登录')

    def wait(self, seconds):
        self.cancelled.wait(min(seconds, max(0, self.deadline-time.monotonic())))
        self.check()

    def waiting(self, url=''):
        with self.lock:
            self.check()
            self.phase, self.url = 'waiting', url

    def checking(self):
        with self.lock:
            self.check()
            self.phase, self.url = 'checking', ''

    def public(self):
        with self.lock:
            return {'id': self.id, 'name': self.name, 'loginMethod': self.method,
                    'phase': self.phase, 'canOpen': bool(self.url) and self.active(),
                    'error': self.error, 'savedId': self.saved}

    def cancel(self):
        with self.lock:
            if self.phase in PENDING:
                self.cancelled.set()
                self.url = ''
            return self.public()

    def run(self, authorize, save, owner_lock):
        failure = '登录未完成，请重新添加'
        try:
            with self.resources:
                result = authorize(self)
                self.checking()
                # Cancellation is linearized with the only persistent operation.
                # Never hold either lock while waiting on the browser or a client.
                with owner_lock, self.lock:
                    self.check()
                    self.saved = save(result)
                    self.phase = 'complete'
        except LoginUnavailable as exc:
            failure = str(exc)
        except Exception:
            # Vendor errors can contain authorization codes and secrets.
            pass
        finally:
            with self.lock:
                self.url = ''
                if self.phase != 'complete':
                    if self.cancelled.is_set():
                        self.phase = 'cancelled'
                    else:
                        self.phase = 'failed'
                        self.error = failure if self.active() else '登录已过期，请重新登录'


class DesktopLogins:
    def __init__(self):
        self.lock = threading.RLock()
        self.attempts = {}
        self.closed = False

    def pending(self, provider=None):
        with self.lock:
            return any(a.phase in PENDING for p, a in self.attempts.items() if not provider or p == provider)

    def start(self, provider, name, method, authorize, save, owner_lock):
        if not isinstance(name, str) or len(name) > 100 or (name and not name.isprintable()):
            raise ValueError('名称长度不能超过 100 字')
        with self.lock:
            if self.closed or self.pending(provider):
                raise ValueError('请先完成或取消正在进行的登录')
            task = Attempt(provider, name.strip(), method)
            self.attempts[provider] = task
            task.thread = threading.Thread(target=task.run, args=(authorize, save, owner_lock),
                                           name='desktop-sign-in-'+provider, daemon=True)
            task.thread.start()
            return task.public()

    def status(self, provider, identifier=None, *, operation='login-status'):
        with self.lock:
            task = self.attempts.get(provider)
        if identifier is None and operation == 'login-status':
            return task.public() if task else {}
        if not task or task.id != identifier:
            raise ValueError('登录已过期，请重新登录')
        if operation == 'login-cancel':
            return task.cancel()
        if operation == 'login-open':
            with task.lock:
                if task.phase != 'waiting' or not task.url or not task.active():
                    raise ValueError('登录已过期，请重新登录')
                return {'url': task.url}
        if operation == 'login-status':
            return task.public()
        raise ValueError('登录方式未通过验证')

    def close(self):
        with self.lock:
            self.closed = True
            tasks = list(self.attempts.values())
        for task in tasks:
            task.cancel()
        deadline = time.monotonic()+3
        for task in tasks:
            task.thread.join(max(0, deadline-time.monotonic()))
