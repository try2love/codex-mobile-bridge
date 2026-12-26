"""Tests for Antigravity platform process filtering, endpoint caching, and LS RPC lock separation."""
import http.client
import io
import json
import os
from pathlib import Path
import plistlib
import struct
import sys
import tempfile
import threading
import unittest
from unittest import mock

from bridge.clients.antigravity.cli_session import AntigravityCli
from bridge.clients.errors import BridgeUnavailable
from bridge.platforms import antigravity as native


ROOT = Path(__file__).resolve().parents[1]


class AntigravityPerfPlatformTests(unittest.TestCase):
    def setUp(self):
        native.invalidate_endpoint_cache()
        self.addCleanup(native.invalidate_endpoint_cache)
        self.temp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(self.temp.cleanup)
        self.home = Path(self.temp.name) / 'home'
        self.home.mkdir()

    def _make_darwin_bundle(self, surface='app'):
        root = self.home / ('Antigravity IDE.app' if surface == 'ide' else 'Antigravity.app')
        (root / 'Contents/MacOS').mkdir(parents=True)
        (root / 'Contents/MacOS/Antigravity').write_bytes(b'fixture')
        identifier = 'com.google.antigravity' + ('-ide' if surface == 'ide' else '')
        (root / 'Contents/Info.plist').write_bytes(plistlib.dumps({
            'CFBundleIdentifier': identifier,
            'CFBundleExecutable': 'Antigravity',
        }))
        server = root / 'Contents/Resources/bin/language_server'
        server.parent.mkdir(parents=True)
        server.write_bytes(b'fixture')
        return server

    def test_fast_basename_filter_skips_resolve_and_proc_env_for_unrelated_processes(self):
        unrelated = [
            '/usr/bin/python3',
            '/usr/bin/bash (deleted)',
            '/opt/node/bin/node',
            '/home/user/.local/bin/agy-helper',
            '/tmp/not_language_server',
            '',
            None,
        ]
        with mock.patch.object(native.sys, 'platform', 'linux'), \
                mock.patch.object(native, '_proc_env', side_effect=AssertionError('must not read /proc/environ')), \
                mock.patch.object(native, 'installation', side_effect=AssertionError('must not inspect installation')), \
                mock.patch.object(native, '_unpacked_root_verified', side_effect=AssertionError('must not scan unpacked root')), \
                mock.patch.object(native.Path, 'resolve', side_effect=AssertionError('must not resolve unrelated path')):
            for idx, image in enumerate(unrelated, start=100):
                self.assertFalse(native._trusted_image(image, pid=idx))
                self.assertFalse(native._trusted_directory_image(image))
                self.assertFalse(native._trusted_appimage_runtime(image, idx))

        # Matching basename still runs full trust checks and rejects untrusted locations.
        forged_ls = self.home / 'tmp/language_server_linux_x64'
        forged_ls.parent.mkdir(parents=True)
        forged_ls.write_bytes(b'forged')
        self.assertFalse(native._trusted_image(forged_ls, pid=None))
        self.assertFalse(native._trusted_image(f'{forged_ls} (deleted)', pid=None))

    def test_endpoint_cache_hit_revalidation_expiry_and_invalidation(self):
        image = self._make_darwin_bundle('app')
        log = self.home / 'Library/Logs/Antigravity/language_server.log'
        log.parent.mkdir(parents=True)
        log.write_text('Language server listening on random port at 12345 for HTTP\n')
        args = ['--standalone', '--app_data_dir', 'antigravity', '--csrf_token', 'a' * 32]
        identity = {'pid': 123, 'uid': 1, 'image': str(image), 'birth': [1, 2]}
        clock = [100.0]

        with mock.patch.object(native.sys, 'platform', 'darwin'), \
                mock.patch.object(Path, 'home', return_value=self.home), \
                mock.patch.object(native.time, 'monotonic', side_effect=lambda: clock[0]), \
                mock.patch.object(native, '_candidates', return_value=[(123, args)]) as candidates, \
                mock.patch.object(native, '_identity', return_value=identity) as ident_mock, \
                mock.patch.object(native, '_listener', return_value=True) as listener_mock, \
                mock.patch.object(native, '_log_ports', wraps=native._log_ports) as log_ports_mock:
            first = native.endpoint('app', self.home)
            self.assertEqual(first['address'], 'http://127.0.0.1:12345')
            self.assertEqual(candidates.call_count, 1)
            self.assertEqual(log_ports_mock.call_count, 1)

            # Mutating returned dict must not pollute cache.
            first['token'] = 'mutated'
            first['identity']['pid'] = 999

            # Within TTL: cache hit does O(1) _identity + _listener revalidation without _candidates/_log_ports.
            clock[0] = 101.5
            second = native.endpoint('app', self.home)
            self.assertEqual(second['token'], 'a' * 32)
            self.assertEqual(second['identity']['pid'], 123)
            self.assertEqual(candidates.call_count, 1)
            self.assertEqual(log_ports_mock.call_count, 1)
            self.assertGreaterEqual(ident_mock.call_count, 3)
            self.assertGreaterEqual(listener_mock.call_count, 2)

            # expected_identity mismatch clears cache and forces full scan.
            third = native.endpoint('app', self.home, expected_identity={'pid': 999})
            self.assertEqual(third['identity']['pid'], 123)
            self.assertEqual(candidates.call_count, 2)

            # TTL expiration clears cache and forces full scan.
            clock[0] = 106.0
            native.endpoint('app', self.home)
            self.assertEqual(candidates.call_count, 3)

            # Surface-scoped invalidation clears only that surface.
            native.invalidate_endpoint_cache('ide')
            clock[0] = 106.5
            native.endpoint('app', self.home)
            self.assertEqual(candidates.call_count, 3)

            native.invalidate_endpoint_cache('app')
            native.endpoint('app', self.home)
            self.assertEqual(candidates.call_count, 4)

    def test_endpoint_cache_invalidates_when_process_identity_or_listener_changes(self):
        image = self._make_darwin_bundle('app')
        log = self.home / 'Library/Logs/Antigravity/language_server.log'
        log.parent.mkdir(parents=True)
        log.write_text('Language server listening on random port at 12345 for HTTP\n')
        args = ['--standalone', '--app_data_dir', 'antigravity', '--csrf_token', 'b' * 32]
        old_identity = {'pid': 123, 'uid': 1, 'image': str(image), 'birth': [1, 2]}
        new_identity = {'pid': 456, 'uid': 1, 'image': str(image), 'birth': [3, 4]}

        state = {'candidates': [(123, args)], 'ident': old_identity, 'listener': True}
        with mock.patch.object(native.sys, 'platform', 'darwin'), \
                mock.patch.object(Path, 'home', return_value=self.home), \
                mock.patch.object(native, '_candidates', side_effect=lambda: list(state['candidates'])) as candidates, \
                mock.patch.object(native, '_identity', side_effect=lambda pid: state['ident']), \
                mock.patch.object(native, '_listener', side_effect=lambda pid, port, img: state['listener']):
            ep1 = native.endpoint('app', self.home)
            self.assertEqual(ep1['identity']['pid'], 123)
            self.assertEqual(candidates.call_count, 1)

            # Process generation changed -> cache revalidation fails -> full scan picks up new PID.
            state['candidates'] = [(456, args)]
            state['ident'] = new_identity
            ep2 = native.endpoint('app', self.home)
            self.assertEqual(ep2['identity']['pid'], 456)
            self.assertEqual(candidates.call_count, 2)

            # Listener disappeared -> cache revalidation fails -> full scan raises ValueError.
            state['listener'] = False
            with self.assertRaises(ValueError):
                native.endpoint('app', self.home)
            self.assertEqual(candidates.call_count, 3)

    def test_endpoint_cache_isolates_monkeypatched_probe_functions(self):
        image = self._make_darwin_bundle('app')
        log = self.home / 'Library/Logs/Antigravity/language_server.log'
        log.parent.mkdir(parents=True)
        log.write_text('Language server listening on random port at 12345 for HTTP\n')
        args = ['--standalone', '--app_data_dir', 'antigravity', '--csrf_token', 'c' * 32]
        identity = {'pid': 123, 'uid': 1, 'image': str(image), 'birth': [1, 2]}

        with mock.patch.object(native.sys, 'platform', 'darwin'), \
                mock.patch.object(Path, 'home', return_value=self.home), \
                mock.patch.object(native, '_candidates', return_value=[(123, args)]) as cand1, \
                mock.patch.object(native, '_identity', return_value=identity), \
                mock.patch.object(native, '_listener', return_value=True):
            self.assertEqual(native.endpoint('app', self.home)['address'], 'http://127.0.0.1:12345')
            self.assertEqual(cand1.call_count, 1)

        # New mock context with same surface/home/identity must not reuse stale entry across patches.
        log.write_text('Language server listening on random port at 23456 for HTTP\n')
        with mock.patch.object(native.sys, 'platform', 'darwin'), \
                mock.patch.object(Path, 'home', return_value=self.home), \
                mock.patch.object(native, '_candidates', return_value=[(123, args)]) as cand2, \
                mock.patch.object(native, '_identity', return_value=identity), \
                mock.patch.object(native, '_listener', return_value=True):
            self.assertEqual(native.endpoint('app', self.home)['address'], 'http://127.0.0.1:23456')
            self.assertEqual(cand2.call_count, 1)

    def test_detail_lookup_is_request_local_and_all_network_calls_still_verify_both_edges(self):
        cli = AntigravityCli(self.home)
        def lookup(surface, home):
            return {'address': 'http://127.0.0.1:12345', 'token': 'fixture', 'surface': surface,
                    'identity': {'pid': 1 if surface == 'app' else 2}}
        with mock.patch('bridge.clients.antigravity.cli_session.endpoint', side_effect=lookup) as discover, \
                mock.patch('bridge.clients.antigravity.cli_session.verify_endpoint') as verify, \
                mock.patch.object(cli._opener, 'open', side_effect=lambda *a, **kw: io.BytesIO(b'{}')) as opened:
            with cli.detail_scope():
                self.assertTrue(cli.available())
                for _ in range(3):
                    self.assertEqual(cli.source_identity(), {'pid': 1})
                self.assertEqual(discover.call_count, 1)
                start = verify.call_count
                cli.call_ls_rpc('GetUserStatus')
                cli.call_ls_rpc('GetAllCascadeTrajectories')
                self.assertEqual(verify.call_count - start, 4)
                self.assertEqual(discover.call_count, 1)
                self.assertEqual(cli.source_identity('ide'), {'pid': 2})
                self.assertEqual(discover.call_count, 2)
                worker = threading.Thread(target=cli.available)
                worker.start()
                worker.join(2)
                self.assertEqual(discover.call_count, 3)
                cli.call_ls_rpc('SendUserCascadeMessage')
                self.assertEqual(discover.call_count, 4)
                verify.side_effect = ValueError('listener replaced')
                with self.assertRaises(BridgeUnavailable):
                    cli.call_ls_rpc('GetUserStatus')
                verify.side_effect = None
                self.assertEqual(opened.call_count, 3)
                self.assertTrue(cli.available())
                self.assertEqual(discover.call_count, 5)
            self.assertTrue(cli.available())
            self.assertEqual(discover.call_count, 6)

    def test_readonly_rpcs_are_not_blocked_by_inflight_write_lock_and_writes_stay_serialized(self):
        cli = AntigravityCli(self.home)
        target = {'address': 'http://127.0.0.1:12345', 'token': 'tok', 'identity': {'pid': 1}, 'surface': 'app'}

        write_entered = threading.Event()
        release_write = threading.Event()
        second_write_entered = threading.Event()
        read_results = {}

        def fake_open(request, timeout=8):
            method = request.full_url.rsplit('/', 1)[-1]
            if method == 'SendUserCascadeMessage':
                if not write_entered.is_set():
                    write_entered.set()
                    self.assertTrue(release_write.wait(timeout=5.0))
                else:
                    second_write_entered.set()
                body = b'{}'
            elif method == 'GetUserStatus':
                body = json.dumps({'userStatus': {'email': 'ks@example.com'}}).encode()
            elif method == 'GetAllCascadeTrajectories':
                body = json.dumps({'trajectorySummaries': {}}).encode()
            elif method == 'RetrieveUserQuotaSummary':
                body = json.dumps({'response': {'groups': []}}).encode()
            elif method == 'GetCascadeTrajectory':
                body = json.dumps({'trajectory': {'steps': []}}).encode()
            elif method == 'GetCascadeTrajectoryGeneratorMetadata':
                body = json.dumps({'generatorMetadata': []}).encode()
            elif method == 'GetSlashCommands':
                body = json.dumps({'commands': []}).encode()
            elif method == 'ListBackgroundTasks':
                body = json.dumps({'tasks': []}).encode()
            else:
                body = b'{}'
            return io.BytesIO(body)

        with mock.patch('bridge.clients.antigravity.cli_session.endpoint', return_value=target), \
                mock.patch('bridge.clients.antigravity.cli_session.verify_endpoint'), \
                mock.patch.object(cli._opener, 'open', side_effect=fake_open):
            t_write1 = threading.Thread(target=lambda: cli.send_user_message('cid-1', 'hello'))
            t_write1.start()
            self.assertTrue(write_entered.wait(timeout=2.0))

            # Second write MUST block behind first write's self._lock.
            t_write2 = threading.Thread(target=lambda: cli.send_user_message('cid-2', 'world'))
            t_write2.start()
            self.assertFalse(second_write_entered.wait(timeout=0.05))

            # All read-only RPCs and high-level read methods MUST complete while write1 holds self._lock.
            for method in (
                'GetUserStatus',
                'RetrieveUserQuotaSummary',
                'GetAllCascadeTrajectories',
                'GetCascadeTrajectory',
                'GetCascadeTrajectoryGeneratorMetadata',
                'GetSlashCommands',
                'ListBackgroundTasks',
            ):
                read_results[method] = cli.call_ls_rpc(method, {})
            self.assertEqual(read_results['GetUserStatus']['userStatus']['email'], 'ks@example.com')
            self.assertEqual(cli.waiting_state_by_cid(surface='app'), ({}, set()))
            self.assertEqual(cli.quota_snapshot(surface='app')['status'], 'ready')
            self.assertEqual(cli.user_status(surface='app', refresh=True)['email'], 'ks@example.com')

            # Second write still hasn't bypassed lock before first write finishes.
            self.assertFalse(second_write_entered.is_set())
            release_write.set()
            t_write1.join(timeout=2.0)
            t_write2.join(timeout=2.0)
            self.assertTrue(second_write_entered.is_set())

    def test_prewrite_user_status_refresh_bypasses_display_cache_and_rpc_error_invalidates_endpoint(self):
        cli = AntigravityCli(self.home)
        target = {'address': 'http://127.0.0.1:12345', 'token': 'tok', 'identity': {'pid': 1}, 'surface': 'app'}
        emails = ['first@example.com', 'switched@example.com']

        def fake_open(request, timeout=8):
            resp = mock.MagicMock()
            resp.__enter__.return_value.read.return_value = json.dumps({
                'userStatus': {'email': emails.pop(0)}
            }).encode()
            return resp

        with mock.patch('bridge.clients.antigravity.cli_session.endpoint', return_value=target), \
                mock.patch('bridge.clients.antigravity.cli_session.verify_endpoint'), \
                mock.patch.object(cli._opener, 'open', side_effect=fake_open) as opened:
            self.assertEqual(cli.user_status('app')['email'], 'first@example.com')
            # Cached display read does not re-hit RPC.
            self.assertEqual(cli.user_status('app')['email'], 'first@example.com')
            self.assertEqual(opened.call_count, 1)
            # 0f8a54ad invariant: refresh=True bypasses display cache and reads native GetUserStatus.
            self.assertEqual(cli.user_status('app', refresh=True)['email'], 'switched@example.com')
            self.assertEqual(opened.call_count, 2)

        # RPC failure invalidates endpoint cache and never retries writes.
        with mock.patch('bridge.clients.antigravity.cli_session.endpoint', return_value=target), \
                mock.patch('bridge.clients.antigravity.cli_session.verify_endpoint'), \
                mock.patch('bridge.clients.antigravity.cli_session.invalidate_endpoint_cache') as inv, \
                mock.patch.object(cli._opener, 'open', side_effect=OSError('conn reset')) as opened:
            with self.assertRaises(BridgeUnavailable):
                cli.call_ls_rpc('SendUserCascadeMessage', {'cascade_id': 'cid'})
            self.assertEqual(opened.call_count, 1)
            inv.assert_called_once_with('app')

    def test_endpoint_negative_cache_ttl_invalidation_and_monkeypatch_isolation(self):
        clock = [200.0]
        with mock.patch.object(native.sys, 'platform', 'darwin'), \
                mock.patch.object(Path, 'home', return_value=self.home), \
                mock.patch.object(native.time, 'monotonic', side_effect=lambda: clock[0]), \
                mock.patch.object(native, '_candidates', return_value=[]) as candidates:
            with self.assertRaises(ValueError):
                native.endpoint('ide', self.home)
            self.assertEqual(candidates.call_count, 1)

            # Within negative TTL (2s): skips full _candidates scan.
            clock[0] = 201.2
            with self.assertRaises(ValueError):
                native.endpoint('ide', self.home)
            self.assertEqual(candidates.call_count, 1)

            # invalidate_endpoint_cache('app') does not clear 'ide' negative cache.
            native.invalidate_endpoint_cache('app')
            with self.assertRaises(ValueError):
                native.endpoint('ide', self.home)
            self.assertEqual(candidates.call_count, 1)

            # invalidate_endpoint_cache('ide') clears negative cache immediately.
            native.invalidate_endpoint_cache('ide')
            with self.assertRaises(ValueError):
                native.endpoint('ide', self.home)
            self.assertEqual(candidates.call_count, 2)

            # Expired negative TTL triggers fresh scan.
            clock[0] = 204.0
            with self.assertRaises(ValueError):
                native.endpoint('ide', self.home)
            self.assertEqual(candidates.call_count, 3)

        # Monkeypatching _candidates breaks negative cache isolation cleanly.
        with mock.patch.object(native.sys, 'platform', 'darwin'), \
                mock.patch.object(Path, 'home', return_value=self.home), \
                mock.patch.object(native.time, 'monotonic', side_effect=lambda: clock[0]), \
                mock.patch.object(native, '_candidates', return_value=[]) as candidates2:
            with self.assertRaises(ValueError):
                native.endpoint('ide', self.home)
            self.assertEqual(candidates2.call_count, 1)

    @unittest.skipUnless(os.name == 'posix', 'AppImage fixture requires POSIX symlinks')
    @mock.patch.object(sys, 'platform', 'linux')
    def test_appimage_runtime_trust_cache_avoids_repeat_env_and_type2_while_detecting_changes(self):
        from bridge.platforms.linux import appimage as linux_appimage

        image = self.home / 'Applications/Antigravity.AppImage'
        image.parent.mkdir(parents=True)
        image.write_bytes(b'\x7fELF\x02\x01\x01\x00AI\x02fixture')
        image.chmod(0o755)
        appdir = Path(self.temp.name) / 'appimage_extracted_cache_test'
        appdir.mkdir()
        (appdir / 'antigravity').write_bytes(b'fixture')
        meta = json.dumps({'name': 'antigravity', 'productName': 'Antigravity', 'version': '2.38.0'}).encode()
        idx = json.dumps({'files': {'package.json': {'size': len(meta), 'offset': '0'}}}).encode()
        (appdir / 'resources').mkdir()
        (appdir / 'resources/app.asar').write_bytes(
            struct.pack('<4I', 4, 8 + len(idx), 4 + len(idx), len(idx)) + idx + meta
        )
        raw_server = str(appdir / 'resources/bin/language_server') + ' (deleted)'

        proc = Path(self.temp.name) / 'appimage-cache-proc'
        for pid, parent, exe_target, env_bytes in (
            (50, 1, str(image), b''),
            (51, 50, str(appdir / 'antigravity') + ' (deleted)', b''),
            (52, 51, raw_server, f'APPIMAGE={image}\0APPDIR={appdir}\0'.encode()),
        ):
            pdir = proc / str(pid)
            pdir.mkdir(parents=True)
            (pdir / 'stat').write_text(f'{pid} (fixture) S {parent} ' + ' '.join(['0'] * 17) + f' {pid}0 0')
            (pdir / 'exe').symlink_to(exe_target)
            (pdir / 'environ').write_bytes(env_bytes)

        def map_proc(value):
            text = str(value)
            if text == '/proc':
                return proc
            if text.startswith('/proc/'):
                return proc / text[len('/proc/'):]
            return Path(text)

        desktop_entry = {'name': 'Antigravity', 'exec': 'AppRun %U', 'type': 'Application', 'startupwmclass': 'Antigravity', 'x-appimage-version': '2.38.0'}
        with mock.patch.object(linux_appimage, 'is_type2', return_value=True) as is_type2_mock, \
                mock.patch.object(linux_appimage, 'metadata', side_effect=lambda p, m: desktop_entry if m == 'antigravity.desktop' else None), \
                mock.patch.object(native, 'Path', side_effect=map_proc), \
                mock.patch.object(native, '_proc_env', wraps=native._proc_env) as env_mock:
            self.assertTrue(native._trusted_appimage_runtime(raw_server, 52))
            self.assertEqual(env_mock.call_count, 1)
            cold_is_type2_calls = is_type2_mock.call_count
            self.assertGreaterEqual(cold_is_type2_calls, 1)

            # Repeat check on same (pid, start_time, image) hits cache without re-reading environ or is_type2.
            self.assertTrue(native._trusted_appimage_runtime(raw_server, 52))
            self.assertEqual(env_mock.call_count, 1)
            self.assertEqual(is_type2_mock.call_count, cold_is_type2_calls)

            # Tampered app.asar invalidates cached trust and fails verification.
            (appdir / 'resources/app.asar').write_bytes(b'forged')
            (proc / '52/environ').write_bytes(f'APPIMAGE={image}\0APPDIR=/tmp/missing\0'.encode())
            self.assertFalse(native._trusted_appimage_runtime(raw_server, 52))

    def test_internal_cache_reads_avoid_deepcopy_while_public_reads_stay_isolated(self):
        import copy as copy_mod
        import inspect

        cli_session_deepcopy_calls = []
        orig_deepcopy = copy_mod.deepcopy

        def tracked_deepcopy(value, memo=None):
            caller = inspect.currentframe().f_back
            while caller and 'unittest' in caller.f_code.co_filename:
                caller = caller.f_back
            if caller and caller.f_code.co_filename.endswith('cli_session.py'):
                cli_session_deepcopy_calls.append(caller.f_code.co_name)
            return orig_deepcopy(value, memo)

        cli = AntigravityCli(self.home)
        target = {'address': 'http://127.0.0.1:12345', 'token': 'tok', 'identity': {'pid': 1}, 'surface': 'app'}
        user_payload = {
            'userStatus': {
                'email': 'ks@example.com',
                'name': 'KS',
                'cascadeModelConfigData': {
                    'clientModelConfigs': [
                        {
                            'modelId': 'gemini-pro-orchestrator-neon',
                            'label': 'Orchestrator (Neon)',
                            'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M537'},
                        }
                    ]
                },
            }
        }
        quota_payload = {
            'response': {
                'groups': [
                    {
                        'displayName': 'Gemini Models',
                        'description': 'models within this group: Orchestrator (Neon)',
                        'buckets': [{'bucketId': '5h', 'window': '5h', 'remainingFraction': 0.8}],
                    }
                ]
            }
        }

        def fake_open(request, timeout=8):
            method = request.full_url.rsplit('/', 1)[-1]
            if method == 'GetUserStatus':
                body = json.dumps(user_payload).encode()
            elif method == 'RetrieveUserQuotaSummary':
                body = json.dumps(quota_payload).encode()
            elif method == 'GetSlashCommands':
                body = json.dumps({'commands': []}).encode()
            else:
                body = b'{}'
            resp = mock.MagicMock()
            resp.__enter__.return_value.read.return_value = body
            return resp

        with mock.patch('bridge.clients.antigravity.cli_session.endpoint', return_value=target), \
                mock.patch('bridge.clients.antigravity.cli_session.verify_endpoint'), \
                mock.patch.object(cli._opener, 'open', side_effect=fake_open), \
                mock.patch('bridge.clients.antigravity.cli_session.copy.deepcopy', side_effect=tracked_deepcopy):
            cat1 = cli.catalog_models(surface='app')
            self.assertEqual(cat1['models'][0]['id'], 'gemini-pro-orchestrator-neon')
            # cli_session itself must do zero copy.deepcopy calls on internal catalog/quota/command reads.
            self.assertEqual(cli_session_deepcopy_calls, [])

            cli.current_model_quota('app', 'gemini-pro-orchestrator-neon', 'Orchestrator (Neon)')
            cli.slash_commands(surface='app')
            self.assertEqual(cli_session_deepcopy_calls, [])

            # Public user_status() and quota_snapshot() still return isolated copies.
            pub_user = cli.user_status('app')
            pub_user['email'] = 'mutated@example.com'
            self.assertEqual(cli.user_status('app')['email'], 'ks@example.com')

            pub_quota = cli.quota_snapshot('app')
            pub_quota['groups'].clear()
            self.assertEqual(len(cli.quota_snapshot('app')['groups']), 1)
            self.assertGreater(len(cli_session_deepcopy_calls), 0)

    def test_unpacked_installation_manifest_cache_isolation_and_tamper_invalidation(self):
        app_dir = Path(self.temp.name) / 'unpacked_agy'
        (app_dir / 'resources').mkdir(parents=True)
        exe = app_dir / 'Antigravity'
        exe.write_bytes(b'bin')
        meta = json.dumps({'name': 'antigravity', 'productName': 'Antigravity', 'version': '2.39.0'}).encode()
        idx = json.dumps({'files': {'package.json': {'size': len(meta), 'offset': '0'}}}).encode()
        asar = app_dir / 'resources/app.asar'
        asar.write_bytes(struct.pack('<4I', 4, 8 + len(idx), 4 + len(idx), len(idx)) + idx + meta)

        with mock.patch.object(native, 'package_manifest', wraps=native.package_manifest) as pkg_spy:
            first = native._unpacked_installation(exe)
            second = native._unpacked_installation(exe)
            self.assertEqual(first['surface'], 'app')
            self.assertEqual(first['version'], '2.39.0')
            self.assertEqual(second, first)
            self.assertEqual(pkg_spy.call_count, 1)

        # Patching package_manifest invalidates cached ASAR reader immediately.
        with mock.patch.object(native, 'package_manifest', return_value={
            'name': 'antigravity-ide', 'productName': 'Antigravity IDE', 'version': '2.99.0',
        }) as patched:
            alt = native._unpacked_installation(exe)
            self.assertEqual(alt['surface'], 'ide')
            self.assertEqual(patched.call_count, 1)

        # Updating app.asar identity invalidates old cache entry cleanly.
        tampered_meta = json.dumps({'name': 'unrelated', 'productName': 'Other', 'version': '0.0.0'}).encode()
        tampered_idx = json.dumps({'files': {'package.json': {'size': len(tampered_meta), 'offset': '0'}}}).encode()
        asar.write_bytes(struct.pack('<4I', 4, 8 + len(tampered_idx), 4 + len(tampered_idx), len(tampered_idx)) + tampered_idx + tampered_meta)
        self.assertIsNone(native._unpacked_installation(exe))

        # product.json path caches and invalidates on modification too.
        prod_file = app_dir / 'resources/app/product.json'
        prod_file.parent.mkdir(parents=True)
        prod_file.write_text(json.dumps({'applicationName': 'antigravity', 'ideVersion': '2.39.0'}), encoding='utf-8')
        with mock.patch.object(native.json, 'loads', wraps=native.json.loads) as json_spy:
            p1 = native._unpacked_installation(exe)
            p2 = native._unpacked_installation(exe)
            self.assertEqual(p1['surface'], 'app')
            self.assertEqual(p2, p1)
            self.assertEqual(json_spy.call_count, 1)
        prod_file.write_text(json.dumps({'applicationName': 'unrelated', 'ideVersion': '0'}), encoding='utf-8')
        os.utime(prod_file, ns=(prod_file.stat().st_atime_ns, prod_file.stat().st_mtime_ns + 1_000_000))
        self.assertIsNone(native._unpacked_installation(exe))

    @unittest.skipUnless(os.name == 'posix', 'Synthetic /proc requires POSIX symlinks')
    @mock.patch.object(sys, 'platform', 'linux')
    def test_linux_listener_fd_hint_cache_fallback_and_socket_removal(self):
        proc = Path(self.temp.name) / 'listener-proc'
        (proc / 'net').mkdir(parents=True)
        (proc / 'net/tcp').write_text(
            '  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n'
            '   0: 0100007F:3039 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 99999\n'
        )
        (proc / 'net/tcp6').write_text('  sl  local_address\n')
        fd_dir = proc / '777/fd'
        fd_dir.mkdir(parents=True)
        (fd_dir / '10').symlink_to('pipe:[1]')
        (fd_dir / '11').symlink_to('socket:[99999]')

        def map_proc(value):
            text = str(value)
            if text == '/proc':
                return proc
            if text.startswith('/proc/'):
                return proc / text[len('/proc/'):]
            return Path(text)

        with mock.patch.object(native, 'Path', side_effect=map_proc):
            with mock.patch.object(native.os, 'scandir', wraps=native.os.scandir) as scan_spy:
                self.assertTrue(native._listener(777, 12345, 'ls'))
                self.assertEqual(scan_spy.call_count, 1)
                self.assertTrue(native._listener(777, 12345, 'ls'))
                self.assertEqual(scan_spy.call_count, 1)

                # Socket moves to a different fd -> falls back to scandir and updates hint.
                (fd_dir / '11').unlink()
                (fd_dir / '12').symlink_to('socket:[99999]')
                self.assertTrue(native._listener(777, 12345, 'ls'))
                self.assertEqual(scan_spy.call_count, 2)
                self.assertTrue(native._listener(777, 12345, 'ls'))
                self.assertEqual(scan_spy.call_count, 2)

                # Socket gone -> rejects and evicts stale hint.
                (fd_dir / '12').unlink()
                self.assertFalse(native._listener(777, 12345, 'ls'))
                self.assertNotIn((777, 12345), native._LISTENER_FD_HINT)

    def test_call_ls_rpc_handles_http_client_exceptions_and_redacts_body(self):
        cli = AntigravityCli(self.home)
        target = {'address': 'http://127.0.0.1:12345', 'token': 'secret-tok', 'identity': {'pid': 1}, 'surface': 'app'}
        for exc in (http.client.IncompleteRead(b'private-partial', 5), http.client.BadStatusLine('private-status')):
            with self.subTest(exc=type(exc).__name__), \
                    mock.patch('bridge.clients.antigravity.cli_session.endpoint', return_value=target), \
                    mock.patch('bridge.clients.antigravity.cli_session.verify_endpoint'), \
                    mock.patch('bridge.clients.antigravity.cli_session.invalidate_endpoint_cache') as inv, \
                    mock.patch.object(cli._opener, 'open', side_effect=exc), \
                    self.assertLogs('bridge.clients.antigravity.cli_session', level='WARNING') as logs:
                with self.assertRaises(BridgeUnavailable):
                    cli.call_ls_rpc('GetUserStatus')
                inv.assert_called_once_with('app')
                self.assertIn(type(exc).__name__, logs.output[0])
                self.assertNotIn('private-', logs.output[0])

    @unittest.skipUnless(os.name == 'posix', 'Synthetic /proc requires POSIX symlinks')
    @mock.patch.object(sys, 'platform', 'linux')
    def test_linux_candidates_skips_vanishing_process_and_listener_handles_missing_tcp6(self):
        from bridge.platforms.linux import desktop as linux_desktop

        proc = Path(self.temp.name) / 'resilient-proc'
        (proc / 'net').mkdir(parents=True)
        (proc / 'net/tcp').write_text(
            '  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n'
            '   0: 0100007F:3039 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 88888\n'
        )
        (proc / '800/fd').mkdir(parents=True)
        (proc / '800/fd/5').symlink_to('socket:[88888]')
        ls_exe = str(self.home / 'antigravity/resources/bin/language_server')
        Path(ls_exe).parent.mkdir(parents=True, exist_ok=True)
        Path(ls_exe).write_bytes(b'ls')
        main = self.home/'antigravity/antigravity'
        main.write_bytes(b'\x7fELFfixture')
        main.chmod(0o755)
        product = main.parent/'resources/app/product.json'
        product.parent.mkdir()
        product.write_text(json.dumps({'applicationName': 'antigravity'}))

        (proc / '801').mkdir(parents=True)  # No cmdline -> vanishes mid-scan
        (proc / '800/cmdline').write_bytes(b'--app_data_dir\x00antigravity\x00')

        def map_proc(value):
            text = str(value)
            if text == '/proc':
                return proc
            if text.startswith('/proc/'):
                return proc / text[len('/proc/'):]
            return Path(text)

        with mock.patch.object(native, 'Path', side_effect=map_proc), \
                mock.patch.object(linux_desktop, '_process_rows', return_value=[
                    (proc / '801', ls_exe),
                    (proc / '800', ls_exe),
                ]):
            cands = list(native._candidates())
            self.assertEqual(len(cands), 1)
            self.assertEqual(cands[0][0], 800)
            # Missing /proc/net/tcp6 degrades cleanly while /proc/net/tcp present returns True.
            self.assertTrue(native._listener(800, 12345, ls_exe))
            (proc / 'net/tcp').unlink()
            with self.assertRaises(FileNotFoundError):
                native._listener(800, 12345, ls_exe)


if __name__ == '__main__':
    unittest.main()
