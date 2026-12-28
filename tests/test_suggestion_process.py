"""Check native CLI request construction without credentials or a live model."""
import hashlib
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

from bridge.clients import suggestion_process as runner
from bridge.clients.antigravity import suggestions as google
from bridge.clients.claude import suggestions as claude


class ProcessTests(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory(dir='.tmp')
        self.addCleanup(self.folder.cleanup)
        self.binary = Path(self.folder.name).resolve()/'launcher'
        self.binary.touch()
        self.home = self.binary.parent
        self.adapter = Mock(home=Path.home())
        self.adapter.cli.profile_resolver.return_value = {'binary': self.binary, 'directory': self.home}
        self.adapter.account_scope.return_value = hashlib.sha256(b'fixture').hexdigest()
        self.account = json.dumps({'auth_method': 'consumer', 'token': {'refresh_token': 'fake'},
                                   'id_token_email': 'fixture'})

    def test_google_uses_stdin_embedded_server_and_a_private_agent_without_tools(self):
        def run(args, **kwargs):
            self.assertIn('--no-server', args)
            self.assertIn('--disable-slash-commands', args)
            self.assertNotIn('private', str(args))
            self.assertNotIn('--continue', args)
            self.assertNotIn('--resume', args)
            self.assertNotIn('--effort', args)
            self.assertNotIn('--model', args)
            self.assertEqual(json.loads(kwargs['input']), {'event': 'user', 'message': {'content': 'prompt\nprivate'}})
            env = kwargs['env']
            self.assertNotIn('GEMINI_API_KEY', env)
            home = Path(env['HOME'])
            self.assertNotEqual(home, Path.home())
            self.assertEqual(kwargs['cwd'], home/'work')
            self.assertIn('tools: []', (home/'.gemini/config/agents/bridge-draft/agent.md').read_text())
            self.assertIn('command(*)', json.loads(args[args.index('--settings')+1])['permissions']['deny'])
            return subprocess.CompletedProcess(args, 0, b'{"event":"result","result":{"status":"SUCCESS","response":"ok"}}')

        check = Mock()
        with patch.dict(os.environ, GEMINI_API_KEY='never'), patch.object(google, 'executables', return_value=[self.binary]), \
                patch.object(google, 'NativeCredentials') as vault, patch.object(runner, '_select',
                return_value=(self.binary, runner._stamp(self.binary))), patch.object(subprocess, 'run', side_effect=run) as proc:
            vault.return_value.read.return_value = self.account
            self.assertEqual(google.sample(self.adapter, {'surfaceDirKey': 'ide'}, '', '', 'prompt', 'private', check), 'ok')
            check.assert_called_once()
            self.adapter.account_scope.return_value = 'other'
            with self.assertRaisesRegex(ValueError, '已变化'):
                google.sample(self.adapter, {'surfaceDirKey': 'ide'}, '', '', 'prompt', 'private', check)
            proc.assert_called_once()
            self.assertFalse(Path(proc.call_args.kwargs['env']['HOME']).exists())

    def test_claude_rejects_unverified_account_and_separates_the_prompt_from_the_command(self):
        with patch.object(runner, '_select', return_value=(self.binary, runner._stamp(self.binary))), \
                patch.object(claude, 'local_owner', return_value='a') as owner, patch.object(subprocess, 'run') as proc:
            proc.return_value = subprocess.CompletedProcess([], 0, b'{"type":"result","subtype":"success","is_error":false,"result":"ok"}')
            self.assertEqual(claude.sample(self.adapter, 'model', 'high', 'prompt', 'private', Mock()), 'ok')
            args = proc.call_args.args[0]
            self.assertEqual(args[args.index('--tools')+1], '')
            for flag in ('--safe-mode', '--restricted', '--no-session-persistence', '--strict-mcp-config', '--disable-slash-commands'):
                self.assertIn(flag, args)
            self.assertNotIn('private', str(args))
            self.assertNotIn('--resume', args)
            self.assertEqual(proc.call_args.kwargs['input'], b'prompt\nprivate')
            owner.side_effect = ['a', 'b']
            with self.assertRaisesRegex(ValueError, '已变化'):
                claude.sample(self.adapter, 'model', 'high', 'prompt', 'private', Mock())
            proc.assert_called_once()

    def test_native_profile_does_not_silently_switch_from_a_project_api_or_provider(self):
        profile = {'directory': self.home, 'binary': self.binary}
        (self.home/'.claude.json').write_text('{"oauthAccount":{"accountUuid":"fixture"}}')
        with patch.dict(os.environ, {'HOME': str(self.home), 'USERPROFILE': str(self.home)}, clear=True):
            self.assertTrue(claude.local_owner(profile))
            with patch.dict(os.environ, CLAUDE_CODE_USE_VERTEX='1'):
                self.assertFalse(claude.local_owner(profile))
            project = self.home/'project'
            (project/'.claude').mkdir(parents=True)
            for value in ({'env': {'ANTHROPIC_BASE_URL': 'https://invalid'}}, {'apiKeyHelper': 'ignored'}):
                (project/'.claude/settings.json').write_text(json.dumps(value))
                self.assertFalse(claude.local_owner(profile, project))
        with patch.object(runner.sys, 'platform', 'linux'):
            self.assertFalse(runner.local_install(self.binary))

    def test_old_binary_is_skipped_before_input_and_a_timeout_never_retries(self):
        old = self.home/'old'
        old.touch()
        with patch.object(runner, '_capabilities', side_effect=[set(), {'--no-server'}]), patch.object(
                subprocess, 'run', side_effect=subprocess.TimeoutExpired(['test'], 1)) as proc:
            with self.assertRaisesRegex(ValueError, '未能独立生成'):
                runner.complete([old, self.binary], Mock(), ['--no-server'], 'text', Mock(), Mock())
            proc.assert_called_once()
            self.assertEqual(proc.call_args.args[0][0], str(self.binary))
