import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import bridge.features.network.interfaces as interfaces
import bridge.platforms.linux.interfaces as linux_interfaces
from bridge.platforms.linux import desktop as linux_desktop
from bridge.clients.codex.catalog import Catalog
from bridge.features.sessions.create import CreationError, open_in_desktop


class LinuxTests(unittest.TestCase):
    @unittest.skipUnless(os.name == 'posix', 'synthetic /proc symlinks')
    def test_deleted_desktop_image_remains_visible_only_for_its_exact_path_and_uid(self):
        with tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1]/'.tmp') as folder:
            root = Path(folder).resolve()
            expected = root/'old-version'/'desktop'
            processes = [root/str(pid) for pid in (123, 124, 125)]
            for process, image in zip(processes, (expected, root/'other-version'/'desktop', expected)):
                process.mkdir(); (process/'exe').symlink_to(str(image)+' (deleted)')
                (process/'cmdline').write_bytes(b'desktop\0--profile\0fixture\0')
            stat = Path.stat
            def owner(path, *args, **kwargs):
                return SimpleNamespace(st_uid=os.getuid()+1) if path == processes[2] else stat(path, *args, **kwargs)
            with patch.object(Path, 'iterdir', return_value=processes), \
                 patch.object(Path, 'stat', autospec=True, side_effect=owner), \
                 patch.object(linux_desktop.os, 'readlink', wraps=os.readlink) as readlink:
                state = {'pids': [], 'commands': {}}
                linux_desktop.inventory({}, lambda image: state if image == expected else None)
                self.assertEqual(state, {'pids': [123], 'commands': {123: 'desktop --profile fixture'}})
                self.assertEqual(linux_desktop.processes(lambda image: image == expected), [123])
                marked = {int(process.name): str(image) for process, image in
                          linux_desktop._process_rows(preserve_deleted_marker=True)}
                self.assertEqual(marked, {
                    123: str(expected)+' (deleted)',
                    124: str(root/'other-version'/'desktop')+' (deleted)',
                })
                self.assertNotIn(processes[2]/'exe', [call.args[0] for call in readlink.call_args_list])

    @unittest.skipUnless(os.name == 'posix', 'synthetic /proc symlinks')
    def test_live_images_remain_visible_but_relative_or_disappearing_images_do_not(self):
        with tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1]/'.tmp') as folder:
            root = Path(folder).resolve(); image = root/'desktop'; image.touch()
            processes = [root/str(pid) for pid in (123, 124, 125)]
            for process in processes: process.mkdir()
            (processes[0]/'exe').symlink_to(image)
            relative = processes[1]/'relative'; relative.touch()
            (processes[1]/'exe').symlink_to('relative')
            with patch.object(Path, 'iterdir', return_value=processes):
                self.assertEqual(list(linux_desktop._process_rows()), [(processes[0], image)])

    def test_ubuntu_chatgpt_package_layout(self):
        runtime = Path('/usr/lib/chatgpt/resources/codex')
        with patch('bridge.clients.codex.catalog.sys.platform', 'linux'), \
                patch('bridge.clients.codex.catalog.shutil.which', return_value=None), \
                patch.object(Path, 'is_file', autospec=True, side_effect=lambda path: path == runtime), \
                patch('bridge.clients.codex.catalog.os.access', return_value=True):
            self.assertEqual(Catalog.find_runtime(), runtime)

    def test_bundled_runtime_precedes_path_cli(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            launcher = root / 'chatgpt'
            launcher.touch()
            runtime = root / 'resources/codex-cli/bin/codex'
            runtime.parent.mkdir(parents=True)
            runtime.touch()
            with patch('bridge.clients.codex.catalog.sys.platform', 'linux'), \
                    patch('bridge.clients.codex.catalog.shutil.which', side_effect=lambda name: str(launcher) if name == 'chatgpt' else '/cli/codex'), \
                    patch('bridge.clients.codex.catalog.os.access', return_value=True):
                self.assertEqual(Catalog.find_runtime(), runtime.resolve())

    def test_runtime_fallback_and_missing_install(self):
        with patch('bridge.clients.codex.catalog.sys.platform', 'linux'), patch.object(Path, 'is_file', return_value=False):
            with patch('bridge.clients.codex.catalog.shutil.which', side_effect=lambda name: '/cli/codex' if name == 'codex' else None):
                self.assertEqual(Catalog.find_runtime(), Path('/cli/codex'))
            with patch('bridge.clients.codex.catalog.shutil.which', return_value=None):
                self.assertIsNone(Catalog.find_runtime())

    @unittest.skipIf(os.name == 'nt', 'POSIX executable permissions and symlinks')
    def test_symlinked_launcher_and_executable_permissions(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            launcher = root / 'app/chatgpt'
            launcher.parent.mkdir()
            launcher.touch()
            link = root / 'chatgpt'
            link.symlink_to(launcher)
            runtime = root / 'app/resources/codex'
            runtime.parent.mkdir()
            runtime.touch()
            is_file = Path.is_file
            with patch('bridge.clients.codex.catalog.shutil.which', side_effect=lambda name: str(link) if name == 'chatgpt' else None), \
                    patch.object(Path, 'is_file', autospec=True,
                                 side_effect=lambda path: is_file(path) if root in path.parents else False):
                runtime.chmod(0o600)
                self.assertIsNone(Catalog.find_linux_runtime())
                runtime.chmod(0o700)
                self.assertEqual(Catalog.find_linux_runtime(), runtime.resolve())

    def test_desktop_link_is_literal_and_keeps_remote_host(self):
        tid = '11111111-1111-4111-8111-111111111111'
        with patch('bridge.features.sessions.create.sys.platform', 'linux'), patch('bridge.features.sessions.create.subprocess.run') as opened:
            open_in_desktop(tid, 'remote host&value')
            self.assertEqual(opened.call_args.args[0],
                             ['xdg-open', 'codex://threads/' + tid + '?hostId=remote+host%26value'])
            self.assertTrue(opened.call_args.kwargs['check'])
            with self.assertRaises(ValueError):
                open_in_desktop('invalid', 'local')
            self.assertEqual(opened.call_count, 1)

    def test_missing_handler_and_timeout_are_actionable(self):
        tid = '11111111-1111-4111-8111-111111111111'
        for error in (FileNotFoundError(), subprocess.CalledProcessError(3, 'xdg-open'),
                      subprocess.TimeoutExpired('xdg-open', 10)):
            with self.subTest(error=error), patch('bridge.features.sessions.create.sys.platform', 'linux'), \
                    patch('bridge.features.sessions.create.subprocess.run', side_effect=error):
                with self.assertRaisesRegex(CreationError, 'xdg-open'):
                    open_in_desktop(tid, 'local')

    def test_linux_interfaces_do_not_depend_on_hostname_dns(self):
        data = [{'addr_info': [{'family': 'inet', 'local': ip} for ip in
                              ('127.0.0.1', '192.168.1.7', '172.16.1.2', '192.168.1.7', '0.0.0.0')]}]
        with patch.object(linux_interfaces.shutil, 'which', return_value='/usr/sbin/ip'), \
                patch.object(linux_interfaces.subprocess, 'run',
                             return_value=subprocess.CompletedProcess([], 0, json.dumps(data))) as command:
            rows = linux_interfaces.enumerate_interfaces()
            self.assertEqual(interfaces.eligible_lan_addresses(rows), ['172.16.1.2', '192.168.1.7'])
            self.assertEqual(command.call_args.args[0], ['/usr/sbin/ip', '-j', '-4', 'address', 'show', 'up'])


    def test_ip_failures_fail_closed_without_dns_guessing(self):
        for value in ('invalid json', '{}', '[null]'):
            with self.subTest(value=value), \
                    patch.object(linux_interfaces.subprocess, 'run',
                                 return_value=subprocess.CompletedProcess([], 0, value)):
                self.assertEqual(interfaces.eligible_lan_addresses(linux_interfaces.enumerate_interfaces()), [])

    def test_default_route_parses_per_line_with_bounds_checks(self):
        with patch.object(linux_interfaces.shutil, 'which', return_value='/usr/sbin/ip'):
            multi = 'default dev wg0 scope link metric 50\ndefault via 192.168.1.1 dev eth0 proto dhcp metric 100\n'
            with patch.object(linux_interfaces.subprocess, 'run',
                              return_value=subprocess.CompletedProcess([], 0, multi)):
                self.assertEqual(linux_interfaces.default_route(), {'type': 'default', 'interface': 'wg0'})
            normal = 'default via 10.0.0.1 dev enp0s3 proto dhcp metric 100\n'
            with patch.object(linux_interfaces.subprocess, 'run',
                              return_value=subprocess.CompletedProcess([], 0, normal)):
                self.assertEqual(linux_interfaces.default_route(),
                                 {'type': 'default', 'interface': 'enp0s3', 'gateway': '10.0.0.1'})
            for malformed in ('default dev\n', 'default via\n', '', '10.0.0.0/24 dev eth0\n'):
                with self.subTest(malformed=malformed), patch.object(
                        linux_interfaces.subprocess, 'run',
                        return_value=subprocess.CompletedProcess([], 0, malformed)):
                    self.assertEqual(linux_interfaces.default_route(), {'type': 'default'})

    @unittest.skipUnless(os.name == 'posix', 'POSIX executables and symlinks')
    def test_discovery_never_accepts_env_or_shell_wrappers_from_desktop_entries(self):
        from bridge.platforms.linux import discovery as linux_discovery

        with tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1]/'.tmp') as folder:
            root = Path(folder).resolve()
            apps = root/'applications'
            apps.mkdir()
            wrappers = []
            for name in ('env', 'sh', 'bash'):
                wrapper = root/name
                wrapper.write_bytes(b'\x7fELFwrapper')
                wrapper.chmod(0o755)
                wrappers.append(wrapper)
                for provider in ('codex', 'claude', 'deepseek', 'zcode', 'antigravity'):
                    self.assertIsNone(linux_discovery.candidate(wrapper, provider))
            # Symlink named sh pointing to dash (Ubuntu /bin/sh -> dash layout) must also be rejected.
            dash = root/'dash'
            dash.write_bytes(b'\x7fELFdash')
            dash.chmod(0o755)
            sh_link = root/'sh-dir'/'sh'
            sh_link.parent.mkdir()
            sh_link.symlink_to(dash)
            self.assertIsNone(linux_discovery.candidate(sh_link, 'codex'))

            (apps/'codex.desktop').write_text(
                f'[Desktop Entry]\nType=Application\nName=Codex\nExec={wrappers[0]} "CODEX_HOME=/tmp/h" /opt/Codex/Codex\n',
                encoding='utf-8',
            )
            (apps/'chatgpt.desktop').write_text(
                f'[Desktop Entry]\nType=Application\nName=ChatGPT\nExec={wrappers[1]} -c "/opt/ChatGPT/ChatGPT"\n',
                encoding='utf-8',
            )
            (apps/'bash.desktop').write_text(
                f'[Desktop Entry]\nType=Application\nName=Codex\nExec={wrappers[2]} -c "/opt/Codex/Codex"\n',
                encoding='utf-8',
            )
            found = list(linux_discovery.candidates(
                'codex', ('Codex', 'ChatGPT'), root,
                {'PATH': '', 'XDG_DATA_HOME': str(root), 'XDG_DATA_DIRS': str(root/'empty')},
            ))
            for wrapper in wrappers:
                self.assertNotIn(wrapper, found)

    def test_desktop_commands_handles_oserror_and_unicode_errors(self):
        with tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1]/'.tmp') as folder:
            proc = Path(folder).resolve()
            (proc/'101').mkdir()
            (proc/'101'/'cmdline').write_bytes(b'/opt/app\0--flag\0')
            (proc/'102').mkdir()
            (proc/'102'/'cmdline').write_bytes(b'\xff\xfeinvalid')
            real_read_bytes = Path.read_bytes

            def fake_read_bytes(path):
                if path == proc/'103'/'cmdline':
                    raise PermissionError('non-dumpable')
                if path == proc/'104'/'cmdline':
                    raise ProcessLookupError('exited')
                return real_read_bytes(path)

            with patch.object(linux_desktop, 'Path', side_effect=lambda v: proc if str(v) == '/proc' else Path(v)), \
                    patch.object(Path, 'read_bytes', autospec=True, side_effect=fake_read_bytes):
                self.assertEqual(linux_desktop.commands([101, 102, 103, 104, 105]), {101: '/opt/app --flag'})

    @unittest.skipUnless(os.name == 'posix', 'POSIX permissions')
    def test_codex_launch_uses_explicit_utf8_for_desktop_entry(self):
        from bridge.platforms.linux import codex_launch

        with tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1]/'.tmp') as folder:
            root = Path(folder).resolve()
            app = root/'opt/Codex/Codex'
            (app.parent/'resources').mkdir(parents=True)
            app.write_bytes(b'\x7fELFcodex')
            app.chmod(0o755)
            (app.parent/'resources/app.asar').write_bytes(b'asar')
            launcher = root/'launcher'
            launcher.write_text('#!/bin/sh\n', encoding='utf-8')
            launcher.chmod(0o755)
            data_home = root/'share'
            apps = data_home/'applications'
            apps.mkdir(parents=True)
            entry_path = apps/'codex.desktop'
            entry_path.write_text(
                f'[Desktop Entry]\nType=Application\nName=Codex 中文名称\nExec="{app}" %U\n',
                encoding='utf-8',
            )
            real_fdopen = codex_launch.os.fdopen
            fdopen_encodings = []

            def spy_fdopen(fd, mode='r', *args, **kwargs):
                fdopen_encodings.append(kwargs.get('encoding'))
                return real_fdopen(fd, mode, *args, **kwargs)

            with patch.dict(os.environ, {'XDG_DATA_HOME': str(data_home), 'XDG_DATA_DIRS': str(root/'empty')}), \
                    patch.object(codex_launch.os, 'fdopen', side_effect=spy_fdopen):
                codex_launch.install(app, root/'home', launcher)
                # Second call exercises the target.read_text(encoding='utf-8') == content idempotency check.
                codex_launch.install(app, root/'home', launcher)
            self.assertEqual(fdopen_encodings, ['utf-8'])
            written = entry_path.read_text(encoding='utf-8')
            self.assertIn('Codex 中文名称', written)
            self.assertIn('/usr/bin/env ', written)
