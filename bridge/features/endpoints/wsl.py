"""WSL account safeguards and terminal routing."""
import copy
import json
import posixpath
import threading
import uuid
from pathlib import Path

from bridge.app.lifecycle import private_json
from bridge.clients.codex.ipc import IPCError
from bridge.clients.codex.remote import RemoteStore, RemoteUnavailable, payload
from bridge.clients.codex.shared_server import SharedServer
from bridge.clients.codex.configuration import magpie_managed
from bridge.features.accounts.draft_identity import draft_identity
from bridge.features.endpoints.wsl_features import WslFeatures
from bridge.platforms.windows import wsl
from bridge.resources import source_text


class WslStore(RemoteStore):
    def __init__(self, entry):
        super().__init__(entry.row['distribution'])
        self.entry = entry

    def call(self, method, args):
        if method not in ('get', 'list'):
            raise RemoteUnavailable('Python Gateway WSL Direct Codex session store is retired')
        source = source_text('features/sessions/store.py')
        source += '\ns=SessionStore(Path(' + repr(self.entry.row['home']) + '),source="cli")\n'
        source += 'print(json.dumps(s.' + method + '(**' + payload(args) + '),ensure_ascii=False))\n'
        return self.entry.read(self.alias, source, timeout=30)


class AccountSession:
    def __init__(self, identifier):
        self.id = identifier
        self.condition = threading.Condition(threading.RLock())
        self.state = {'id': identifier, 'requests': []}
        self.connected = False
        self.activating = False
        self.refreshing = False
        self.loading = False
        self.error = None

    def changed(self):
        self.condition.notify_all()


class WslEntry(WslFeatures):
    def __init__(self, row, directory):
        self.row = dict(row)
        self.host = row['id']
        self.data_dir = Path(directory)
        self.lock = threading.RLock()
        self.connection_lock = threading.RLock()
        self.write_lock = threading.RLock()
        self.closed = threading.Event()
        self.live = {}
        self.server = None
        self.generation = None
        self.daemon_identity = None
        self.subscriptions = {}
        self._managed_routes = {}
        self.receipts_path = self.data_dir / 'operations.json'
        self.receipts = json.loads(self.receipts_path.read_text(encoding='utf-8')) if self.receipts_path.exists() else {}
        self.store = WslStore(self)
        self._init_features()

    def read(self, alias, source, timeout=20):
        self._require_open()
        prefix = 'import os\nos.environ["CODEX_HOME"]=' + repr(self.row['home']) + '\n'
        try:
            return wsl.read(self.row['distribution'], prefix + source, self.row['user'], timeout)
        except (OSError, ValueError, TimeoutError) as exc:
            raise RemoteUnavailable('WSL 入口暂不可用，请检查发行版和原 Codex') from exc

    def _require_open(self):
        if self.closed.is_set():
            raise IPCError('WSL 入口已关闭')

    def runtime(self):
        with self.connection_lock:
            if self.closed.is_set():
                raise IPCError('WSL 入口已关闭')
            if self.server is not None and not self.server.closed:
                return self.server
            try:
                info = wsl.probe(self.row['distribution'], self.row['user'])
                item = next((home for home in info['homes'] if home['home'] == self.row['home']), None)
                daemon = item.get('daemon') if item else None
                if info['user'] != self.row['user'] or not daemon:
                    raise IPCError('WSL 现有 Codex 共享服务不可用；此网关不会启动或恢复 Direct 会话')
                self.daemon_identity = dict(daemon)
                stream = wsl.Stream(self.row['distribution'], self.row['user'], self.row['home'], daemon)
                if self.closed.is_set():
                    stream.close()
                    raise IPCError('WSL 入口已关闭')
                server = SharedServer(stream)
                self.generation = uuid.uuid4().hex
                self.subscriptions.clear()
                self.server = server
                if self.closed.is_set():
                    server.close()
                    raise IPCError('WSL 入口已关闭')
                return server.start()
            except (OSError, ValueError, TimeoutError) as exc:
                raise IPCError('无法连接已运行的 WSL Codex 共享服务；此网关不会启动 Direct 会话') from exc

    def account_session(self, identifier):
        uuid.UUID(identifier)
        with self.lock:
            return self.live.setdefault(identifier, AccountSession(identifier))

    def _account_draft_state(self, provider):
        from bridge.features.accounts.wsl_account_payload import worker_source
        source = worker_source() + '\n' + source_text('features/accounts/draft_identity.py')
        source += '\nstore=AccountStore("codex", ' + repr(self.row['home']) + ')\nfiles=store.files()\n'
        source += 'config=_toml_loads((files["config.toml"] or b"").decode())\n'
        source += 'owner=codex_account_identity(store.directory,' + payload(provider) + ',os.environ,shared_auth=True,toml_loads=_toml_loads)\n'
        source += 'print(json.dumps({"identity":_identity(files),"provider":config.get("model_provider","openai"),"owner":owner}))\n'
        value = self.read(self.row['distribution'], source)
        if not value.get('identity') or value.get('provider') != provider:
            raise IPCError('WSL 草稿账号身份无法核验，请刷新后重新选择')
        return {**value, 'accountIdentity': draft_identity('codex', self.host, provider, value['owner']) if value.get('owner') else ''}

    def _account_draft_catalog(self, provider):
        sessions, visited = {}, set()
        for archived in (False, True):
            offset = 0
            while True:
                rows = self.store.list(query='', limit=200, offset=offset, archived=archived, source='cli')
                if not isinstance(rows, list):
                    raise IPCError('WSL 历史会话目录无法完整核验，账号尚未切换')
                for row in rows:
                    identifier = row.get('id')
                    if not isinstance(identifier, str) or not identifier or identifier in visited:
                        raise IPCError('WSL 历史会话目录已变化，账号尚未切换')
                    visited.add(identifier)
                    if (row.get('model_provider') or 'openai') != provider:
                        continue
                    cwd = row.get('cwd')
                    if not isinstance(cwd, str) or not cwd or identifier in sessions:
                        raise IPCError('WSL 历史会话目录已变化，账号尚未切换')
                    sessions[identifier] = {'id': identifier, 'cwd': cwd, 'provider': provider}
                if len(rows) < 200:
                    break
                offset += len(rows)
        return sessions

    def capture_account_drafts(self, provider):
        state = self._account_draft_state(provider)
        sessions = self._account_draft_catalog(provider)
        if self._account_draft_state(provider) != state:
            raise IPCError('WSL 草稿账号身份已变化，账号尚未切换')
        return {'version': 1, 'entry': self.host, 'provider': provider, 'identity': state['identity'],
                'accountIdentity': state['accountIdentity'], 'sessions': list(sessions.values())}

    def _account_draft_records(self):
        path = self.data_dir / 'account-drafts.json'
        if not path.exists():
            return {'version': 1, 'entry': self.host, 'sessions': {}}
        value = json.loads(path.read_text(encoding='utf-8'))
        if value.get('version') != 1 or value.get('entry') != self.host or not isinstance(value.get('sessions'), dict):
            raise IPCError('WSL 草稿续接记录无法核验')
        return value

    def complete_account_drafts(self, snapshot, appliedIdentity):
        if (snapshot.get('version') != 1 or snapshot.get('entry') != self.host
                or not isinstance(snapshot.get('sessions'), list)):
            raise IPCError('WSL 草稿续接归属无法核验')
        provider = snapshot.get('provider')
        state = self._account_draft_state(provider)
        if state['identity'] != appliedIdentity:
            raise IPCError('WSL 草稿续接配置身份已变化')
        if not snapshot.get('accountIdentity') or not state['accountIdentity']:
            return []
        value = self._account_draft_records()
        updated = copy.deepcopy(value)
        drafts = []
        catalog = self._account_draft_catalog(provider)
        for saved in snapshot['sessions']:
            identifier = saved['id']
            current = catalog.get(identifier)
            if current != saved or saved['provider'] != provider:
                raise IPCError('原 WSL 草稿会话身份或目录已变化')
            previous = value['sessions'].get(identifier) or {}
            same_tuple = previous.get('cwd') == saved['cwd'] and previous.get('provider') == provider
            preceding = (previous.get('appliedIdentity') == snapshot['identity'] and
                         previous.get('accountIdentity') == snapshot['accountIdentity'])
            repeated = (previous.get('appliedIdentity') == appliedIdentity and
                        previous.get('accountIdentity') == state['accountIdentity'])
            prior = (previous.get('previousAccountIdentities') or []) if same_tuple and (preceding or repeated) else []
            lineage = list(dict.fromkeys([*prior, snapshot['accountIdentity']]))
            lineage = [item for item in lineage if isinstance(item, str) and len(item) == 64
                       and item != state['accountIdentity']][-32:]
            updated['sessions'][identifier] = {**saved, 'appliedIdentity': appliedIdentity,
                'accountIdentity': state['accountIdentity'], 'previousAccountIdentities': lineage}
            drafts.append({'id': identifier, 'previousAccountIdentity': snapshot['accountIdentity'],
                           'accountIdentity': state['accountIdentity']})
        if self._account_draft_state(provider) != state:
            raise IPCError('WSL 草稿续接配置身份已变化')
        self.data_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
        private_json(self.data_dir / 'account-drafts.json', updated)
        return drafts

    def _account_route(self):
        from bridge.features.accounts.wsl_account_payload import worker_source
        summary = worker_source()
        summary += '\nstore=AccountStore("codex", ' + repr(self.row['home']) + ')\nprint(json.dumps(store.route_summary()))\n'
        path = posixpath.join(self.row['home'], '.codex-mobile-bridge-accounts', 'store.json')
        source = 'import os,json\nif not os.path.lexists(' + repr(path) + '):\n print(json.dumps({"managed":False}))\nelse:\n exec(' + repr(summary) + ')\n'
        return self.read(self.row['distribution'], source)

    def _check_account_route(self, runtime, thread, *, new=False):
        route = self._account_route()
        if route.get('managed') is False:
            previous = self._managed_routes.get(thread.get('id'))
            if previous is not None and previous[0] == self.generation:
                raise IPCError('WSL 账号管理状态已变化，请退出原 WSL 服务后重新连接')
            return None
        if not route.get('valid'):
            raise IPCError('WSL 账号配置已变化，请在账号页面核验后重新连接')
        config = runtime.request('config/read', {'includeLayers': False, 'cwd': thread.get('cwd')}).get('config') or {}
        provider = config.get('model_provider') or 'openai'
        definition = (config.get('model_providers') or {}).get(provider) or {}
        if ((thread.get('modelProvider') and thread['modelProvider'] != provider) or provider != route['provider']):
            raise IPCError('此历史会话的提供商与当前接入不同；请先选择原接入')
        if (definition.get('base_url') != route['baseUrl']
                or definition.get('wire_api', 'responses') != 'responses'
                or definition.get('requires_openai_auth') is not True
                or config.get('cli_auth_credentials_store', 'file') != 'file'
                or config.get('openai_base_url') not in (None, route['baseUrl'])
                or config.get('forced_login_method') not in (None, 'api')
                or any(config.get(key) for key in ('profile', 'profiles', 'api_key_helper', 'credential_store'))
                or any(definition.get(key) for key in ('env_key', 'experimental_bearer_token', 'http_headers',
                    'env_http_headers', 'auth', 'aws', 'query_params', 'gateway_oauth'))):
            raise IPCError('此项目覆盖了已选择的 WSL API 地址或认证，请在原 CLI 修正项目配置后重新连接')
        proof = (self.generation, route['appliedIdentity'], route['accountIdentity'],
                 thread.get('cwd'), provider, thread.get('model'))
        previous = self._managed_routes.get(thread.get('id'))
        if (not new and thread.get('status', {}).get('type') != 'notLoaded'
                and (previous is None or previous[:-1] != proof[:-1])):
            raise IPCError('此 WSL 会话已由其他连接加载，无法核验原 API 路由；请退出原 WSL 服务后重新连接')
        return proof

    def access_summary(self):
        current = {'status': 'error', 'kind': 'external', 'id': None, 'name': 'WSL 外部管理'}
        try:
            config = self.runtime().request('config/read', {'includeLayers': False}).get('config') or {}
            current.update(status='ready', name='Magpie' if magpie_managed(config=config) else '原 WSL 终端接入')
        except (IPCError, RemoteUnavailable):
            pass
        return {'scope': 'wsl', 'scopeLabel': self.row['label'], 'accounts': [], 'current': current,
                'activeId': None, 'canSwitch': False, 'canManageDesktop': False, 'blockers': [],
                'switch': {'phase': 'idle'}, 'management': {'mode': 'external', 'external': True,
                    'reason': 'WSL 接入由原终端或 Magpie 管理，请在原环境中切换'},
                'desktopUpdate': {'state': 'unsupported'}, 'reminders': {}}

    def close(self):
        with self.write_lock:
            self.closed.set()
            self._close_features()
            server = self.server
            self.server = None
            if server is not None:
                server.close()
