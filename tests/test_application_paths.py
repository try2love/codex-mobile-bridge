"""Desktop-only installation overrides, fresh execution identity and stable accounts."""
import json
import os
from pathlib import Path
import plistlib
import sys
import tempfile
import threading
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

from bridge.clients.application_paths import validate_application
from bridge.clients.discovery import BUNDLE_IDS, discover_clients, inventory_current
from bridge.clients.manager import DesktopSessions
from bridge.features.accounts.accounts import Accounts
from bridge.platforms.windows import discovery as windows


class ApplicationPathsTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.home = self.root/'user'
        self.home.mkdir()
        self.apps = self.home/'Applications'
        self.apps.mkdir()
        self.preferences = {'codexHome': str(self.home/'.codex'), 'codexBin': str(self.home/'selected-cli')}
        self.patch('bridge.app.desktop.Desktop.preferences', return_value=self.preferences)
        self.patch('pathlib.Path.home', return_value=self.home)
        self.patch('bridge.clients.discovery.discover_clients', side_effect=self.discover)
        self.accounts = SimpleNamespace(index={'desktopExecutable': '', 'accounts': [{'id': 'existing'}]},
            home=self.home/'.codex', runtime=self.home/'selected-cli', independent=False,
            gate=threading.RLock(), lock=threading.RLock(), save=Mock(), assert_editable=Mock(), desktop_status=Mock())
        bridge = SimpleNamespace(accounts=self.accounts)
        self.manager = manager = DesktopSessions(self.root, bridge)
        self.addCleanup(manager.close)
        manager.wsl_inventory_scanned = True
        manager.clients = Mock(return_value={'clients': []})
        manager._configure_zcode = Mock()
        manager._configure_antigravity = Mock()
        manager._zcode_official_status = Mock(return_value={})
        manager._prepare_discovered = Mock()
        manager.config.update(enabled={'codex': True, 'claude': False, 'deepseek': False, 'antigravity': False},
                              claudeHome=str(self.home/'existing'), deepseekManualBinding={'instanceId': 'retained'})
        self.active = set()
        inventory = lambda paths: {Path(p): {'pids': [42] if Path(p) in self.active else []} for p in paths}
        self.patch('bridge.clients.desktop_app.process_inventory', side_effect=inventory)
        self.patch('bridge.clients.application_paths.process_inventory', side_effect=inventory)
        self.patch('bridge.clients.desktop_app.DesktopApp.discover', return_value='')
        self.patch('sys.platform', new='darwin')
        manager.scan(scan_wsl=False, inventory_only=True)

    def patch(self, target, **kwargs):
        p = patch(target, **kwargs)
        self.addCleanup(p.stop)
        return p.start()

    def discover(self, preferences):
        return discover_clients(preferences, platform='darwin', home=self.home, env={}, applications=[self.apps])

    def bundle(self, name, identifier, root=None):
        app = (root or self.root)/(name+'.app')
        image = app/'Contents/MacOS'/name
        image.parent.mkdir(parents=True)
        image.write_bytes(b'fixture')
        image.chmod(0o700)
        (app/'Contents/Info.plist').write_bytes(plistlib.dumps({
            'CFBundleIdentifier': identifier, 'CFBundleExecutable': name}))
        return app, image

    def paths(self):
        result = self.manager.control({'action': 'client-profiles', 'operation': 'applications'})
        return {(row['family'], row['surface']): row for row in result['applications']}

    def select(self, family, path, surface='', previous='', **extra):
        return self.manager.control({'action': 'client-profiles', 'operation': 'set-application', 'family': family,
            'application': str(path) if isinstance(path, Path) else path, 'surface': surface, 'previous': str(previous), **extra})

    def test_default_programs_and_antigravity_surfaces_do_not_change_enabled_accounts_or_homes(self):
        programs = {**{(key, ''): value for key, value in BUNDLE_IDS.items()},
                    ('antigravity', 'app'): 'com.google.antigravity', ('antigravity', 'ide'): 'com.google.antigravity-ide'}
        self.assertEqual(set(self.paths()), set(programs) | {('antigravity', 'cli')})
        before = dict(self.manager.config['enabled'])
        for (family, surface), identifier in programs.items():
            with self.subTest(family=family, surface=surface):
                app, image = self.bundle(family+surface, identifier)
                self.select(family, app, surface)
                row = self.paths()[family, surface]
                self.assertEqual(row['application'], str(image if family == 'codex' else app))
                self.assertFalse(row['missing'])
                self.assertEqual(row['detected'], str(app))
        saved = json.loads(self.manager.config_path.read_text())
        self.assertEqual(saved['enabled'], before)
        self.assertEqual(saved['discovered']['claude']['dataDirectory'], str(self.home/'existing'))
        self.assertEqual(saved['deepseekManualBinding'], {'instanceId': 'retained'})
        self.assertEqual(self.accounts.index['accounts'], [{'id': 'existing'}])
        self.assertEqual(self.accounts.index['desktopExecutableSource'], 'manual')
        self.assertEqual(self.preferences['codexBin'], str(self.home/'selected-cli'))
        self.manager._prepare_discovered.assert_not_called()
        self.assertTrue(inventory_current(saved, self.manager._discovery_preferences()))

    def test_missing_pin_rejects_silent_substitution_until_reset(self):
        for family in ('claude', 'codex', 'deepseek', 'zcode'):
            with self.subTest(family=family):
                app, image = self.bundle(family, BUNDLE_IDS[family])
                default, _ = self.bundle(family, BUNDLE_IDS[family], self.apps)
                self.select(family, app)
                app.rename(app.with_suffix('.old'))
                self.manager.scan(scan_wsl=False, inventory_only=True)
                unavailable = self.paths()[family, '']
                self.assertTrue(unavailable['missing'])
                self.assertFalse(unavailable['detected'])
                self.select(family, None, previous=image if family == 'codex' else app)
                self.assertTrue(default.samefile(self.paths()[family, '']['detected']))
                self.assertFalse(self.paths()[family, '']['application'])

    def test_missing_surface_does_not_select_a_different_ide_or_block_app(self):
        ide, _ = self.bundle('IDE', 'com.google.antigravity-ide')
        app, _ = self.bundle('App', 'com.google.antigravity')
        desktop, _ = self.bundle('Antigravity IDE', 'com.google.antigravity-ide', self.apps)
        self.select('antigravity', ide, 'ide')
        self.select('antigravity', app, 'app')
        ide.rename(ide.with_suffix('.old'))
        self.manager.scan(scan_wsl=False, inventory_only=True)
        rows = self.paths()
        self.assertTrue(rows['antigravity', 'ide']['missing'])
        self.assertFalse(rows['antigravity', 'ide']['detected'])
        self.assertEqual(rows['antigravity', 'app']['detected'], str(app))
        self.select('antigravity', None, 'ide', ide)
        self.assertEqual(self.paths()['antigravity', 'ide']['detected'], str(desktop))
        self.assertEqual(self.paths()['antigravity', 'app']['application'], str(app))

    def test_live_gui_login_and_stale_forms_cannot_retarget_the_current_installation(self):
        old, image = self.bundle('old', BUNDLE_IDS['claude'])
        new, _ = self.bundle('new', BUNDLE_IDS['claude'])
        self.select('claude', old)
        self.active.add(image)
        before = self.manager.config_path.read_bytes()
        for target in (new, None):
            with self.assertRaisesRegex(ValueError, '仍在运行'):
                self.select('claude', target, previous=old)
        self.active.clear()
        with patch.object(self.manager.desktop_logins, 'pending', return_value=True):
            with self.assertRaisesRegex(ValueError, '登录'):
                self.select('claude', new, previous=old)
        with self.assertRaisesRegex(ValueError, '已变更'):
            self.select('claude', new)
        self.assertEqual(before, self.manager.config_path.read_bytes())
        with patch.object(self.manager, '_save_client_settings', side_effect=OSError('full')):
            with self.assertRaises(OSError):
                self.select('claude', new, previous=old)
        self.assertEqual(self.paths()['claude', '']['application'], str(old))
        self.select('claude', new, previous=old)
        self.assertEqual(self.paths()['claude', '']['application'], str(new))

    @unittest.skipIf(os.name == 'nt', 'Windows junctions use separate native fixtures')
    def test_active_alias_and_selected_program_match_without_changing_the_live_process(self):
        app, image = self.bundle('target', BUNDLE_IDS['claude'])
        alias = self.root/'origin.app'
        alias.symlink_to(app, target_is_directory=True)
        self.manager.config['discovered']['claude'].update(
            installed=True, application=str(alias), executable=str(alias/'Contents/MacOS'/image.name))
        self.active.add(image)
        self.select('claude', alias)
        self.assertEqual(self.paths()['claude', '']['application'], str(app))
        self.assertFalse(self.paths()['claude', '']['missing'])

    def test_account_panel_and_default_program_editor_share_the_same_selection(self):
        app, image = self.bundle('alias', BUNDLE_IDS['codex'])
        Accounts.control(self.accounts, {'action': 'configure', 'desktopExecutable': str(app)})
        self.assertEqual(self.paths()['codex', '']['application'], str(image))
        self.active.add(image)
        with self.assertRaisesRegex(ValueError, '仍在运行'):
            Accounts.control(self.accounts, {'action': 'scanDesktop'})
        another, _ = self.bundle('different', BUNDLE_IDS['codex'])
        with self.assertRaisesRegex(ValueError, '仍在运行'):
            self.select('codex', another, previous=image)
        self.active.clear()
        self.accounts.save.side_effect = OSError('failed')
        with self.assertRaises(OSError):
            self.select('codex', another, previous=image)
        self.assertEqual(self.accounts.index['desktopExecutable'], str(image))

    def test_strict_local_payload_provider_identity_and_no_interpreters(self):
        app, _ = self.bundle('fake', BUNDLE_IDS['claude'])
        before = self.manager.config_path.read_bytes()
        for value in ([], True, '', 'a/b', '//network/file', str(app)+'\n', str(app)+' --flag',
                      str(app/'Contents/Info.plist'), str(app)):
            with self.assertRaises(ValueError):
                self.select('codex', value)
        for family, surface in (('antigravity','app'), ('zcode',''), ('claude','ide'), ('ssh','')):
            with self.assertRaises(ValueError):
                self.select(family, app, surface)
        with self.assertRaises(ValueError):
            self.select('claude', app, entry='other')
        self.assertEqual(before, self.manager.config_path.read_bytes())
        self.accounts.save.assert_not_called()

    def test_windows_registration_only_follows_the_same_package_and_single_gui(self):
        old = self.root/'old/Claude.exe'
        new = self.root/'new/Claude.exe'
        for path in (old, new):
            path.parent.mkdir()
            path.write_bytes(b'not executed')
        identity = {'packageFamilyName':'Claude_fixture', 'applicationUserModelId':'Claude_fixture!App'}
        prefs = {'claudeApplication':str(old), 'claudeInstallation':{**identity, 'executable':str(old)}}
        def scan(*records):
            with patch.object(windows, 'registered_candidates', side_effect=lambda p, _: records if p == 'claude' else []):
                return discover_clients(prefs, platform='win32', home=self.home, env={}, windows_inventory={})['claude']
        entry = {'executable':str(new), **identity}
        self.assertEqual(scan(entry)['replacesExecutable'], str(old))
        self.assertEqual(scan({**entry,'applicationUserModelId':'Claude_fixture!Other'})['executable'], str(old))
        self.assertEqual(scan(entry, {**entry,'executable':str(old)})['executable'], str(old))

    @unittest.skipIf(os.name == 'nt', 'POSIX execution modes')
    def test_linux_manual_selection_requires_a_native_gui_image(self):
        program = self.root/'claude-desktop'
        with patch.object(sys, 'platform', 'linux'):
            for payload in (b'#!/bin/sh\n', b'\x7fELF'):
                program.write_bytes(payload)
                program.chmod(0o700)
                with self.assertRaises(ValueError):
                    validate_application(str(program), 'claude', '')
            (self.root/'resources').mkdir()
            (self.root/'resources/app.asar').touch()
            self.assertEqual(validate_application(str(program), 'claude', '')[1], str(program))
            with self.assertRaises(ValueError):
                validate_application(str(program), 'deepseek', '')
