import copy
import io
import json
import os
import socket
import ssl
import tempfile
import threading
import unittest
import zipfile
from email.message import Message
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch, MagicMock
from urllib.parse import urlsplit

import bridge.features.network.access as access
from bridge.api.httpd import Handler
from bridge.app.desktop import Desktop
from bridge.features.notifications.channels import Notifications, write_json
from bridge.features.network.ssh_tunnel import SSHTunnel, command
from bridge.features.network.tunnel import QuickTunnel
import run

ROOT = Path(__file__).resolve().parents[1]


class LineStream:
    def __init__(self, lines, gate):
        self.lines = lines
        self.gate = gate

    def __iter__(self):
        yield from self.lines
        self.gate.wait()


class AccessTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=ROOT/'.tmp')
        self.directory = Path(self.temp.name)
        self.desktop = Desktop(self.directory)
        self.desktop.status = lambda: {'running': False, 'pid': None}
        self.value = self.desktop.snapshot()
        self.value['preferences'].update(codexHome=str(self.directory))

    def test_snapshot_survives_zero_filled_rebuildable_state_files(self):
        # Power loss leaves size-correct but zero-filled JSON.
        entries = self.desktop.preferences()['connections']
        names = ['address-notifications.json', 'security-notifications.json',
                 'cloudflare-status.json', 'network-status.json',
                 'notification-status.json']
        names += ['ssh-status-' + entry['id'] + '.json' for entry in entries]
        for name in names:
            (self.directory/name).write_bytes(b'\0' * 327)
        value = self.desktop.snapshot()
        self.assertEqual(value['addressNotificationStatus'], {})
        self.assertEqual(value['securityNotificationStatus'], {})
        self.assertEqual(value['externalStatus'], {})
        self.assertIn('runtime', value)
        self.assertTrue(value['urls'])

    def tearDown(self):
        self.temp.cleanup()

    def server(self):
        value = copy.deepcopy(self.value)
        value['preferences']['connections'] = [{**access.DEFAULTS, 'id':'server', 'name':'Server', 'enabled':True, 'accessMode':'server', 'publicUrl':'https://codex.example.com/', 'sshTarget':'my-server'}]
        return value

    def test_legacy_quick_settings_roundtrip_keeps_lan_and_port(self):
        write_json(self.directory/'desktop.json', {'tunnel': True, 'port': 8787, 'lan': True})
        self.assertEqual(self.desktop.preferences()['connections'][0]['accessMode'], 'quick')
        value = self.desktop.snapshot()
        value['preferences']['codexHome'] = str(self.directory)
        self.desktop.save(value)
        self.assertTrue(self.desktop.preferences()['tunnel'])
        self.assertEqual(self.desktop.preferences()['port'], 8787)

    def test_fixed_url_allowlist_export_and_mode_switch(self):
        value = self.server()
        value['origins'] = ['https://another.example.com']
        self.desktop.save(value)
        state = self.desktop.snapshot()
        self.assertEqual(state['urls'][0], 'https://codex.example.com/')
        self.assertEqual(self.desktop.config()['publicUrl'], 'https://codex.example.com')
        self.assertIn('https://codex.example.com', state['origins'])
        self.assertEqual(self.desktop.config()['connections'][0]['sshTarget'], 'my-server')
        self.assertNotIn('--tunnel', self.desktop.argv())
        path = self.desktop.export_deployment({'id':'server'})['path']
        with zipfile.ZipFile(path) as archive:
            self.assertEqual(set(archive.namelist()), {'compose.yaml', 'Caddyfile', '部署说明.md', 'DEPLOYMENT_EN.md'})
            self.assertIn('127.0.0.1:18787', archive.read('Caddyfile').decode())
            self.assertNotIn('首次登录.txt', archive.namelist())
        state['preferences']['connections'] = []
        self.desktop.save(state)
        self.assertEqual(self.desktop.config()['origins'], ['https://another.example.com'])
        self.assertEqual(self.desktop.config()['publicUrl'], '')
        self.assertNotIn('--ssh-target', self.desktop.argv())
        self.assertEqual(self.desktop.preferences()['port'], 8787)

    def test_invalid_input_never_partially_saves(self):
        before = self.desktop.config()
        for changes in [dict(publicUrl='https://a.example/path'), dict(publicUrl='https://x;evil'),
                        dict(publicUrl='https://user:password@a.example'), dict(publicUrl='http://a.example'),
                        dict(publicUrl='https://example.com:65536'), dict(publicUrl='https://example.com:0'),
                        dict(sshTarget='-oProxyCommand=evil'),
                        dict(sshTarget='a; echo bad'), dict(sshRemotePort=True), dict(sshRemotePort=22)]:
            value = self.server()
            value['preferences']['connections'][0].update(changes)
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                self.desktop.save(value)
            self.assertEqual(self.desktop.config(), before)

    def test_server_custom_https_port_survives_save_and_export(self):
        for url in ('https://93.184.216.34:8443', 'https://bridge.example.com:8443',
                    'https://[2606:4700:4700::1111]:8443'):
            with self.subTest(url=url):
                value = self.server()
                value['preferences']['connections'][0]['publicUrl'] = url
                self.desktop.save(value)
                self.assertEqual(self.desktop.config()['origins'], [url])
                files = self.desktop.deployment({'id': 'server'})['files']
                self.assertIn(url + ' {', files['Caddyfile'])
                for name in ('部署说明.md', 'DEPLOYMENT_EN.md'):
                    self.assertIn('TCP 8443', files[name])

    def test_default_https_port_matches_browser_origin_serialization(self):
        value = self.server()
        value['preferences']['connections'][0]['publicUrl'] = 'https://CODEX.example.com:443/'
        self.desktop.save(value)
        self.assertEqual(self.desktop.config()['origins'], ['https://codex.example.com'])

    def test_nas_requires_reachable_computer_address_and_generates_literal_config(self):
        value = self.value
        value['preferences']['connections'] = [{**access.DEFAULTS, 'id':'nas', 'name':'NAS', 'enabled':True, 'accessMode':'nas', 'publicUrl':'https://codex.example.com:8443', 'proxyUpstream':'http://192.168.2.30:8787'}]
        self.desktop.save(value)
        files = self.desktop.deployment({'id':'nas'})['files']
        self.assertIn('proxy_pass http://192.168.2.30:8787;', files['nginx.conf'])
        self.assertIn('Host $http_host', files['nginx.conf'])
        for guide in ('部署说明.md', 'DEPLOYMENT_EN.md'):
            self.assertIn('X-CMB-Device', files[guide])
            self.assertIn('X-Forwarded-For', files[guide])
        self.assertIn('127.0.0.1', files['compose.yaml'])
        for changes in [dict(lan=False), dict(proxyUpstream='http://127.0.0.1:8787'),
                        dict(proxyUpstream='http://192.168.2.30:80'), dict(proxyUpstream='http://x/${evil}:8787')]:
            invalid = copy.deepcopy(value)
            (invalid['preferences'] if 'lan' in changes else invalid['preferences']['connections'][0]).update(changes)
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                self.desktop.save(invalid)

    def test_external_https_entry_uses_loopback_without_lan_or_local_browser(self):
        value = copy.deepcopy(self.value)
        value['preferences'].update(lan=False, localAccess=False, connections=[{
            'id': 'external', 'name': 'External', 'enabled': True,
            'accessMode': 'external', 'publicUrl': 'https://PHONE.example.com:8443/',
        }])
        self.desktop.save(value)
        state = self.desktop.snapshot()
        self.assertEqual(state['urls'], ['https://phone.example.com:8443/'])
        self.assertEqual(state['notificationUrls'], [])  # The gateway is stopped.
        self.assertEqual(self.desktop.config()['origins'], ['https://phone.example.com:8443'])
        self.assertEqual(self.desktop.config()['publicUrl'], 'https://phone.example.com:8443')
        self.assertEqual(self.desktop.preferences()['connections'][0]['proxyUpstream'], '')
        with patch('bridge.app.desktop.interfaces.enumerate_interfaces', return_value=[]), \
                patch('bridge.app.desktop.socket.socket'), patch('bridge.app.desktop.subprocess.Popen') as spawn:
            self.assertTrue(self.desktop.start()['started'])
        self.assertEqual(spawn.return_value.stdin.write.call_args.args[0], b'{}')
        with self.assertRaisesRegex(ValueError, '自有服务器或 NAS'):
            self.desktop.deployment({'id': 'external'})
        self.assertEqual(access.public_urls(self.desktop.preferences()), ['https://phone.example.com:8443'])
        from bridge.features.notifications.addresses import entry_urls
        self.assertEqual(entry_urls(self.desktop.preferences(), ['127.0.0.1']), ['https://phone.example.com:8443'])

    def test_external_rejects_non_https_and_subpaths_without_saving(self):
        value = copy.deepcopy(self.value)
        value['preferences']['connections'] = [{'id': 'external', 'enabled': True, 'accessMode': 'external', 'publicUrl': ''}]
        before = self.desktop.config()
        for url in ('', 'http://phone.example.com', 'https://phone.example.com/path',
                    'https://phone.example.com:99999', 'https://phone.example.com:',
                    'https://phone.example.com/?token=x', 'https://phone.example.com?',
                    'https://phone.example.com#'):
            value['preferences']['connections'][0]['publicUrl'] = url
            with self.subTest(url=url), self.assertRaises(ValueError):
                self.desktop.save(value)
            self.assertEqual(self.desktop.config(), before)

    def test_public_ipv6_literal_uses_the_browser_authority_in_the_saved_allowlist(self):
        value = copy.deepcopy(self.value)
        value['preferences'].update(lan=False, localAccess=False, connections=[{
            'id': 'external', 'enabled': True, 'accessMode': 'external',
            'publicUrl': 'https://[2001:0DB8:0000:0000:0000:0000:0000:0042]:8443/',
        }])
        state = self.desktop.save(value)
        expected = 'https://[2001:db8::42]:8443'
        self.assertEqual(state['urls'], [expected+'/'])
        self.assertEqual(self.desktop.config()['origins'], [expected])
        self.assertEqual(state['preferences']['connections'][0]['publicUrl'], expected)

        # The configured URL authority, HTTP Host and browser Origin use the same
        # canonical compressed literal; the existing exact allowlist remains intact.
        host = urlsplit(expected).netloc
        self.assertEqual(self.desktop.config()['origins'], ['https://'+host])
        request = Handler.__new__(Handler)
        request.server = SimpleNamespace(hosts={host}, secure_hosts={host}, local_access=False, lan_tls=None)
        request.client_address = ('::1', 9443)
        request.headers = Message()
        request.headers['Host'] = host
        request.headers['Origin'] = 'https://'+host
        request.connection = SimpleNamespace(getsockname=lambda: ('::1', 8787))
        request.command, request.path = 'POST', '/api/test'
        request.check_request(write=True)
        request.headers.replace_header('Origin', 'https://[2001:0db8:0:0:0:0:0:42]:8443')
        with self.assertRaisesRegex(PermissionError, '跨站'):
            request.check_request(write=True)

        # IPv4 literals use the same existing HTTPS-origin canonicalization.
        self.assertEqual(access.origin('https://192.0.2.42:443'), 'https://192.0.2.42')
        self.assertEqual(access.origin('https://192.0.2.42:8443'), 'https://192.0.2.42:8443')
        self.assertEqual(access.origin('https://[2001:db8::42]:443'), 'https://[2001:db8::42]')
        with self.assertRaises(ValueError):
            access.origin('https://2001:db8::42')
        with self.assertRaises(ValueError):
            access.origin('https://[fe80::42%25eth0]')

        # An older saved origin using a non-canonical spelling is replaced on
        # save, rather than retained beside the normalized public URL.
        config = self.desktop.config()
        config['origins'] = ['https://[2001:0db8:0:0:0:0:0:42]:8443']
        write_json(self.desktop.config_path, config)
        legacy_preferences = json.loads((self.directory/'desktop.json').read_text())
        legacy_preferences['connections'][0]['publicUrl'] = 'https://[2001:0db8:0:0:0:0:0:42]:8443/'
        write_json(self.directory/'desktop.json', legacy_preferences)
        value = self.desktop.snapshot()
        self.desktop.save(value)
        self.assertEqual(self.desktop.config()['origins'], [expected])

        value['preferences']['connections'][0]['publicUrl'] = 'http://[2001:db8::42]:8443'
        with self.assertRaises(ValueError):
            self.desktop.save(value)
        self.assertEqual(self.desktop.config()['origins'], [expected])

    def test_startup_normalizes_legacy_ip_literal_origins_before_allowlisting(self):
        config_path = self.directory/'config.json'
        expanded = 'https://[2001:0DB8:0000:0000:0000:0000:0000:0042]'
        config_path.write_text(json.dumps({'auth': {'mode': 'password'}, 'origins': [expanded]}))
        listener, monitor = MagicMock(), MagicMock()
        monitor.scan.side_effect = RuntimeError('stop after listener configuration')
        argv = ['run.py', '--config', str(config_path), '--origin', expanded,
                '--origin', 'https://192.0.2.42:443']
        with patch.object(run.sys, 'argv', argv), patch.object(run.sys, 'stdout', MagicMock()), \
                patch.object(run.sys, 'stderr', MagicMock()), patch.object(run, 'Bridge'), \
                patch.object(run, 'GatewayServer', return_value=listener) as server_factory, \
                patch.object(run, 'DynamicListenerManager'), patch.object(run, 'RuntimeNetworkMonitor', return_value=monitor), \
                patch.object(run, 'NetworkAdaptation'), patch.object(run, 'adaptation_settings', return_value={'enabled': False}), \
                patch.object(run, 'GatewayControl'), patch.object(run.signal, 'signal'), \
                self.assertRaisesRegex(RuntimeError, 'stop after listener'):
            run.main(connections=[])
        listener_config = server_factory.call_args.kwargs.get('config') or server_factory.call_args.args[2]
        self.assertCountEqual(listener_config['origins'], [
            'https://[2001:db8::42]', 'https://192.0.2.42',
            'http://127.0.0.1:8787', 'http://localhost:8787',
        ])

    def test_external_probe_classifies_tls_network_redirect_and_wrong_target(self):
        preferences = {'port': 8787, 'connections': [{
            'id': 'external', 'enabled': True, 'accessMode': 'external',
            'publicUrl': 'https://phone.example.com:8443'}]}
        selected = access.select_connection({**preferences, 'lan': False}, {'id': 'external'})
        cases = [(ssl.SSLError('certificate failed'), 'TLS'),
                 (socket.gaierror('DNS failed'), '无法连接'),
                 (ValueError('入口返回 HTTP 302 重定向'), '重定向')]
        for error, message in cases:
            with self.subTest(error=error), patch.object(access, 'read_auth', side_effect=error):
                with self.assertRaisesRegex(ValueError, message):
                    access.check_entry(selected, instance_id='current')
        with patch.object(access, 'read_auth', return_value={'instanceId': 'other'}) as probe:
            with self.assertRaisesRegex(ValueError, '当前网关'):
                access.check_entry(selected, instance_id='current')
            probe.assert_called_once_with('https://phone.example.com:8443')

    def test_external_probe_never_sends_credentials_or_follows_redirect(self):
        response = MagicMock(status=302)
        connection = MagicMock()
        connection.getresponse.return_value = response
        with patch.object(access.http.client, 'HTTPSConnection', return_value=connection) as create:
            with self.assertRaisesRegex(ValueError, '重定向'):
                access.read_auth('https://phone.example.com:8443')
        self.assertEqual(create.call_args.args, ('phone.example.com', 8443))
        connection.request.assert_called_once_with('GET', '/api/auth', headers={'Cache-Control': 'no-cache'})
        connection.close.assert_called_once()

    def test_running_configuration_cannot_change_external_access(self):
        self.desktop.save(self.value)
        self.desktop.status = lambda: {'running': True, 'pid': os.getpid()}
        with self.assertRaisesRegex(ValueError, '先停止'):
            self.desktop.save(self.server())
        invalid = copy.deepcopy(self.value)
        invalid['origins'] = ['https://new.example.com']
        with self.assertRaisesRegex(ValueError, '先停止'):
            self.desktop.save(invalid)

    def test_probe_checks_current_instance_and_does_not_send_credentials(self):
        preferences = access.select_connection(self.server()['preferences'], {'id':'server'})
        for remote, success in [({'instanceId': 'same'}, True), ({'instanceId': 'another'}, False), ({}, False)]:
            with patch('bridge.features.network.access.read_auth', side_effect=[{'instanceId': 'same'}, remote]) as read:
                if success:
                    self.assertIn('已连到当前网关', access.check_entry(preferences)['message'])
                else:
                    with self.assertRaisesRegex(ValueError, '当前网关'):
                        access.check_entry(preferences)
                self.assertEqual(read.call_args_list[0].args, ('http://127.0.0.1:8787',))
        self.desktop.save(self.server())
        with self.assertRaisesRegex(ValueError, '先启动'):
            self.desktop.check_entry({'id':'server'})

    def test_fixed_notification_url_precedence_keeps_explicit_override(self):
        notifications = Notifications(None, self.directory, lambda: ['https://a.trycloudflare.com'], lambda: 'https://fixed.example.com')
        self.assertTrue(notifications.click_url({}, 'id', 'local').startswith('https://fixed.example.com/#'))
        self.assertTrue(notifications.click_url({'clickBase': 'https://override.example.com'}, 'id', 'local').startswith('https://override.example.com/#'))

    def test_old_tunnel_url_and_stale_ssh_status_are_not_shown(self):
        self.desktop.save(self.server())
        (self.directory/'外网地址.txt').write_text('https://stale.trycloudflare.com')
        write_json(self.directory/'ssh-status.json', {'pid': 101, 'message': 'old connection'})
        self.desktop.status = lambda: {'running': True, 'pid': 102}
        state = self.desktop.snapshot()
        self.assertFalse(any('trycloudflare' in u for u in state['urls']))
        self.assertEqual(state['externalStatus'], {})

    def test_parallel_entries_migrate_and_disable_independently(self):
        legacy = {'port':8787, 'lan':True, 'accessMode':'server', 'publicUrl':'https://old.example.com', 'sshTarget':'old-server'}
        write_json(self.directory/'desktop.json', legacy)
        self.assertEqual(self.desktop.preferences()['connections'][0]['id'], 'legacy-server')
        self.assertEqual(json.loads((self.directory/'desktop.json').read_text(encoding='utf-8')), legacy)
        value = self.server()
        value['preferences']['connections'] += [
            {**access.DEFAULTS,'id':'quick','name':'Temporary','accessMode':'quick','enabled':True},
            {**access.DEFAULTS,'id':'nas','name':'Home','accessMode':'nas','enabled':True,'publicUrl':'https://nas.example.com','proxyUpstream':'http://192.168.1.10:8787'}]
        self.desktop.save(value)
        self.assertIn('--lan', self.desktop.argv())
        self.assertIn('--tunnel', self.desktop.argv())
        self.assertEqual(self.desktop.config()['origins'], ['https://codex.example.com','https://nas.example.com'])
        value=self.desktop.snapshot()
        value['preferences']['connections'][0]['enabled']=False
        self.desktop.save(value)
        self.assertEqual(self.desktop.config()['publicUrl'],'https://nas.example.com')
        self.assertEqual(self.desktop.config()['origins'],['https://nas.example.com'])
        self.assertIn('--tunnel', self.desktop.argv())
        with self.assertRaises(ValueError): self.desktop.deployment({'id':'server'})
        self.assertIn('192.168.1.10:8787',self.desktop.deployment({'id':'nas'})['files']['nginx.conf'])

    def test_duplicate_forward_and_quick_connections_are_rejected(self):
        for kind in ['quick','server']:
            value=self.server();first=value['preferences']['connections'][0]
            first['accessMode']=kind
            value['preferences']['connections'].append({**first,'id':'other','publicUrl':'https://other.example.com'})
            with self.subTest(kind=kind),self.assertRaises(ValueError):self.desktop.save(value)

    def test_latest_log_records_keep_traceback_order(self):
        (self.directory/'gateway.log').write_text('startup\n2026-10-01 10:00:00 INFO old\n2026-10-01 10:01:00 ERROR new\nTraceback:\n  call()\nValueError: bad\n',encoding='utf-8')
        text=self.desktop.logs()['text']
        self.assertLess(text.index('ERROR new'),text.index('INFO old'))
        self.assertIn('ERROR new\nTraceback:\n  call()\nValueError: bad',text)


class SSHTests(unittest.TestCase):
    def test_command_uses_private_forward_and_existing_identity(self):
        with patch('bridge.features.network.ssh_tunnel.shutil.which', return_value='/usr/bin/ssh'):
            args = command('my-server', 18787, 8787)
        self.assertEqual(args[-2:], ['127.0.0.1:18787:127.0.0.1:8787', 'my-server'])
        for value in ['StrictHostKeyChecking=yes', 'BatchMode=yes', 'ExitOnForwardFailure=yes',
                      'ControlPath=none', 'ForwardAgent=no', 'UpdateHostKeys=no']:
            self.assertIn(value, args)

    def test_success_close_and_failed_connection_retry(self):
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as folder, patch('bridge.features.network.ssh_tunnel.shutil.which', return_value='ssh'):
            tunnel = SSHTunnel('test', 18787, 8787, folder)
            seen = []
            ready = threading.Event()
            real_status = tunnel.status
            def status(state, message):
                seen.append(state)
                real_status(state, message)
                if state == 'retrying':
                    ready.set()
            tunnel.status = status
            class Process:
                stderr = io.StringIO('debug1: remote forward success for: listen 127.0.0.1:18787, connect 127.0.0.1:8787\n')
                def wait(self, **kwargs): return 255
                def poll(self): return 255
            with patch('bridge.features.network.ssh_tunnel.subprocess.Popen', return_value=Process()) as spawn:
                tunnel.start()
                self.assertTrue(ready.wait(2))
                tunnel.close()
                self.assertFalse(tunnel.thread.is_alive())
                self.assertEqual(spawn.call_count, 1)
            self.assertEqual(seen, ['connecting', 'connected', 'retrying', 'stopped'])
            self.assertEqual(json.loads((Path(folder)/'ssh-status.json').read_text(encoding='utf-8'))['state'], 'stopped')


class ConcurrentRuntimeTests(unittest.TestCase):
    def test_parallel_entries_serve_lan_while_quick_tunnel_waits_and_close_all(self):
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as directory:
            data = Path(directory)
            config = data/'config.json'
            config.write_text(json.dumps({'auth': {'mode': 'none'}, 'origins': []}), encoding='utf-8')
            rows = [
                {**access.DEFAULTS, 'id': 'a', 'enabled': True, 'accessMode': 'server', 'sshTarget': '93.184.216.34', 'publicUrl': ''},
                {**access.DEFAULTS, 'id': 'b', 'enabled': True, 'accessMode': 'server', 'sshTarget': 'server-b', 'publicUrl': 'https://b.example.com'},
                {**access.DEFAULTS, 'id': 'quick', 'enabled': True, 'accessMode': 'quick'},
                {**access.DEFAULTS, 'id': 'off', 'enabled': False, 'accessMode': 'server'}]
            connecting, closed = threading.Event(), threading.Event()
            quick = MagicMock()
            def connect():
                connecting.set()
                if not closed.wait(3):
                    raise RuntimeError('LAN was blocked by the tunnel handshake')
                raise RuntimeError('closed')
            quick.start.side_effect = connect
            quick.close.side_effect = closed.set
            server = MagicMock()
            def serve(**kwargs):
                self.assertTrue(connecting.wait(2))
                self.assertFalse(closed.is_set())
            server.serve_forever.side_effect = serve
            tunnels = [MagicMock(), MagicMock()]
            with patch.object(run.sys, 'argv', ['run.py', '--config', str(config), '--lan']), \
                 patch.object(run.sys, 'stdout', MagicMock()), patch.object(run.sys, 'stderr', MagicMock()), \
                 patch('bridge.features.network.interfaces.enumerate_interfaces', return_value=[]), \
                 patch('bridge.features.network.runtime.network_signature', return_value={'fixture': True}), \
                 patch.object(run, 'Bridge'), patch.object(run, 'Notifications'), \
                 patch.object(run, 'GatewayControl'), patch.object(run.signal, 'signal'), \
                 patch.object(run, 'GatewayServer', return_value=server) as make_server, \
                 patch.object(run, 'SSHTunnel', side_effect=tunnels) as make_ssh, \
                 patch('bridge.app.network_runtime.QuickTunnel', return_value=quick), \
                 patch('bridge.features.network.server_connection.Path.home', return_value=data):
                run.main(connections=rows)
            self.assertEqual([call.args[-1] for call in make_ssh.call_args_list], ['a', 'b'])
            for tunnel in tunnels:
                tunnel.start.assert_called_once()
                tunnel.close.assert_called_once()
            self.assertTrue(closed.is_set())
            self.assertIn('https://93.184.216.34', make_server.call_args.args[2]['origins'])
            self.assertEqual(make_server.call_args.args[2]['publicUrl'], 'https://93.184.216.34')
            self.assertIn('https://b.example.com', make_server.call_args.args[2]['origins'])
            self.assertFalse((data/'gateway.pid').exists())

    def test_quick_tunnel_concurrent_close_cleans_process_and_cannot_restart(self):
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as directory:
            data = Path(directory)
            executable = data/'cloudflared'
            executable.touch()
            tunnel = QuickTunnel(executable, 8787, data, MagicMock())
            spawning, release = threading.Event(), threading.Event()
            process = MagicMock(stdout=io.StringIO(''))
            process.poll.return_value = None
            def spawn(*args, **kwargs):
                spawning.set()
                release.wait(2)
                return process
            errors = []
            def start():
                try: tunnel.start()
                except RuntimeError as error: errors.append(str(error))
            with patch('bridge.features.network.tunnel.subprocess.Popen', side_effect=spawn):
                starter = threading.Thread(target=start)
                starter.start()
                self.assertTrue(spawning.wait(2))
                closer = threading.Thread(target=tunnel.close)
                closer.start()
                self.assertTrue(tunnel.closed.wait(2))
                release.set()
                starter.join(3); closer.join(3)
                self.assertFalse(starter.is_alive() or closer.is_alive())
                process.terminate.assert_called()
                with self.assertRaisesRegex(RuntimeError, '隧道已停止'): tunnel.start()
            self.assertTrue(errors)
            tunnel.on_origin.assert_not_called()

    def test_quick_tunnel_keeps_waiting_while_cloudflared_retries_api(self):
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as directory:
            data = Path(directory)
            executable = data/'cloudflared';executable.touch()
            api_ready = threading.Event()
            first_failure = threading.Event()
            terminated = threading.Event()
            class RetryStream:
                def __init__(self): self.lines = iter([
                    'failed to request quick Tunnel: Post "https://api.trycloudflare.com/tunnel": EOF',
                    'https://late.trycloudflare.com',
                    'Registered tunnel connection',
                ])
                def __iter__(self):
                    yield next(self.lines)
                    first_failure.set()
                    api_ready.wait(3)
                    yield from self.lines
                    # Keep stdout open while the mock child is still alive.
                    terminated.wait(10)
            process = MagicMock(stdout=RetryStream(), poll=lambda: None)
            process.terminate.side_effect = lambda: (api_ready.set(), terminated.set())
            tunnel = QuickTunnel(executable, 8787, data, MagicMock())
            starter = threading.Thread(target=tunnel.start)
            try:
                with patch('bridge.features.network.tunnel.subprocess.Popen', return_value=process):
                    starter.start()
                    # A slow Quick Tunnel must remain explicitly connecting instead
                    # of turning into a false failure while cloudflared retries.
                    self.assertTrue(first_failure.wait(2))
                    self.assertFalse(tunnel.ready.is_set())
                    self.assertEqual(json.loads((data/'cloudflare-status.json').read_text(encoding='utf-8'))['state'], 'connecting')
                    api_ready.set();starter.join(3)
                    self.assertFalse(starter.is_alive())
                    self.assertEqual(tunnel.url, 'https://late.trycloudflare.com')
                    self.assertEqual(tunnel.on_origin.call_args.args, ('https://late.trycloudflare.com',))
            finally:
                tunnel.close();starter.join(3)
            self.assertFalse(starter.is_alive())
            process.terminate.assert_called_once()

    def test_quick_tunnel_creates_new_url_after_tunnel_not_found(self):
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as directory:
            data = Path(directory)
            executable = data/'cloudflared'
            executable.touch()
            old_gate, new_gate = threading.Event(), threading.Event()
            old_process = MagicMock(stdout=LineStream([
                'https://old.trycloudflare.com',
                'Registered tunnel connection',
                'ERR Connection terminated error="Unauthorized: Tunnel not found"',
            ], old_gate))
            old_process.poll.return_value = None
            old_process.terminate.side_effect = old_gate.set
            new_process = MagicMock(stdout=LineStream([
                'https://new.trycloudflare.com',
                'Registered tunnel connection',
            ], new_gate))
            new_process.poll.return_value = None
            new_process.terminate.side_effect = new_gate.set
            tunnel = QuickTunnel(executable, 8787, data, MagicMock())
            tunnel.RESTART_DELAY = 0

            replaced = threading.Event()
            tunnel.on_origin.side_effect = lambda url: replaced.set() if url == 'https://new.trycloudflare.com' else None
            real_is_set = tunnel.ready.is_set
            def ready_after_loss():
                # Force the reader to report loss before the supervisor checks
                # readiness, as can happen on a busy Windows runner.
                if tunnel.process is old_process:
                    tunnel.broken.wait(3)
                return real_is_set()

            with patch('bridge.features.network.tunnel.subprocess.Popen', side_effect=[old_process, new_process]), \
                 patch.object(tunnel.ready, 'is_set', side_effect=ready_after_loss):
                starter = threading.Thread(target=tunnel.start)
                try:
                    starter.start()
                    self.assertTrue(replaced.wait(5), 'Lost tunnel was not replaced promptly')
                    starter.join(3)
                    self.assertFalse(starter.is_alive())
                    self.assertEqual(tunnel.url, 'https://new.trycloudflare.com')
                    self.assertEqual(tunnel.on_origin.call_args_list[0].args, ('https://old.trycloudflare.com',))
                    self.assertEqual(tunnel.on_origin.call_args_list[-1].args, ('https://new.trycloudflare.com',))
                finally:
                    tunnel.close()
                    starter.join(3)
                old_process.terminate.assert_called_once()
                new_process.terminate.assert_called_once()

    def test_quick_tunnel_replaces_session_after_repeated_local_readiness_failure(self):
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as directory:
            data = Path(directory)
            executable = data/'cloudflared';executable.touch()
            old_gate, new_gate = threading.Event(), threading.Event()
            old_process = MagicMock(stdout=LineStream([
                'Starting metrics server on 127.0.0.1:43210/metrics',
                'https://old-network.trycloudflare.com',
                'Registered tunnel connection',
            ], old_gate))
            old_process.poll.return_value = None
            old_process.terminate.side_effect = old_gate.set
            new_process = MagicMock(stdout=LineStream([
                'https://new-network.trycloudflare.com',
                'Registered tunnel connection',
            ], new_gate))
            new_process.poll.return_value = None
            new_process.terminate.side_effect = new_gate.set
            tunnel = QuickTunnel(executable, 8787, data, MagicMock())
            tunnel.RESTART_DELAY = 0
            tunnel.NETWORK_GRACE = 0
            tunnel.NETWORK_RECHECK = 0
            tunnel._local_readiness = lambda port: False

            old_origin = threading.Event()
            new_origin = threading.Event()
            def origin_changed(url):
                if url.endswith('old-network.trycloudflare.com'):
                    old_origin.set()
                elif url.endswith('new-network.trycloudflare.com'):
                    new_origin.set()
            tunnel.on_origin.side_effect = origin_changed
            with patch('bridge.features.network.tunnel.subprocess.Popen',
                       side_effect=[old_process, new_process]):
                starter = threading.Thread(target=tunnel.start)
                try:
                    starter.start()
                    self.assertTrue(old_origin.wait(5), 'First Quick Tunnel was not established')
                    self.assertTrue(tunnel.ready.wait(1))
                    self.assertTrue(tunnel.network_changed())
                    self.assertTrue(new_origin.wait(5), 'Network change did not replace Quick Tunnel')
                    starter.join(3)
                    self.assertFalse(starter.is_alive())
                    self.assertEqual(tunnel.url, 'https://new-network.trycloudflare.com')
                finally:
                    tunnel.close()
                    starter.join(3)
                self.assertFalse(starter.is_alive())
                old_process.terminate.assert_called_once()
                new_process.terminate.assert_called_once()

    def test_quick_tunnel_suppresses_transient_entry_updates(self):
        tunnel = QuickTunnel(Path('.tmp')/'unused-cloudflared', 8787, Path('.tmp'), MagicMock())
        try:
            self.assertFalse(tunnel.entry_stable())
            self.assertTrue(tunnel.network_changed())
            self.assertFalse(tunnel.entry_stable())
            tunnel.broken.clear()
            tunnel.finished.clear()
            tunnel.ready.set()
            self.assertTrue(tunnel.entry_stable())
            tunnel.network_changed()
            self.assertTrue(tunnel.entry_stable())
            tunnel.finished.set()
            self.assertFalse(tunnel.entry_stable())
        finally:
            tunnel.close()
