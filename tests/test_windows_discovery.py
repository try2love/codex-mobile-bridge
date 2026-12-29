import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

from bridge.clients.discovery import discover_clients
from bridge.platforms.windows import discovery_ext


class WindowsDiscoveryTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()
        self.home = self.root/'user'
        self.home.mkdir()
        self.env = {'LOCALAPPDATA': str(self.root/'Local'),
                    'APPDATA': str(self.root/'Roaming'),
                    'ProgramFiles': str(self.root/'Program Files')}

    def executable(self, path, *, electron=True):
        path = self.root/path
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b'MZ-fixture')
        if electron:
            resource = path.parent/'resources/app.asar'
            resource.parent.mkdir(exist_ok=True)
            resource.write_bytes(b'fixture')
        return path

    def scan(self, inventory, preferences=None):
        return discover_clients(preferences, platform='win32', home=self.home,
                                env=self.env, windows_inventory=inventory)

    @staticmethod
    def deny(method, directory):
        def check(path, *args, **kwargs):
            if directory in path.parents:
                raise PermissionError('protected package')
            return method(path, *args, **kwargs)
        return patch.object(Path, method.__name__, check)

    def test_protected_candidate_does_not_hide_readable_clients_or_portable_app(self):
        from bridge.platforms import antigravity
        from bridge.platforms.windows import discovery

        apps = {name: self.executable('portable/'+name+'/'+exe) for name, exe in (
            ('codex', 'ChatGPT.exe'), ('claude', 'Claude.exe'), ('deepseek', 'DeepSeek Harness.exe'),
            ('zcode', 'ZCode.exe'), ('antigravity', 'Antigravity.exe'))}
        product = apps['antigravity'].parent/'resources/app/product.json'
        product.parent.mkdir()
        product.write_text('{"applicationName":"antigravity","ideVersion":"2.43.1"}')
        protected = self.root/'Program Files/WindowsApps'

        def candidates(provider, *args):
            yield protected/apps[provider].name
            yield apps[provider]

        with patch.object(discovery, 'candidates', candidates), \
                self.deny(Path.is_file, protected), self.deny(Path.resolve, protected):
            with self.subTest('individual installation check'):
                self.assertIsNone(antigravity.installation(protected/'Antigravity.exe', platform='win32'))
            rows = self.scan({})
        self.assertEqual({key: row['executable'] for key, row in rows.items()},
                         {key: str(path) for key, path in apps.items()})

    def test_unreadable_saved_executable_cannot_authorize_its_replacement(self):
        protected = self.root/'Protected'
        saved = str(protected/'ChatGPT.exe')
        preferences = {'desktopExecutable': saved}
        available = self.executable('Local/Programs/ChatGPT/ChatGPT.exe')
        with self.deny(Path.resolve, protected):
            row = self.scan({}, preferences)['codex']
        self.assertEqual(row['executable'], str(available))
        self.assertNotIn('replacesExecutable', row)
        self.assertEqual(preferences['desktopExecutable'], saved)

    def test_protected_registration_does_not_hide_a_later_gui(self):
        protected = self.root/'Protected'
        available = self.executable('Readable/ChatGPT.exe')
        inventory = {'appPaths': [{'Name': 'ChatGPT.exe', 'Path': str(image)}
                                  for image in (protected/'ChatGPT.exe', available)]}
        with self.deny(Path.is_file, protected):
            self.assertEqual(self.scan(inventory)['codex']['executable'], str(available))

    def test_inaccessible_old_store_gui_is_not_evidence_of_removal(self):
        old = self.root/'WindowsApps/OpenAI.Codex_1.2.3.0_x64__2p2nqsd0c76g0/app/ChatGPT.exe'
        new = self.executable('WindowsApps/OpenAI.Codex_1.2.4.0_x64__2p2nqsd0c76g0/app/ChatGPT.exe')
        family = 'OpenAI.Codex_2p2nqsd0c76g0'
        current = {'executable': str(new), 'packageFamilyName': family, 'applicationUserModelId': family+'!App'}
        with self.deny(Path.stat, old.parent), self.deny(Path.lstat, old.parent):
            self.assertIsNone(discovery_ext.legacy_package_application(old, current))
        self.assertIsNotNone(discovery_ext.legacy_package_application(old, current))

    def test_protected_runtime_does_not_hide_the_gui_or_a_readable_runtime(self):
        gui = self.executable('Local/Programs/ChatGPT/ChatGPT.exe')
        cli = self.executable('Local/Programs/ChatGPT/codex.exe', electron=False)
        with self.deny(Path.is_file, gui.parent/'resources'):
            row = self.scan({})['codex']
        self.assertEqual(row['executable'], str(gui))
        self.assertEqual(row['runtime'], str(cli))

    def test_store_registration_finds_apps_without_listing_windowsapps(self):
        codex = self.executable('Protected/OpenAI.Codex_1/app/ChatGPT.exe')
        claude = self.executable('Protected/Claude_2/app/Claude.exe')
        inventory = {'packages': [
            {'Name': 'OpenAI.Codex', 'InstallLocation': str(codex.parent.parent)},
            {'Name': 'Claude', 'InstallLocation': str(claude.parent.parent),
             'PackageFamilyName': 'Claude_testfamily'}]}
        with patch('pathlib.Path.glob', side_effect=PermissionError('protected root')):
            rows = self.scan(inventory)
        self.assertEqual(rows['codex']['executable'], str(codex))
        self.assertEqual(rows['claude']['executable'], str(claude))
        self.assertEqual(rows['claude']['packageFamilyName'], 'Claude_testfamily')

    def test_stopped_custom_drive_dsh_uses_versioned_uninstall_icon_parent(self):
        dsh = self.executable('Other drive/DSH/DSH Desktop/DSH Desktop.exe')
        rows = self.scan({'uninstall': [{'DisplayName': 'DSH Desktop 2.0.17',
                                        'DisplayIcon': str(dsh.parent/'uninstallerIcon.ico')}]})
        self.assertEqual(rows['deepseek']['executable'], str(dsh))
        self.assertEqual(rows['deepseek']['dataDirectory'], str(self.home/'.dsh'))

    def test_store_manifest_selects_visible_gui_before_shims_and_helpers(self):
        shim = self.executable('Store/App/app/Codex.exe')
        self.executable('Store/App/app/ChatGPT.exe')
        gui = self.executable('Store/App/gui/ChatGPT.exe')
        helper = self.executable('Store/App/app/resources/codex-command-runner.exe', electron=False)
        (shim.parent.parent/'AppxManifest.xml').write_text(
            '<Package xmlns="urn:appx" xmlns:uap="urn:uap"><Applications>'
            '<Application Id="CodexCoreCommandRunner" Executable="app/resources/codex-command-runner.exe">'
            '<uap:VisualElements AppListEntry="none"/></Application>'
            '<Application Id="Hidden" Executable="app/Codex.exe">'
            '<uap:VisualElements AppListEntry="none"/></Application>'
            '<Application Id="App" Executable="gui\\ChatGPT.exe"><uap:VisualElements/></Application>'
            '</Applications></Package>')
        rows = self.scan({'packages': [{'Name': 'OpenAI.Codex', 'InstallLocation': str(shim.parent.parent),
                                       'PackageFamilyName': 'OpenAI.Codex_fixture'}]})
        self.assertEqual(rows['codex']['executable'], str(gui))
        self.assertEqual(rows['codex']['applicationUserModelId'], 'OpenAI.Codex_fixture!App')
        self.assertNotEqual(rows['codex']['executable'], str(helper))

    def test_shared_executable_uses_only_the_unambiguous_default_activation(self):
        gui = self.executable('Store/Package/app/ChatGPT.exe')
        folder = gui.parent.parent
        inventory = {'packages': [{'Name': 'OpenAI.Codex', 'InstallLocation': str(folder),
                                   'PackageFamilyName': 'OpenAI.Codex_fixture'}]}

        def entry(name, parameters=''):
            return (f'<Application Id="{name}" Executable="app/ChatGPT.exe" {parameters}>'
                    '<VisualElements/></Application>')

        main = entry('Renamed.Desktop')
        extra = entry('Second', 'u:Parameters="--another-mode"')
        tool = entry('Third', 'Parameters="--tool"')
        for entries, expected in (
                ([main, extra], 'OpenAI.Codex_fixture!Renamed.Desktop'),
                ([extra, tool, main], 'OpenAI.Codex_fixture!Renamed.Desktop'),
                ([main, entry('AlsoDefault'), extra], ''),
                ([tool, extra], ''), ([extra], '')):
            with self.subTest(entries=entries), \
                    patch.object(discovery_ext, 'windows_installations', return_value=inventory):
                (folder/'AppxManifest.xml').write_text(
                    '<Package xmlns="urn:appx" xmlns:u="urn:future"><Applications>'
                    + ''.join(entries) + '</Applications></Package>')
                self.assertEqual(self.scan(inventory)['codex'].get('applicationUserModelId', ''), expected)
                self.assertEqual(discovery_ext.application_user_model_id(gui), expected)

    def test_aumid_requires_valid_family_and_visible_manifest_identifier(self):
        gui = self.executable('Store/App/app/ChatGPT.exe')
        manifest = gui.parent.parent/'AppxManifest.xml'
        for family, identifier, visual, expected in (
            ('OpenAI.Codex_fixture', 'Native.App-1', '<VisualElements/>', 'OpenAI.Codex_fixture!Native.App-1'),
            ('OpenAI.Codex_fixture', '', '<VisualElements/>', None),
            ('OpenAI.Codex_fixture', 'Bad!Id', '<VisualElements/>', None),
            ('Bad!Family', 'App', '<VisualElements/>', None),
            ('', 'App', '<VisualElements/>', None),
            ('OpenAI.Codex_fixture', 'Hidden', '<VisualElements AppListEntry="none"/>', None),
            ('OpenAI.Codex_fixture', 'Invisible', '', None)):
            with self.subTest(family=family, identifier=identifier, visual=visual):
                manifest.write_text('<Package><Applications><Application Id="'+identifier+'" '
                                    'Executable="app/ChatGPT.exe">'+visual+'</Application></Applications></Package>')
                row = self.scan({'packages': [{'Name': 'OpenAI.Codex', 'InstallLocation': str(gui.parent.parent),
                                              'PackageFamilyName': family}]})['codex']
                self.assertEqual(row['executable'], str(gui))
                self.assertEqual(row.get('applicationUserModelId'), expected)

    def test_store_fallback_prefers_chatgpt_over_codex_shim(self):
        shim = self.executable('Store/App/app/Codex.exe')
        gui = self.executable('Store/App/app/ChatGPT.exe')
        inventory = {'packages': [{'Name': 'OpenAI.Codex', 'InstallLocation': str(shim.parent.parent)}]}
        for manifest in (None, '<broken', ' ' * (1024 * 1024 + 1)):
            with self.subTest(manifest='missing' if manifest is None else len(manifest)):
                if manifest is not None:
                    (shim.parent.parent/'AppxManifest.xml').write_text(manifest)
                self.assertEqual(self.scan(inventory)['codex']['executable'], str(gui))

    def test_store_filesystem_fallback_prefers_gui_over_codex_shim(self):
        self.executable('Program Files/WindowsApps/OpenAI.Codex_1/app/Codex.exe')
        gui = self.executable('Program Files/WindowsApps/OpenAI.Codex_1/app/ChatGPT.exe')
        self.assertEqual(self.scan({})['codex']['executable'], str(gui))

    def test_squirrel_filesystem_fallback_prefers_newest_numeric_version(self):
        for provider, name in (('codex', 'Codex'), ('claude', 'Claude'),
                               ('deepseek', 'DSH Desktop'), ('zcode', 'ZCode')):
            with self.subTest(provider=provider):
                self.executable(f'Local/{name}/app-2.9.10/{name}.exe')
                newest = self.executable(f'Local/{name}/app-2.10.0/{name}.exe')
                self.assertEqual(self.scan({})[provider]['executable'], str(newest))

    def test_store_filesystem_fallback_prefers_newest_numeric_version(self):
        self.executable('Program Files/WindowsApps/OpenAI.Codex_1.2.9.0_x64/app/ChatGPT.exe')
        self.executable('Program Files/WindowsApps/OpenAI.Codex_1.2.10.0_x64/app/Codex.exe')
        gui = self.executable('Program Files/WindowsApps/OpenAI.Codex_1.2.10.0_x64/app/ChatGPT.exe')
        runtime = self.executable('Program Files/WindowsApps/OpenAI.Codex_1.2.10.0_x64/app/resources/codex.exe',
                                  electron=False)
        self.executable('Program Files/WindowsApps/OpenAI.Codex_1.2.11.0_x64/app/resources/codex.exe',
                        electron=False)
        row = self.scan({})['codex']
        self.assertEqual(row['executable'], str(gui))
        self.assertEqual(row['runtime'], str(runtime))

    def test_bundled_runtime_discovery_prefers_gui_over_codex_shim(self):
        from bridge.clients.desktop_app import DesktopApp
        runtime = self.executable('Store/App/app/resources/codex.exe', electron=False)
        self.executable('Store/App/app/Codex.exe')
        gui = self.executable('Store/App/app/ChatGPT.exe')
        with patch('bridge.clients.desktop_app.sys.platform', 'win32'):
            self.assertEqual(DesktopApp.discover(runtime), str(gui))

    def test_manifest_does_not_escape_package_or_select_runtime(self):
        gui = self.executable('Store/App/app/ChatGPT.exe')
        self.executable('Store/Escape/ChatGPT.exe')
        self.executable('Store/App/app/resources/codex.exe', electron=False)
        (gui.parent.parent/'AppxManifest.xml').write_text(
            '<Package><Applications>'
            '<Application Executable="../Escape/ChatGPT.exe"><VisualElements/></Application>'
            '<Application Executable="app/resources/codex.exe"><VisualElements/></Application>'
            '</Applications></Package>')
        rows = self.scan({'packages': [{'Name': 'OpenAI.Codex', 'InstallLocation': str(gui.parent.parent)}]})
        self.assertEqual(rows['codex']['executable'], str(gui))

    def test_registered_install_location_and_quoted_display_icon(self):
        dsh = self.executable('Custom/DSH Desktop.exe')
        claude = self.executable('Custom Claude/Claude.exe')
        rows = self.scan({'uninstall': [
            {'DisplayName': 'DeepSeek Harness', 'InstallLocation': str(dsh.parent)},
            {'DisplayName': 'Claude Desktop', 'DisplayIcon': '"'+str(claude)+'",0'}]})
        self.assertEqual(rows['deepseek']['executable'], str(dsh))
        self.assertEqual(rows['claude']['executable'], str(claude))

    def test_app_paths_and_running_gui_fallback_exclude_cli(self):
        runtime = self.executable('Codex/bin/version/codex.exe', electron=False)
        gui = self.executable('Custom Codex/ChatGPT.exe')
        claude = self.executable('Custom Claude/Claude.exe')
        rows = self.scan({'appPaths': [{'Name': 'codex.exe', 'Path': str(runtime)},
                                      {'Name': 'Claude.exe', 'Path': str(claude)}],
                          'processes': [{'ProcessName': 'codex', 'Path': str(runtime)},
                                        {'ProcessName': 'ChatGPT', 'Path': str(gui)}]})
        self.assertEqual(rows['codex']['executable'], str(gui))
        self.assertEqual(rows['claude']['executable'], str(claude))
        self.assertFalse(self.scan({'processes': [{'ProcessName': 'codex', 'Path': str(runtime)}]})['codex']['installed'])

    def test_unpacked_electron_dsh_and_missing_candidates(self):
        dsh = self.executable('Portable/DSH Desktop.exe', electron=False)
        package = dsh.parent/'resources/app/package.json'
        package.parent.mkdir(parents=True)
        package.write_text('{}')
        rows = self.scan({'processes': [{'ProcessName': 'DSH Desktop', 'Path': str(dsh)},
                                       {'ProcessName': 'Claude', 'Path': str(self.root/'missing/Claude.exe')}]})
        self.assertTrue(rows['deepseek']['installed'])
        self.assertFalse(rows['claude']['installed'])

    def test_explicit_and_registered_applications_precede_filesystem_versions(self):
        explicit = self.executable('Selected/Claude.exe')
        registered = self.executable('Registered/Claude.exe')
        self.executable('Local/Claude/app-99.0.0/Claude.exe')
        self.assertEqual(self.scan({'processes': [{'ProcessName': 'Claude', 'Path': str(registered)}]})
                         ['claude']['executable'], str(registered))
        rows = self.scan({'processes': [{'ProcessName': 'Claude', 'Path': str(registered)}]},
                         {'claudeApplication': str(explicit)})
        self.assertEqual(rows['claude']['executable'], str(explicit))

    def test_similar_product_names_do_not_match(self):
        wrong = self.executable('Wrong/DSH Desktop.exe')
        rows = self.scan({'uninstall': [{'DisplayName': 'DSH Desktop Tools',
                                        'InstallLocation': str(wrong.parent)}],
                          'packages': [{'Name': 'Unrelated.Claude',
                                        'InstallLocation': str(wrong.parent)}]})
        self.assertFalse(any(row['installed'] for row in rows.values()))

    def test_native_snapshot_runs_once_per_real_scan(self):
        with patch.dict(os.environ, self.env, clear=True), \
                patch('bridge.clients.discovery.windows_installations', return_value={}) as inventory:
            discover_clients(platform='win32', home=self.home)
        inventory.assert_called_once_with()

    def test_explicit_environment_does_not_inspect_host_installations(self):
        with patch('bridge.clients.discovery.windows_installations') as inventory:
            discover_clients(platform='win32', home=self.home, env=self.env)
        inventory.assert_not_called()


class WindowsInventoryTests(unittest.TestCase):
    def inventory(self):
        from bridge.platforms.windows.discovery_ext import windows_installations
        return windows_installations()

    def test_snapshot_uses_windows_powershell_utf8_and_bounded_timeout(self):
        response = Mock(stdout=json.dumps({'packages': [{'Name': 'Claude'}]}), returncode=0)
        with patch('bridge.platforms.windows.discovery_ext.subprocess.run', return_value=response) as run:
            self.assertEqual(self.inventory()['packages'][0]['Name'], 'Claude')
        self.assertEqual(run.call_args.args[0][0], 'powershell.exe')
        self.assertEqual(run.call_args.kwargs['encoding'], 'utf-8')
        self.assertLessEqual(run.call_args.kwargs['timeout'], 15)

    def test_unavailable_metadata_does_not_abort_filesystem_scan(self):
        for error in (OSError('no powershell'), subprocess.TimeoutExpired('powershell.exe', 12)):
            with self.subTest(error=type(error).__name__), \
                    patch('bridge.platforms.windows.discovery_ext.subprocess.run', side_effect=error):
                self.assertEqual(self.inventory(), {})
        for output in ('invalid-json', '[]', 'null'):
            with self.subTest(output=output), \
                    patch('bridge.platforms.windows.discovery_ext.subprocess.run', return_value=Mock(stdout=output)):
                self.assertEqual(self.inventory(), {})


if __name__ == '__main__':
    unittest.main()
