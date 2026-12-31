"""Attach to the existing Harness Desktop host; never start another runtime."""
import http.client
import json
import os
import re
import secrets
import shutil
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path
from bridge.features.accounts.models import NoRedirect
from bridge.app.lifecycle import private_json
from bridge.clients.errors import BridgeUnavailable, DesktopInternalError, HistoryPageTooLarge, ResumePreflightBlocked
from bridge.clients.file_mentions import file_mentions, display_file_mentions
from bridge.features.sessions.file_changes import incomplete_edit, text_change, valid_path
from bridge.features.sessions.create import ArchiveNotSent
from bridge.features.sessions.stream_json import JsonReader, JsonStream, StoredString, has_stored_text, json_body, text_length
from bridge.features.sessions.sleep import end_tool_sleep, project_tool_sleep
from bridge.clients.deepseek.setup import MARKER, insertion, require_directory, verified_installation, connector_identity, legacy_account_configured, without_empty_array
from bridge.clients.deepseek import provenance

PLUGIN_ID = re.compile(r'''["']?id["']?\s*:\s*["']?codex-mobile-desktop(?:["'\s,}]|$)''')
BRIDGE_REVISION = 13
MAX_RESPONSE_BYTES = 32 * 1024 * 1024
# Revisions 3–10 share the complete native-agent lifecycle schema; presentation
# and fork capability additions do not invalidate an older idle snapshot.
LIFECYCLE_REVISIONS = (3, 4, 5, 6, 7, 8, 9, 10, 11, 12, BRIDGE_REVISION)
UPDATE_REASON = 'Harness 接入需要更新，请结束任务后点击“重启并接入”'


def _write_patch(patch, text):
    patch = patch.resolve()
    temp = patch.with_suffix('.mobile.tmp')
    temp.write_text(text, encoding='utf-8')
    temp.chmod(patch.stat().st_mode & 0o777)
    temp.replace(patch)


class _SessionWatch:
    """One authenticated, owner-bound wait shared by every viewer of this chat."""
    interval = 3

    def __init__(self, adapter, sid, *, locate_record, transcript_events):
        self.adapter = adapter
        self.sid = sid
        self.revision = 0
        self.record_path = None
        self.transcript_events = transcript_events
        self.check_history = not transcript_events and not locate_record
        self.next_lookup = 0 if locate_record else None
        self.cursor = self._read(0)

    def _read(self, wait_ms):
        result = self.adapter.call('watch-session', self.sid, {
            'cursor': getattr(self, 'cursor', None), 'waitMs': wait_ms})
        cursor = result.get('cursor')
        if not isinstance(cursor, str) or not cursor or len(cursor) > 64:
            raise BridgeUnavailable('Harness 会话订阅已断开')
        if self.next_lookup is not None and time.monotonic() >= self.next_lookup:
            # New sessions may not have a JSONL yet. Keep the event channel
            # alive, retry after the first wait, then at most twice a minute.
            self.next_lookup = time.monotonic() + (self.interval if not wait_ms else 30)
            try:
                self.record_path = self.adapter._record_path(self.sid)
            except (OSError, ValueError, KeyError):
                pass
            if self.record_path:
                self.next_lookup = None
            if wait_ms:
                self.check_history = not self.transcript_events and not self.record_path
        return cursor

    def __call__(self, previous, timeout):
        cursor = self._read(int(timeout * 1000))
        if cursor != self.cursor:
            self.cursor = cursor
            self.revision += 1


class DeepSeek:
    def __init__(self, directory, home=None):
        self.directory = Path(directory).expanduser().resolve()
        self.home = Path(home or os.environ.get('DSH_HOME', '').strip() or Path.home()/'.dsh').expanduser().resolve()
        self.reused = False
        self.legacy_protocol = False
        self.installation = None
        self.receipts_path = None

    def install(self):
        return self.ensure_installed()

    def connection_error(self):
        if not (self.home/'profiles/desktop/cordis.patch.yml').is_file():
            return '未找到 Harness 桌面档案。使用 Web 或第三方客户端时，请在“第三方客户端：手动安装与绑定”中扫描并绑定其接入插件；官方桌面版请先启动一次并确认数据目录。'
        return 'DeepSeek 桌面未连接，请安装接入插件并重新打开 Harness'

    def repair_missing_connector(self, expected, check_stopped):
        from bridge.clients.deepseek.orphan import repair
        return repair(self, expected, check_stopped, private_json)

    def _line(self):
        entry = {'insert': [{'id': 'codex-mobile-desktop', 'name': (self.directory/'mobile-host.mjs').as_uri(),
                             'config': {'configPath': str(self.directory/'connection.json')}}]}
        return '- '+json.dumps(entry, ensure_ascii=False)

    def installation_status(self):
        patch = self.home/'profiles/desktop/cordis.patch.yml'
        text = patch.read_text('utf-8') if patch.is_file() else ''
        try:
            block = insertion(text)
        except ValueError:
            block = None
        owned = bool(block and block[0] == json.loads(self._line()[2:]) and len(PLUGIN_ID.findall(text)) == 1)
        return {'installed': owned, 'desktopProfileReady': patch.is_file(),
                'conflict': bool(MARKER in text or PLUGIN_ID.search(text)) and not owned}

    def discover_existing(self):
        """Inspect a desktop profile without installing, launching or rewriting it."""
        patch = self.home/'profiles/desktop/cordis.patch.yml'
        if not patch.is_file():
            return {'installed': False, 'desktopProfileReady': False, 'updateRequired': False}
        text = patch.read_text('utf-8')
        if MARKER not in text and not PLUGIN_ID.search(text):
            return {'installed': False, 'desktopProfileReady': True, 'updateRequired': False}
        return {**self.use_existing(), 'desktopProfileReady': True}

    def use_existing(self, directory=None):
        """Restore a verified previous Bridge connector without taking it over."""
        text = (self.home/'profiles/desktop/cordis.patch.yml').read_text('utf-8')
        block = insertion(text)
        verified = verified_installation(block[0], self.home) if block and len(PLUGIN_ID.findall(text)) == 1 else None
        if not verified or (directory is not None and Path(directory).resolve() != verified[0]):
            raise ValueError('已有 Harness 接入无法验证，尚未修改配置')
        self.directory, self.legacy_protocol, self.installation = verified
        self.reused = True
        self.receipts_path = self.directory.parent/'requests.sqlite'
        return {'installed': True, 'changed': False, 'restartRequired': self.legacy_protocol,
                'updateRequired': self.legacy_protocol, 'reused': True,
                'sourceDirectory': str(self.directory), 'protocolReady': True, 'legacyProtocol': self.legacy_protocol}

    def checkpoint_installation(self):
        self.use_existing()
        return provenance.checkpoint(self)

    def _record_installation(self, content, *, previous=None, pending_endpoint=None):
        _, metadata = provenance.packaged_source()
        credentials = json.loads((self.directory/'connection.json').read_text('utf-8'))
        entry = json.loads(self._line()[2:])
        if previous and previous['identity'] != provenance.identity(self.home, self.directory, entry, credentials):
            raise provenance.ProvenanceError('Harness 接入身份在安装期间变化，尚未登记')
        return provenance.write_receipt(self.home, self.directory, json.loads(self._line()[2:]), credentials, content,
                                        protocol=metadata['protocol'], revision=metadata['revision'],
                                        previous=previous, pending_endpoint=pending_endpoint)

    def pending_upgrade(self):
        """Only a recognized, strictly older installed revision may auto-update."""
        receipt = self.installation
        if (not receipt or not receipt.get('installationId') or receipt['protocol'] != provenance.PROTOCOL
                or receipt['revision'] not in LIFECYCLE_REVISIONS):
            return
        source = receipt['source']
        if (receipt['revision'] < BRIDGE_REVISION or
                source.get('revision', 0) < provenance.SOURCE_REVISION and
                source['sha256'] != provenance.source_digest(provenance.packaged_source()[0])):
            return (self.directory, receipt['installationId'], receipt['identity'], receipt['source']['sha256'])

    def update_existing(self, *, expected=None, check_stopped=None):
        """Keep the verified profile, endpoint credentials and request ledger in place."""
        from bridge.platforms.profile_lease import acquire
        lock = provenance.receipt_path(self.home, self.directory).with_suffix('.lock')
        provenance.plain_path(lock)
        with acquire(lock, busy='其他网关正在更新 Harness 接入，请稍后重试'):
            return self._update_stopped(expected, check_stopped)

    def _update_stopped(self, expected, check_stopped):
        self.use_existing(self.directory)
        if (self.installation['protocol'] != provenance.PROTOCOL or
                (self.installation['revision'], self.installation['source'].get('revision', 0)) >
                (BRIDGE_REVISION, provenance.SOURCE_REVISION)
                or expected is not None and expected != self.pending_upgrade()):
            raise provenance.ProvenanceError('Harness 接入版本或安装记录已变化，已保留现有接入')
        previous = provenance.checkpoint(self)
        target = self.directory/'mobile-host.mjs'
        content = Path(__file__).with_name('host.mjs').read_bytes()
        before = target.read_bytes()
        if provenance.source_digest(before) != previous['source']['sha256']:
            raise provenance.ProvenanceError('Harness 接入源码在更新期间变化，尚未替换')
        changed = before != content
        endpoint = self.directory/'endpoint.json'
        pending = json.loads(endpoint.read_text('utf-8')) if changed and endpoint.is_file() else previous.get('pendingEndpoint')
        if changed:
            fd, name = tempfile.mkstemp(prefix='.host-', dir=target.parent)
            try:
                with os.fdopen(fd, 'wb') as stream:
                    stream.write(content)
                if check_stopped:
                    check_stopped()
                if target.read_bytes() != before:
                    raise provenance.ProvenanceError('Harness 接入源码在更新期间变化，尚未替换')
                os.replace(name, target)
            finally:
                Path(name).unlink(missing_ok=True)
        self.installation = self._record_installation(content, previous=previous, pending_endpoint=pending)
        self.legacy_protocol = False
        return {'installed': True, 'changed': changed, 'restartRequired': True,
                'reused': True, 'sourceDirectory': str(self.directory)}

    def ensure_installed(self):
        """Attach to the user's existing desktop profile, without starting a Host.

        Repeated scans do not rewrite files or rotate an active connector token.
        A source update requires a normal desktop restart; it never restarts an
        active desktop from this configuration operation.
        """
        patch = self.home/'profiles/desktop/cordis.patch.yml'
        if not patch.is_file():
            raise ValueError('未找到 Harness 桌面配置，请先启动一次 DeepSeek Harness，或选择正确的数据目录')
        text = patch.read_text('utf-8')
        line = self._line()
        block = insertion(text)
        owned = bool(block and block[0] == json.loads(line[2:]) and len(PLUGIN_ID.findall(text)) == 1)
        verified = require_directory(block[0], self.home) if block and len(PLUGIN_ID.findall(text)) == 1 else None
        source = Path(__file__).with_name('host.mjs')
        # A previous preview may own an active Host. Reuse its verified transport
        # and receipt ledger without replacing its loaded source or credentials.
        if verified and (not owned or self.reused or verified[1] or
                         (verified[0]/'mobile-host.mjs').read_bytes() != source.read_bytes()):
            return self.use_existing()
        if (MARKER in text or PLUGIN_ID.search(text)) and not verified:
            raise ValueError('已有 Harness 接入无法验证，尚未修改配置')
        source = Path(__file__).with_name('host.mjs')
        target = self.directory/'mobile-host.mjs'
        content = source.read_bytes()
        source_changed = not target.is_file() or target.read_bytes() != content
        self.directory.mkdir(parents=True, exist_ok=True, mode=0o700)
        config = self.directory/'connection.json'
        config_changed = not config.exists()
        if not config.exists():
            private_json(config, {'token': secrets.token_urlsafe(32), 'endpoint': str(self.directory/'endpoint.json')})
        else:
            saved = json.loads(config.read_text('utf-8'))
            if not isinstance(saved.get('token'), str) or not saved['token'] or saved.get('endpoint') != str(self.directory/'endpoint.json'):
                raise ValueError('Harness 接入配置无效，请先移除接入后重新扫描')
        if source_changed:
            temp = target.with_suffix('.tmp')
            temp.write_bytes(content)
            temp.chmod(0o600)
            temp.replace(target)
        if not owned:
            backup = self.directory/'cordis.patch.before-mobile.yml'
            if not backup.exists():
                shutil.copyfile(patch, backup)
                backup.chmod(0o600)
            text = without_empty_array(text) + '\n'+MARKER+'\n'+line+'\n'
            _write_patch(patch, text)
        record = self.directory/'installation.json'
        if not record.exists() or not owned:
            private_json(record, {'home': str(self.home), 'line': line})
        previous = provenance.read_receipt(self.home, self.directory)
        self._record_installation(content, previous=previous, pending_endpoint=(previous or {}).get('pendingEndpoint'))
        changed = not owned or source_changed or config_changed
        return {'installed': True, 'changed': changed, 'restartRequired': changed}

    def uninstall(self):
        if self.reused:
            raise ValueError('当前使用已有 Harness 接入，未移除原接入配置')
        record = self.directory/'installation.json'
        if not record.exists():
            return {'installed': False}
        saved = json.loads(record.read_text())
        patch = Path(saved['home'])/'profiles/desktop/cordis.patch.yml'
        text = patch.read_text('utf-8')
        block = insertion(text)
        if not block or block[0] != json.loads(saved['line'][2:]) or len(PLUGIN_ID.findall(text)) != 1:
            raise ValueError('插件配置已被修改，请在 Harness 中检查后移除')
        remaining = text[:block[1]]+text[block[2]:]
        backup = self.directory/'cordis.patch.before-mobile.yml'
        if backup.is_file():
            original = backup.read_text('utf-8')
            normalized = without_empty_array(original)
            if normalized != original and remaining.strip() == normalized.strip():
                remaining = original
        _write_patch(patch, remaining)
        # Invalidate the current generation immediately; reload removes the plugin.
        config = self.directory/'connection.json'
        private_json(config, {'token': secrets.token_urlsafe(32), 'endpoint': str(self.directory/'endpoint.json')})
        record.unlink()
        provenance.receipt_path(self.home, self.directory).unlink(missing_ok=True)
        return {'installed': False, 'restartRequired': True}

    def native_watch(self, sid):
        status = self.call('status')
        if status.get('sessionEvents') is True and not status.get('updateRequired'):
            return _SessionWatch(self, sid, locate_record=status.get('recordLocation') is True,
                                 transcript_events=status.get('transcriptEvents') is True)

    def record_path(self, sid):
        if self.call('status').get('recordLocation') is not True:
            return None
        return self._record_path(sid)

    def _record_path(self, sid):
        value = self.call('record-location', sid)
        path = value.get('path')
        if valid_path(path):
            location = Path(path)
            if location.is_absolute() and not location.drive.startswith('\\\\'):
                return path
        return None

    def call(self, action, sid=None, body=None, *, expected_connection=None):
        receipt = None
        expected_endpoint = None
        turn_stream = action == 'detail' and (body or {}).get('historySync') is True
        if turn_stream:
            body = {key: item for key, item in body.items() if key != 'historySync'}
        if not getattr(self, 'manual', False):
            installation = self.installation_status()
            if not installation['installed'] and not installation['conflict']:
                raise BridgeUnavailable(self.connection_error())
            reused = self.reused
            self.use_existing(self.directory)
            self.reused = reused
            entry = json.loads(self._line()[2:])
            directory, credentials, content = connector_identity(entry, self.home)
            receipt = provenance.verify(self.home, directory, entry, credentials, content)
            if action not in ('status', 'list', 'detail', 'catalog', 'lifecycle', 'record-location', 'history-image', 'watch-session'):
                try:
                    expected_endpoint = json.loads((self.directory/'endpoint.json').read_text('utf-8'))
                except (OSError, ValueError) as exc:
                    raise BridgeUnavailable(self.connection_error()) from exc
                status = self.call('status')
                if status.get('connected') is not True:
                    raise BridgeUnavailable(self.connection_error())
                native_quit = (action == 'quit' and receipt['protocol'] == provenance.PROTOCOL and
                               type(status.get('bridgeRevision')) is int and status.get('nativeQuit') is True and
                               status.get('bridgeRevision') in LIFECYCLE_REVISIONS and not status.get('updateReason'))
                if status.get('updateRequired') and not native_quit:
                    raise ResumePreflightBlocked(status.get('updateReason') or UPDATE_REASON)
                current = connector_identity(entry, self.home)
                if current != (directory, credentials, content) or provenance.verify(self.home, directory, entry, current[1], current[2]) != receipt:
                    raise ResumePreflightBlocked('Harness 接入在核验期间变化，本次操作未发送，请重新检查')
        if action == 'create' and body and 'model' in body and self.call('status').get('createModels') is not True:
            raise ResumePreflightBlocked('Harness 接入需要更新后才能预设新会话模型；尚未创建会话')
        if action == 'send' and body and body.get('resolvedReferences'):
            body = {**body, 'text': file_mentions(body.get('text', ''), body['resolvedReferences'])}
            body.pop('resolvedReferences')
        if action == 'create' and body and body.get('directoryProject'):
            project = body['directoryProject']
            body = {**body, 'projectDirectory': project['directoryIdentity']}
            body.pop('directoryProject')
        try:
            config = json.loads((self.directory/'connection.json').read_text())
            endpoint = json.loads((self.directory/'endpoint.json').read_text())
            if (expected_connection is not None and (config, endpoint) != expected_connection or
                    expected_endpoint is not None and (endpoint != expected_endpoint or config != credentials)):
                raise ResumePreflightBlocked('Harness 运行实例或凭据已变化，本次操作未发送，请重新检查')
            port = endpoint['port']
            if not isinstance(port, int) or not 1 <= port <= 65535:
                raise ValueError('Harness 端口无效')
            request = urllib.request.Request(f'http://127.0.0.1:{port}/mobile', data=json.dumps({'action': action, 'sid': sid, 'body': body or {}}).encode(), headers={'Authorization': 'Bearer '+config['token'], 'Content-Type': 'application/json'})
            with urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect()).open(request, timeout=30) as response:
                paged = action == 'detail' and 'historyLimit' in (body or {})
                if action == 'detail' and (not paged or body['historyLimit'] == 1):
                    # Unpaged clients and single-record pages have no smaller
                    # native window. Stream the same read without changing writes.
                    try:
                        value = JsonReader(JsonStream(response)).read()
                    except (ValueError, EOFError) as exc:
                        raise BridgeUnavailable(self.connection_error()) from exc
                else:
                    raw = response.read(MAX_RESPONSE_BYTES + 1)
                    if len(raw) > MAX_RESPONSE_BYTES:
                        if paged:
                            raise HistoryPageTooLarge('请缩小历史分页后重试')
                        raise BridgeUnavailable('响应内容过大')
                    value = json.loads(raw)
        except urllib.error.HTTPError as exc:
            try:
                payload = json.loads(exc.read(4096))
                message = payload.get('error', 'Harness 拒绝了操作') if isinstance(payload, dict) else 'Harness 拒绝了操作'
                internal = exc.code >= 500 or (isinstance(payload, dict) and payload.get('internal') is True)
            except (OSError, http.client.HTTPException, ValueError):
                message = 'Harness 拒绝了操作'
                internal = exc.code >= 500
            finally:
                if getattr(exc, 'fp', None) is not None:
                    exc.close()
            if internal:
                raise DesktopInternalError(message) from exc
            raise BridgeUnavailable(message) from exc
        except (OSError, KeyError, http.client.HTTPException, json.JSONDecodeError, UnicodeDecodeError) as exc:
            # 捕获 HTTPException（如 IncompleteRead）及响应体解码异常，避免泄漏 500 或原始英文错误，
            # 同时保留上方的明确端口 ValueError 校验。
            raise BridgeUnavailable(self.connection_error()) from exc
        if not isinstance(value, dict):
            raise BridgeUnavailable(self.connection_error())
        if action == 'archive' and value.get('archiveNotSent') is True:
            raise ArchiveNotSent(value.get('message') or '原生客户端拒绝归档，操作未发送')
        if action == 'detail':
            records = value.pop('records', [])
            if turn_stream:
                value['_turnStream'] = True
            value['messages'] = messages(records, cwd=(value.get('session') or {}).get('cwd'), turn_stream=turn_stream)
            value['turns'] = turns(records)
            if not isinstance(value.get('capabilities'), dict):
                # Older connectors still provide readable history. Do not imply
                # their old message protocol supports the new composer controls.
                value['capabilities'] = {name: False for name in (
                    'models', 'effort', 'permissions', 'attachments', 'skills', 'queue', 'steer', 'send')}
                value['notice'] = UPDATE_REASON
        if action == 'status' and self.legacy_protocol and value.get('connected') and 'configured' not in value:
            configured = False
            if legacy_account_configured(self.home):
                rows = self.call('list').get('sessions', [])
                sid = next((row.get('id') for row in rows if row.get('id')), None)
                if sid:
                    catalog = self.call('catalog', sid, {'section': 'models'})
                    configured = any(str(model.get('id', '')).startswith('deepseek-account/') for model in catalog.get('models', []))
            value.update(configured=configured, configurationEvidence='stored-account-and-catalog' if configured else 'unknown',
                         protocolReady=True, legacyProtocol=True, reused=self.reused)
        if action == 'status':
            revision = value.get('bridgeRevision')
            value['updateRequired'] = self.legacy_protocol or type(revision) is not int or revision not in provenance.SUPPORTED_REVISIONS
            if receipt and (revision != receipt['revision'] or receipt.get('pendingEndpoint') == endpoint):
                value.update(updateRequired=True, updateReason='Harness 磁盘接入已更新，原进程尚未重新加载；请结束任务后重新接入')
        return value

    def project_environments(self):
        state = self.call('status')
        if not state.get('connected') or not state.get('projectDirectories'):
            return []
        return [{'surface': 'desktop', 'host': 'local', 'hostLabel': '此电脑',
                 'name': 'DSH Desktop · 此电脑', 'scope': str(self.home),
                 'createRequiresMessage': False}]


def turns(records):
    """Project native turn boundaries; an idle session is never completion evidence."""
    result = {}
    endings = {'completed', 'aborted', 'blocked', 'error', 'max-tokens', 'interrupted', 'forked'}
    for record in records:
        event = record.get('event', {})
        kind, data, sequence = event.get('type'), event.get('data') or {}, event.get('seq')
        if kind not in ('turn/start', 'turn/end'):
            continue
        turn = data.get('turn')
        if type(turn) is not int or turn < 0 or type(sequence) is not int or sequence < 0:
            continue
        identifier = str(turn)
        if identifier in result and result[identifier]['sequence'] >= sequence:
            continue
        value = {'turnId': identifier, 'status': 'inProgress', 'sequence': sequence}
        if kind == 'turn/end':
            reason = data.get('reason')
            ending = reason.get('kind') if isinstance(reason, dict) else None
            if ending not in endings:
                continue
            value.update(status='completed' if ending == 'completed' else 'interrupted' if ending in ('aborted', 'interrupted') else 'failed', endReason=ending)
        result[identifier] = value
    return sorted(result.values(), key=lambda value: value['sequence'])


def _edit_evidence(kind, data, cwd):
    if kind == 'tool/call':
        call_id, name = data.get('callId'), data.get('name')
        if (not isinstance(call_id, str) or not call_id or incomplete_edit(data)
                or name not in ('edit', 'write', 'apply_patch', 'str_replace_editor')):
            return {}
        call = {'id': call_id}
        if name in ('write', 'edit'):
            args = data.get('arguments')
            if isinstance(args, str):
                try:
                    args = json.loads(args)
                except ValueError:
                    args = None
            if isinstance(args, dict) and valid_path(args.get('file_path')):
                call.update(path=args['file_path'], cwd=cwd)
                if name == 'write':
                    call['create'] = args.get('content')
        return {'_editCall': call}
    if kind != 'tool/result':
        return {}
    message, meta = data.get('message'), data.get('meta')
    source = message.get('source') if isinstance(message, dict) else None
    if not isinstance(source, dict) or source.get('kind') != 'tool' or not isinstance(source.get('callId'), str):
        return {}
    result = {'id': source['callId'], 'success': message.get('isError') is False and not incomplete_edit(data, message, meta)}
    if result['success'] and isinstance(meta, dict):
        # A stopped multi-file patch can include earlier applied hunks.
        # Never fill a missing hunk from the proposed patch text.
        hunks = meta.get('diffs')
        if isinstance(hunks, list) and hunks:
            result['changes'] = [text_change(h.get('path'), h['oldText'] or '', h.get('newText'))
                                 for h in hunks if isinstance(h, dict) and 'oldText' in h and not incomplete_edit(h)
                                 and ('status' not in h or h['status'] == 'completed')
                                 and (h['oldText'] is None or isinstance(h['oldText'], str))]
        elif hunks == [] and meta.get('operation') == 'create' and not meta.get('stopped'):
            result['created'] = True
            if valid_path(meta.get('path')):
                result['path'] = meta['path']
    return {'_editResult': result}


def messages(records, *, cwd=None, turn_stream=False):
    result = []
    active_waits = {}
    final_assistant = None
    current_turn = None
    states = {turn['turnId']: turn['status'] for turn in turns(records)}
    clocks = {}
    for record in records:
        event = record.get('event', {})
        turn = (event.get('data') or {}).get('turn')
        if type(turn) is int and turn >= 0 and event.get('time') is not None:
            name = {'turn/start': 'turnStartedAt', 'turn/end': 'turnCompletedAt'}.get(event.get('type'))
            if name:
                clocks.setdefault(str(turn), {})[name] = event['time']
    for item in records:
        event = item.get('event', {})
        data = event.get('data') or {}
        kind = event.get('type')
        native_turn = data.get('turn')
        if type(native_turn) is int and native_turn >= 0:
            current_turn = str(native_turn)
        if turn_stream and kind in ('turn/start', 'turn/end') and type(native_turn) is int and native_turn >= 0:
            evidence = turns([item])
            if evidence or kind == 'turn/end':
                boundary = {'_turnBoundary': 'start' if kind == 'turn/start' else 'end',
                            'turnId': str(native_turn), 'time': event.get('time'),
                            'turnStatus': evidence[0]['status'] if evidence else 'unknown'}
                if boundary['turnStatus'] == 'completed':
                    boundary['forkMessageId'] = str(evidence[0]['sequence'])
                result.append(boundary)
        first_row = len(result)
        if kind == 'turn/start':
            final_assistant = None
            active_waits.clear()
        if kind == 'turn/end':
            if (final_assistant is not None and isinstance(data.get('reason'), dict)
                    and data['reason'].get('kind') == 'completed'
                    and type(event.get('seq')) is int and event['seq'] >= 0):
                final_assistant['forkMessageId'] = str(event['seq'])
                final_assistant['phase'] = 'final_answer'
            final_assistant = None
            current_turn = None
        if kind in ('user/message', 'assistant/message'):
            message = data.get('message', data)
            metadata = {}
            if event.get('time') is not None:
                metadata['timestamp'] = event['time']
            source_kind = (message.get('source') or {}).get('kind')
            if kind == 'user/message' and isinstance(source_kind, str) and source_kind and source_kind != 'user':
                metadata.update(role='activity', kind='context', activityType='context', title='上下文')
            if kind == 'assistant/message':
                selection = data.get('modelSelection') or {}
                source = message.get('source') or {}
                provider, model = source.get('provider'), source.get('model')
                if isinstance(provider, str) and isinstance(model, str) and model:
                    metadata['model'] = provider+'/'+model if provider else model
                    if (selection.get('provider') == provider and selection.get('model') == model
                            and isinstance(selection.get('reasoningEffort'), str)):
                        metadata['effort'] = selection['reasoningEffort']
            content = message.get('content', [])
            if isinstance(content, str):
                content = [{'type': 'text', 'text': content}]
            first_part = len(result)
            for i, block in enumerate(content):
                if block.get('type') == 'image':
                    result.append({'id': str(event.get('seq'))+':'+str(i), 'role': kind.split('/')[0], 'text':'',
                        'attachments':[{'type':'image','name':(block.get('attachment') or {}).get('name') or '图片',
                                        '_nativeImage':{'seq':event.get('seq'),'part':i}}], **metadata})
                    continue
                text = block.get('text') or block.get('thinking') or ''
                if text:
                    result.append({'id': str(event.get('seq'))+':'+str(i), 'role': 'reasoning' if block.get('type') in ('thinking', 'reasoning') else kind.split('/')[0], 'text': text, **metadata})
                    if kind == 'assistant/message' and result[-1]['role'] == 'assistant':
                        final_assistant = result[-1]
            visible = False
            for row in result[first_part:]:
                if row['role'] not in ('user', 'assistant') or visible:
                    row.pop('timestamp', None)
                else:
                    visible = True
        elif kind in ('tool/call', 'tool/result', 'todo/write'):
            tool = data.get('name') or data.get('toolName')
            text = json_body(data)
            result.append({'id': str(event.get('seq')), 'role': 'activity', 'kind': kind,
                           **({} if has_stored_text(data) else _edit_evidence(kind, data, cwd)),
                           'title': tool or kind, 'text': text,
                           **({'status': data['status']} if kind == 'tool/call' and isinstance(data.get('status'), str) else {}),
                           **({'activityType': 'tool-output'} if kind == 'tool/result' and not (isinstance(tool, str) and tool) else {'activityType': 'plan'} if kind == 'todo/write' else {}),
                           **({'activityInputLength': text_length(text), 'activityOutputOffset': text_length(text)} if kind == 'tool/call' else
                              {'activityInputLength': 0, 'activityOutputOffset': 0} if kind == 'tool/result' else {}),
                           **({'toolName': tool[:160]} if isinstance(tool, str) and tool else {})})
            call_id = data.get('toolCallId') or data.get('callId')
            if kind == 'tool/call':
                project_tool_sleep(result[-1], tool, data.get('input') or data.get('arguments') or data.get('args'), data)
                if result[-1].get('sleep', {}).get('running') and isinstance(call_id, str) and call_id:
                    active_waits[call_id] = result[-1]
            elif kind == 'tool/result' and isinstance(call_id, str):
                end_tool_sleep(active_waits.pop(call_id, None), data.get('completedAtMs'))
        # Presentation metadata follows native boundaries, including a user
        # supplement inside a turn. It does not change write/approval routing.
        for row in result[first_row:]:
            if current_turn is not None:
                row['turnId'] = current_turn
                row.update(clocks.get(current_turn, {}))
                if current_turn in states:
                    row['turnStatus'] = states[current_turn]
                if row['role'] == 'assistant' and current_turn in states:
                    row['phase'] = 'commentary'
    for message in result:
        if not isinstance(message.get("text"), StoredString):
            display_file_mentions(message)
    return result
