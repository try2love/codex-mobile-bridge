"""Durable opt-out and compare/restore of Bridge-owned launch environment."""
from contextlib import nullcontext
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from bridge.clients.codex import desktop_runtime as runtime
from bridge.platforms.macos import codex_launch as macos
from bridge.platforms.windows import codex_launch as windows

ROOT=Path(__file__).resolve().parents[1]


@unittest.skipIf(os.name=='nt','POSIX private-record fixtures; registry contract is mocked')
class TakeoverReleaseTests(unittest.TestCase):
    def setUp(self):
        temporary=tempfile.TemporaryDirectory(dir=ROOT/'.tmp');self.addCleanup(temporary.cleanup)
        self.home=Path(temporary.name).resolve();self.root=self.home/'bridge-desktop-runtime'
        self.root.mkdir(mode=0o700)
        self.launcher=str(self.root/'gui/generation/codex-launcher')
        self.platform=patch.object(runtime.sys,'platform','darwin');self.platform.start();self.addCleanup(self.platform.stop)
        self.state={'version':1,'home':str(self.home),'enabled':True,'installedEnvironment':self.launcher,
                    'originalEnvironment':'/original/native-codex'}
        runtime._write(self.root/'takeover.json',json.dumps(self.state))
        runtime._write(self.root/'ordinary-launch.json',json.dumps({'version':1,'home':str(self.home)}))

    def test_release_restores_original_and_preserves_live_writer_without_reinstall(self):
        environment=[self.launcher]
        active=b'{"live":"writer"}'
        (self.root/'active.json').write_bytes(active)
        quit_receipt=b'{"version":1,"phase":"submitted","target":{"fixture":"pending"}}'
        (self.root/'normal-quit.json').write_bytes(quit_receipt)
        with patch.object(macos,'get_environment',side_effect=lambda:environment[0]), \
             patch.object(macos,'set_environment',side_effect=lambda value:environment.__setitem__(0,value)) as write, \
             patch.object(macos,'remove_login_environment',return_value=True):
            result=runtime.release_takeover(self.home)
            self.assertTrue(result['environmentRestored']);self.assertTrue(result['loginRemoved'])
            self.assertEqual(environment[0],'/original/native-codex')
            self.assertEqual((self.root/'active.json').read_bytes(),active)
            self.assertEqual((self.root/'normal-quit.json').read_bytes(),quit_receipt)
            self.assertTrue(runtime.takeover_disabled(self.home))
            self.assertFalse(runtime._read(self.root/'ordinary-launch.json')['enabled'])
            self.assertEqual(runtime.launch_environment(self.home,'application'),{})
            self.assertFalse(runtime.enable_ordinary_launch(self.home,'application'))
            self.assertIsNone(runtime.connect(self.home,'native'))
            self.assertIsNone(runtime.hosted_endpoint(self.home))
            write.assert_called_once_with('/original/native-codex')

    def test_other_tools_environment_is_preserved_even_after_recorded_install(self):
        with patch.object(macos,'get_environment',return_value='/another/tool'), \
             patch.object(macos,'set_environment') as write, \
             patch.object(macos,'remove_login_environment',return_value=False):
            result=runtime.release_takeover(self.home)
        self.assertTrue(result['environmentPreserved']);self.assertFalse(result['environmentRestored'])
        write.assert_not_called();self.assertTrue(runtime.takeover_disabled(self.home))

    def test_environment_change_between_inspection_and_restore_is_not_overwritten(self):
        with patch.object(macos,'get_environment',side_effect=[self.launcher,'/raced/tool']), \
             patch.object(macos,'set_environment') as write, \
             patch.object(macos,'remove_login_environment',return_value=False):
            result=runtime.release_takeover(self.home)
        self.assertFalse(result['environmentRestored']);write.assert_not_called()

    def test_login_removal_checks_ownership_and_preserves_external_replacement(self):
        launcher=Path(self.launcher)
        launch_agents=self.home/'Library/LaunchAgents'
        launch_agents.mkdir(parents=True, exist_ok=True)
        launch_agents.chmod(0o700)
        with patch.object(macos.Path,'home',return_value=self.home), \
             patch.object(macos,'_login_service',return_value=None), \
             patch.object(macos,'_sync_login_environment'):
            macos.install_login_environment(launcher)
            self.assertTrue(macos.remove_login_environment(self.root))
            macos.install_login_environment(launcher)
            with self.assertRaisesRegex(ValueError,'已保留'):
                macos.remove_login_environment(self.home/'other-runtime')
            self.assertTrue((self.home/'Library/LaunchAgents'/(macos.LABEL+'.plist')).is_file())

    def test_explicit_configuration_reenables_after_release(self):
        runtime._write(self.root/'takeover.json',json.dumps({**self.state,'enabled':False}))
        with patch.object(runtime,'_configure') as configure, \
             patch.object(runtime,'exclusive_lock',return_value=nullcontext()):
            runtime.configure(self.home,'app','cli')
        configure.assert_called_once_with(self.home,'app','cli')
        self.assertFalse(runtime.takeover_disabled(self.home))
        self.assertNotIn('originalEnvironment',runtime.takeover_state(self.home))

    def test_release_winning_registration_lock_cannot_be_undone_by_pending_prepare(self):
        application=str(self.home/'app.exe')
        with patch.object(runtime.sys,'platform','win32'), \
             patch.object(runtime,'settings',return_value={'application':application}), \
             patch.object(runtime,'takeover_disabled',side_effect=[False,True]), \
             patch.object(runtime,'exclusive_lock',return_value=nullcontext()), \
             patch.object(windows,'install') as install,patch.object(windows,'set_environment') as environment:
            self.assertFalse(runtime.enable_ordinary_launch(self.home,application))
        install.assert_not_called();environment.assert_not_called()

    def test_registry_restore_keeps_exact_original_type_and_unexpanded_value(self):
        original={'value':r'%USERPROFILE%\native\codex.exe','kind':2}
        with patch.object(windows,'capture_environment',return_value={'value':'dispatcher.exe','kind':1}), \
             patch.object(windows,'set_environment') as write:
            self.assertTrue(windows.restore_environment('dispatcher.exe',original))
        write.assert_called_once_with(original['value'],kind=2)
        with patch.object(windows,'capture_environment',return_value={'value':'other.exe','kind':1}), \
             patch.object(windows,'set_environment') as write:
            self.assertFalse(windows.restore_environment('dispatcher.exe',original))
        write.assert_not_called()


if __name__=='__main__':unittest.main()
