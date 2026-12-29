"""Ordinary Windows launch contracts; native Explorer acceptance is separate."""
import hashlib
import json
import os
from pathlib import Path
import tempfile
from contextlib import nullcontext
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

from bridge.clients.codex import desktop_runtime as runtime
from bridge.clients.codex import desktop_runtime_windows as windows
from bridge.platforms.windows import codex_launch

ROOT = Path(__file__).resolve().parents[1]


class WindowsOrdinaryLaunchTests(unittest.TestCase):
    def test_windows_metadata_rejects_legacy_history_reads_before_dispatch(self):
        client = windows.MetadataClient(self.home, {'generation': 'active'})
        client.service = Mock()
        client.service._exchange.return_value = {'result': {'done': True}}
        with patch.object(windows, '_verify'):
            for params in ({}, {'includeTurns': True}, {'includeTurns': 0}):
                with self.assertRaises(windows.AppServerRequestNotSent):
                    client.request('thread/read', params)
            client.service._exchange.assert_not_called()
            params = {'threadId': 'selected', 'includeTurns': False}
            self.assertEqual(client.request('thread/read', params), {'done': True})
            client.service._exchange.assert_called_once_with(
                {'command': 'call', 'generation': 'active', 'method': 'thread/read', 'params': params}, timeout=90)
            client.service._exchange.side_effect = EOFError()
            with self.assertRaises(windows.AppServerUnknownResult):
                client.request('thread/read', params)
            self.assertEqual(client.service._exchange.call_count, 2)

    def setUp(self):
        temporary = tempfile.TemporaryDirectory(dir=ROOT/'.tmp')
        self.addCleanup(temporary.cleanup)
        self.home = Path(temporary.name).resolve()
        self.root = self.home/'bridge-desktop-runtime/records'
        self.root.mkdir(parents=True)
        self.application = self.home/'App/ChatGPT.exe'
        self.application.parent.mkdir()
        self.application.write_bytes(b'app')
        self.cli = self.application.parent/'resources/codex.exe'
        self.cli.parent.mkdir();self.cli.write_bytes(b'native')
        raw = b'immutable helper'
        self.helper = self.root/'gui'/hashlib.sha256(raw).hexdigest()/'codex-launcher.exe'
        self.helper.parent.mkdir(parents=True);self.helper.write_bytes(raw)
        self.config = {'version':1, 'home':str(self.home), 'application':os.path.normcase(str(self.application)),
                       'cli':str(self.cli), 'launcher':str(Path(windows.sys.executable).resolve()),
                       'sandboxFamily':'OpenAI.Codex_fixture'}
        self.record = {**self.config, 'dispatcher':str(self.helper), 'cliRelative':'resources/codex.exe',
                       'applicationUserModelId':'OpenAI.Codex_fixture!App'}
        self.dispatcher = {'pid':4, 'parent':2, 'image':str(self.helper), 'created':4}
        self.parent = {'pid':2, 'parent':1, 'image':os.path.normcase(str(self.application)), 'created':2}

    def test_failed_reservation_requires_proof_that_the_whole_launch_chain_has_gone(self):
        from bridge.platforms.windows import codex_daemon_env
        def proc(pid):
            return {'pid':pid,'parent':pid-1,'created':100+pid,'session':2,'image':str(self.application)}
        record = {'version':runtime.VERSION,'home':str(self.home),'ready':False,'runtime':None,
                  'app':proc(10),'host':proc(11),'dispatcher':proc(12),'adapter':proc(13),'cli':str(self.cli)}
        with patch.object(runtime, 'sys', SimpleNamespace(platform='win32')), \
                patch.object(codex_daemon_env, 'recorded_process_absent', return_value=True) as absent, \
                patch('bridge.platforms.windows.force_exit._Native') as native:
            parents = native.return_value.process_parents
            parents.return_value = {41:13}
            with self.assertRaisesRegex(ValueError,'待核对'):
                runtime.require_inactive(record)
            parents.return_value = {41:40}
            absent.side_effect = lambda pid,_: pid != 11
            with self.assertRaisesRegex(ValueError,'待核对'):
                runtime.require_inactive(record)
            absent.side_effect = None
            for bad in ({'ready':True}, {'adapter':None}, {'app':proc(15)}, {'dispatcher':{'pid':12}}):
                with self.subTest(bad=bad), self.assertRaisesRegex(ValueError,'待核对'):
                    runtime.require_inactive({**record,**bad})
            runtime.require_inactive(record)

    def test_install_keeps_third_party_override_and_never_writes_configuration(self):
        with patch.object(codex_launch.local_service, 'directory', side_effect=lambda path,**kw:Path(path)), \
             patch.object(codex_launch, 'get_environment', return_value='/other/tool.exe'), \
             patch.object(codex_launch.local_service, 'write_record') as write, \
             patch.object(codex_launch, 'set_environment') as environment:
            with self.assertRaisesRegex(ValueError, '保留原配置'):
                codex_launch.install(self.root, self.config, self.helper, ['gateway.exe'])
            write.assert_not_called();environment.assert_not_called()

    def test_store_handoff_only_releases_our_hook_for_the_current_generation(self):
        state = {'enabled':True,'home':str(self.home),'installedEnvironment':str(self.helper),'originalEnvironment':None}
        row = {**self.record, 'enabled':True}
        app = self.record['applicationUserModelId']
        active = {'generation':'old','ready':True,'app':{'image':self.config['application']}}
        (self.root/'active.json').touch()
        def read(p):
            return active if p.name=='active.json' else row
        with patch.object(runtime,'sys',SimpleNamespace(platform='win32')), \
                patch.object(runtime,'exclusive_lock',return_value=nullcontext()), \
                patch.object(runtime,'takeover_state',return_value=state), \
                patch.object(runtime,'_read',side_effect=read), \
                patch.object(runtime,'_write') as write, \
                patch.object(codex_launch,'restore_environment',return_value=True) as restore:
            self.assertFalse(runtime.prepare_store_update(self.home,'other!App'))
            state['enabled'] = False
            self.assertFalse(runtime.prepare_store_update(self.home,app))
            state['enabled'] = True
            row['dispatcher'] = '/other/tool.exe'
            self.assertFalse(runtime.prepare_store_update(self.home,app))
            restore.assert_not_called()
            row['dispatcher'] = str(self.helper)
            self.assertTrue(runtime.prepare_store_update(self.home,app))
            restore.assert_called_once_with(str(self.helper),None)
            receipt = json.loads(write.call_args.args[1])
            self.assertTrue(receipt['enabled'])
            self.assertTrue(runtime.waiting_for_store_update(self.home,receipt))
            active['generation'] = 'new'
            self.assertFalse(runtime.waiting_for_store_update(self.home,receipt))

    def test_same_store_generation_recovers_when_official_cli_is_ready_without_a_restart(self):
        entry = self.record['applicationUserModelId']
        state = {'enabled':True,'home':str(self.home),'installedEnvironment':str(self.helper),
                 'originalEnvironment':None,'storeUpdateGeneration':'old'}
        (self.root/'active.json').touch()
        def read(path):
            return {'generation':'old'} if path.name=='active.json' else self.record
        with patch.object(runtime,'sys',SimpleNamespace(platform='win32')), \
                patch.object(runtime,'_read',side_effect=read), \
                patch.object(codex_launch,'application_user_model_id',return_value=entry) as registered, \
                patch.object(codex_launch,'registered_cli',return_value=str(self.cli)) as available:
            self.assertFalse(runtime.waiting_for_store_update(self.home,state))
            registered.return_value = ''
            self.assertTrue(runtime.waiting_for_store_update(self.home,state))
            registered.return_value = 'other!App'
            self.assertTrue(runtime.waiting_for_store_update(self.home,state))
            registered.return_value = entry
            available.side_effect = PermissionError()
            self.assertTrue(runtime.waiting_for_store_update(self.home,state))

    def test_missing_protected_runtime_releases_only_same_store_hook_before_reading_stdin(self):
        path = self.invoke()
        with patch.object(codex_launch,'registered_cli',side_effect=PermissionError('denied')), \
                patch.object(codex_launch,'application_user_model_id',return_value=self.record['applicationUserModelId']), \
                patch.object(runtime,'prepare_store_update') as pause, patch.object(windows,'run') as share:
            with self.assertRaises(PermissionError):
                windows.ordinary_run(path,['app-server'])
            pause.assert_called_once_with(self.home,self.record['applicationUserModelId'])
            share.assert_not_called()

    def test_store_update_with_an_extra_activation_still_yields_for_native_download(self):
        from bridge.platforms.windows import discovery_ext
        folder = self.home/'Updated'
        gui = folder/'app/ChatGPT.exe'
        gui.parent.mkdir(parents=True)
        gui.touch()
        resources = gui.parent/'resources'
        resources.mkdir()
        (resources/'app.asar').touch()
        (resources/'codex.exe').touch()
        (folder/'AppxManifest.xml').write_text(
            '<Package xmlns:p="urn:activation"><Applications>'
            '<Application Id="Tool" Executable="app/ChatGPT.exe" p:Parameters="--another-mode">'
            '<VisualElements/></Application>'
            '<Application Id="App" Executable="app/ChatGPT.exe"><VisualElements/></Application>'
            '</Applications></Package>')
        inventory = {'packages': [{'Name':'OpenAI.Codex', 'InstallLocation':str(folder),
                                   'PackageFamilyName':self.config['sandboxFamily']}]}
        self.parent['image'] = os.path.normcase(str(gui))
        path = self.invoke()
        with patch.object(discovery_ext, 'windows_installations', return_value=inventory), \
                patch('bridge.platforms.windows.discovery.installed_runtime', return_value=None), \
                patch.object(runtime, 'prepare_store_update') as release, \
                patch.object(windows, 'run') as share, patch.object(windows, '_write') as write:
            with self.assertRaises(PermissionError):
                windows.ordinary_run(path, ['app-server'])
            release.assert_called_once_with(self.home, self.record['applicationUserModelId'])
            share.assert_not_called()
            write.assert_not_called()

    def test_store_transition_only_yields_for_verified_package_without_matching_runtime(self):
        entry = self.record['applicationUserModelId']
        other = self.home/'updated'/'ChatGPT.exe'
        new_cli = other.parent/'resources/codex.exe'
        other.parent.mkdir()
        other.write_bytes(b'updated App')
        new_cli.parent.mkdir()
        new_cli.write_bytes(b'new runtime')
        row = {'applicationUserModelId':entry,'executable':str(other),'dataDirectory':str(self.home),'runtime':''}
        with patch.object(runtime,'sys',SimpleNamespace(platform='win32')), \
                patch.object(runtime,'prepare_store_update') as release, \
                patch.object(runtime,'takeover_state',return_value={'enabled':True}), \
                patch.object(codex_launch,'application_user_model_id',return_value=entry) as registered, \
                patch('bridge.platforms.windows.discovery.installed_runtime',return_value=new_cli) as usable:
            runtime.reconcile_store_runtime(self.home,row)
            release.assert_not_called()
            registered.assert_not_called()
            usable.return_value = None
            cancelled = iter([False, False, True])
            runtime.reconcile_store_runtime(self.home,row,cancelled=lambda:next(cancelled))
            for changed in ({'dataDirectory':str(self.home/'other')}, {'applicationUserModelId':'other!App'},
                            {'runtime':str(new_cli)}, {'executable':''}):
                runtime.reconcile_store_runtime(self.home,{**row,**changed})
            release.assert_not_called()
            runtime.reconcile_store_runtime(self.home,row)
            release.assert_called_once_with(self.home,entry)
            release.reset_mock()
            registered.return_value = ''
            runtime.reconcile_store_runtime(self.home,row)
            release.assert_not_called()

    def test_native_cache_recovery_only_restores_the_approved_launcher_and_never_changes_owner(self):
        entry = self.record['applicationUserModelId']
        state = {'enabled':True,'home':str(self.home),'installedEnvironment':str(self.helper),
                 'originalEnvironment':None,'storeUpdateGeneration':'previous'}
        row = {'applicationUserModelId':entry,'executable':str(self.application),
               'dataDirectory':str(self.home),'runtime':''}
        command = [self.config['launcher'],'codex-desktop-launch','--configuration',str(self.root/'settings.json'),'--']
        record = {**self.record, 'application':str(self.home/'previous/ChatGPT.exe'),'command':command}
        with patch.object(runtime,'sys',SimpleNamespace(platform='win32')), \
                patch.object(runtime,'takeover_state',return_value=state), \
                patch.object(runtime,'settings',return_value=self.config), \
                patch.object(runtime,'owned_cli_override',return_value=True) as owned, \
                patch.object(runtime,'_windows_runtime_command',return_value=command[:1]), \
                patch.object(runtime,'exclusive_lock',return_value=nullcontext()), \
                patch.object(runtime,'_read',return_value=record), patch.object(runtime,'_write') as write, \
                patch.object(codex_launch,'application_user_model_id',return_value=entry), \
                patch.object(codex_launch,'capture_environment',return_value={'value':'user-cli','kind':1}) as env, \
                patch.object(codex_launch,'set_environment') as register:
            runtime.reconcile_store_runtime(self.home,row)
            env.return_value = None
            owned.return_value = False
            runtime.reconcile_store_runtime(self.home,row)
            owned.return_value = True
            state['enabled'] = False
            runtime.reconcile_store_runtime(self.home,row)
            state['enabled'] = True
            record['applicationUserModelId'] = 'other!App'
            runtime.reconcile_store_runtime(self.home,row)
            register.assert_not_called()
            write.assert_not_called()
            record['applicationUserModelId'] = entry
            runtime.reconcile_store_runtime(self.home,row)
            register.assert_called_once_with(str(self.helper))
            self.assertEqual(write.call_count,1)
            self.assertEqual(write.call_args.args[0],self.root/'takeover.json')
            self.assertNotIn('storeUpdateGeneration',json.loads(write.call_args.args[1]))

    def test_old_store_owner_cannot_erase_registered_entry_when_installation_moves(self):
        with patch.object(codex_launch.local_service,'directory',side_effect=lambda p,**kw:Path(p)), \
                patch.object(codex_launch,'application_user_model_id',return_value=''), \
                patch.object(codex_launch.local_service,'write_record') as write:
            with self.assertRaises(ValueError):
                codex_launch.install(self.root,self.config,self.helper,['gateway.exe'],register_environment=False)
            write.assert_not_called()

    def test_explicit_app_launch_exports_dispatcher_without_private_gateway_environment(self):
        with patch.object(runtime.sys,'platform','win32'), \
             patch.object(runtime,'takeover_disabled',return_value=False), \
             patch.object(runtime,'settings',return_value=self.config), \
             patch.object(runtime,'exclusive_lock',return_value=nullcontext()), \
             patch.object(codex_launch,'install',return_value=str(self.helper)) as install:
            value=runtime.launch_environment(self.home,self.application)
        self.assertEqual(value['CODEX_CLI_PATH'],str(self.helper))
        self.assertNotIn('CMB_CODEX_DESKTOP_CONFIGURATION',value)
        self.assertFalse(install.call_args.kwargs['register_environment'])

    def test_legacy_persisted_gateway_path_without_private_environment_is_native_only(self):
        with patch.dict(os.environ,{'USERPROFILE':str(self.home),'CODEX_HOME':str(self.home),
                'CODEX_CLI_PATH':windows.sys.executable},clear=True), \
             patch.object(windows,'_read',return_value=self.config), \
             patch.object(windows.subprocess,'CREATE_NO_WINDOW',0,create=True), \
             patch.object(windows.subprocess,'call',return_value=0) as call, \
             patch.object(windows,'run') as share:
            self.assertEqual(windows.inherited_cli(['app-server']),0)
        self.assertEqual(call.call_args.args[0],[str(self.cli),'app-server'])
        self.assertEqual(call.call_args.kwargs['env']['CODEX_CLI_PATH'],str(self.cli))
        share.assert_not_called()

    def test_legacy_owned_gateway_forwards_auxiliary_cli_arguments_verbatim(self):
        arguments = ['--profile', 'my profile', '--version']
        with patch.dict(os.environ, {'USERPROFILE':str(self.home),'CODEX_HOME':str(self.home),
                'CODEX_CLI_PATH':windows.sys.executable}, clear=True), \
             patch.object(windows, '_read', return_value=self.config), \
             patch.object(windows.subprocess, 'CREATE_NO_WINDOW', 0, create=True), \
             patch.object(windows.subprocess, 'call', return_value=23) as call:
            self.assertEqual(windows.inherited_cli(arguments), 23)
        self.assertEqual(call.call_args.args[0], [str(self.cli), *arguments])

    def test_unknown_cli_override_does_not_turn_gateway_into_a_cli(self):
        with patch.dict(os.environ, {'CODEX_CLI_PATH':'C:/another/custom-codex.exe'}, clear=True), \
             patch.object(windows, '_read') as read, patch.object(windows.subprocess, 'call') as call:
            self.assertIsNone(windows.inherited_cli(['--version']))
        read.assert_not_called();call.assert_not_called()

    def test_selected_installation_follows_registered_identity_without_a_version_path(self):
        with patch.object(codex_launch, 'application_user_model_id', return_value=self.record['applicationUserModelId']):
            self.assertTrue(codex_launch.selected_application(self.home/'Future/ChatGPT.exe', self.record))
        with patch.object(codex_launch, 'application_user_model_id', return_value='Other!App'):
            self.assertFalse(codex_launch.selected_application(self.home/'Other/ChatGPT.exe', self.record))
        with patch.object(codex_launch, 'application_user_model_id', return_value=''):
            self.assertTrue(codex_launch.selected_application(self.application, self.record))

    def invoke(self, *, environment=None, config=None, record=None):
        selected = config or self.config
        configuration = self.root/'settings.json'
        def read(path):
            return record or self.record if Path(path).name == 'ordinary-launch.json' else selected
        patches = [patch.object(windows, 'directory', return_value=self.root),
                   patch.object(codex_launch, 'process_application_user_model_id',
                                return_value=self.record['applicationUserModelId']),
                   patch.object(windows, '_read', side_effect=read),
                   patch.object(windows, 'process_identity', side_effect=lambda pid:
                       self.dispatcher if pid in (os.getppid(),4) else self.parent),
                   patch.dict(os.environ, {'USERPROFILE':str(self.home),'CODEX_HOME':str(self.home),
                       **(environment or {})}, clear=True)]
        for item in patches:item.start();self.addCleanup(item.stop)
        return str(configuration)

    def test_other_profile_passes_through_without_consuming_stdin_or_starting_a_bridge(self):
        path = self.invoke(environment={'CODEX_HOME':str(self.home/'other')})
        with patch.object(windows.subprocess, 'CREATE_NO_WINDOW', 0, create=True), \
             patch.object(windows.subprocess, 'call', return_value=17) as call, \
             patch.object(windows, 'run') as share:
            self.assertEqual(windows.ordinary_run(path, ['app-server','--new-feature']),17)
            self.assertEqual(call.call_args.args[0],[str(self.cli),'app-server','--new-feature'])
            share.assert_not_called()

    def test_same_image_different_or_unverified_activation_never_owns_the_writer(self):
        path = self.invoke()
        for actual in ('OpenAI.Codex_fixture!Alternate', ''):
            with self.subTest(actual=actual), \
                    patch.object(codex_launch, 'process_application_user_model_id', return_value=actual) as query, \
                    patch.object(windows.subprocess, 'CREATE_NO_WINDOW', 0, create=True), \
                    patch.object(windows.subprocess, 'call', return_value=0) as native, \
                    patch.object(windows, '_write') as write, patch.object(windows, 'run') as share:
                self.assertEqual(windows.ordinary_run(path, ['app-server']), 0)
                query.assert_called_once_with(self.parent['pid'])
                self.assertEqual(native.call_args.args[0], [str(self.cli), 'app-server'])
                write.assert_not_called()
                share.assert_not_called()

    def test_selected_app_uses_the_verified_dispatcher_chain(self):
        path = self.invoke()
        with patch.object(runtime, 'desktop_owner', return_value=(self.parent,None)), \
             patch.object(windows, 'run', return_value=0) as share:
            self.assertEqual(windows.ordinary_run(path,['app-server']),0)
            share.assert_called_once_with(path,['app-server'],dispatcher=self.dispatcher)

    def test_staged_windows_generation_requires_the_registered_dispatch_and_a_stopped_writer(self):
        old = str(self.root/'previous/gateway.exe')
        new = str(self.root/'current/gateway.exe')
        config = {**self.config, 'command':[old], 'launcher':old, 'gatewayExecutable':str(self.home/'gateway.exe')}
        record = {**self.record, **config, 'launcher':new,
                  'command':[new, 'codex-desktop-launch', '--configuration', str(self.root/'settings.json'), '--']}
        path = self.invoke(config=config, record=record)
        with patch.object(runtime, 'directory', return_value=self.root), \
                patch.object(runtime, 'sys', SimpleNamespace(frozen=True, executable=new, platform='win32')), \
                patch.object(windows, 'sys', SimpleNamespace(executable=new, stdin=None, stdout=None, stderr=None)), \
                patch.object(runtime, 'settings', return_value=config), \
                patch.object(runtime, 'initialization_lock', return_value=nullcontext()), \
                patch.object(runtime, 'desktop_owner'), patch.object(runtime, 'takeover_disabled', return_value=False), \
                patch('bridge.clients.codex.desktop_runtime_selection.active_cli', return_value=self.cli) as active, \
                patch('bridge.clients.codex.desktop_runtime_bundle.verify') as verify, \
                patch.object(windows.subprocess, 'CREATE_NO_WINDOW', 0, create=True), \
                patch.object(windows.subprocess, 'call', return_value=0) as native, \
                patch.object(windows, '_write') as write, patch.object(windows, 'run', return_value=0) as run:
            self.assertEqual(windows.ordinary_run(path, ['app-server']), 0)
            native.assert_called_once()
            run.assert_not_called()
            write.assert_not_called()
            active.return_value = None
            record['command'].append('--unexpected')
            with self.assertRaises(runtime.DesktopRuntimeOutdated):
                windows.ordinary_run(path, ['app-server'])
            write.assert_not_called()
            record['command'].pop()
            self.assertEqual(windows.ordinary_run(path, ['app-server']), 0)
            self.assertEqual(verify.call_args.args[1], Path(new))
            self.assertEqual(json.loads(write.call_args.args[1]), {**config, 'command':[new], 'launcher':new})
            run.assert_called_once()

    def test_computer_use_caller_passes_through_registered_cli_without_a_writer(self):
        self.parent = {**self.parent, 'image':str(self.home/'sky/codex-computer-use.exe')}
        path = self.invoke(environment={'CODEX_CLI_PATH':str(self.helper)})
        with patch.object(codex_launch, 'application_user_model_id', return_value=''), \
             patch.object(windows.subprocess, 'CREATE_NO_WINDOW', 0, create=True), \
             patch.object(windows.subprocess, 'call', return_value=0) as call, \
             patch.object(windows, 'run') as share, patch.object(windows, '_write') as write:
            self.assertEqual(windows.ordinary_run(path,['app-server']),0)
            self.assertEqual(call.call_args.args[0], [str(self.cli),'app-server'])
            self.assertEqual(call.call_args.kwargs['env']['CODEX_CLI_PATH'],str(self.cli))
            self.assertNotIn('CMB_CODEX_DESKTOP_CONFIGURATION',call.call_args.kwargs['env'])
            share.assert_not_called(); write.assert_not_called()

    def test_computer_use_caller_uses_downloaded_native_cache_when_no_bundle_exists(self):
        self.parent = {**self.parent, 'image':str(self.home/'sky/codex-computer-use.exe')}
        local=self.home/'Local'
        old=local/'OpenAI/Codex/bin/previous/codex.exe';old.parent.mkdir(parents=True);old.write_bytes(b'old')
        new=local/'OpenAI/Codex/bin/update/codex.exe';new.parent.mkdir(parents=True);new.write_bytes(b'new')
        os.utime(old,(100,100));os.utime(new,(200,200))
        self.cli.unlink()
        path=self.invoke(config={**self.config,'cli':str(old)},
            record={**self.record,'cli':str(old),'cliRelative':None},environment={'LOCALAPPDATA':str(local)})
        with patch.object(codex_launch,'application_user_model_id',return_value=''), \
             patch.object(windows.subprocess,'CREATE_NO_WINDOW',0,create=True), \
             patch.object(windows.subprocess,'call',return_value=0) as call, \
             patch.object(windows,'run') as share:
            self.assertEqual(windows.ordinary_run(path,['app-server']),0)
            self.assertEqual(call.call_args.args[0],[str(new),'app-server'])
            share.assert_not_called()

    def test_changed_dispatcher_binary_cannot_create_native_writer(self):
        self.helper.write_bytes(b'replaced')
        path = self.invoke()
        with patch.object(windows, 'run') as share:
            with self.assertRaisesRegex(ValueError,'身份已变化'):
                windows.ordinary_run(path,['app-server'])
            share.assert_not_called()

    def test_installed_runtime_precedes_unverified_download_cache_without_a_hash_pin(self):
        local=self.home/'Local'
        old=local/'OpenAI/Codex/bin/previous/codex.exe';old.parent.mkdir(parents=True);old.write_bytes(b'old')
        new=local/'OpenAI/Codex/bin/additive-update/codex.exe';new.parent.mkdir(parents=True);new.write_bytes(b'new')
        os.utime(old,(100,100));os.utime(new,(200,200))
        config={**self.config,'cli':str(old)}
        record={**self.record,'cli':str(old),'cliRelative':None}
        path=self.invoke(config=config,record=record,environment={'LOCALAPPDATA':str(local)})
        from contextlib import nullcontext
        with patch.object(runtime,'desktop_owner',return_value=(self.parent,None)), \
             patch.object(runtime,'initialization_lock',return_value=nullcontext()), \
             patch.object(windows,'_write') as write,patch.object(windows,'run',return_value=0):
            windows.ordinary_run(path,['app-server'])
            self.assertEqual(json.loads(write.call_args.args[1])['cli'],str(self.cli))
        from bridge.platforms.windows.discovery import cached_runtime_candidates
        self.assertEqual(cached_runtime_candidates(self.cli,env={'LOCALAPPDATA':str(local)}),[])

    def test_active_app_keeps_its_verified_download_runtime(self):
        old = self.home/'Local/OpenAI/Codex/bin/active/codex.exe'
        old.parent.mkdir(parents=True); old.touch()
        config = {**self.config, 'cli': str(old)}
        path = self.invoke(config=config, record={**self.record, 'cli': str(old), 'cliRelative': None})
        with patch('bridge.clients.codex.desktop_runtime_selection.active_cli', return_value=old) as active, \
             patch.object(runtime, 'desktop_owner', return_value=(self.parent,None)), \
             patch.object(windows, '_write') as write, patch.object(windows, 'run', return_value=0):
            self.assertEqual(windows.ordinary_run(path, ['app-server']), 0)
        active.assert_called_once_with(self.home, application=self.parent['image'])
        write.assert_not_called()

    def test_computer_use_auxiliary_caller_keeps_the_live_app_runtime(self):
        old = self.home/'Local/OpenAI/Codex/bin/active/codex.exe'
        old.parent.mkdir(parents=True); old.touch()
        self.parent = {**self.parent, 'image': str(self.home/'sky/codex-computer-use.exe')}
        path = self.invoke(config={**self.config, 'cli': str(old)},
                           record={**self.record, 'cli': str(old), 'cliRelative': None})
        with patch('bridge.clients.codex.desktop_runtime_selection.active_cli', return_value=old), \
             patch.object(codex_launch, 'application_user_model_id', return_value=''), \
             patch.object(windows.subprocess, 'CREATE_NO_WINDOW', 0, create=True), \
             patch.object(windows.subprocess, 'call', return_value=0) as call, \
             patch.object(windows, 'run') as share, patch.object(windows, '_write') as write:
            self.assertEqual(windows.ordinary_run(path, ['app-server']), 0)
        self.assertEqual(call.call_args.args[0], [str(old), 'app-server'])
        share.assert_not_called(); write.assert_not_called()

    def test_registered_explicit_external_cli_is_not_replaced_by_app_bundle(self):
        outside = self.home/'explicit-cli.exe'; outside.touch()
        record = {**self.record, 'cli': str(outside), 'cliRelative': None}
        self.assertEqual(codex_launch.registered_cli(record), str(outside))

    def test_new_package_path_rebinds_same_identity_but_not_an_existing_writer(self):
        old = {**self.config,'application':str(self.home/'Old/ChatGPT.exe'),
               'cli':str(self.home/'Old/resources/codex.exe')}
        path = self.invoke(config=old)
        from contextlib import nullcontext
        with patch.object(codex_launch,'selected_application',return_value=True), \
             patch.object(runtime,'desktop_owner',return_value=(self.parent,None)), \
             patch.object(runtime,'initialization_lock',return_value=nullcontext()), \
             patch.object(windows,'_write') as write,patch.object(windows,'run',return_value=0):
            self.assertEqual(windows.ordinary_run(path,['app-server']),0)
            value=json.loads(write.call_args.args[1])
            self.assertEqual(value['application'],os.path.normcase(str(self.application)))
            self.assertEqual(value['cli'],str(self.cli))
            self.assertEqual(value['home'],self.config['home'])
            self.assertEqual(value['sandboxFamily'],self.config['sandboxFamily'])
            (self.root/'active.json').write_text('{}')
            with patch.object(windows,'require_inactive',side_effect=ValueError('writer alive')):
                write.reset_mock()
                with self.assertRaisesRegex(ValueError,'writer alive'):
                    windows.ordinary_run(path,['app-server'])
                write.assert_not_called()

    def test_record_verifies_all_dispatcher_generations_and_parent_edges(self):
        app={'pid':1,'parent':99,'image':'app'}
        dispatcher={'pid':2,'parent':1,'image':'launcher'}
        adapter={'pid':3,'parent':2,'image':'gateway'}
        native={'pid':4,'parent':3,'image':'native'}
        rows={r['pid']:r for r in (app,dispatcher,adapter,native)}
        record={'app':app,'dispatcher':dispatcher,'adapter':adapter,'runtime':native}
        with patch.object(runtime.sys,'platform','win32'), \
             patch.object(runtime,'process_identity',side_effect=lambda pid:dict(rows[pid])):
            runtime.verify_record(record)
            with self.assertRaisesRegex(ValueError,'ancestry'):
                runtime.verify_record({**record,'dispatcher':{**dispatcher,'parent':99}})
            rows[2]={**dispatcher,'created':'reused'}
            with self.assertRaisesRegex(ValueError,'generation'):
                runtime.verify_record(record)


if __name__ == '__main__':
    unittest.main()
