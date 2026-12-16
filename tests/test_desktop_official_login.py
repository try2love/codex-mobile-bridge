"""New sign-ins are private, cancellable and separate from applying an account."""
import base64
import hashlib
import http.client
import json
from pathlib import Path
import os
import sqlite3
import sys
import tempfile
import threading
import time
import unittest
from unittest.mock import patch
from urllib.parse import urlsplit

from bridge.clients.deepseek.accounts import DeepSeekAccounts, GRANT_KEY, ORIGIN


class LoginTests(unittest.TestCase):
    def setUp(self):
        scratch = Path(__file__).resolve().parents[1]/'.tmp'
        scratch.mkdir(exist_ok=True)
        temp = tempfile.TemporaryDirectory(dir=scratch)
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.home = self.root/'current'
        self.home.mkdir()
        self.store = DeepSeekAccounts(self.root/'saved', self.home)
        self.live = {'kind': 'grant', 'payload': {'version': 1, 'token': 'first', 'issuer': ORIGIN}}
        self.store.path.write_text(json.dumps({'version': 1, 'records': {GRANT_KEY: self.live}, 'refs': {}}))
        self.store.path.chmod(0o600)
        self.active = self.store.import_current('First')['activeId']
        self.before = self.store.path.read_bytes()

    def unchanged(self):
        self.assertEqual(self.store.path.read_bytes(), self.before)
        self.assertEqual(self.store.index['activeId'], self.active)
        self.assertEqual(self.store.public()['activeId'], self.active)

    def test_deepseek_add_is_not_a_switch(self):
        grant = dict(token='second', user={'email': 'test@example.invalid', 'id': 'user2'})
        added = self.store.add_login('Second', grant)
        self.assertNotEqual(added, self.active)
        self.unchanged()
        self.store.validate_saved(added)
        self.assertEqual(self.store._snapshot(self.store._row(added))['payload']['token'], 'second')
        self.assertNotIn('second', json.dumps(self.store.public()))
        self.assertEqual(self.store.add_login('Different', grant), added)
        self.assertEqual(self.store.add_login('Renamed', {'token': 'first'}), self.active)
        self.assertEqual(self.store._row(self.active)['name'], 'First')
        self.assertEqual(len(self.store.index['accounts']), 2)
        self.unchanged()

    def test_deepseek_bad_or_uncommitted_grant_is_discarded(self):
        for grant in ({}, {'token': '  '}, {'token': 'a\nb'}, {'token': 5}):
            with self.assertRaises(ValueError):
                self.store.add_login('New', grant)
        with patch.object(self.store, '_save', side_effect=OSError):
            with self.assertRaises(OSError):
                self.store.add_login('New', {'token': 'not-saved'})
        self.unchanged()
        self.assertEqual(len(self.store.index['accounts']), 1)
        self.assertEqual(len(list(self.store.directory.glob('*.json'))), 2)

    def controller(self):
        from bridge.features.accounts.desktop_login import DesktopLogins
        login = DesktopLogins()
        self.addCleanup(login.close)
        return login

    def sessions(self):
        from bridge.clients.manager import DesktopSessions
        from contextlib import nullcontext
        owner = DesktopSessions.__new__(DesktopSessions)
        owner.closed, owner.client_lock = threading.Event(), threading.RLock()
        owner.instance = owner.instances = None
        owner.config, owner.settings_unavailable = {}, False
        owner.desktop_logins, owner.account_operations = self.controller(), set()
        owner._changing = lambda *args, **kwargs: nullcontext()
        owner._account_store = lambda provider: self.store
        owner._descriptor = lambda provider: dict(installed=True, id=provider, executable='native',
                                                  dataDirectory=str(self.home))
        return owner

    def test_only_desktop_dispatch_can_enroll_and_directory_drift_discards_grant(self):
        owner = self.sessions()
        request = dict(action='accounts', provider='deepseek', operation='login-start', language='en')
        with self.assertRaises(ValueError):
            owner.client_accounts('deepseek', request)
        for extra in ({'url': 'https://example.invalid'}, {'token': 'private'}, {'name': 'a\nb'},
                      {'provider': 'unknown'}, {'language': 'unknown'}):
            with self.assertRaises(ValueError):
                owner.control({**request, **extra})
        entered, finish = threading.Event(), threading.Event()
        def authorize(attempt, version, locale):
            self.assertEqual(locale, 'en_US')
            attempt.waiting('https://platform.deepseek.com/dsh/authorize?private')
            entered.set()
            finish.wait(3)
            return {'token': 'second'}
        with patch('bridge.clients.deepseek.login.authorize', authorize):
            result = owner.control(request)
            self.assertTrue(entered.wait(2))
            self.assertTrue(owner.login_pending())
            public = owner.control(dict(action='accounts', provider='deepseek', operation='login-status'))
            self.assertEqual(public['id'], result['id'])
            self.assertNotIn('private', str(public))
            with self.assertRaisesRegex(ValueError, '登录'):
                owner.assert_detachable()
            for operation in ('switch', 'import-current', 'open-client'):
                with self.assertRaisesRegex(ValueError, '正在进行的登录'):
                    owner.control(dict(action='accounts', provider='deepseek', operation=operation))
            owner._descriptor = lambda provider: dict(installed=True, id=provider, executable='native',
                                                      dataDirectory='different')
            finish.set()
            owner.desktop_logins.attempts['deepseek'].thread.join(3)
            self.assertFalse(owner.login_pending())
            self.assertEqual(owner.desktop_logins.status('deepseek')['phase'], 'failed')
            self.assertEqual(len(self.store.index['accounts']), 1)
            self.unchanged()

    def test_saved_login_is_bound_to_requested_instance(self):
        owner, child = self.sessions(), self.sessions()
        owner.resolve_instance = lambda family, entry, **opts: child
        with patch('bridge.clients.deepseek.login.authorize', return_value={'token': 'second'}):
            request = dict(action='accounts', provider='deepseek', entry='deepseek:fixture')
            result = owner.control(dict(request, operation='login-start', name='New'))
            child.desktop_logins.attempts['deepseek'].thread.join(3)
            self.assertFalse(owner.desktop_logins.attempts)
            status = owner.control(dict(request, operation='login-status', id=result['id']))
            self.assertEqual(status['phase'], 'complete')
            self.assertEqual(self.store._row(status['savedId'])['name'], 'New')
            self.unchanged()

    def test_deepseek_browser_uses_one_loopback_state_and_s256(self):
        from bridge.clients.deepseek import login
        manager = self.controller()
        posted = {}
        def post(method, body, headers):
            posted[method] = body
            if method == 'auth_init':
                return {'authorize_id': 'fixture', 'authorize_url': ORIGIN+'/dsh/authorize?id=test', 'expires_in': 30}
            return {'token': 'new-grant', 'authorized_url': ORIGIN+'/dsh/authorized'}
        with patch.object(login, '_post', post):
            status = manager.start('deepseek', 'Test', 'deepseek', lambda a: login.authorize(a, '1', 'en_US'),
                                   lambda result: self.store.add_login('Test', result), threading.Lock())
            task = manager.attempts['deepseek']
            for _ in range(200):
                if task.phase != 'starting':
                    break
                time.sleep(.01)
            self.assertEqual(task.phase, 'waiting')
            init = posted['auth_init']
            uri = urlsplit(init['redirect_uri'])
            self.assertEqual(uri.hostname, '127.0.0.1')
            self.assertEqual(init['code_challenge_method'], 'S256')
            state = init['state']
            for query, origin, expected in [
                    ('state=bad&code=ABC', uri.netloc, 400),
                    ('state='+state+'&code=ABC', 'mail.invalid', 400),
                    ('state='+state+'&state='+state+'&code=ABC', uri.netloc, 400),
                    ('state='+state+'&code=ABC&code=DEF', uri.netloc, 400),
                    ('state='+state+'&code=ABC', uri.netloc, 200)]:
                conn = http.client.HTTPConnection(uri.netloc, timeout=3)
                try:
                    conn.request('GET', uri.path+'?'+query, headers={'Host': origin})
                    response = conn.getresponse()
                    self.assertEqual(response.status, expected)
                    self.assertEqual(response.getheader('Cache-Control'), 'no-store')
                    self.assertNotIn(b'ABC', response.read())
                finally:
                    conn.close()
            task.thread.join(3)
            self.assertEqual(task.phase, 'complete')
            exchanged = posted['auth_exchange']
            self.assertEqual(exchanged['redirect_uri'], init['redirect_uri'])
            digest = hashlib.sha256(exchanged['code_verifier'].encode()).digest()
            self.assertEqual(base64.urlsafe_b64encode(digest).decode().rstrip('='), init['code_challenge'])
            self.assertEqual(exchanged['code'], 'ABC')
            self.unchanged()
            for private in (state, 'new-grant', 'authorize?', 'code_verifier', 'redirect_uri'):
                self.assertNotIn(private, json.dumps([status, manager.status('deepseek')]))
            with self.assertRaises(ValueError):
                manager.status('deepseek', status['id'], operation='login-open')

    def test_deepseek_rejects_cross_origin_or_invalid_landing(self):
        from bridge.clients.deepseek.login import _page
        for url in ('https://u@platform.deepseek.com/dsh/authorize', ORIGIN+'@elsewhere.invalid/dsh/authorize',
                    ORIGIN+':443/dsh/authorize', ORIGIN+'/dsh/authorized', ORIGIN+'/dsh/authorize#fake',
                    'http://platform.deepseek.com/dsh/authorize', ORIGIN+'/dsh/authorize?\nx'):
            with self.subTest(url=url), self.assertRaises(ValueError):
                _page(url, '/dsh/authorize')

    def test_cancel_races_exchange_and_old_status_cannot_cancel_next_login(self):
        manager = self.controller()
        stop, entered = threading.Event(), threading.Event()
        results = []
        def auth(task):
            task.waiting('https://example.invalid/secret')
            entered.set()
            stop.wait(3)
            return 'late'
        def start():
            return manager.start('deepseek', 'Test', 'deepseek', auth, results.append, threading.Lock())
        first = start()
        self.assertTrue(entered.wait(2))
        self.assertNotIn('secret', str(manager.status('deepseek')))
        self.assertTrue(manager.status('deepseek', first['id'], operation='login-open')['url'].endswith('secret'))
        with self.assertRaises(ValueError):
            start()
        manager.status('deepseek', first['id'], operation='login-cancel')
        with self.assertRaises(ValueError):
            manager.status('deepseek', first['id'], operation='login-open')
        stop.set()
        manager.attempts['deepseek'].thread.join(3)
        self.assertEqual(manager.status('deepseek')['phase'], 'cancelled')
        self.assertFalse(results)
        entered.clear()
        stop.clear()
        second = start()
        self.assertTrue(entered.wait(2))
        with self.assertRaises(ValueError):
            manager.status('deepseek', first['id'], operation='login-cancel')
        with self.assertRaises(ValueError):
            manager.status('claude', second['id'], operation='login-open')
        stop.set()
        manager.attempts['deepseek'].thread.join(3)
        self.assertEqual(results, ['late'])

    def test_expiry_discard_and_exception_redaction(self):
        manager = self.controller()
        saved = []
        def expired(task):
            task.deadline = time.monotonic() - 1
            return 'private-token'
        def error(task):
            raise ValueError('raw-auth-error')
        for authorize in (expired, error):
            manager.start('deepseek', '', 'deepseek', authorize, saved.append, threading.Lock())
            manager.attempts['deepseek'].thread.join(3)
            state = manager.status('deepseek')
            self.assertEqual(state['phase'], 'failed')
            self.assertNotIn('raw-auth-error', str(state))
            self.assertNotIn('private-token', str(state))
            self.assertFalse(saved)

    @unittest.skipUnless(os.name == 'posix', 'The isolated provider uses POSIX pipes')
    def test_google_authenticates_only_with_advertised_browser_method_and_cleans_up(self):
        from bridge.clients.antigravity import login
        from bridge.features.accounts.desktop_login import Attempt, LoginUnavailable
        fixture = self.root/'fake-cli.py'
        fixture.write_text("""import json,os,sys
from pathlib import Path
if '--help' in sys.argv:
    print('--gemini-dir --app-data-dir --disable-telemetry')
    sys.exit()
assert '--login' not in sys.argv and '--disable-telemetry' in sys.argv
assert os.environ['AGY_CLI_FORCE_FILE_TOKEN_STORAGE']=='true'
assert Path.home()==Path.cwd()
def reply(request,result):
    print(json.dumps(dict(jsonrpc='2.0',method='info',params={})))
    print(json.dumps(dict(jsonrpc='2.0',id=request['id'],result=result)),flush=True)
start=json.loads(input())
assert start['method']=='initialize' and start['params']=={'protocolVersion':1,'clientCapabilities':{}}
mode=sys.argv[1]
method='oauth-personal' if mode=='cancel' else mode
reply(start,dict(protocolVersion=1,authMethods=[dict(id=method)]))
line=sys.stdin.readline()
if method!='oauth-personal':
    assert not line
    sys.exit()
request=json.loads(line)
assert request['method']=='authenticate' and request['params']=={'methodId':'oauth-personal'}
target=Path('.gemini/antigravity-cli/antigravity-oauth-token')
target.parent.mkdir(parents=True)
target.write_text(json.dumps({'auth_method':'consumer','token':{'refresh_token':'fake'},'id_token_email':'test@example.invalid'}))
if mode=='cancel':
    Path('waiting').touch()
    assert sys.stdin.read()==''
    sys.exit()
reply(request,{})
assert sys.stdin.read()==''
""")
        for method in ('terminal-login', 'cancel', 'oauth-personal'):
            with self.subTest(method=method), patch.object(login, 'command', return_value=[
                    sys.executable, '-I', '-B', str(fixture), method]):
                attempt = Attempt('antigravity', '', 'antigravity')
                if method == 'terminal-login':
                    with self.assertRaisesRegex(LoginUnavailable, '未找到'):
                        login.authorize(attempt, {}, self.root)
                elif method == 'cancel':
                    saved = []
                    worker = threading.Thread(target=attempt.run, args=(
                        lambda task: login.authorize(task, {}, self.root), saved.append, threading.Lock()))
                    worker.start()
                    try:
                        deadline = time.monotonic() + 5
                        while not list((self.root/'sign-in').glob('google-*/waiting')):
                            self.assertLess(time.monotonic(), deadline)
                            time.sleep(.02)
                    finally:
                        attempt.cancel()
                        worker.join(5)
                    self.assertFalse(worker.is_alive())
                    self.assertEqual(attempt.phase, 'cancelled')
                    self.assertEqual(saved, [])
                else:
                    result = login.authorize(attempt, {}, self.root)
                    self.assertEqual(login.identity(result), 'test@example.invalid')
                    self.assertEqual(attempt.phase, 'checking')
                self.assertFalse(list((self.root/'sign-in').iterdir()))
                self.unchanged()

    def test_google_uses_only_private_grant_until_explicit_switch(self):
        from bridge.clients.antigravity import accounts, login
        with patch('pathlib.Path.home', return_value=self.home), \
                patch.object(accounts, 'NativeCredentials') as system, patch.object(accounts, 'require_stopped') as stop:
            store = accounts.AntigravityAccounts(self.root/'google', self.home, lambda: {'accounts': []})
            token = json.dumps({'auth_method': 'consumer', 'token': {'refresh_token': 'fixture'},
                                'id_token_email': 'test@example.invalid'})
            directory = self.root/'isolated'
            path = directory/'.gemini'/accounts.TOKEN_FILES[1]
            path.parent.mkdir(parents=True)
            path.write_text(token)
            if not hasattr(os, 'getuid'):
                uid = patch.object(os, 'getuid', return_value=path.stat().st_uid, create=True)
                uid.start()
                self.addCleanup(uid.stop)
            with patch.object(os, 'getuid', return_value=path.stat().st_uid + 1):
                with self.assertRaises(ValueError):
                    login._new_identity(directory)
            grant = login._new_identity(directory)
            identifier = store.add_login('test', grant)
            self.assertEqual(identifier, store.add_login('different', grant))
            self.assertEqual(len(store.public()['accounts']), 1)
            self.assertNotIn('fixture', str(store.public()))
            self.assertEqual(store.public()['activeIds'], [])
            self.assertEqual(store.validate_saved(identifier), 'test@example.invalid')
            self.assertFalse((self.home/'.gemini').exists())
            system.assert_not_called()
            stop.assert_not_called()
            other = directory/'.gemini'/accounts.TOKEN_FILES[0]
            other.write_text(token.replace('test@', 'other@'))
            with self.assertRaises(ValueError):
                login._new_identity(directory)
            other.unlink()
            path.unlink()
            path.symlink_to(self.store.path)
            with self.assertRaises(ValueError):
                login._new_identity(directory)
            with self.assertRaises(ValueError):
                store.add_login('test', token.replace('consumer', 'enterprise'))

    def test_claude_waits_for_its_own_window_to_close_and_rechecks_before_save(self):
        from bridge.clients.claude import login
        from bridge.features.accounts.desktop_login import Attempt, LoginUnavailable
        app = {'executable': '/fixture/Claude', 'dataDirectory': str(self.home)}
        attempt = Attempt('claude', '', 'claude')
        stopped = {'running': False}
        running = {'running': True, 'mainPids': [101]}
        with patch.object(login.sys, 'platform', 'darwin'), \
                patch('bridge.platforms.macos.discovery.candidate', return_value=app), \
                patch.object(login, 'launch_profile', return_value={'launched': True, 'running': True}) as launch, \
                patch.object(login, 'require_owned') as owned, patch.object(attempt, 'wait'), \
                patch.object(login, 'inspect_client', side_effect=[running, stopped, stopped, running, stopped]), \
                attempt.resources:
            grant = login.authorize(attempt, app, self.root)
            selected = launch.call_args.args[0]
            owned.assert_called_once_with(selected, running)
            profile = selected['nativeProfile']
            self.assertTrue(profile.home.is_relative_to(self.root/'sign-in'))
            self.assertNotEqual(profile.home, self.home)
            with self.assertRaises(LoginUnavailable):
                grant()
        self.assertFalse(profile.home.exists())
        self.unchanged()

    def test_claude_saves_only_closed_new_desktop_profile(self):
        from bridge.clients.claude.accounts import ClaudeAccounts
        from bridge.clients.profiles import resolve_profile
        from contextlib import closing
        store = ClaudeAccounts(self.root/'claude', self.home)
        profile = resolve_profile('claude', self.root/'new')
        profile.home.mkdir()
        (profile.home/'local-sessions').mkdir()
        (profile.home/'local-sessions/history').write_text('not-an-account')
        with closing(sqlite3.connect(profile.home/'Cookies')) as db, db:
            db.execute('CREATE TABLE cookies (host_key TEXT,name TEXT,value TEXT,encrypted_value BLOB,expires_utc INTEGER)')
            db.executemany('INSERT INTO cookies VALUES (?,?,?,?,?)',
                           [('.claude.ai', k, 'test-'+k, b'', 0) for k in ('sessionKey', 'lastActiveOrg')])
        with patch.object(store, '_current', side_effect=AssertionError('active profile read')):
            added = store.add_login('Second', profile)
            self.assertEqual(added, store.add_login('Renamed', profile))
            self.assertFalse((store.directory/'profiles'/added/'local-sessions').exists())
            store.validate_saved(added)
        self.assertEqual(store.public()['accounts'][0]['name'], 'Second')
        self.assertIsNone(store.public()['activeId'])
        self.assertFalse((self.home/'Cookies').exists())
        with self.assertRaises(ValueError):
            store.add_login('Original', resolve_profile('claude', self.home))
        self.unchanged()
