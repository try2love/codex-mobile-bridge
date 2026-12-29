"""Desktop host compatibility without starting a second native executor."""
import json
import copy
import socket
import tempfile
import threading
import unittest
from types import SimpleNamespace
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from unittest.mock import patch
from unittest.mock import Mock

from bridge.clients.codex import desktop_runtime as runtime
from bridge.clients.codex import desktop_host
from bridge.clients.codex.desktop_stdio import DesktopStdio
from bridge.clients.codex.app_server import AppServerRequestNotSent, AppServerUnavailable, AppServerUnknownResult
from bridge.clients.codex.desktop_host import HostedSessions, CONTROL_METHODS, _Follower, MetadataClient
from bridge.clients.codex.ipc import DesktopIPC, IPCError, validate_stream_state
from bridge.clients.codex.remote import AppHosts


class HostedOwnerTests(unittest.TestCase):
    def test_hosted_sessions_never_construct_the_retired_cli_proxy(self):
        with tempfile.TemporaryDirectory() as folder:
            router = Mock()
            with patch('bridge.clients.codex.cli_session.CodexAppServer',
                       side_effect=AssertionError('Hosted must not construct the legacy CLI proxy')) as legacy_client:
                sessions = HostedSessions(folder, router, lambda *_: None, lambda *_: None)
            try:
                self.assertIsInstance(sessions.client, desktop_host._NativeClient)
                self.assertIs(sessions.client.router, router)
                legacy_client.assert_not_called()
            finally:
                sessions._disconnect()

    def test_desktop_readiness_uses_native_endpoint_or_real_desktop_snapshot(self):
        from bridge.app.service import Bridge
        bridge = SimpleNamespace(local=True, observation_enabled=lambda:True, codex_home=Path('/fixture'),
            ipc=SimpleNamespace(lock=threading.RLock(), socket=object(), client_id='client'),
            lock=threading.RLock(), live={})
        with patch.object(runtime, 'hosted_endpoint', return_value=None) as endpoint:
            self.assertFalse(Bridge.desktop_connection_ready(bridge))
            bridge.live['ide'] = SimpleNamespace(origin='ide', runtime='desktop', connected=True)
            self.assertFalse(Bridge.desktop_connection_ready(bridge))
            bridge.live['desktop'] = SimpleNamespace(origin='desktop', runtime='desktop', connected=True)
            self.assertTrue(Bridge.desktop_connection_ready(bridge))
            bridge.ipc.socket = None
            self.assertFalse(Bridge.desktop_connection_ready(bridge))
            endpoint.return_value = {'path':'/verified.sock', 'generation':'g'}
            self.assertFalse(Bridge.desktop_connection_ready(bridge))
            bridge.ipc.socket = object()
            bridge.ipc.hosted = True
            bridge.ipc.path = '/verified.sock'
            bridge.ipc.hosted_generation = 'g'
            self.assertTrue(Bridge.desktop_connection_ready(bridge))
            bridge.ipc.hosted_generation = 'previous'
            self.assertFalse(Bridge.desktop_connection_ready(bridge))
            endpoint.side_effect = ValueError('process generation changed')
            self.assertFalse(Bridge.desktop_connection_ready(bridge))

    def test_primary_app_and_its_bundled_host_have_the_same_verified_owner(self):
        app = {'pid': 1, 'parent': 99, 'image': '/Applications/Codex.app/Contents/MacOS/Codex'}
        host = {'pid': 2, 'parent': 1, 'image': '/Applications/Codex.app/Contents/Frameworks/Runtime.framework/Helpers/Host.app/Contents/MacOS/Host'}
        with patch.object(runtime.sys, 'platform', 'darwin'), \
             patch.object(runtime, 'process_identity', side_effect=lambda pid: dict({1: app, 2: host}[pid])):
            self.assertEqual(runtime.desktop_owner(app, app['image']), (app, None))
            self.assertEqual(runtime.desktop_owner(host, app['image']), (app, host))

    def test_unrelated_host_and_replaced_ancestor_are_rejected(self):
        app = {'pid': 1, 'parent': 99, 'image': '/Applications/Codex.app/Contents/MacOS/Codex'}
        host = {'pid': 2, 'parent': 1, 'image': '/tmp/Host'}
        with patch.object(runtime.sys, 'platform', 'darwin'), \
             patch.object(runtime, 'process_identity', return_value=app):
            with self.assertRaises(ValueError): runtime.desktop_owner(host, app['image'])
        host['image'] = '/Applications/Codex.app/Contents/Frameworks/Host'
        with patch.object(runtime.sys, 'platform', 'darwin'), \
             patch.object(runtime, 'process_identity', return_value={**app, 'image': '/Applications/Other.app/Contents/MacOS/Other'}):
            with self.assertRaises(ValueError): runtime.desktop_owner(host, app['image'])

    def test_native_host_launch_scopes_are_preserved(self):
        args = ['-c', 'features.code_mode_host=true', 'app-server', '--analytics-default-enabled',
                '--plugin-mcp-launch-cwd', 'plugin@source', 'cua_repl', '/project',
                '--mcp-launch-cwd', 'node_repl', '/runtime/node_repl', '/project']
        self.assertEqual(runtime.server_arguments(args, '/private/runtime.sock'),
                         args + ['--listen', 'unix:///private/runtime.sock'])
        self.assertIsNone(runtime.server_arguments(args[:-1], '/private/runtime.sock'))

    def test_windows_utility_host_and_legacy_main_are_distinguished_by_ancestry(self):
        main = {'pid': 1, 'parent': 99, 'image': 'C:/Codex/Codex.exe'}
        host = {'pid': 2, 'parent': 1, 'image': main['image']}
        identities = {1: main, 2: host, 99: {'image': 'C:/Windows/explorer.exe'}}
        with patch.object(runtime.sys, 'platform', 'win32'), \
             patch.object(runtime, 'process_identity', side_effect=lambda pid: identities[pid]):
            self.assertEqual(runtime.desktop_owner(main, main['image']), (main, None))
            self.assertEqual(runtime.desktop_owner(host, main['image']), (main, host))

    def test_invalid_hosted_record_never_connects_to_the_old_socket(self):
        ipc = DesktopIPC('/legacy.sock', codex_home='/fixture')
        with patch.object(runtime, 'hosted_endpoint', side_effect=ValueError('generation changed')), \
             patch('bridge.clients.codex.ipc.connect_stream') as connect:
            with self.assertRaises(IPCError): ipc.connect()
            connect.assert_not_called()

    def test_missing_hosted_endpoint_rejects_old_local_ipc_without_connecting(self):
        ipc = DesktopIPC('/legacy.sock', codex_home='/fixture')
        with patch.object(runtime, 'hosted_endpoint', return_value=None), \
             patch('bridge.clients.codex.ipc.connect_stream') as connect:
            with self.assertRaisesRegex(IPCError, '旧 IPC 连接不再兼容'):
                ipc.connect()
            connect.assert_not_called()

    def test_existing_hosted_socket_is_closed_if_its_record_disappears_before_request(self):
        disconnected = Mock()
        ipc = DesktopIPC('/legacy.sock', on_disconnect=disconnected, codex_home='/fixture')
        old = Mock()
        ipc.socket, ipc.client_id, ipc.hosted = old, 'client', True
        ipc.path, ipc.hosted_generation = '/fixture/host.sock', 'generation'
        with patch.object(runtime, 'hosted_endpoint', return_value=None), \
                patch.object(ipc, '_send') as send:
            with self.assertRaisesRegex(IPCError, '本机 Codex Desktop 连接已变化'):
                ipc.request('thread-owner-discovery', {'conversationId': 'thread'})
            send.assert_not_called()
        old.shutdown.assert_called_once()
        old.close.assert_called_once()
        disconnected.assert_called_once()

    def test_windows_follower_owns_a_duplicate_and_closes_it_on_setup_failure(self):
        from bridge.platforms.windows import local_service
        api = Mock(); api.GetCurrentProcess.return_value = 1
        api.DuplicateHandle.return_value = 12; api.DUPLICATE_SAME_ACCESS = 2
        connection = Mock(); connection.fileno.return_value = 11
        with patch.dict('sys.modules', {'_winapi': api}), patch.object(local_service, 'WindowsPipe') as pipe:
            local_service.byte_stream(connection, duplicate=True)
            api.DuplicateHandle.assert_called_once_with(1, 11, 1, 0, False, 2)
            pipe.assert_called_once_with(12)
            connection.close.assert_not_called()
            api.SetNamedPipeHandleState.side_effect = OSError('pipe mode')
            with self.assertRaises(OSError): local_service.byte_stream(connection, duplicate=True)
            api.CloseHandle.assert_called_once_with(12)


class HostedAcceptTests(unittest.TestCase):
    def run_serve(self, failure=None):
        connections=[];streams={};followers=[];observed={}
        class Stream:
            def __init__(self,label):self.label,self.closed=label,False
            def close(self):self.closed=True
        class Connection:
            def __init__(self,label):self.label,self.closed=label,False
            def close(self):
                self.closed=True
                if self.label=='bad' and failure=='close':raise OSError('client already closed')
        peers=[] if failure is None else [Connection(label) for label in ('existing','bad','later')]
        connections.extend(peers)
        class Listener:
            calls=0
            close=Mock()
            def accept(self):
                self.calls+=1
                if self.calls>len(connections)+1:raise AssertionError('fatal listener failure was retried')
                if not peers:raise OSError('listener stopped')
                return peers.pop(0)
        listener=Listener()
        child=SimpleNamespace(pid=102,stdin=Mock(),stdout=Mock(),returncode=0,wait=Mock(return_value=0))
        class Stopped:
            stopped=False
            def is_set(self):return self.stopped
            def set(self):self.stopped=True
            def wait(self):
                observed['openBeforeAppEof']={label:not stream.closed for label,stream in streams.items()}
                observed['nativeOpenBeforeAppEof']=not child.stdin.close.called
                self.set()
        class Follower:
            closed=False
            def __init__(self,stream,*args):
                self.stream=stream
                followers.append(self)
            def read(self):pass
            def close(self):self.closed=True;self.stream.close()
        class Worker:
            def __init__(self,target,**kwargs):self.target=target
            def start(self):
                if self.target.__name__=='accept':self.target()
        def require_peer(connection,*,server,verify_image):
            self.assertTrue(server)
            if connection.label=='bad' and failure=='peer':raise PermissionError('untrusted peer')
        def byte_stream(connection,*,duplicate):
            self.assertTrue(duplicate)
            if connection.label=='bad' and failure=='conversion':raise BrokenPipeError('client disconnected')
            stream=Stream(connection.label);streams[connection.label]=stream
            return stream
        from bridge.platforms.windows import local_service
        temporary_root=Path(__file__).resolve().parents[1]/'.tmp'
        temporary_root.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir=temporary_root) as folder:
            home=Path(folder);config={'home':str(home),'cli':str(home/'native-cli')}
            runtime.private_directory(runtime.directory(home))
            app={'pid':100,'parent':99,'image':'official-app','created':1,'session':1}
            adapter={'pid':101,'parent':100,'image':'gateway','created':2,'session':1}
            native={'pid':102,'parent':101,'image':config['cli'],'created':3,'session':1}
            identities={100:app,101:adapter,102:native}
            with patch.object(desktop_host,'os',SimpleNamespace(name='nt',getpid=lambda:101)), \
                 patch.object(desktop_host,'threading',SimpleNamespace(Event=Stopped,Lock=threading.Lock,Thread=Worker)), \
                 patch.object(desktop_host,'signal',SimpleNamespace(SIGTERM=15,SIGINT=2,signal=Mock())), \
                 patch.object(desktop_host,'subprocess',SimpleNamespace(PIPE=-1,CREATE_NO_WINDOW=0,TimeoutExpired=TimeoutError)), \
                 patch.object(desktop_host,'HostedSessions'),patch.object(desktop_host,'DesktopStdio'), \
                 patch.object(desktop_host,'_Follower',Follower), \
                 patch.object(runtime,'process_identity',side_effect=lambda pid:dict(identities[pid])), \
                 patch.object(runtime,'spawn_native',return_value=child) as spawn, \
                 patch.object(local_service,'listener',return_value=listener), \
                 patch.object(local_service,'require_peer',side_effect=require_peer) as peer_check, \
                 patch.object(local_service,'byte_stream',side_effect=byte_stream):
                result=desktop_host.serve(config,app,None,['app-server'],{'id':1,'method':'initialize','params':{}})
        return {'result':result,'listener':listener,'connections':connections,'streams':streams,'followers':followers,
                'observed':observed,'peerCheck':peer_check,'spawn':spawn,'child':child,'unaccepted':peers}

    def test_rejected_peer_does_not_block_the_next_valid_connection(self):
        result=self.run_serve('peer')
        self.assertEqual([f.stream.label for f in result['followers']],['existing','later'])
        self.assertTrue(all(c.closed for c in result['connections']))
        self.assertNotIn('bad',result['streams'])
        self.assertEqual(result['observed']['openBeforeAppEof'],{'existing':True,'later':True})
        self.assertTrue(result['observed']['nativeOpenBeforeAppEof'])
        result['peerCheck'].assert_called()
        result['spawn'].assert_called_once()

    def test_disconnected_conversion_does_not_block_the_next_valid_connection(self):
        result=self.run_serve('conversion')
        self.assertEqual([f.stream.label for f in result['followers']],['existing','later'])
        self.assertTrue(all(c.closed for c in result['connections']))
        self.assertEqual(result['observed']['openBeforeAppEof'],{'existing':True,'later':True})
        self.assertTrue(result['observed']['nativeOpenBeforeAppEof'])

    def test_failed_original_close_releases_the_duplicate_without_a_follower(self):
        result=self.run_serve('close')
        self.assertEqual([f.stream.label for f in result['followers']],['existing','later'])
        self.assertTrue(result['streams']['bad'].closed)
        self.assertTrue(all(c.closed for c in result['connections']))
        self.assertTrue(result['observed']['openBeforeAppEof']['existing'])
        self.assertTrue(result['observed']['openBeforeAppEof']['later'])

    def test_listener_failure_exits_without_retrying_or_stopping_native_early(self):
        result=self.run_serve()
        self.assertEqual(result['result'],0)
        self.assertEqual(result['listener'].calls,1)
        result['listener'].close.assert_called_once()
        result['peerCheck'].assert_not_called()
        self.assertTrue(result['observed']['nativeOpenBeforeAppEof'])
        result['child'].stdin.close.assert_called_once()
        result['child'].wait.assert_called_once_with(timeout=25)


class HostedStdioTests(unittest.TestCase):
    def setUp(self):
        self.writes, self.app = [], []
        self.written = threading.Event()
        def write(data):
            self.writes.append(json.loads(data)); self.written.set()
        self.router = DesktopStdio(write, self.app.append, lambda info: None,
                                   control_methods={'thread/loaded/list', 'turn/start'})
        self.addCleanup(self.router.close)
        self.router.from_app({'id': 1, 'method': 'initialize', 'params': {}})
        self.router.from_native({'id': self.writes[-1]['id'], 'result': {'codexHome': '/fixture', 'userAgent': 'Codex Desktop/0.180.0'}})
        self.written.clear()

    def test_native_control_reply_is_private_and_the_app_keeps_receiving_events(self):
        with ThreadPoolExecutor(max_workers=1) as pool:
            call = pool.submit(self.router.request_packet, 'turn/start', {'threadId': 't'})
            self.assertTrue(self.written.wait(2))
            request = self.writes[-1]
            self.router.from_native({'id': request['id'], 'result': {'turn': {'id': 'turn'}}})
            self.assertEqual(call.result(2)['result']['turn']['id'], 'turn')
        event = {'method': 'turn/started', 'params': {'threadId': 't', 'turn': {'id': 'turn'}}}
        self.router.from_native(event)
        self.assertEqual(self.app[-1], event)
        self.assertEqual(len(self.app), 2)
        with self.assertRaises(AppServerRequestNotSent):
            self.router.request_packet('thread/resume', {'threadId': 't'})

    def test_desktop_and_phone_cannot_answer_the_same_approval_twice(self):
        approval = {'id': 7, 'method': 'item/commandExecution/requestApproval',
                    'params': {'threadId': 't', 'turnId': 'turn'}}
        self.router.from_native(approval)
        self.router.respond(7, {'decision': 'decline'}, thread_id='t')
        count = len(self.writes)
        self.router.from_app({'id': 7, 'result': {'decision': 'accept'}})
        self.assertEqual(len(self.writes), count)
        with self.assertRaises(AppServerRequestNotSent):
            self.router.respond(7, {'decision': 'accept'}, thread_id='t')
        self.router.from_native({**approval, 'id': 8})
        self.router.from_app({'id': 8, 'result': {'decision': 'decline'}})
        with self.assertRaises(AppServerRequestNotSent):
            self.router.respond(8, {'decision': 'accept'}, thread_id='t')

    def test_approval_cannot_cross_thread_boundaries(self):
        self.router.from_native({'id': 7, 'method': 'item/fileChange/requestApproval',
                                 'params': {'threadId': 'other'}})
        count = len(self.writes)
        with self.assertRaises(AppServerRequestNotSent):
            self.router.respond(7, {'decision': 'accept'}, thread_id='t')
        self.assertEqual(len(self.writes), count)

    def test_resolved_approval_cannot_be_replayed_by_either_view(self):
        self.router.from_native({'id': 7, 'method': 'item/fileChange/requestApproval',
                                 'params': {'threadId': 't'}})
        self.router.from_native({'method': 'serverRequest/resolved',
                                 'params': {'threadId': 't', 'requestId': 7}})
        count = len(self.writes)
        self.router.from_app({'id': 7, 'result': {'decision': 'accept'}})
        with self.assertRaises(AppServerRequestNotSent):
            self.router.respond(7, {'decision': 'accept'}, thread_id='t')
        self.assertEqual(len(self.writes), count)


class HostedSessionTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.thread = {'id': 't', 'cwd': self.temp.name, 'modelProvider': 'original-provider',
                       'model': 'original-model', 'status': {'type': 'idle'}, 'historyMode': 'paginated', 'canAcceptDirectInput': True,
                       'path': '/fixture/rollout.jsonl', 'ephemeral': False, 'turns': []}
        self.turns = [{'id': 'turn', 'status': 'completed', 'items': []}]
        self.items = [{'turnId': 'turn', 'item': {'type': 'agentMessage', 'id': 'answer', 'text': 'history'}}]
        self.writes, self.app, self.states = [], [], []
        self.drop_start = False
        def write(data):
            message = json.loads(data); self.writes.append(message)
            method = message.get('method')
            if method is None:
                return
            params = message.get('params') or {}
            if method == 'initialize': value = {'codexHome': self.temp.name, 'userAgent': 'Codex Desktop/0.180.0'}
            elif method == 'thread/loaded/list': value = {'data': ['t'], 'nextCursor': None}
            elif method == 'thread/read': value = {'thread': copy.deepcopy(self.thread)}
            elif method == 'thread/turns/list':
                self.assertEqual(params['itemsView'], 'notLoaded')
                value = {'data': [{**copy.deepcopy(turn), 'itemsView': 'notLoaded', 'items': []}
                                  for turn in reversed(self.turns[-params['limit']:])],
                         'itemsRevision': 'fixture',
                         'nextCursor': 'older' if len(self.turns) > params['limit'] else None}
            elif method == 'thread/items/list':
                rows = [copy.deepcopy(row) for row in self.items if params.get('turnId', row['turnId']) == row['turnId']]
                if params.get('sortDirection') == 'desc': rows.reverse()
                limit = params.get('limit', len(rows))
                value = {'data': rows[:limit], 'nextCursor': 'older-items' if len(rows) > limit else None}
            elif method == 'thread/sample': value = self.sample_result
            elif method == 'turn/start':
                if self.drop_start: return
                value = {'turn': {'id': 'new-turn', 'status': 'inProgress'}}
            elif method == 'thread/revert':
                self.router.from_native({'method': 'thread/status/changed',
                    'params': {'threadId': 't', 'status': {'type': 'notLoaded'}}})
                self.turns = []
                self.items = []
                value = {'thread': copy.deepcopy(self.thread)}
            elif method == 'turn/steer': value = {'turnId': params['expectedTurnId']}
            else: raise AssertionError(method)
            self.router.from_native({'id': message['id'], 'result': value})
        self.router = DesktopStdio(write, self.app.append, lambda value: None, control_methods=CONTROL_METHODS)
        self.state_changed = threading.Event()
        self.sessions = HostedSessions(self.temp.name, self.router,
            lambda tid, state: (self.states.append(state), self.state_changed.set()), lambda *args: None)
        self.addCleanup(self.sessions._disconnect)
        self.addCleanup(self.router.close)
        self.router.from_app({'id': 1, 'method': 'initialize', 'params': {}})

    def desktop_prediction(self, suggestion='接着做', **changes):
        self.sample_result = {'sourceTurnId': 'turn', 'text': json.dumps({'suggestion': suggestion})}
        params = {'threadId': 't', 'expectedTurnId': 'turn', 'threadSource': 'composer_predictions', **changes}
        self.router.from_app({'id': 8, 'method': 'thread/sample', 'params': params})

    def prediction_request(self):
        hint = self.sessions.predictions.describe('t')
        return {'sourceTurnId': 'turn', 'predictionId': hint['id'], 'generate': True}

    def test_prediction_reuses_desktop_result_and_keeps_turns_separate(self):
        # The desktop opened this thread before the phone followed it.
        self.router.from_app({'id': 7, 'method': 'thread/read', 'params': {'threadId': 't'}})
        self.router.from_native({'method': 'turn/started', 'params': {'threadId': 't', 'turn': self.turns[0]}})
        self.desktop_prediction()
        self.assertEqual(self.app[-1], {'id': 8, 'result': self.sample_result})
        self.sessions.attach('t')
        hint = self.sessions.predictions.describe('t')
        self.assertEqual(hint['text'], '接着做')
        self.desktop_prediction('其他功能', threadSource='other')
        self.assertEqual(self.sessions.predictions.describe('t'), hint)
        self.assertEqual(self.sessions.call('t', 'thread-follower-prediction',
                          {**self.prediction_request(), 'sourceTurnId': 'older'}), {})
        self.assertEqual(sum(p.get('method') == 'thread/sample' for p in self.writes), 2)

    def test_prediction_deduplicates_and_never_starts_a_turn(self):
        self.sessions.attach('t')
        self.sample_result = {'sourceTurnId': 'turn', 'text': '{"suggestion":"试一下"}'}
        params = self.prediction_request()
        def predict(**changes):
            return self.sessions.call('t', 'thread-follower-prediction', {**params, **changes})
        self.sessions.states['t']['threadRuntimeStatus'] = {'type': 'active'}
        self.assertEqual(predict(), {})
        self.sessions.states['t']['threadRuntimeStatus'] = {'type': 'idle'}
        self.assertEqual(predict(generate=False), {})
        self.assertEqual(predict(predictionId='0' * 24), {})
        done = threading.Event()
        self.sessions.predictions.notify = lambda tid: (done.set()
            if self.sessions.predictions.describe(tid)['status'] == 'ready' else None)
        self.assertEqual(predict(), {'pending': True})
        self.assertTrue(done.wait(2))
        self.assertEqual(predict(), {})
        self.assertEqual(self.sessions.predictions.describe('t')['text'], '试一下')
        self.assertEqual([p['method'] for p in self.writes if p.get('method') in
                          ('thread/sample', 'turn/start')], ['thread/sample'])
        params = next(p['params'] for p in self.writes if p.get('method') == 'thread/sample')
        self.assertTrue(params['disableMcp'])
        self.assertNotIn('effort', params)
        self.assertEqual(params['expectedTurnId'], 'turn')

    def test_configured_prediction_is_explicit_and_leaves_the_parent_unchanged(self):
        from bridge.app.service import Bridge, LiveSession
        from bridge.clients.codex.prediction_options import PredictionOptions
        self.thread['modelProvider'] = 'openai'
        (Path(self.temp.name)/'auth.json').write_text(json.dumps({'tokens': {'account_id': 'fixture'}}))
        session = LiveSession('t')
        session.state = self.sessions.attach('t')
        session.owner, session.connected = 'fixture', True
        bridge = Bridge.__new__(Bridge)
        bridge.host, bridge.lock, bridge.live = 'local', threading.Lock(), {'t': session}
        bridge.ipc = Mock(hosted=True, composer_predictions=True, prediction_options=False)
        bridge.prediction_options = PredictionOptions(self.temp.name)
        bridge._draft_account_identity = Mock(return_value='a'*64)
        bridge.catalog_reader = Mock()
        bridge.catalog_reader.get_kind.return_value = {'models': [{'id':'other', 'efforts':['new_effort']}]}
        initial = self.sessions.predictions.describe('t')
        session.composer_prediction = bridge._prediction_hint(session, {'composerPrediction':initial})
        settings = {'mode':'custom', 'model':'other', 'effort':'new_effort', 'prompt':'我的自定义要求', 'account':'a'*64}
        self.assertNotIn('options', session.view()['composerPrediction'])
        with self.assertRaises(ValueError):
            bridge.prediction('t', 'turn', initial['id'], True, settings=settings)
        self.sessions.predictions.configurable = bridge.ipc.prediction_options = True
        session.composer_prediction = bridge._prediction_hint(session, {'composerPrediction':initial})
        self.assertEqual(session.view()['composerPrediction']['options'], 1)
        self.assertEqual(bridge.prediction('t', 'turn', initial['id']), {})
        with self.assertRaises(ValueError):
            bridge.prediction('t', 'turn', initial['id'], True, settings={**settings, 'extra': 'ignore'})
        bridge._draft_account_identity.side_effect = ['a'*64, 'b'*64]
        with self.assertRaisesRegex(ValueError, '账号或会话已变化'):
            bridge.prediction('t', 'turn', initial['id'], True, settings=settings)
        bridge._draft_account_identity.side_effect = None
        bridge.ipc.request.assert_not_called()
        def send(method, params, **kw):
            return {'result': self.sessions.call('t', method, params)}
        bridge.ipc.request.side_effect = send
        self.sample_result = {'sourceTurnId':'turn', 'text':'{"suggestion":"检查一下"}'}
        done = threading.Event()
        self.sessions.predictions.notify = lambda _: done.set()
        self.assertEqual(bridge.prediction('t', 'turn', initial['id'], True, settings=settings), {'pending':True})
        self.assertTrue(done.wait(2))
        packet, = [p['params'] for p in self.writes if p.get('method') == 'thread/sample']
        self.assertEqual((packet['model'], packet['effort']), ('other','new_effort'))
        self.assertTrue(packet['disableMcp'])
        self.assertNotIn('threadSource', packet)
        self.assertNotIn('owner', packet)
        self.assertIn('我的自定义要求', packet['prompt'])
        self.assertNotIn('我的自定义要求', repr(session.view()))
        self.assertEqual(session.state['latestModel'], 'original-model')
        self.assertFalse(any(p.get('method') in ('turn/start','thread/resume','thread/settings/update') for p in self.writes))
        self.assertEqual(self.sessions.predictions.describe('t')['text'], '检查一下')

    def test_moderated_candidates_and_hidden_commands_are_not_offered(self):
        self.sessions.attach('t')
        for text in ('/compact', 'ok\nsend', 'ok\u202ehidden'):
            self.desktop_prediction(text)
            self.assertNotIn('text', self.sessions.predictions.describe('t'))
        self.desktop_prediction('正常内容')
        self.assertEqual(self.sessions.predictions.describe('t')['status'], 'ready')
        meta = {'prompt': {'check': {'outputs': [{'results':[{'labels':['signal']}]}]}}}
        self.router.from_native({'method':'turn/moderationMetadata','params':{'threadId':'t','turnId':'turn','metadata':meta}})
        self.assertIsNone(self.sessions.predictions.describe('t'))
        self.desktop_prediction('迟到的结果')
        self.assertIsNone(self.sessions.predictions.describe('t'))

    def test_account_change_invalidates_ready_and_inflight_predictions(self):
        self.sessions.attach('t')
        self.desktop_prediction()
        store = self.sessions.predictions
        old = store.describe('t')
        row = store.observe({'params': {'threadSource': 'composer_predictions', 'threadId': 't',
                                        'expectedTurnId': 'turn'}})
        self.assertEqual(old['status'], 'ready')
        self.router.from_native({'method': 'account/updated', 'params': {}})
        store.complete(row, {'sourceTurnId': 'turn', 'text': '{"suggestion":"晚到的建议"}'})
        current = store.describe('t')
        self.assertNotEqual(current['id'], old['id'])
        self.assertEqual(current['status'], 'available')

    def test_prediction_rejects_wrong_turn_and_invalid_sample(self):
        self.sessions.attach('t')
        for source, text in [('old', '{"suggestion":"过期"}'), ('turn', 'not json'),
                             ('turn', '{"suggestion":null}'), ('turn', None)]:
            self.sample_result = {'sourceTurnId': source, 'text': text}
            self.router.from_app({'id': 8, 'method': 'thread/sample', 'params': {'threadId': 't',
                                  'threadSource': 'composer_predictions', 'expectedTurnId': 'turn'}})
            self.assertNotIn('text', self.sessions.predictions.describe('t'))

    def test_prediction_requires_negotiation_and_delivers_text_only_with_the_right_snapshot(self):
        state = self.sessions.attach('t')
        self.desktop_prediction()
        def connect(**capability):
            follower = _Follower(Mock(), 'owner', 'token', 'generation', self.sessions)
            reply = follower.handle({'type': 'request', 'method': 'initialize', 'params': {
                'generation': 'generation', 'controlToken': 'token', **capability}})
            follower.following['t'] = 'local'
            return follower, reply
        old, init = connect()
        self.assertNotIn('composerPrediction', init)
        self.assertNotIn('composerPredictionOptions', connect(composerPrediction=1, composerPredictionOptions=1)[1])
        self.sessions.predictions.configurable = True
        self.assertEqual(connect(composerPrediction=1, composerPredictionOptions=1)[1]['composerPredictionOptions'], 1)
        self.assertNotIn('composerPredictionOptions', connect(composerPrediction=1)[1])
        self.assertEqual(old._prediction_extra('t', 'local', state, False), {})
        follower, init = connect(composerPrediction=1)
        self.assertEqual(init['composerPrediction'], 1)
        def extra(snapshot=None):
            return follower._prediction_extra('t', 'local', snapshot, snapshot is None)
        self.assertEqual(extra(), {})
        self.assertEqual(extra({**state, 'threadRuntimeStatus': {'type': 'active'}}), {})
        self.assertEqual(extra(), {})
        delivered = extra(state)['composerPrediction']
        self.assertEqual(delivered['text'], '接着做')
        self.assertEqual(extra(), {})
        repeated = extra(state)['composerPrediction']
        self.assertEqual(repeated['id'], delivered['id'])
        self.assertNotIn('text', repeated)
        self.assertEqual(follower._prediction_extra('t', 'ssh-id', state, False), {})
        self.desktop_prediction('新建议')
        updated = extra()['composerPrediction']
        self.assertNotEqual(updated['id'], delivered['id'])
        self.assertEqual(updated['text'], '新建议')

    def test_prediction_rejects_rebound_desktop_metadata_and_late_results(self):
        self.sessions.attach('t')
        with patch.object(self.router, 'write'):
            self.desktop_prediction()
        pending = next(iter(self.router.pending))
        self.thread['hostId'] = 'ssh-id'
        self.router.from_app({'id': 7, 'method': 'thread/read', 'params': {'threadId': 't'}})
        self.router.from_native({'id': pending, 'result': self.sample_result})
        self.assertIsNone(self.sessions.predictions.describe('t'))
        self.assertIn('t', self.sessions.joined)

    def test_prediction_rechecks_live_idle_without_invalidating_a_temporary_unload(self):
        self.sessions.attach('t')
        self.sessions.on_disconnect = Mock()
        for status in ('active', 'notLoaded', 'missing'):
            with self.subTest(status=status):
                self.sessions.predictions.forget('t')
                self.thread['status'] = {'type': status}
                done = threading.Event()
                self.sessions.predictions.notify = lambda tid: (done.set()
                    if self.sessions.predictions.describe(tid)['status'] == 'empty' else None)
                with patch.object(self.sessions.client, 'is_loaded', return_value=status != 'missing'):
                    self.sessions.call('t', 'thread-follower-prediction', self.prediction_request())
                    self.assertTrue(done.wait(2))
                self.assertIn('t', self.sessions.joined)
        self.sessions.on_disconnect.assert_not_called()
        self.assertFalse(any(p.get('method') in ('thread/sample', 'turn/start') for p in self.writes))

    def test_prediction_declines_during_desktop_revert_and_does_not_refollow(self):
        self.sessions.attach('t')
        self.sessions.on_disconnect = Mock()
        request = self.prediction_request()
        with patch.object(self.router, 'write'):
            self.router.from_app({'id': 20, 'method': 'thread/revert', 'params': {'threadId': 't'}})
        request_id = next(iter(self.router.pending))
        self.assertEqual(self.sessions.call('t', 'thread-follower-prediction', request), {})
        self.router.from_native({'method': 'thread/status/changed',
            'params': {'threadId': 't', 'status': {'type': 'notLoaded'}}})
        self.assertEqual(self.sessions.call('t', 'thread-follower-prediction', request), {})
        self.router.from_native({'id': request_id, 'result': {}})
        self.assertIn('t', self.sessions.joined)
        self.sessions.on_disconnect.assert_not_called()

    def test_prediction_reentry_preserves_completed_sample_but_fences_late_replies(self):
        self.sessions.retain('t', 'subscriber')
        self.desktop_prediction()
        old = self.sessions.predictions.describe('t')
        with patch.object(self.router, 'write'):
            self.desktop_prediction('迟到')
        request_id = next(iter(self.router.pending))
        self.sessions.release('t', 'subscriber')
        self.assertIsNone(self.sessions.predictions.describe('t'))
        self.sessions.retain('t', 'other')
        self.router.from_native({'id': request_id, 'result': self.sample_result})
        self.assertEqual(self.sessions.predictions.describe('t'), old)

    def test_manual_prediction_reentry_and_account_change_while_away(self):
        self.sessions.retain('t', 'subscriber')
        self.sample_result = {'sourceTurnId': 'turn', 'text': '{"suggestion":"手动生成"}'}
        done = threading.Event()
        store = self.sessions.predictions
        store.notify = lambda tid: done.set() if store.describe(tid)['status'] == 'ready' else None
        self.sessions.call('t', 'thread-follower-prediction', self.prediction_request())
        self.assertTrue(done.wait(2))
        old = store.describe('t')
        self.assertEqual(old['text'], '手动生成')
        self.sessions.release('t', 'subscriber')
        self.sessions.retain('t', 'other')
        self.assertEqual(store.describe('t'), old)
        store.notify = lambda tid: None
        self.sessions.release('t', 'other')
        self.router.from_native({'method': 'account/updated', 'params': {}})
        self.sessions.retain('t', 'new')
        self.assertNotIn('text', store.describe('t'))
        self.assertNotEqual(store.describe('t')['id'], old['id'])

    def test_prediction_release_discards_cache_and_late_app_replies(self):
        self.sessions.retain('t', 'subscriber')
        self.desktop_prediction()
        old = self.sessions.predictions.describe('t')
        with patch.object(self.router, 'write'):
            self.desktop_prediction('迟到')
        request_id = next(iter(self.router.pending))
        self.sessions.release('t', 'subscriber')
        self.thread['modelProvider'] = 'different-provider'
        self.sessions.retain('t', 'other')
        self.router.from_native({'id': request_id, 'result': self.sample_result})
        current = self.sessions.predictions.describe('t')
        self.assertNotEqual(old['id'], current['id'])
        self.assertNotIn('text', current)

    def test_only_the_old_local_host_reports_a_connector_update(self):
        from bridge.app.service import Bridge, LiveSession
        s = LiveSession('t')
        state = self.sessions.attach('t')
        s.owner = 'desktop-runtime:old'
        bridge = Bridge.__new__(Bridge)
        bridge.host, bridge.lock, bridge.live = 'local', threading.Lock(), {'t': s}
        bridge.ipc = Mock(hosted=True, hosted_generation='old', component_revision=0, composer_predictions=False)
        bridge.released_cli = Mock(contains=Mock(return_value=False))
        bridge.notification_event, bridge.notification_dirty = threading.Event(), set()
        bridge.store, bridge.accounts, bridge._access = None, None, Mock(return_value={'canSend':True})
        def publish():
            bridge._event({'method':'thread-stream-state-changed', 'sourceClientId':s.owner, 'version':13,
                'params':{'conversationId':'t', 'hostId':'local', 'change': {
                    'type':'snapshot', 'revision':1, 'conversationState':state}}})
        publish()
        self.assertEqual(s.view().get('composerPrediction'), {'status':'update-required'})
        self.assertTrue(s.connected)
        s.connection_epoch += 1
        self.assertNotIn('composerPrediction', s.view())
        bridge.ipc.hosted_generation = 'different'
        publish()
        self.assertNotIn('composerPrediction', s.view())
        bridge.ipc.hosted_generation = 'old'
        bridge.ipc.composer_predictions = True  # Compatible older host already supports suggestions.
        publish()
        self.assertNotIn('composerPrediction', s.view())
        bridge.ipc.request.assert_not_called()

    def test_prediction_view_and_gateway(self):
        from bridge.app.service import Bridge, LiveSession
        from bridge.features.sessions.sync import watch
        session = LiveSession('t')
        session.state = self.sessions.attach('t')
        session.owner = 'fixture'
        session.connected = True
        bridge = Bridge.__new__(Bridge)
        bridge.host = 'local'
        bridge.ipc = Mock(hosted=True, composer_predictions=True)
        bridge.lock, bridge.live = threading.Lock(), {'t': session}
        self.assertNotIn('composerPrediction', session.view())
        def snapshot():
            return bridge._prediction_hint(session, {'composerPrediction': self.sessions.predictions.describe('t')})
        session.composer_prediction = snapshot()
        hint = session.view()['composerPrediction']
        timeline = SimpleNamespace(meta=session.view(), rows=[])
        before = watch(timeline)['version']
        self.assertEqual(bridge.prediction('t', 'turn', hint['id']), {})
        bridge.ipc.request.assert_not_called()
        bridge.ipc.request.side_effect = IPCError('timeout')
        self.assertEqual(bridge.prediction('t', 'turn', hint['id'], True), {})
        self.assertTrue(session.connected)
        self.desktop_prediction()
        session.composer_prediction = snapshot()
        timeline.meta = session.view()
        self.assertFalse(watch(timeline, ifVersion=before)['notModified'])
        current = timeline.meta['composerPrediction']
        self.assertNotIn('text', current)
        self.assertEqual(bridge.prediction('t', 'turn', current['id']), {'text': '接着做'})
        self.assertEqual(bridge._prediction_hint(session, {'composerPrediction': current})['text'], '接着做')
        for text in ('/compact', 'ok\nsend', '\u202eabc', 'a'*501, 'x\t', 'ok\n'):
            self.assertIsNone(bridge._prediction_hint(session, {'composerPrediction': {**current, 'text': text}}))
        session.connecting = True
        self.assertEqual(bridge.prediction('t', 'turn', current['id']), {})
        self.assertEqual(bridge._prediction_hint(session, {'composerPrediction': current})['text'], '接着做')
        session.connecting = False
        with patch.dict(session.state, {'modelProvider': 'different'}):
            self.assertEqual(bridge.prediction('t', 'turn', current['id']), {})
            self.assertIsNone(bridge._prediction_hint(session, {'composerPrediction': current}))
        session.owner = 'replacement'
        self.assertEqual(bridge.prediction('t', 'turn', current['id']), {})
        session.owner = 'fixture'
        self.assertEqual(bridge.prediction('t', 'turn', hint['id']), {})
        bridge.ipc.composer_predictions = False
        self.assertEqual(bridge.prediction('t', 'turn', current['id'], True), {})
        bridge.ipc.request.assert_called_once()
        session.origin = 'cli'
        self.assertNotIn('composerPrediction', session.view())

    def test_prediction_never_holds_the_host_gate_across_ipc(self):
        from bridge.app.service import Bridge, LiveSession
        from bridge.features.accounts.operation_gate import OperationGate
        session = LiveSession('t')
        session.state = self.sessions.attach('t')
        session.owner, session.connected = 'fixture', True
        bridge = Bridge.__new__(Bridge)
        bridge.host, bridge.lock, bridge.live = 'local', threading.Lock(), {'t': session}
        bridge.entry_gate, bridge.closed = OperationGate(), threading.Event()
        bridge.accounts = SimpleNamespace(gate=OperationGate(), check_ready=Mock())
        bridge.ipc = Mock(hosted=True, composer_predictions=True)
        hint = self.sessions.predictions.describe('t')
        session.composer_prediction = bridge._prediction_hint(session, {'composerPrediction': hint})
        started, release = threading.Event(), threading.Event()
        def waiting(*args, **kwargs):
            started.set()
            release.wait(3)
            return {'result': {'pending': True}}
        bridge.ipc.request.side_effect = waiting
        with ThreadPoolExecutor(max_workers=1) as pool:
            task = pool.submit(bridge.prediction, 't', 'turn', hint['id'], True)
            try:
                self.assertTrue(started.wait(2))
                for gate in (bridge.entry_gate, bridge.accounts.gate):
                    self.assertTrue(gate.acquire(timeout=0.5))
                    gate.release()
            finally:
                release.set()
            self.assertEqual(task.result(timeout=2), {'pending': True})
        bridge.accounts.check_ready.assert_called_once()

    def test_prediction_rechecks_desktop_sampling_immediately_before_the_native_write(self):
        self.sessions.attach('t')
        send = self.router.request_packet
        settled = threading.Event()
        def intercept(method, *args, **kwargs):
            if method == 'thread/sample':
                self.desktop_prediction('桌面先到')
            return send(method, *args, **kwargs)
        def notify(tid):
            if not self.sessions.predictions.entries[tid].sampling:
                settled.set()
        self.sessions.predictions.notify = notify
        with patch.object(self.router, 'request_packet', side_effect=intercept):
            reply = self.sessions.call('t', 'thread-follower-prediction', self.prediction_request())
            self.assertEqual(reply, {'pending': True})
            self.assertTrue(settled.wait(2))
        self.assertEqual(self.sessions.predictions.describe('t')['text'], '桌面先到')
        self.assertEqual(len([p for p in self.writes if p.get('method') == 'thread/sample']), 1)

    def test_prediction_quick_response_and_subscription_fallback_are_mutually_exclusive(self):
        from bridge.app.service import Bridge, LiveSession
        state = self.sessions.attach('t')
        for case in ('sole', 'second-viewer', 'slow', 'connection-changed'):
            with self.subTest(case=case):
                s = LiveSession('t')
                s.state, s.owner, s.connected = state, 'fixture', True
                b = Bridge.__new__(Bridge)
                b.host, b.lock, b.live = 'local', threading.Lock(), {'t': s}
                b.ipc = Mock(hosted=True, composer_predictions=True)
                b.released_cli = Mock(contains=Mock(return_value=False))
                initial = self.sessions.predictions.describe('t')
                s.composer_prediction = b._prediction_hint(s, {'composerPrediction': initial})
                def result():
                    b._event({'method': 'thread-composer-prediction-changed', 'sourceClientId': 'fixture',
                        'params': {'conversationId': 't', 'hostId': 'local', 'composerPrediction':
                            {**initial, 'status': 'ready', 'text': '继续'}}})
                def request(*args, **kwargs):
                    if case != 'slow':
                        result()
                    if case == 'connection-changed':
                        s.connection_epoch += 1
                    return {'result': {'pending': True}}
                b.ipc.request.side_effect = request
                with patch('bridge.app.service.time.monotonic', side_effect=[0, 5]):
                    response = b.prediction('t', 'turn', initial['id'], True, inline=lambda: case != 'second-viewer')
                self.assertIsNone(s.inline_prediction)
                if case == 'slow':
                    result()
                self.assertEqual(response, {'text': '继续'} if case == 'sole' else {'pending': True})
                self.assertEqual(s.prediction_revision, 0 if case == 'sole' else 1)
                self.assertEqual(b.prediction('t', 'turn', initial['id']),
                                 {} if case == 'connection-changed' else {'text': '继续'})
                b.ipc.request.assert_called_once()

    def test_prediction_only_update_reuses_the_live_timeline_and_long_reply(self):
        from bridge.app.service import Bridge, LiveSession
        from bridge.features.sessions import sync
        self.items[0]['item']['text'] = '已读内容' * 40000
        s = LiveSession('t')
        s.state = self.sessions.attach('t')
        s.owner, s.connected = 'fixture', True
        bridge = Bridge.__new__(Bridge)
        bridge.host, bridge.lock, bridge.live = 'local', threading.Lock(), {'t': s}
        bridge.store = Mock(history_revision=Mock(return_value='same'))
        bridge.ipc = Mock(hosted=True, composer_predictions=True)
        bridge.released_cli = Mock(contains=Mock(return_value=False))
        bridge.session = Mock(return_value=s)
        bridge._sync_source = Mock(return_value='same')
        bridge._overlay_native_goal = lambda session, tid, view: view
        bridge._refresh_async = bridge._goal_runtime_available = bridge._refresh_session_goal = Mock(return_value=False)
        bridge._annotate_upload_attachments = bridge._merge_submission_attachments = Mock()
        def publish(hint):
            bridge._event({'method': 'thread-composer-prediction-changed', 'sourceClientId': 'fixture',
                'params': {'conversationId': 't', 'hostId': 'local', 'composerPrediction': hint}})
        publish(self.sessions.predictions.describe('t'))
        probe, _, _ = bridge.sync_watch_source('t')
        stamp = probe()
        version = bridge.timeline_read('t', sync_mode='watch')['version']
        initial = sync.read(s.sync_timeline, 'recent')
        self.assertIn('已读内容', initial['rows'][-1]['text'])
        known = {row['key']: row['version'] for row in initial['index']}
        original_rows = s.sync_timeline.rows
        self.desktop_prediction('私有建议')
        with patch.object(s, '_snapshot', side_effect=AssertionError('rebuilt history for a suggestion')):
            publish(self.sessions.predictions.describe('t'))
            self.assertNotEqual(probe(), stamp)
            self.assertFalse(bridge.timeline_read('t', sync_mode='watch', ifVersion=version)['notModified'])
            delta = sync.read(s.sync_timeline, 'recent', known=known, ifVersion=initial['version'])
            self.assertIs(s.sync_timeline.rows, original_rows)
            self.assertEqual(delta['rows'], [])
            self.assertEqual(delta['meta']['composerPrediction']['status'], 'ready')
            self.assertNotIn('私有建议', json.dumps(delta, ensure_ascii=False))
            publish(None)
            bridge.timeline_read('t', sync_mode='watch')
            self.assertNotIn('composerPrediction', s.sync_timeline.meta)
            self.assertTrue(s.connected)

    def test_additive_features_fields_items_and_notifications_preserve_baseline_control(self):
        self.thread['newFeature'] = {'enabled': True}
        self.turns[0]['newFeature'] = {'enabled': True}
        self.items.append({'turnId': 'turn', 'item': {'id': 'future', 'type': 'futureWidget', 'newField': [1, 2]}})
        state = self.sessions.attach('t')
        validate_stream_state(101, {**state, 'futureState': {'enabled': True}})
        event = {'method': 'futureFeature/progress', 'params': {'threadId':'t', 'newField': {'x':1}}}
        self.router.from_native(event)
        self.assertEqual(self.app[-1], event)
        result = self.sessions.call('t', 'thread-follower-start-turn', {'message':'baseline after additive update'})
        self.assertIsInstance(result, dict)
        self.assertTrue(any(packet.get('method') == 'turn/start' for packet in self.writes))

    def test_passive_attach_reads_paged_history_without_resuming(self):
        state = self.sessions.attach('t')
        validate_stream_state(99, state)
        self.assertEqual(state['turns'][0]['items'][0]['text'], 'history')
        self.assertEqual(state['modelProvider'], 'original-provider')
        methods = [m.get('method') for m in self.writes]
        self.assertNotIn('thread/resume', methods)
        self.assertNotIn('thread/start', methods)
        self.assertNotIn('turn/start', methods)
        with self.assertRaises(AppServerRequestNotSent): self.sessions.attach('saved-only')

    def test_new_paginated_turn_keeps_visible_history_before_any_output(self):
        from bridge.app.service import LiveSession
        before = self.sessions.attach('t')
        display = LiveSession('t')
        with display.condition:
            display.set_history(before)
            display.connected = True
            display.state = before
        self.assertEqual(display.view()['turns'][0]['messages'][0]['text'], 'history')
        self.turns.append({'id': 'new-turn', 'status': 'inProgress', 'items': []})
        self.items.append({'turnId': 'new-turn', 'item': {
            'type': 'userMessage', 'id': 'input', 'content': [{'type': 'inputText', 'text': 'new input'}]}})
        self.thread['status'] = {'type': 'active'}
        display.state = self.sessions.refresh('t')
        visible = display.view()
        self.assertEqual([turn['id'] for turn in visible['turns']], ['turn', 'new-turn'])
        self.assertEqual(visible['turns'][0]['messages'][0]['text'], 'history')
        self.assertEqual(visible['turns'][1]['messages'][0]['text'], 'new input')

    def test_paginated_tail_uses_only_observed_native_confirmed_items(self):
        self.sessions.attach('t')
        for i in range(45):
            tid = 'next-' + str(i)
            self.turns.append({'id': tid, 'status': 'completed', 'items': []})
            self.items.append({'turnId': tid, 'item': {'id': tid, 'type': 'agentMessage', 'text': tid}})
            state = self.sessions.refresh('t')
            self.assertEqual([t['turnId'] for t in state['turns']], [t['id'] for t in self.turns[-40:]])
        queries = [m['params'] for m in self.writes if m.get('method') == 'thread/items/list']
        self.assertEqual([p['turnId'] for p in queries], ['turn'] + ['next-' + str(i) for i in range(45)])
        self.assertFalse(state['turnsPagination']['hasLoadedOldest'])

    def test_reverted_headers_discard_removed_cached_turns(self):
        self.sessions.attach('t')
        self.turns.append({'id': 'new-turn', 'status': 'completed', 'items': []})
        self.sessions.refresh('t')
        # Native headers no longer confirm the old turn, even if the tail id stays.
        self.turns = self.turns[-1:]
        state = self.sessions.refresh('t')
        self.assertEqual([t['turnId'] for t in state['turns']], ['new-turn'])
        self.assertTrue(state['turnsPagination']['hasLoadedOldest'])
        self.turns.clear()
        self.assertEqual(self.sessions.refresh('t')['turns'], [])

    def test_existing_data_is_always_read_in_pages_and_old_edit_protocol_is_refused(self):
        self.thread['historyMode'] = 'legacy'
        self.sessions.attach('t')
        with self.assertRaises(AppServerRequestNotSent):
            self.sessions.call('t', 'thread-follower-edit-last-user-turn', {'turnId': 'turn', 'message': 'new'})
        self.assertTrue(any(m.get('method') == 'thread/turns/list' for m in self.writes))
        self.assertFalse(any(m.get('params', {}).get('includeTurns') for m in self.writes))
        self.assertFalse(any(m.get('method') in ('thread/rollback', 'thread/revert', 'turn/start') for m in self.writes))

    def test_direct_input_needs_fresh_native_permission(self):
        self.sessions.attach('t')
        del self.thread['canAcceptDirectInput']
        for method in ('thread-follower-start-turn', 'thread-follower-steer-turn', 'thread-follower-edit-last-user-turn'):
            with self.assertRaises(AppServerRequestNotSent):
                self.sessions.call('t', method, {})
        self.assertFalse(any(m.get('method') in ('thread/revert', 'turn/start', 'turn/steer') for m in self.writes))

    def test_partial_or_revised_item_page_blocks_edit_before_revert(self):
        self.items = [{'turnId': 'turn', 'item': {'type': 'userMessage', 'content': [{'type': 'text', 'text': 'old'}]}}]
        self.sessions.attach('t')
        original = self.sessions.client.request
        for partial in (True, False):
            headers = []
            def request(method, *args, **kwargs):
                result = original(method, *args, **kwargs)
                if method == 'thread/turns/list':
                    headers.append(result)
                    if len(headers) == 2:
                        result['itemsRevision'] = 'changed'
                if method == 'thread/items/list' and partial:
                    result['nextCursor'] = 'more'
                return result
            with patch.object(self.sessions.client, 'request', side_effect=request), self.assertRaises(AppServerRequestNotSent):
                self.sessions.call('t', 'thread-follower-edit-last-user-turn', {'turnId': 'turn', 'message': 'new'})
            self.assertEqual(len(headers), 1 if partial else 2)
        self.assertFalse(any(m.get('method') in ('thread/revert', 'turn/start') for m in self.writes))

    def test_reconnect_does_not_reuse_previous_connection_history(self):
        self.sessions.attach('t')
        self.sessions._invalidate('t')
        self.turns.append({'id': 'new-turn', 'status': 'completed', 'items': []})
        state = self.sessions.attach('t')
        self.assertEqual([t['turnId'] for t in state['turns']], ['new-turn'])
        self.assertFalse(state['turnsPagination']['hasLoadedOldest'])

    def test_cached_tail_respects_byte_limit_without_loading_old_items(self):
        self.items[0]['item']['text'] = 'a' * 4096
        self.sessions.attach('t')
        self.turns.append({'id': 'new-turn', 'status': 'inProgress', 'items': []})
        with patch('bridge.clients.codex.desktop_host.MAX_LINE', 2048):
            state = self.sessions.refresh('t')
        self.assertEqual([t['turnId'] for t in state['turns']], ['new-turn'])
        self.assertFalse(state['turnsPagination']['hasLoadedOldest'])
        queries = [m['params']['turnId'] for m in self.writes if m.get('method') == 'thread/items/list']
        self.assertEqual(queries, ['turn', 'new-turn'])

    def test_cached_tail_status_comes_from_current_native_headers(self):
        self.turns[0]['status'] = 'inProgress'
        self.sessions.attach('t')
        self.turns[0].update(status='completed', completedAt=123)
        self.turns.append({'id': 'new-turn', 'status': 'inProgress', 'items': []})
        state = self.sessions.refresh('t')
        self.assertEqual(state['turns'][0]['status'], 'completed')
        self.assertEqual(state['turns'][0]['turnCompletedAtMs'], 123000)

    def test_same_status_delta_during_read_is_not_overwritten(self):
        self.turns[0]['status'] = 'inProgress'
        self.sessions.attach('t')
        original = self.sessions.client.request
        def request(method, params=None, *args, **kwargs):
            result = original(method, params, *args, **kwargs)
            if method == 'thread/items/list':
                self.router.from_native({'method': 'item/agentMessage/delta', 'params': {
                    'threadId': 't', 'turnId': 'turn', 'itemId': 'answer', 'delta': ' fresh'}})
            return result
        with patch.object(self.sessions.client, 'request', side_effect=request):
            state = self.sessions.refresh('t')
        self.assertEqual(state['turns'][0]['items'][0]['text'], 'history fresh')

    def test_newer_turn_event_wins_over_paginated_read(self):
        self.sessions.attach('t')
        original = self.sessions.client.request
        def request(method, params=None, *args, **kwargs):
            result = original(method, params, *args, **kwargs)
            if method == 'thread/items/list':
                self.router.from_native({'method': 'turn/started', 'params': {'threadId': 't',
                    'turn': {'id': 'event-turn', 'status': 'inProgress', 'items': []}}})
            return result
        with patch.object(self.sessions.client, 'request', side_effect=request):
            state = self.sessions.refresh('t')
        self.assertEqual([t['turnId'] for t in state['turns']], ['turn', 'event-turn'])
        self.assertEqual(state['threadRuntimeStatus']['type'], 'active')

    def test_attach_with_an_oversized_older_turn_only_reads_current_turn(self):
        self.turns.insert(0, {'id': 'old', 'status': 'completed', 'items': []})
        self.items.insert(0, {'turnId': 'old', 'item': {'type': 'agentMessage', 'text': 'x' * 8192}})
        with patch('bridge.clients.codex.desktop_host.MAX_LINE', 4096):
            state = self.sessions.attach('t')
        self.assertEqual(state['turnsPagination'], {'hasLoadedOldest': False})
        self.assertEqual([turn['turnId'] for turn in state['turns']], ['turn'])
        queries = [m['params'] for m in self.writes if m.get('method') == 'thread/items/list']
        self.assertEqual([p.get('turnId') for p in queries], ['turn'])

    def test_paginated_empty_thread_is_readable_before_materialization(self):
        self.thread['path'] = None
        state = self.sessions.attach('t')
        self.assertEqual(state['turns'], [])
        self.assertFalse(any(m.get('method') == 'thread/turns/list' for m in self.writes))

    def test_long_current_turn_connects_without_fetching_every_item_page(self):
        self.items = [{'turnId': 'turn', 'item': {'type': 'agentMessage', 'id': str(i), 'text': 'x'}} for i in range(2000)]
        state = self.sessions.attach('t')
        self.assertEqual(len(state['turns'][0]['items']), 100)
        self.assertEqual(state['turns'][0]['items'][-1]['id'], '1999')
        self.assertFalse(state['turnsPagination']['hasLoadedOldest'])
        self.assertEqual(len([m for m in self.writes if m.get('method') == 'thread/items/list']), 1)

    def test_slow_projection_does_not_block_native_app_or_reply(self):
        self.sessions.attach('t')
        entered, release, delivered = threading.Event(), threading.Event(), threading.Event()
        original = self.sessions.publish_state
        def slow(thread_id, state):
            entered.set()
            release.wait(2)
            return original(thread_id, state)
        event = {'method': 'item/agentMessage/delta', 'params': {'threadId': 't', 'turnId': 'turn', 'itemId': 'answer', 'delta': '!'}}
        self.addCleanup(release.set)
        with patch.object(self.sessions, 'publish_state', side_effect=slow):
            worker = threading.Thread(target=lambda: (self.router.from_native(event), delivered.set()), daemon=True)
            worker.start()
            try:
                self.assertTrue(entered.wait(1))
                self.assertTrue(delivered.wait(.2), 'Desktop output waited for history projection')
                self.assertIn(event, self.app)
            finally:
                release.set()
                worker.join(2)

    def test_last_follower_release_discards_observation_without_closing_runtime(self):
        follower = _Follower(Mock(), 'owner', 'token', 'generation', self.sessions)
        follower.authenticated = True
        request = {'method': 'thread-stream-following-changed', 'sourceClientId': follower.client_id,
                   'params': {'hostId': 'local', 'conversationId': 't', 'following': True}}
        follower.handle(request)
        follower.handle({**request, 'params': {**request['params'], 'following': False}})
        self.assertNotIn('t', self.sessions.joined)
        self.assertNotIn('t', self.sessions.states)
        self.assertTrue(self.router.ready)

    def test_unknown_control_state_refuses_attachment_and_mutations(self):
        self.sessions.attach('t')
        self.thread['status'] = {'type': 'future-state'}
        with self.assertRaises(AppServerUnavailable): self.sessions.attach('t')
        with self.assertRaises(AppServerUnavailable):
            self.sessions.call('t', 'thread-follower-start-turn', {'turnStart': {'request': {'input': []}}})
        self.assertFalse(any(m.get('method') == 'turn/start' for m in self.writes))

    def test_unknown_turn_shape_also_refuses_mutations_before_native_dispatch(self):
        self.sessions.attach('t')
        self.sessions.states['t']['turns'][0]['status'] = 'future-status'
        with self.assertRaises(AppServerRequestNotSent):
            self.sessions.call('t', 'thread-follower-start-turn', {'turnStart': {'request': {'input': []}}})
        self.assertFalse(any(m.get('method') == 'turn/start' for m in self.writes))

    def test_unknown_send_result_is_not_replayed(self):
        self.sessions.attach('t'); self.drop_start = True
        with self.assertRaises(AppServerUnknownResult):
            self.sessions.call('t', 'thread-follower-start-turn',
                {'turnStart': {'request': {'input': [{'type': 'text', 'text': 'hello'}],
                                           'clientUserMessageId': 'submission'}}}, timeout=.01)
        sent = [m for m in self.writes if m.get('method') == 'turn/start']
        self.assertEqual(len(sent), 1)
        self.assertEqual(sent[0]['params']['threadId'], 't')
        self.assertNotIn('modelProvider', sent[0]['params'])
        self.assertNotIn('cwd', sent[0]['params'])

    def test_native_edit_preserves_attachments_and_reverts_only_the_confirmed_turn(self):
        self.items.insert(0, {'turnId': 'turn', 'item': {'type': 'userMessage', 'id': 'user',
            'content': [{'type': 'text', 'text': 'original'}, {'type': 'localImage', 'path': '/fixture/image.png'}]}})
        self.sessions.attach('t')
        self.sessions.call('t', 'thread-follower-edit-last-user-turn', {'turnId': 'turn', 'message': 'edited'})
        writes = [m for m in self.writes if m.get('method') in ('thread/revert', 'turn/start')]
        self.assertEqual([m['method'] for m in writes], ['thread/revert', 'turn/start'])
        self.assertEqual(writes[0]['params'], {'threadId': 't', 'beforeTurnId': 'turn'})
        self.assertEqual(writes[1]['params']['input'], [{'type': 'text', 'text': 'edited', 'text_elements': []},
                                                     {'type': 'localImage', 'path': '/fixture/image.png'}])
        self.assertNotIn('modelProvider', writes[1]['params'])

    def test_edit_unknown_send_cannot_report_the_whole_operation_unsent(self):
        self.items = [{'turnId': 'turn', 'item': {'type': 'userMessage', 'content': [{'type': 'text', 'text': 'old'}]}}]
        self.sessions.attach('t')
        self.drop_start = True
        with self.assertRaises(AppServerUnknownResult):
            self.sessions.call('t', 'thread-follower-edit-last-user-turn', {'turnId': 'turn', 'message': 'new'}, timeout=.01)
        self.assertEqual(len([m for m in self.writes if m.get('method') == 'thread/revert']), 1)

    def test_edit_retains_the_native_file_reference_wrapper(self):
        from bridge.features.sessions.model import attachment_prompt
        original = attachment_prompt('old', [{'name': 'spec', 'path': '/fixture/spec.txt'}])
        self.items = [{'turnId': 'turn', 'item': {'type': 'userMessage', 'content': [{'type': 'text', 'text': original}]}}]
        self.sessions.attach('t')
        self.sessions.call('t', 'thread-follower-edit-last-user-turn', {'turnId': 'turn', 'message': 'new'})
        sent = next(m for m in self.writes if m.get('method') == 'turn/start')['params']['input'][0]['text']
        self.assertEqual(sent, attachment_prompt('new', [{'name': 'spec', 'path': '/fixture/spec.txt'}]))

    def test_edit_rejects_a_changed_turn_before_any_write(self):
        self.sessions.attach('t')
        with self.assertRaises(AppServerRequestNotSent):
            self.sessions.call('t', 'thread-follower-edit-last-user-turn', {'turnId': 'stale', 'message': 'new'})
        self.assertFalse(any(m.get('method') in ('thread/revert', 'turn/start') for m in self.writes))

    def test_running_followup_preserves_images_and_file_context(self):
        file_path = str(Path('/fixture/spec.txt').resolve())
        self.turns[0]['status'] = 'inProgress'
        self.sessions.attach('t')
        self.sessions.call('t', 'thread-follower-steer-turn', {
            'input': [{'type': 'text', 'text': 'follow up'}, {'type': 'localImage', 'path': '/fixture/image.png'}],
            'attachments': [{'path': '/fixture/image.png'}],
            'restoreMessage': {'context': {'fileAttachments': [{'path': file_path}]}}})
        call = next(m for m in self.writes if m.get('method') == 'turn/steer')
        self.assertEqual(call['params']['expectedTurnId'], 'turn')
        self.assertIn(file_path, call['params']['input'][0]['text'])
        self.assertEqual(call['params']['input'][1], {'type': 'localImage', 'path': '/fixture/image.png'})

    def test_one_follower_leaving_keeps_the_other_subscription_and_state(self):
        self.sessions.retain('t', 'one')
        self.sessions.retain('t', 'two')
        self.sessions.release('t', 'one')
        self.assertIn('t', self.sessions.joined)
        self.sessions.release('t', 'two')
        self.assertNotIn('t', self.sessions.states)

    def test_following_a_cold_chat_does_not_disconnect_other_chats(self):
        follower = _Follower(Mock(), 'owner', 'token', 'generation', self.sessions)
        follower.authenticated = True
        self.sessions.on_disconnect = lambda tid=None: follower.close() if tid in follower.following else None
        request = {'method': 'thread-stream-following-changed', 'sourceClientId': follower.client_id,
                   'params': {'hostId': 'local', 'conversationId': 't', 'following': True}}
        follower.handle(request)
        with self.assertRaises(AppServerRequestNotSent):
            follower.handle({**request, 'params': {**request['params'], 'conversationId': 'cold'}})
        self.assertFalse(follower.closed)
        self.assertIn('t', self.sessions.joined)
        self.assertEqual(follower.following, {'t': 'local'})

    def test_streamed_new_turn_keeps_previously_observed_history(self):
        self.sessions.attach('t')
        for tid in ('second', 'third'):
            self.turns.append({'id': tid, 'status': 'completed', 'items': []})
            self.items.append({'turnId': tid, 'item': {'id': tid, 'type': 'agentMessage', 'text': tid}})
            self.sessions.refresh('t')
        self.sessions.native_event({'method': 'turn/started', 'params': {'threadId': 't',
            'turn': {'id': 'fourth', 'status': 'inProgress', 'items': []}}})
        self.sessions.native_event({'method': 'item/agentMessage/delta', 'params': {'threadId': 't',
            'turnId': 'fourth', 'itemId': 'output', 'delta': 'new output'}})
        state = self.sessions.states['t']
        self.assertEqual([turn['turnId'] for turn in state['turns']], ['turn', 'second', 'third', 'fourth'])
        self.assertEqual(state['turns'][0]['items'][0]['text'], 'history')
        self.assertEqual(state['turns'][-1]['items'][0]['text'], 'new output')

    def test_cached_truncated_items_cannot_claim_complete_history(self):
        self.items = [{'turnId': 'turn', 'item': {'type': 'agentMessage', 'id': str(i), 'text': 'x'}}
                      for i in range(101)]
        self.sessions.attach('t')
        self.turns.append({'id': 'next', 'status': 'inProgress', 'items': []})
        state = self.sessions.refresh('t')
        self.assertEqual([turn['turnId'] for turn in state['turns']], ['turn', 'next'])
        self.assertFalse(state['turns'][0]['_itemsComplete'])
        self.assertFalse(state['turnsPagination']['hasLoadedOldest'])

    def test_streamed_turns_and_revision_evidence_remain_bounded(self):
        self.sessions.attach('t')
        for i in range(45):
            self.sessions.native_event({'method': 'turn/started', 'params': {'threadId': 't',
                'turn': {'id': 'stream-' + str(i), 'status': 'inProgress', 'items': []}}})
        turns = self.sessions.states['t']['turns']
        self.assertEqual([turn['turnId'] for turn in turns], ['stream-' + str(i) for i in range(5, 45)])
        self.assertLessEqual(len(self.sessions.turn_revisions['t']), 40)
        self.assertFalse(self.sessions.states['t']['turnsPagination']['hasLoadedOldest'])

    def test_streaming_state_is_bounded_and_deltas_remain_ordered(self):
        self.sessions.attach('t')
        for i in range(250):
            self.sessions.native_event({'method': 'item/started', 'params': {'threadId': 't', 'turnId': 'turn',
                'item': {'type': 'agentMessage', 'id': str(i), 'text': ''}}})
            self.sessions.native_event({'method': 'item/agentMessage/delta', 'params': {'threadId': 't', 'turnId': 'turn',
                'itemId': str(i), 'delta': str(i)}})
        state = self.sessions.states['t']
        self.assertEqual(len(state['turns'][0]['items']), 100)
        self.assertEqual(state['turns'][0]['items'][-1]['text'], '249')
        self.assertFalse(state['turns'][0]['_itemsComplete'])
        self.assertFalse(state['turnsPagination']['hasLoadedOldest'])

    def test_native_events_and_approvals_reach_both_views(self):
        self.sessions.attach('t')
        self.state_changed.clear()
        event = {'method': 'turn/started', 'params': {'threadId': 't',
                 'turn': {'id': 'active', 'status': 'inProgress', 'items': []}}}
        self.router.from_native(event)
        self.router.from_native({'method': 'item/agentMessage/delta',
            'params': {'threadId': 't', 'turnId': 'active', 'itemId': 'output', 'delta': 'live text'}})
        self.assertTrue(self.state_changed.wait(2))
        self.state_changed.clear()
        self.assertEqual(self.states[-1]['turns'][-1]['items'][0]['text'], 'live text')
        self.assertIn(event, self.app)
        approval = {'id': 41, 'method': 'item/commandExecution/requestApproval',
                    'params': {'threadId': 't', 'turnId': 'active'}}
        self.router.from_native(approval)
        self.assertTrue(self.state_changed.wait(2))
        self.state_changed.clear()
        self.assertEqual(self.states[-1]['requests'], [approval])
        self.sessions.call('t', 'thread-follower-command-approval-decision', {'requestId': 41, 'decision': 'decline'})
        self.assertEqual([m for m in self.writes if m.get('id') == 41],
                         [{'id': 41, 'result': {'decision': 'decline'}}])

    def test_approval_and_user_input_reply_to_original_jsonrpc_id(self):
        self.sessions.attach('t')
        for request_id, method, desktop_method, payload, expected in [
            (73, 'item/commandExecution/requestApproval', 'thread-follower-command-approval-decision',
             {'decision': 'decline'}, {'decision': 'decline'}),
            (74, 'item/tool/requestUserInput', 'thread-follower-submit-user-input',
             {'response': {'answers': {'choice': {'answers': ['continue']}}}},
             {'answers': {'choice': {'answers': ['continue']}}}),
        ]:
            with self.subTest(method=method), patch.object(self.sessions, '_queue_refresh'):
                self.router.from_native({'id': request_id, 'method': method,
                                         'params': {'threadId': 't'}})
                self.assertEqual(self.sessions.call('t', desktop_method,
                                                    {'requestId': request_id, **payload}), {'submitted': True})
                self.assertEqual([message for message in self.writes if message.get('id') == request_id],
                                 [{'id': request_id, 'result': expected}])
                self.assertNotIn(request_id, self.sessions.requests['t'])

    def test_uncertain_hosted_approval_response_is_never_replayed(self):
        self.sessions.attach('t')
        request_id = 91
        self.router.from_native({'id': request_id, 'method': 'item/tool/requestUserInput',
                                 'params': {'threadId': 't'}})
        with patch.object(self.router, 'respond',
                          side_effect=AppServerUnknownResult('response may have been sent')) as respond, \
                patch.object(self.sessions, '_queue_refresh'):
            with self.assertRaises(AppServerUnknownResult):
                self.sessions.call('t', 'thread-follower-submit-user-input',
                    {'requestId': request_id, 'response': {'answers': {'choice': {'answers': ['yes']}}}})
            self.assertNotIn(request_id, self.sessions.requests['t'])
            with self.assertRaises(AppServerUnavailable):
                self.sessions.call('t', 'thread-follower-submit-user-input',
                    {'requestId': request_id, 'response': {'answers': {'choice': {'answers': ['yes']}}}})
            respond.assert_called_once_with(request_id, {'answers': {'choice': {'answers': ['yes']}}}, thread_id='t')

    def test_release_restore_probes_without_publishing_an_unverified_peer(self):
        home = Path(self.temp.name).resolve()
        root = runtime.private_directory(runtime.directory(home))
        app = {'pid': 88, 'image': str(home/'desktop')}
        config = {'version': runtime.VERSION, 'home': str(home), 'cli': str(home/'cli'), 'application': app['image']}
        state = {'version': runtime.VERSION, 'home': str(home), 'enabled': False}
        record = {'app': app, 'transport': 'desktop-stdio'}
        for name, data in [('takeover', state), ('settings', config), ('active', record)]:
            runtime._write(root/(name + '.json'), json.dumps(data))
        endpoint = {'path': '/fixture/host.sock', 'controlToken': 'a' * 64, 'generation': 'one', 'record': record}
        before = (root/'active.json').read_bytes()
        for failure in ('changed', 'rejected', None):
            left, right = socket.socketpair()
            self.addCleanup(left.close); self.addCleanup(right.close)
            def require_enabled():
                # Deployed adapters check this on every request, including initialize.
                if runtime.takeover_disabled(home) or failure == 'rejected':
                    raise AppServerRequestNotSent('disabled')
            follower = _Follower(right, 'desktop-runtime:one', endpoint['controlToken'], 'one', self.sessions,
                                 verify=require_enabled)
            self.addCleanup(follower.close)
            threading.Thread(target=follower.read, daemon=True).start()
            def verify(*_):
                self.assertTrue(runtime.takeover_disabled(home))
                self.assertIsNone(runtime.hosted_endpoint(home))
            def retained(directory):
                if failure == 'changed' and not runtime.takeover_disabled(directory):
                    return dict(endpoint, generation='other')
                return endpoint
            with patch('bridge.clients.codex.ipc.connect_stream', return_value=left), \
                 patch.object(runtime, '_retained_endpoint', side_effect=retained), \
                 patch.object(runtime, 'verify_hosted_peer', side_effect=verify) as peer:
                if failure:
                    with self.assertRaisesRegex(ValueError, '原生连接已变化'):
                        runtime.restore_live_takeover(home, app, home/'cli')
                else:
                    self.assertTrue(runtime.restore_live_takeover(home, app, home/'cli'))
                peer.assert_called_once_with(left, endpoint)
            self.assertEqual(runtime.takeover_disabled(home), bool(failure))
            if failure:
                self.assertEqual(runtime.takeover_state(home), state)
            self.assertEqual((root/'active.json').read_bytes(), before)
            self.assertEqual([m['method'] for m in self.writes], ['initialize'])

    def test_production_ipc_handshake_follow_and_owner_use_the_same_runtime(self):
        self.sessions.predictions.configurable = True
        left, right = socket.socketpair()
        self.addCleanup(left.close); self.addCleanup(right.close)
        token, generation, owner = 'a' * 64, 'fixture-generation', 'desktop-runtime:fixture-generation'
        remote_host = 'remote-ssh-discovered:fixture'
        Path(self.temp.name, '.codex-global-state.json').write_text(json.dumps({
            'codex-managed-remote-connections': [{'hostId': remote_host, 'alias': 'fixture'}],
            'remote-projects': [{'id': 'project', 'hostId': remote_host, 'remotePath': self.thread['cwd']}],
            'thread-project-membership-host-ids': {'t': remote_host}}), encoding='utf-8')
        follower = _Follower(right, owner, token, generation, self.sessions)
        self.addCleanup(follower.close)
        self.sessions.on_state = follower.snapshot
        threading.Thread(target=follower.read, daemon=True).start()
        delivered = threading.Event(); snapshots = []
        def event(value):
            snapshots.append(value); delivered.set()
        endpoint = {'path': '/fixture/host.sock', 'generation': generation, 'controlToken': token}
        ipc = DesktopIPC('/fixture/old.sock', event, codex_home=self.temp.name)
        self.addCleanup(ipc.close)
        with patch('bridge.clients.codex.ipc.connect_stream', return_value=left), \
             patch.object(runtime, 'hosted_endpoint', return_value=endpoint), \
             patch.object(runtime, 'verify_hosted_peer') as verify:
            ipc.connect()
            verify.assert_called_once_with(left, endpoint)
            self.assertTrue(ipc.composer_predictions)
            self.assertTrue(ipc.prediction_options)
            self.assertEqual(ipc.component_revision, runtime.HOST_REVISION)
            self.assertEqual(ipc.owner('t'), owner)
            ipc.follow('t', owner)
            self.assertTrue(delivered.wait(2))
            self.assertEqual(snapshots[-1]['params']['change']['conversationState']['id'], 't')
            self.assertEqual(snapshots[-1]['params']['composerPrediction']['status'], 'available')
            delivered.clear()
            self.sessions.predictions.notify = follower.prediction_changed
            self.desktop_prediction()
            self.assertTrue(delivered.wait(2))
            self.assertEqual(snapshots[-1]['method'], 'thread-composer-prediction-changed')
            self.assertEqual(snapshots[-1]['params']['composerPrediction']['text'], '接着做')
            self.assertNotIn('change', snapshots[-1]['params'])
            ipc.follow('t', owner, False)
            with patch.object(ipc, '_remote_connection') as remote:
                with self.assertRaisesRegex(IPCError, 'no-client-found'):
                    ipc.request('thread-owner-discovery', {'hostId': 'local', 'conversationId': 'cold'})
                remote.assert_not_called()
            remote = Mock()
            remote.request.return_value = {'resultType': 'success', 'result': {'ok': True}}
            with patch.object(ipc, '_remote_connection', return_value=remote):
                self.assertEqual(ipc.request('thread-follower-interrupt-turn', {'conversationId': 'remote-thread'},
                                             target='remote-owner', host='remote:test')['result'], {'ok': True})
                remote.request.assert_called_once_with('thread-follower-interrupt-turn',
                    {'conversationId': 'remote-thread'}, 'remote-owner', 'remote:test', 15, deadline=None)
                ipc.follow('remote-thread', 'remote-owner', host='remote:test')
                remote.follow.assert_called_once_with('remote-thread', 'remote-owner', True, 'remote:test')
        self.assertFalse(any(m.get('method') in ('thread/resume', 'turn/start') for m in self.writes))

    def test_quota_preflight_reads_fresh_native_failure_through_hosted_ipc(self):
        from bridge.app.service import Bridge
        from bridge.features.sessions.quota_continue import candidate
        self.thread.update(modelProvider='openai', status={'type': 'systemError'})
        self.turns = [{'id': 'quota-turn', 'status': 'failed', 'items': [],
                       'error': {'codexErrorInfo': 'usageLimitExceeded'}}]
        left, right = socket.socketpair()
        self.addCleanup(left.close); self.addCleanup(right.close)
        owner = 'desktop-runtime:fixture-generation'
        follower = _Follower(right, owner, 'a' * 64, 'fixture-generation', self.sessions)
        self.addCleanup(follower.close)
        self.sessions.on_state = follower.snapshot
        threading.Thread(target=follower.read, daemon=True).start()
        bridge = Bridge.__new__(Bridge)
        bridge.host = 'local'; bridge.codex_home = Path(self.temp.name)
        bridge.ipc = SimpleNamespace(path='/fixture/old.sock', original_path='/fixture/old.sock', codex_home=self.temp.name)
        bridge.accounts = Mock(); bridge.accounts.blockers.return_value = []
        bridge.live = {}; bridge.remote_bridges = {}; bridge.lock = threading.RLock()
        observed = []
        def validate(state, actual_owner):
            observed.append(candidate(SimpleNamespace(connected=True, runtime='desktop', origin='desktop',
                state=state, owner=actual_owner)))
        endpoint = {'path': '/fixture/host.sock', 'generation': 'fixture-generation', 'controlToken': 'a' * 64}
        with patch('bridge.clients.codex.ipc.connect_stream', return_value=left), \
                patch.object(runtime, 'hosted_endpoint', return_value=endpoint) as endpoint_lookup, \
                patch.object(runtime, 'verify_hosted_peer') as verify:
            bridge.assert_desktop_idle(timeout=3, identifiers={'t'}, validate_state=validate, allow_quota_error=True)
        verify.assert_called_once_with(left, endpoint)
        self.assertTrue(endpoint_lookup.called)
        self.assertTrue(observed)
        self.assertTrue(all(row and row['turnId'] == 'quota-turn' and row['owner'] == owner for row in observed))
        self.assertFalse(any(m.get('method') in ('thread/resume', 'thread/start', 'turn/start') for m in self.writes))

    def test_metadata_preserves_native_errors_and_explicit_not_sent_results(self):
        client = MetadataClient(self.temp.name)
        with patch.object(client.client, 'request', return_value={'result': {
                'id': 'native', 'error': {'code': -32600, 'message': 'already has an active writer'}}}):
            with self.assertRaisesRegex(Exception, 'active writer') as error:
                client.request('thread/fork', {'threadId': 't'})
            self.assertEqual(error.exception.rpc_error['code'], -32600)
        failure = IPCError('generation changed'); failure.not_sent = True
        with patch.object(client.client, 'request', side_effect=failure):
            with self.assertRaises(AppServerRequestNotSent): client.request('thread/fork', {'threadId': 't'})


if __name__ == '__main__':
    unittest.main()
