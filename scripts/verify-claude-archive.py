#!/usr/bin/env python3
"""Explicit, offline native picker acceptance using synthetic chats only.

No receipt is installed unless --record is provided. The selected configuration
is only stat'ed; native processes see a separate synthetic HOME/config/project.
macOS requires sandbox-exec; Linux/WSL requires an existing bubblewrap executable.
"""
import argparse
import codecs
import fcntl
import json
import os
from pathlib import Path
import pty
import re
import select
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import termios
import time
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from bridge.clients.claude import file_archive as archive


class Screen:
    """Small VT screen reader for picker acceptance, never a transcript parser."""
    def __init__(self, height=45, width=120):
        self.height, self.width = height, width
        self.rows = [[' ']*width for _ in range(height)]
        self.y = self.x = 0
        self.saved = (0, 0)
        self.pending = ''

    def feed(self, text):
        self.pending += text
        while self.pending:
            value = self.pending[0]
            if value == '\x1b':
                match = re.match(r'\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[78])', self.pending)
                if not match:
                    return
                code = match[0]
                self.pending = self.pending[len(code):]
                if code == '\x1b7': self.saved = (self.y, self.x)
                elif code == '\x1b8': self.y, self.x = self.saved
                elif code.startswith('\x1b['):
                    final, params = code[-1], code[2:-1]
                    if params.startswith(('?', '>')): continue
                    args = [int(n or 0) for n in params.split(';')] if all(n.isdigit() or not n for n in params.split(';')) else [0]
                    n = args[0] or 1
                    if final in ('H', 'f'): self.y, self.x = max(0, n-1), max(0, (args[1] or 1)-1) if len(args)>1 else 0
                    elif final == 'A': self.y -= n
                    elif final == 'B': self.y += n
                    elif final == 'C': self.x += n
                    elif final == 'D': self.x -= n
                    elif final == 'G': self.x = n-1
                    elif final == 'd': self.y = n-1
                    elif final == 'J' and args[0] in (2, 3): self.rows = [[' ']*self.width for _ in range(self.height)]
                    elif final == 'K':
                        start, end = (0, self.width) if args[0] == 2 else (0, self.x+1) if args[0] == 1 else (self.x, self.width)
                        self.rows[self.y][start:end] = [' ']*(end-start)
                    self.x = min(self.width-1, max(0, self.x))
                    self.y = min(self.height-1, max(0, self.y))
                continue
            self.pending = self.pending[1:]
            if value == '\r': self.x = 0
            elif value == '\n': self.y = min(self.height-1, self.y+1)
            elif value == '\b': self.x = max(0, self.x-1)
            elif value >= ' ':
                self.rows[self.y][self.x] = value
                self.x = min(self.width-1, self.x+1)

    def text(self):
        return '\n'.join(''.join(row).rstrip() for row in self.rows)


def sandbox_command(work, binary):
    runtime = Path(sys.base_prefix).resolve()
    if sys.platform == 'darwin':
        quoted = lambda path: json.dumps(str(path), ensure_ascii=False)
        policy = '''(version 1)
(deny default)
(import "system.sb")
(allow signal (target self))
(allow file-map-executable)
(allow file-ioctl (subpath "/dev"))
(allow ipc-posix-shm (ipc-posix-name "apple.shm.notification_center"))
(deny mach-lookup (global-name "com.apple.securityd") (global-name "com.apple.securityd.xpc"))
(allow process-exec process-fork process-info* sysctl-read)
(allow file-read-metadata)
(allow file-read* (subpath "/System") (subpath "/usr") (subpath "/bin") (subpath "/sbin") (subpath "/dev"))
(allow file-read* (literal %s) (subpath %s) (subpath %s))
(allow file-write* (subpath %s) (subpath "/dev"))
''' % (quoted(binary), quoted(runtime), quoted(work), quoted(work))
        file = work/'isolation.sb'
        file.write_text(policy)
        return ['/usr/bin/sandbox-exec', '-f', str(file)]
    if sys.platform == 'linux':
        bwrap = shutil.which('bwrap')
        if not bwrap:
            raise RuntimeError('Linux acceptance requires an existing bubblewrap; no software will be installed.')
        command = [bwrap, '--unshare-user', '--unshare-pid', '--unshare-net', '--unshare-ipc', '--unshare-uts',
                   '--new-session', '--die-with-parent', '--cap-drop', 'ALL', '--proc', '/proc', '--dev', '/dev', '--tmpfs', '/tmp']
        for path in ('/usr', '/bin', '/sbin', '/lib', '/lib64', '/etc/ld.so.cache', '/etc/localtime',
                     '/etc/passwd', '/etc/group', '/etc/nsswitch.conf'):
            if Path(path).exists(): command += ['--ro-bind', path, path]
        if not runtime.is_relative_to('/usr'):
            command += ['--ro-bind', str(runtime), str(runtime)]
        command += ['--ro-bind', str(binary), str(binary), '--bind', str(work), str(work)]
        return command
    raise RuntimeError('Native archive acceptance is not implemented for this platform.')


def check_isolation(command, work, env):
    # The sentinel is outside the allowed tree but still inside task-owned work.
    sentinel = work.parent/(work.name+'-outside')
    sentinel.write_text('synthetic isolation sentinel')
    try:
        with socket.socket() as listener:
            listener.bind(('127.0.0.1', 0));listener.listen(1)
            probe = '''import errno,json,os,socket,sys
checks={}
for name,path in [('outside',sys.argv[1]),('home',sys.argv[2])]:
    try:
        if name=='home': os.listdir(path)
        else:
            with open(path,'rb') as stream: stream.read(1)
        checks[name]=False
    except OSError as error: checks[name]=error.errno in (errno.EACCES,errno.EPERM,errno.ENOENT)
with socket.socket() as sock:
    sock.settimeout(2)
    checks['network']=sock.connect_ex(('127.0.0.1',int(sys.argv[3]))) in (errno.EACCES,errno.EPERM,errno.ENETUNREACH,errno.EHOSTUNREACH,errno.ECONNREFUSED)
print(json.dumps(checks))
'''
            result = subprocess.run(command+[str(Path(sys.executable).resolve()), '-I', '-S', '-B', '-c', probe,
                                   str(sentinel), str(Path.home()), str(listener.getsockname()[1])],
                                   cwd=work, env=env, capture_output=True, text=True, timeout=10)
            if result.returncode or json.loads(result.stdout) != {'outside': True, 'home': True, 'network': True}:
                raise RuntimeError('Isolation preflight failed: '+result.stderr[-800:])
    finally:
        sentinel.unlink()


def picker(command, work, env, project, binary, phase, target, control, other, expected):
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 45, 120, 0, 0))
    process = None
    raw = bytearray()
    try:
        process = subprocess.Popen(command+[str(binary), '--resume', '--setting-sources', 'user',
                                   '--strict-mcp-config', '--mcp-config', '{"mcpServers":{}}'],
                                   cwd=project, env=env, stdin=slave, stdout=slave, stderr=slave,
                                   start_new_session=True)
        os.close(slave);slave = None
        screen = Screen()
        decoder = codecs.getincrementaldecoder('utf-8')('replace')
        def wait_for(label, timeout):
            deadline = time.monotonic()+timeout
            while time.monotonic() < deadline:
                if process.poll() is not None: break
                ready, _, _ = select.select([master], [], [], 0.2)
                if not ready: continue
                try: chunk = os.read(master, 65536)
                except OSError: break
                if not chunk: break
                raw.extend(chunk)
                if len(raw) > 4*1024*1024: raise RuntimeError('Native picker output limit exceeded')
                screen.feed(decoder.decode(chunk))
                text = screen.text()
                if 'Resume session' in text and label in text and 'Esc to cancel' in text and 'Loading conversations' not in text:
                    return text
            raise RuntimeError('Native picker did not become ready: '+phase)
        current = wait_for(control, 45)
        if (target in current) != expected or other in current:
            raise RuntimeError('Unexpected current-project picker contents: '+phase)
        (work/(phase+'-current.txt')).write_text(current)
        if 'Ctrl+A' not in current: raise RuntimeError('All-project picker shortcut was not shown')
        os.write(master, b'\x01')
        all_projects = wait_for(other, 8)
        if (target in all_projects) != expected or control not in all_projects:
            raise RuntimeError('Unexpected all-project picker contents: '+phase)
        (work/(phase+'-all.txt')).write_text(all_projects)
    finally:
        (work/(phase+'.terminal')).write_bytes(raw)
        if slave is not None: os.close(slave)
        if process is not None and process.poll() is None:
            # Own isolated picker only. Never select a chat or send a prompt.
            os.write(master, b'\x1b')
            try: process.wait(timeout=2)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid, signal.SIGTERM)
                try: process.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL);process.wait(timeout=3)
        os.close(master)


def seed_chat(profile, project, title):
    native, user = str(uuid.uuid4()), str(uuid.uuid4())
    directory = profile/'projects'/re.sub(r'[^a-zA-Z0-9]', '-', str(project))
    directory.mkdir(parents=True, exist_ok=True)
    common = {'cwd': str(project), 'sessionId': native, 'isSidechain': False,
              'userType': 'external', 'timestamp': '2026-01-01T00:00:00.000Z'}
    rows = [{**common, 'type': 'user', 'uuid': user, 'parentUuid': None,
             'message': {'role': 'user', 'content': title}},
            {**common, 'type': 'assistant', 'uuid': str(uuid.uuid4()), 'parentUuid': user,
             'message': {'id': 'fixture', 'type': 'message', 'role': 'assistant',
                         'content': [{'type': 'text', 'text': 'Synthetic archive fixture.'}],
                         'model': 'synthetic', 'stop_reason': 'end_turn',
                         'usage': {'input_tokens': 1, 'output_tokens': 1}}}]
    path = directory/(native+'.jsonl')
    path.write_text(''.join(json.dumps(row)+'\n' for row in rows))
    return native, path


def validate(binary, work):
    identity = archive.capability_identity(binary)
    profile, project, other_project = work/'config', work/'project', work/'other-project'
    for directory in (profile, project, other_project, work/'home', work/'tmp'):
        directory.mkdir(mode=0o700)
    key = 'sk-ant-api03-invalid-offline-fixture'
    state = {'hasCompletedOnboarding': True, 'theme': 'light',
             'customApiKeyResponses': {'approved': [key[-20:]], 'rejected': []},
             'projects': {str(project): {'hasTrustDialogAccepted': True, 'allowedTools': [],
                                        'hasCompletedProjectOnboarding': True, 'mcpServers': {}}}}
    (profile/'.claude.json').write_text(json.dumps(state))
    (profile/'settings.json').write_text('{}')
    target, control, other = ['CMB_'+name+'_'+uuid.uuid4().hex[:8] for name in ('TARGET', 'CONTROL', 'OTHER')]
    native, path = seed_chat(profile, project, target)
    seed_chat(profile, project, control)
    seed_chat(profile, other_project, other)
    original = path.read_bytes()
    env = {'PATH': '/usr/bin:/bin:/usr/sbin:/sbin', 'HOME': str(work/'home'),
           'TMPDIR': str(work/'tmp'), 'CLAUDE_CODE_TMPDIR': str(work/'tmp'),
           'CLAUDE_CONFIG_DIR': str(profile), 'TERM': 'xterm-256color', 'LANG': 'en_US.UTF-8',
           'ANTHROPIC_API_KEY': key, 'DISABLE_UPDATES': '1', 'DISABLE_AUTOUPDATER': '1',
           'CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC': '1', 'CLAUDE_CODE_AUTO_CONNECT_IDE': 'false',
           'CLAUDE_CODE_DISABLE_OFFICIAL_MARKETPLACE_AUTOINSTALL': '1', 'IS_DEMO': '1'}
    command = sandbox_command(work, binary)
    check_isolation(command, work, env)
    checks = {'isolated': True}
    for phase, visible in (('visible', True), ('hidden', False), ('restored', True)):
        if phase == 'hidden': archive.change(profile, path, native, True)
        if phase == 'restored':
            archive.change(profile, profile/'bridge-archives'/native/path.name, native, False)
        picker(command, work, env, project, binary, phase, target, control, other, visible)
        checks[phase+'Current'] = checks[phase+'All'] = True
        print('Verified native picker:', phase, flush=True)
    checks['bytesPreserved'] = path.read_bytes() == original
    if not checks['bytesPreserved'] or archive.capability_identity(binary) != identity:
        raise RuntimeError('Native binary or synthetic transcript changed during acceptance')
    result = {'binary': identity, 'checks': checks, 'validatorRevision': archive.ARCHIVE_VALIDATOR_REVISION}
    (work/'acceptance.json').write_text(json.dumps(result, indent=2))
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--work-dir', type=Path, required=True)
    parser.add_argument('--config-dir', type=Path, help='Existing selected profile; required with --record')
    parser.add_argument('--record', action='store_true', help='After native acceptance, install a private capability receipt into the selected profile')
    args = parser.parse_args()
    if args.record and (args.config_dir is None or not args.config_dir.is_dir()):
        parser.error('--record requires an existing --config-dir')
    if sys.platform not in ('darwin', 'linux'): parser.error('This platform has no native acceptance validator')
    binary = args.binary.resolve(strict=True)
    profile_identity = archive._identity(args.config_dir) if args.record else None
    if args.record: archive.capability_path(args.config_dir)
    args.work_dir.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix='claude-archive-', dir=args.work_dir)).resolve()
    result = validate(binary, work)
    if args.record:
        if archive._identity(args.config_dir) != profile_identity:
            raise RuntimeError('Selected profile changed during native acceptance; no receipt installed')
        print('Receipt:', archive.record_capability(args.config_dir, binary, result['binary'], result['checks']))
    print('Evidence:', work)


if __name__ == '__main__':
    main()
