#!/usr/bin/env python3
"""Linux native SSH-Desktop fixture: isolated home, two clients, loopback model."""
import argparse
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from bridge.clients.codex.app_server import CodexAppServer
from bridge.clients.codex.remote_desktop import RemoteDesktopIPC, proxy_command
from bridge.clients.codex.ipc import IPCError
from bridge.features.sessions.store import SessionStore


def wait(check, timeout=25):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        result = check()
        if result:
            return result
        time.sleep(.05)
    raise AssertionError('Isolated native fixture timed out')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--codex', required=True)
    parser.add_argument('--output', required=True)
    args = parser.parse_args()
    cli = Path(args.codex).resolve(strict=True)
    assert sys.platform == 'linux' and cli.is_absolute()
    calls, owner_events, bridge_events = [], [], []
    hold = threading.Event()
    approval_sent = False

    class Model(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_POST(self):
            nonlocal approval_sent
            value = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
            calls.append(value)
            user = next((x for x in reversed(value.get('input', [])) if x.get('role') == 'user'), {})
            text = json.dumps(user)
            item = {'id': 'msg_'+str(len(calls)), 'type': 'message', 'role': 'assistant',
                    'status': 'completed', 'content': [{'type': 'output_text', 'text': 'SSH_DESKTOP_OK', 'annotations': []}]}
            if 'Synthetic approval' in text and not approval_sent:
                approval_sent = True
                names = [x.get('name') for x in value.get('tools', [])]
                name = next(n for n in ('exec_command', 'shell_command', 'shell') if n in names)
                command = ({'cmd': 'printf SSH_APPROVAL_FIXTURE'} if name == 'exec_command' else
                           {'command': ['sh', '-c', 'printf SSH_APPROVAL_FIXTURE'] if name == 'shell' else 'printf SSH_APPROVAL_FIXTURE'})
                command.update(sandbox_permissions='require_escalated', justification='Isolated approval fixture')
                item = {'id': 'fc_fixture', 'type': 'function_call', 'call_id': 'call_fixture',
                        'name': name, 'arguments': json.dumps(command)}
            response = {'id': 'resp_'+str(len(calls)), 'object': 'response', 'created_at': 0,
                'status': 'completed', 'model': 'fixture-model', 'output': [item],
                'usage': {'input_tokens': 10, 'output_tokens': 5, 'total_tokens': 15}}
            events = [{'type': 'response.created', 'response': {**response, 'status': 'in_progress', 'output': []}},
                      {'type': 'response.output_item.added', 'output_index': 0, 'item': item},
                      {'type': 'response.output_item.done', 'output_index': 0, 'item': item},
                      {'type': 'response.completed', 'response': response}]
            self.send_response(200)
            self.send_header('Content-Type', 'text/event-stream')
            self.end_headers()
            try:
                if 'Synthetic hold' in text:
                    event = events.pop(0)
                    self.wfile.write(('event: '+event['type']+'\ndata: '+json.dumps(event)+'\n\n').encode())
                    self.wfile.flush()
                    hold.wait(30)
                for event in events:
                    self.wfile.write(('event: '+event['type']+'\ndata: '+json.dumps(event)+'\n\n').encode())
                    self.wfile.flush()
            except (OSError, BrokenPipeError):
                pass

    upstream = ThreadingHTTPServer(('127.0.0.1', 0), Model)
    threading.Thread(target=upstream.serve_forever, daemon=True).start()
    checks = []
    def passed(name):
        checks.append(name)
        print('PASS:', name, flush=True)
    try:
        with tempfile.TemporaryDirectory(prefix='cmb-ssh-fixture-') as folder:
            root = Path(folder)
            home = root/'home'
            home.mkdir(mode=0o700)
            config = home/'config.toml'
            config.write_text('model="fixture-model"\nmodel_provider="fixture"\napproval_policy="on-request"\n'
                'sandbox_mode="read-only"\ncli_auth_credentials_store="file"\n[analytics]\nenabled=false\n'
                '[model_providers.fixture]\nname="Loopback fixture"\nwire_api="responses"\n'
                'base_url="http://127.0.0.1:'+str(upstream.server_port)+'/v1"\n')
            original = config.read_bytes()
            environment = {k: v for k, v in os.environ.items() if not k.startswith(('OPENAI_', 'CODEX_'))}
            environment.update(CODEX_HOME=str(home), HOME=str(root))
            log = (root/'native.log').open('wb')
            proc = subprocess.Popen([str(cli), 'app-server', '--listen', 'unix://', '--managed-daemon'],
                env=environment, cwd=root, stdin=subprocess.DEVNULL, stdout=log, stderr=log)
            owner = ipc = None
            try:
                endpoint = home/'app-server-control/app-server-control.sock'
                wait(endpoint.exists)
                # The owned foreground fixture uses managed-daemon protocol but
                # has no installer supervisor. Publish only its real OS identity.
                from bridge.platforms.linux.codex_daemon_env import _identity
                state = home/'app-server-daemon'
                state.mkdir(mode=0o700, exist_ok=True)
                (state/'daemon.pid').write_text(json.dumps({'pid': proc.pid, 'processIdentity': {
                    'bootId': Path('/proc/sys/kernel/random/boot_id').read_text().strip(),
                    'startTicks': _identity(proc.pid)[0]}}))
                owner = CodexAppServer(endpoint, cli=cli, on_event=owner_events.append,
                    on_server_request=owner_events.append, client_name='Codex Desktop')
                owner.connect()
                thread = owner.request('thread/start', {'cwd': str(root)})['thread']
                sid = thread['id']
                owner.request('turn/start', {'threadId': sid, 'input': [{'type': 'text', 'text': 'Synthetic owner seed'}]})
                wait(lambda: any(x.get('method') == 'turn/completed' for x in owner_events))
                store = SessionStore(home)
                assert store.get(sid)['origin'] == 'desktop'

                def make_ipc():
                    value = RemoteDesktopIPC(str(root/'missing.sock'), home, 'ssh-fixture', 'fixture', store,
                                              bridge_events.append, lambda: None)
                    value.native.client.process_factory = lambda command, **kw: subprocess.Popen(
                        ['sh', '-c', command[-1]], env={**environment, 'SHELL': '/bin/sh'}, **kw)
                    return value
                ipc = make_ipc()
                ipc.connect()
                try:
                    ipc.follow(sid, None, host='ssh-fixture')
                    raise AssertionError('passive follow unexpectedly granted control')
                except IPCError:
                    pass
                assert len(calls) == 1
                passed('Verified native peer and passive read without resume or model request')
                ipc.activate(sid)
                assert bridge_events[-1]['params']['change']['conversationState']['id'] == sid
                assert proc.poll() is None
                passed('Explicit join of original Desktop thread on same native process')

                def send(text):
                    return ipc.request('thread-follower-start-turn', {'conversationId': sid,
                        'turnStart': {'request': {'input': [{'type': 'text', 'text': text}]}}},
                        target=ipc.client_id, host='ssh-fixture')['result']
                def idle():
                    return owner.request('thread/read', {'threadId': sid, 'includeTurns': False})['thread']['status']['type'] == 'idle'
                send('Synthetic bridge reply')
                wait(lambda: len(calls) >= 2 and idle())
                wait(lambda: any(x.get('method') == 'turn/completed' and
                    x['params']['turn'].get('status') == 'completed' for x in owner_events[2:]))
                passed('Bridge send publishes completion to original owner')
                send('Synthetic approval')
                def approval():
                    return next((r for r in ipc.native.requests.get(sid, {}).values()
                        if r['method'] == 'item/commandExecution/requestApproval'), None)
                request = wait(approval)
                owner_request = wait(lambda: next((event for event in owner_events
                    if event.get('method') == 'item/commandExecution/requestApproval' and
                    event.get('params', {}).get('threadId') == sid), None))
                ipc.request('thread-follower-command-approval-decision', {'conversationId': sid,
                    'requestId': request['id'], 'decision': 'cancel'}, target=ipc.client_id, host='ssh-fixture')
                wait(idle)
                wait(lambda: any(event.get('method') == 'serverRequest/resolved' and
                    event.get('params', {}).get('requestId') == owner_request['id'] for event in owner_events))
                try:
                    ipc.request('thread-follower-command-approval-decision', {'conversationId': sid,
                        'requestId': request['id'], 'decision': 'accept'}, target=ipc.client_id, host='ssh-fixture')
                    raise AssertionError('approval replay unexpectedly accepted')
                except IPCError:
                    pass
                passed('Approval delivered to both connections and consumed by Bridge once')
                count = len(calls)
                result = send('Synthetic hold interrupt')
                wait(lambda: len(calls) > count)
                ipc.request('thread-follower-interrupt-turn', {'conversationId': sid,
                    'expectedTurnId': result['turn']['id']}, target=ipc.client_id, host='ssh-fixture')
                wait(idle)
                passed('Bridge interrupts only original active turn')
                hold.set()
                ipc.close()
                assert idle()
                ipc = make_ipc()
                ipc.activate(sid)
                passed('Independent follower reconnects while original owner remains connected')
                count = len(calls)
                hold.clear()
                send('Synthetic hold disconnect')
                wait(lambda: len(calls) > count)
                ipc.close()
                hold.set()
                wait(idle)
                assert proc.poll() is None and config.read_bytes() == original
                assert not (home/'auth.json').exists()
                passed('Follower exit preserves owner task, provider and configuration')
            except Exception:
                log.flush()
                print((root/'native.log').read_text(errors='replace')[-5000:], flush=True)
                raise
            finally:
                hold.set()
                if ipc:
                    ipc.close()
                if owner:
                    owner.close()
                proc.terminate()
                try:
                    proc.wait(timeout=8)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=3)
                log.close()
    finally:
        hold.set()
        upstream.shutdown()
        upstream.server_close()
        Path(args.output).write_text(json.dumps({'checks': checks, 'passed': len(checks) == 7}, indent=2)+'\n')


if __name__ == '__main__':
    main()
