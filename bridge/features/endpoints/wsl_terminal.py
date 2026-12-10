"""WSL PTYs use the same acknowledged input protocol as SSH terminals."""
import uuid
from bridge.features.terminals.manager import TerminalManager, directory_root
from bridge.platforms.posix.terminal import RemoteTerminalSession
from bridge.platforms.windows import wsl


class WslTerminals:
    def __init__(self):
        self.manager = TerminalManager()

    def terminal(self, entry, identifier, owner, action, params):
        uuid.UUID(identifier)
        directory = params.get('directory', 'project')
        if directory not in ('project', 'home') or ('directory' in params and action not in ('info', 'open')):
            raise ValueError('无效终端目录范围')
        if action in ('info', 'open'):
            def root():
                project = entry.store.get(identifier).get('cwd')
                return directory_root(project, directory, reader=lambda source: entry.read(entry.host, source))
            if action == 'info':
                return {'cwd': root(), 'host': entry.host, 'mode': 'pty', 'shell': None, 'directory': directory}
            def transport(source):
                source = 'import os\nos.environ["CODEX_HOME"]=' + repr(entry.row['home']) + '\n' + source
                return wsl.command(entry.row['distribution'], entry.row['user']) + ['-u', '-c', source]
            def factory(cwd, cols, rows):
                return RemoteTerminalSession(None, cwd, cols, rows, transport=transport, transport_name='WSL')
            result = self.manager.open_session(owner, identifier, params.get('id', ''), root,
                params.get('cols'), params.get('rows'), session_factory=factory)
            return {**result, 'host': entry.host, 'mode': 'pty'}
        if action not in ('input', 'resize', 'close', 'poll', 'complete'):
            raise ValueError('未知终端操作')
        session = self.manager.session(owner, identifier, params.get('id', ''))
        if action == 'input':
            return session.write(params.get('inputId'), params.get('data'))
        if action == 'resize':
            return session.resize(params.get('cols'), params.get('rows'))
        if action == 'complete':
            return session.complete(params.get('text'), params.get('selectionStart'))
        if action == 'close':
            session.stop()
            return {'closed': True}
        after, wait = params.get('after', 0), params.get('waitMs', 0)
        if type(after) is not int or not 0 <= after <= 10**12:
            raise ValueError('无效输出游标')
        if type(wait) is not int or not 0 <= wait <= 1000:
            raise ValueError('无效等待时间')
        return {**session.read(after, wait), 'host': entry.host, 'mode': 'pty'}

    def close(self):
        self.manager.close()
