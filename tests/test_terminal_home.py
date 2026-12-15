import os
import io
import json
import sqlite3
import tempfile
import time
import unittest
import uuid
from contextlib import redirect_stdout
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

from bridge.app.service import Bridge
from bridge.clients.codex.remote import RemoteStore
from bridge.clients.manager import DesktopSessions
from bridge.clients.errors import BridgeUnavailable
from bridge.features.terminals.manager import TerminalManager, TerminalProjectUnavailable, directory_root


class TerminalHomeTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1]/'.tmp')
        self.addCleanup(self.temp.cleanup)
        self.home = Path(self.temp.name).resolve()
        self.project = self.home/'removed-project'
        self.row = {'cwd': str(self.project), 'provider': 'original', 'owner': 'native-owner'}
        self.bridge = SimpleNamespace(local=True, host='local', store=Mock(), terminals=TerminalManager())
        self.bridge.store.get.return_value = self.row
        self.addCleanup(self.bridge.terminals.close)
        self.thread, self.identifier = str(uuid.uuid4()), str(uuid.uuid4())

    def call(self, action, **params):
        return Bridge.terminal(self.bridge, self.thread, 'phone', action, {'id': self.identifier, **params})

    def test_missing_project_is_explicit_and_does_not_start_a_terminal(self):
        with self.assertRaisesRegex(TerminalProjectUnavailable, '项目目录不可用'):
            self.call('info')
        self.assertEqual(self.bridge.terminals.sessions, {})

    def test_permission_errors_and_unavailable_home_do_not_offer_project_fallback(self):
        self.project.mkdir()
        with patch('bridge.platforms.posix.terminal.os.access', return_value=False):
            with self.assertRaises(PermissionError): self.call('info')
        with patch('bridge.platforms.posix.terminal.Path.stat', side_effect=PermissionError('denied')):
            with self.assertRaisesRegex(PermissionError, 'denied'): self.call('info')
        with patch('bridge.platforms.posix.terminal.terminal_directory', side_effect=ValueError('home unavailable')):
            with self.assertRaises(ValueError) as caught: self.call('info', directory='home')
        self.assertNotIsInstance(caught.exception, TerminalProjectUnavailable)

    def test_directory_is_only_accepted_for_info_and_open(self):
        for action in ('start', 'poll', 'input', 'close'):
            with self.subTest(action=action), self.assertRaisesRegex(ValueError, '目录范围'):
                self.call(action, directory='home')
        for value in ('/arbitrary', None, True):
            with self.subTest(value=value), self.assertRaisesRegex(ValueError, '目录范围'):
                self.call('info', directory=value)

    @unittest.skipIf(os.name == 'nt', 'POSIX remote source execution')
    def test_directory_probe_source_executes_without_installed_bridge_package(self):
        def reader(source):
            output = io.StringIO()
            with redirect_stdout(output):
                exec(source, {'__name__': 'standalone_terminal_probe'})
            return json.loads(output.getvalue())
        self.assertEqual(directory_root(str(self.home), reader=reader), str(self.home))
        with self.assertRaises(TerminalProjectUnavailable):
            directory_root(str(self.project), reader=reader)
        with patch('pwd.getpwuid', return_value=SimpleNamespace(pw_dir=str(self.home))):
            self.assertEqual(directory_root(str(self.project), 'home', reader=reader), str(self.home))

    @unittest.skipIf(os.name == 'nt', 'Local POSIX PTY')
    def test_explicit_home_pty_and_existing_project_pty_keep_independent_roots(self):
        shell = self.home/'fixture-shell'
        shell.write_text('#!/bin/sh\nexec /bin/sh -i\n'); shell.chmod(0o700)
        self.project.mkdir()
        with patch('bridge.platforms.posix.terminal.default_shell', return_value=str(shell)), \
             patch('pwd.getpwuid', return_value=SimpleNamespace(pw_dir=str(self.home))), \
             patch.dict(os.environ, {'HOME': str(self.home), 'HISTFILE': str(self.home/'history')}):
            first = self.call('open', cols=80, rows=24)
            old = self.bridge.terminals.session('phone', self.thread, self.identifier)
            old_pid = old.process.pid
            old.write(str(uuid.uuid4()), "printf '__OLD_%s__\\n' ready\r")
            deadline = time.monotonic() + 5
            while '__OLD_ready__' not in old.read()['output'] and time.monotonic() < deadline:
                time.sleep(.02)
            self.assertIn('__OLD_ready__', old.read()['output'])
            self.project.rmdir()
            self.assertEqual(self.call('open', directory='home', cols=80, rows=24)['cwd'], first['cwd'])
            self.assertEqual(old.process.pid, old_pid)
            self.assertFalse(old.done.is_set())
            home_id = str(uuid.uuid4())
            result = Bridge.terminal(self.bridge, self.thread, 'phone', 'open',
                {'id': home_id, 'directory': 'home', 'cols': 80, 'rows': 24})
        self.assertEqual(result['cwd'], str(self.home))
        home = self.bridge.terminals.session('phone', self.thread, home_id)
        home.write(str(uuid.uuid4()), "printf '__CWD_%s__\\n' \"$(pwd)\"\r")
        deadline = time.monotonic() + 5
        marker = '__CWD_' + str(self.home) + '__'
        while marker not in home.read()['output'] and time.monotonic() < deadline:
            time.sleep(.02)
        self.assertIn(marker, home.read()['output'])
        self.assertFalse(old.done.is_set())
        self.assertNotEqual(old.process.pid, home.process.pid)
        self.assertEqual(self.row['cwd'], str(self.project))

    @unittest.skipIf(os.name == 'nt', 'POSIX account database')
    def test_explicit_home_uses_current_user_home_not_codex_or_environment_home(self):
        with patch('pwd.getpwuid', return_value=SimpleNamespace(pw_dir=str(self.home), pw_shell="/bin/sh")), \
             patch.dict(os.environ, {'HOME': '/wrong-user', 'CODEX_HOME': '/separate-account'}):
            result = self.call('info', directory='home')
        self.assertEqual(result['cwd'], str(self.home))
        self.assertEqual(result['directory'], 'home')
        self.assertEqual(result['host'], 'local')
        self.assertEqual(self.row, {'cwd': str(self.project), 'provider': 'original', 'owner': 'native-owner'})
        self.assertEqual(self.bridge.terminals.sessions, {})

    def test_ssh_home_is_resolved_on_the_original_host_and_never_locally(self):
        store = RemoteStore('original-host'); store.get = Mock(return_value=self.row)
        self.bridge.store, self.bridge.local, self.bridge.host = store, False, 'ssh:original-host'
        with patch('bridge.app.service.ssh_read', return_value={'cwd': '/home/original-user'}) as reader:
            result = self.call('info', directory='home')
        self.assertEqual(result['cwd'], '/home/original-user')
        self.assertEqual(result['host'], 'ssh:original-host')
        self.assertEqual(reader.call_args.args[0], 'original-host')
        self.assertIn('terminal_directory', reader.call_args.args[1])
        self.assertIn('s.get(' + repr(self.thread) + ')', reader.call_args.args[1])
        store.get.assert_not_called()
        reader.assert_called_once()

    @unittest.skipIf(os.name == 'nt', 'POSIX remote source execution')
    def test_ssh_binds_directory_and_validates_it_in_one_standalone_probe(self):
        self.project.mkdir()
        db = sqlite3.connect(self.home/'state_5.sqlite')
        self.addCleanup(db.close)
        with db:
            db.execute('CREATE TABLE threads(id TEXT,cwd TEXT,source TEXT,archived INTEGER,updated_at INTEGER)')
            db.execute("INSERT INTO threads VALUES (?,?,'cli',0,1)", (self.thread, str(self.project)))
        self.bridge.store, self.bridge.local, self.bridge.host = RemoteStore('fixture'), False, 'ssh:fixture'
        def probe(alias, source):
            self.assertEqual(alias, 'fixture')
            output = io.StringIO()
            with redirect_stdout(output), patch.dict(os.environ, {'CODEX_HOME': str(self.home)}):
                exec(source, {'__name__': 'standalone_terminal_probe'})
            return json.loads(output.getvalue())
        with patch('bridge.app.service.ssh_read', side_effect=probe) as reader:
            self.assertEqual(self.call('info')['cwd'], str(self.project))
            reader.assert_called_once()

    def test_ssh_failure_does_not_fall_back_to_gateway_home(self):
        store = RemoteStore('original-host'); store.get = Mock(return_value=self.row)
        self.bridge.store, self.bridge.local = store, False
        with patch('bridge.app.service.ssh_read', side_effect=OSError('target unavailable')), \
             patch('bridge.platforms.posix.terminal.RemoteTerminalSession', side_effect=AssertionError('unexpected SSH spawn')):
            with self.assertRaisesRegex(OSError, 'target unavailable'):
                self.call('open', directory='home', cols=80, rows=24)
        self.assertEqual(self.bridge.terminals.sessions, {})

    def test_remote_permission_or_invalid_response_never_offers_project_fallback(self):
        for result,error in [({'error':'remote denied','permission':True},PermissionError),
                             ({'cwd':'C:\\gateway-home'},ValueError),
                             ({'cwd':None},ValueError)]:
            with self.subTest(result=result), self.assertRaises(error) as caught:
                directory_root(str(self.project), 'home', reader=lambda source: result)
            self.assertNotIsInstance(caught.exception, TerminalProjectUnavailable)


class DesktopTerminalHomeTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1]/'.tmp')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()
        self.manager = DesktopSessions(self.root/'gateway')
        self.addCleanup(self.manager.close)
        self.manager.config['enabled'] = dict.fromkeys(('deepseek','claude','zcode','antigravity'), True)
        self.row = {'id':'original-session','cwd':str(self.root/'removed'),'host':'local','provider':'original','owner':'native-owner'}
        self.manager.call = Mock(return_value={'sessions':[self.row]})

    def test_terminal_only_relaxes_project_existence_for_each_local_provider(self):
        for provider in ('deepseek','claude','zcode','antigravity'):
            with self.subTest(provider=provider):
                bridge = self.manager.workspace_bridge(provider, self.row['id'], terminal=True)
                with self.assertRaises(TerminalProjectUnavailable):
                    bridge.terminal(None, 'phone', 'info', {})
                with patch('bridge.platforms.posix.terminal.terminal_directory', return_value=str(self.root)):
                    info = bridge.terminal(None, 'phone', 'info', {'directory':'home'})
                self.assertEqual(info['cwd'], str(self.root))
                self.assertEqual(bridge.root, self.row['cwd'])
                with self.assertRaises((ValueError, OSError, BridgeUnavailable)):
                    self.manager.workspace_bridge(provider, self.row['id'])
                with self.assertRaises((ValueError, OSError)):
                    bridge.workspace(None, 'git-status', {})
        self.assertEqual(self.row['owner'], 'native-owner')
        self.assertEqual(self.row['provider'], 'original')

    def test_existing_terminal_poll_survives_project_removal_and_keeps_binding_gate(self):
        project = Path(self.row['cwd']); project.mkdir()
        bridge = self.manager.workspace_bridge('deepseek', self.row['id'], terminal=True)
        identifier = str(uuid.uuid4());session = Mock()
        session.read.return_value = {'cwd':str(project),'shell':'fixture-shell','running':True,'output':'kept','cursor':4}
        self.manager.terminals.sessions[('phone',bridge.identifier,identifier)] = session
        project.rmdir()
        recovered = self.manager.workspace_bridge('deepseek', self.row['id'], terminal=True)
        result = recovered.terminal(None,'phone','poll',{'id':identifier})
        self.assertEqual((result['cwd'],result['shell'],result['host'],result['mode']),
                         (str(project),'fixture-shell','local','pty'))
        session.stop.assert_not_called()
        self.manager.binding_epochs['deepseek'] += 1
        with self.assertRaises(BridgeUnavailable): recovered.terminal(None,'phone','poll',{'id':identifier})
        session.stop.assert_not_called()

    def test_unknown_remote_and_cowork_never_fall_back_to_gateway_user(self):
        for provider,host,backend in [('deepseek','ssh:foreign',None),('claude','local','cowork')]:
            self.row.update(host=host,backend=backend)
            with self.subTest(provider=provider), self.assertRaisesRegex(ValueError,'不支持手机终端'):
                self.manager.workspace_bridge(provider,self.row['id'],terminal=True)
        self.row.update(host='wsl-claude:original',backend='cli')
        self.manager.workspace_roots.clear()
        bridge = self.manager.workspace_bridge('claude',self.row['id'],terminal=True)
        with self.assertRaisesRegex(ValueError,'WSL Claude Code 暂不提供手机终端'):
            bridge.terminal(None,'phone','info',{'directory':'home'})


if __name__ == '__main__':
    unittest.main()
