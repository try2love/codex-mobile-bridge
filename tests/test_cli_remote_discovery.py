import unittest
import json
import tempfile
import threading
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

from bridge.clients.codex.remote import AppHosts, RemoteStore, RemoteUnavailable, ssh_command


class RemoteDiscoveryTests(unittest.TestCase):
    def _ssh_bridges(self, home):
        from bridge.app.service import Bridge
        root, remote = Bridge.__new__(Bridge), Bridge.__new__(Bridge)
        root.host, remote.host = 'local', 'one'
        root.hosts, remote.hosts = AppHosts(home), AppHosts(home)
        root.remote_bridges = {'one': remote}
        root.entries = None
        root.store = SimpleNamespace(list=lambda **kwargs: [])
        remote.store = RemoteStore('fixture')
        for item in (root, remote):
            item.lock = threading.Lock()
            item.listed = set()
            item.session_pins = SimpleNamespace(identifiers=lambda: [])
            item.organization_commands = SimpleNamespace(native_memberships=lambda: [])
        return root, remote

    def test_gateway_switch_is_persistent_and_never_overrides_native_access(self):
        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory)
            path = home / '.codex-global-state.json'
            prefs = home / 'gateway.json'
            state = {'codex-managed-remote-connections': [{'hostId': 'one', 'alias': 'fixture'}],
                     'remote-connection-auto-connect-by-host-id': {'one': True}}
            path.write_text(json.dumps(state))
            root, remote = self._ssh_bridges(home)
            root.hosts = remote.hosts = AppHosts(home, preferences=prefs)
            root.host_errors = [{'host': 'one'}]
            remote.store.poll_results['list'] = ('key', 1, None, 'stale')
            identity = root.ssh_status()[0]['identity']
            self.assertTrue(remote._ssh_enabled())
            with self.assertRaises(ValueError):
                root.set_ssh_enabled('one', 'false', identity)
            root.set_ssh_enabled('one', False, identity)
            self.assertEqual(root.host_errors, [])
            self.assertFalse(remote._ssh_enabled())
            self.assertFalse(remote.store.poll_results)
            self.assertEqual(json.loads(path.read_text()), state)
            self.assertEqual(AppHosts(home, preferences=prefs).hosts(), {})
            self.assertIn('one', AppHosts(home).hosts())
            with patch('bridge.app.service.ssh_connection') as connect, patch.object(remote.store, 'poll') as poll:
                self.assertEqual(root.ssh_status()[0]['state'], 'disabled')
                self.assertEqual(root.list(), [])
                with self.assertRaises(ValueError):
                    root.retry_ssh('one')
                with self.assertRaises(KeyError):
                    root.for_host('one', cached=True)
                poll.assert_not_called()
                connect.assert_not_called()
            state['codex-managed-remote-connections'][0]['alias'] = 'other'
            path.write_text(json.dumps(state))
            with self.assertRaises(ValueError):
                root.set_ssh_enabled('one', True, identity)
            state['remote-connection-auto-connect-by-host-id']['one'] = False
            path.write_text(json.dumps(state))
            self.assertEqual(root.ssh_status(), [])
            with self.assertRaises(ValueError):
                root.set_ssh_enabled('one', True, identity)
            state['remote-connection-auto-connect-by-host-id']['one'] = True
            state['codex-managed-remote-connections'][0]['alias'] = 'fixture'
            path.write_text(json.dumps(state))
            root.set_ssh_enabled('one', True, identity)
            self.assertTrue(remote._ssh_enabled())
            prefs.write_text('invalid')
            self.assertFalse(remote._ssh_enabled())

    def test_disabling_during_list_hides_late_failure_and_stops_open_subscription(self):
        from bridge.api.update_sources import source_for
        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory)
            path = home / '.codex-global-state.json'
            def save(enabled):
                path.write_text(json.dumps({
                    'codex-managed-remote-connections': [{'hostId': 'one', 'alias': 'fixture'}],
                    'remote-connection-auto-connect-by-host-id': {'one': enabled}}), encoding='utf-8')
            save(True)
            root, remote = self._ssh_bridges(home)
            remote.message_management = Mock()
            def offline(*args):
                save(False)
                raise RemoteUnavailable('stale failure')
            probe, _, _ = source_for(SimpleNamespace(bridge=root, desktop_sessions=None),
                {'kind': 'queue', 'provider': 'codex', 'entry': '', 'id': 'chat', 'host': 'one'}, 'owner')
            with patch.object(remote.store, 'poll', side_effect=offline) as read:
                self.assertEqual(root.list(), [])
                self.assertEqual(root.host_errors, [])
                self.assertEqual(root.list(), [])
                read.assert_called_once()
                with self.assertRaises(KeyError):
                    probe()
                remote.message_management.assert_not_called()

    def test_disabled_host_is_not_retried_or_maintained_even_with_an_existing_bridge(self):
        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory)
            path = home / '.codex-global-state.json'
            key = 'electron-account-remote-preference:remote-connection-auto-connect-by-host-id:account'
            state = {'codex-managed-remote-connections': [{'hostId': 'one', 'alias': 'fixture'}],
                     'electron-renderer-content-owner': 'account', key: {'one': True}}
            path.write_text(json.dumps(state), encoding='utf-8')
            root, remote = self._ssh_bridges(home)
            remote.store.poll_results['list'] = ('key', 1, None, 'stale failure')
            remote.live = {'busy': Mock()}
            remote.accounts, remote.closed = Mock(), Mock()
            remote._recover_desktop_transport, remote._maintain_session = Mock(), Mock()
            self.assertIs(root.for_host('one', cached=True), remote)
            self.assertIn('one', remote.hosts.hosts(cached=True))
            state[key]['one'] = False
            path.write_text(json.dumps(state), encoding='utf-8')
            with patch('bridge.app.service.retry_ssh') as retry:
                self.assertEqual(root.ssh_status(), [])
                with self.assertRaises(KeyError):
                    root.for_host('one', cached=True)
                with self.assertRaises(ValueError):
                    root.retry_ssh('one')
                remote.closed.wait.side_effect = [False, True]
                remote._maintain()
                retry.assert_not_called()
                remote._recover_desktop_transport.assert_not_called()
                remote._maintain_session.assert_not_called()
                self.assertEqual(remote.store.poll_results, {})
                self.assertIn('busy', remote.live)
                state[key]['one'] = True
                path.write_text(json.dumps(state), encoding='utf-8')
                root.retry_ssh('one')
                retry.assert_called_once_with('fixture')

    def test_passive_hosts_cache_invalidates_and_keeps_live_reads_independent(self):
        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory)
            path = home / '.codex-global-state.json'
            def save(alias):
                path.write_text(json.dumps({'codex-managed-remote-connections': [
                    {'hostId': 'remote:one', 'alias': alias, 'nested': {'name': 'original'}}]}), encoding='utf-8')
            save('first')
            hosts = AppHosts(home)
            with patch.object(hosts, 'state', wraps=hosts.state) as read:
                for _ in range(5):
                    value = hosts.hosts(cached=True)
                    self.assertEqual(value['remote:one']['alias'], 'first')
                    value['remote:one']['nested']['name'] = 'mutated'
                self.assertEqual(read.call_count, 1)
                self.assertEqual(hosts.hosts(cached=True)['remote:one']['nested']['name'], 'original')
                save('second-alias')
                self.assertEqual(hosts.hosts(cached=True)['remote:one']['alias'], 'second-alias')
                self.assertEqual(read.call_count, 2)
                hosts.hosts()
                hosts.hosts()
                self.assertEqual(read.call_count, 4)
                path.unlink()
                self.assertEqual(hosts.hosts(cached=True), {})
                save('replacement')
                self.assertEqual(hosts.hosts(cached=True)['remote:one']['alias'], 'replacement')

    def test_passive_hosts_cache_discards_a_file_replaced_while_reading(self):
        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory)
            path = home / '.codex-global-state.json'
            def state(alias):
                return json.dumps({'codex-managed-remote-connections': [
                    {'hostId': 'remote:one', 'alias': alias}]})
            path.write_text(state('old'), encoding='utf-8')
            replacement = home / 'replacement.json'
            replacement.write_text(state('replacement'), encoding='utf-8')
            hosts = AppHosts(home)
            read = hosts.state
            def replace_after_read():
                value = read()
                replacement.replace(path)
                return value
            with patch.object(hosts, 'state', side_effect=replace_after_read):
                self.assertEqual(hosts.hosts(cached=True), {})
            self.assertEqual(hosts.hosts(cached=True)['remote:one']['alias'], 'replacement')

    def test_passive_host_resolution_reuses_parse_but_regular_resolution_reads_fresh(self):
        from bridge.app.service import Bridge
        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory)
            (home / '.codex-global-state.json').write_text(json.dumps({
                'codex-managed-remote-connections': [{'hostId': 'remote:one', 'alias': 'server'}]}), encoding='utf-8')
            bridge = Bridge.__new__(Bridge)
            bridge.host = 'local'
            bridge.entries = None
            bridge.lock = threading.Lock()
            bridge.hosts = AppHosts(home)
            source = bridge.remote_bridges = {'remote:one': object()}
            with patch.object(bridge.hosts, 'state', wraps=bridge.hosts.state) as read:
                for _ in range(5):
                    self.assertIs(bridge.for_host('remote:one', cached=True), source['remote:one'])
                self.assertEqual(read.call_count, 1)
                for _ in range(3):
                    bridge.for_host('remote:one')
                self.assertEqual(read.call_count, 4)

    def test_managed_aliases_do_not_require_project_references(self):
        hosts = AppHosts(Path('/unused'))
        hosts.state = lambda: {'remote-projects': [{'hostId': 'remote:project'}],
                               'thread-project-membership-host-ids': {'thread': 'remote:member'},
                               'codex-managed-remote-connections': [
            {'hostId': 'remote:one', 'alias': 'saved-host', 'displayName': 'Saved'},
            {'hostId': 'remote:project', 'alias': 'project-host'},
            {'hostId': 'remote:member', 'alias': 'member-host'},
            {'hostId': 'remote:bad', 'alias': '-bad'},
            {'hostId': 'remote:spaces', 'alias': 'host ; command'},
        ]}
        self.assertEqual(set(hosts.hosts()), {'remote:one', 'remote:project', 'remote:member'})
        self.assertEqual(set(hosts.lifecycle_hosts()), {'remote:project', 'remote:member'})

    def test_ssh_login_shell_keeps_strict_options_and_alias_as_argument(self):
        command = ssh_command('saved-host')
        self.assertEqual(command[-2], 'saved-host')
        self.assertIn('"$SHELL" -lc', command[-1])
        self.assertIn('python3 -', command[-1])
        self.assertIn('StrictHostKeyChecking=yes', command)
        self.assertIn('BatchMode=yes', command)
        for alias in ('-bad', 'bad host', 'bad\ncommand', ''):
            with self.assertRaises(RemoteUnavailable):
                ssh_command(alias)

    def test_remote_diagnostics_carries_home_provenance_without_paths(self):
        store = RemoteStore('saved-host')
        with patch('bridge.clients.codex.remote.ssh_read', return_value={'status': 'ok'}) as read:
            result = store.discovery_diagnostics('thread-id')
        self.assertEqual(result, {'status': 'ok'})
        source = read.call_args.args[1]
        self.assertIn('discovery_diagnostics', source)
        self.assertIn('result["homeSource"] = home_source', source)
        self.assertNotIn('saved-host', source)


if __name__ == '__main__':
    unittest.main()
