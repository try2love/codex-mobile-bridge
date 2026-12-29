"""Optional Codex composer samples. Never start, resume or invalidate a conversation."""
import secrets
import threading
from dataclasses import dataclass, field

from bridge.features.sessions.model import prediction_turn
from bridge.features.sessions.suggestions import parse_suggestion
from bridge.features.accounts.draft_identity import codex_account_identity
from bridge.features.accounts.models import valid_model_id, valid_effort

from .app_server import AppServerError, response_result
from .prediction_options import custom_prompt, parent_model, valid_prompt


def _identity(thread):
    provider, cwd = thread.get('modelProvider'), thread.get('cwd')
    if (thread.get('hostId', 'local') == 'local' and isinstance(provider, str) and provider
            and isinstance(cwd, str) and cwd):
        return provider, cwd


def _suggestion(result, turn):
    if not isinstance(result, dict) or result.get('sourceTurnId') != turn:
        return None
    return parse_suggestion(result.get('text'))


def _restricted(metadata):
    """Do not expose a raw sample when the source turn carries unresolved safety signals."""
    if not isinstance(metadata, dict):
        return True
    try:
        for kind in ('prompt', 'generation'):
            for group in (metadata.get(kind) or {}).values():
                for output in group['outputs']:
                    for result in output['results']:
                        if result.get('flagged') or result.get('labels'):
                            return True
                        # The desktop's score thresholds are not part of this protocol.
                        if kind == 'prompt' and any((result.get('_modapi_scores') or {}).values()):
                            return True
        return False
    except (AttributeError, TypeError, KeyError):
        return True


@dataclass
class _Entry:
    thread: str
    turn: str
    identity: tuple
    token: str = field(default_factory=lambda: secrets.token_hex(12))
    text: str = ''
    native: int = 0
    sampling: bool = False
    attempted: bool = False

    def view(self):
        status = ('ready' if self.text else 'pending' if self.native or self.sampling
                  else 'empty' if self.attempted else 'available')
        return {'id': self.token, 'sourceTurnId': self.turn, 'status': status,
                **({'text': self.text} if self.text else {})}


class ComposerPredictions:
    """One entry per thread in this native process. The entry object fences late replies."""

    def __init__(self, sessions, notify):
        self.sessions = sessions
        self.notify = notify
        self.entries = {}
        self.observed = {}
        self.blocked = {}
        self.configurable = False
        self.slots = threading.BoundedSemaphore(2)

    def moderate(self, params):
        tid, turn = params.get('threadId'), params.get('turnId')
        if not tid or not turn or not _restricted(params.get('metadata')):
            return
        self.blocked[tid, turn] = True
        if len(self.blocked) > 128:
            self.blocked.pop(next(iter(self.blocked)))
        current = self.entries.get(tid)
        if current and current.turn == turn:
            self.forget(tid, keep_identity=True)
            self.notify(tid)

    def forget(self, thread_id, *, keep_identity=False):
        self.entries.pop(thread_id, None)
        if not keep_identity:
            self.observed.pop(thread_id, None)

    def release(self, tid):
        # Drop the observation and fence in-flight samples. A fresh attach must
        # verify the same local thread, provider, cwd and turn before reuse.
        row = self.entries.get(tid)
        if (row and row.text and tid in self.sessions.joined and self._identity(tid) == row.identity
                and prediction_turn(self.sessions.states.get(tid) or {}) == row.turn):
            self.entries[tid] = _Entry(tid, row.turn, row.identity, token=row.token, text=row.text)
            self.observed.pop(tid, None)
        else:
            self.forget(tid)

    def remember(self, thread):
        tid = thread['id']
        identity = _identity(thread)
        changed = tid in self.entries and self.entries[tid].identity != identity
        if changed:
            self.forget(tid)
        # A later App read can identify a different host before the follower
        # refreshes. Keep that negative result until there is a verified match.
        self.observed[tid] = identity
        if len(self.observed) > 128:
            self.observed.pop(next(iter(self.observed)))
        return changed

    def _identity(self, tid):
        s = self.sessions
        if tid in s.joined:
            if s.thread_hosts.get(tid) == 'local' and s.joined[tid] is s.client.process:
                identity = _identity(s.metadata.get(tid, {}))
                if self.observed.get(tid, identity) == identity:
                    return identity
        else:
            # A sample can arrive before the first mobile follow. Only reuse it
            # when the App identified this thread and the subsequent attach agrees.
            return self.observed.get(tid)

    def _entry(self, tid, turn):
        if (tid, turn) in self.blocked:
            return None
        identity = self._identity(tid)
        if not identity:
            return None
        row = self.entries.get(tid)
        if not row or (row.turn, row.identity) != (turn, identity):
            row = self.entries[tid] = _Entry(tid, turn, identity)
            if len(self.entries) > 128:
                self.entries.pop(next(iter(self.entries)))
        return row

    def observe(self, request):
        params = request.get('params') or {}
        if not isinstance(params, dict) or params.get('threadSource') != 'composer_predictions':
            return None
        tid, turn = params.get('threadId'), params.get('expectedTurnId')
        if not all(isinstance(v, str) and 0 < len(v) <= 128 for v in (tid, turn)):
            return None
        with self.sessions.lock:
            current = prediction_turn(self.sessions.states.get(tid) or {})
            if current and current != turn:
                return None
            row = self._entry(tid, turn)
            if row:
                row.native += 1
                return row

    def complete(self, row, result, *, mobile=False):
        text = _suggestion(result, row.turn)
        with self.sessions.lock:
            if self.entries.get(row.thread) is not row or self._identity(row.thread) != row.identity:
                return
            if mobile:
                row.sampling = False
            else:
                row.native -= 1
            if text and text != row.text and not (mobile and row.text):
                row.text = text
                # A requested result can complete in the initiating HTTP response.
                # Independent desktop replacements always get a new reference.
                if not mobile:
                    row.token = secrets.token_hex(12)
            notify = row.thread in self.sessions.joined
        if notify:
            self.notify(row.thread)

    def describe(self, tid):
        with self.sessions.lock:
            s = self.sessions
            turn = prediction_turn(s.states.get(tid) or {})
            if not turn or tid not in s.joined or s.requests.get(tid) or tid in s.editing:
                return None
            row = self._entry(tid, turn)
            return row.view() if row else None

    def _eligible(self, row):
        # Called with the router locked so that the last check and the actual
        # write are ordered against desktop samples, edits and approvals.
        s = self.sessions
        with s.lock:
            return (self.entries.get(row.thread) is row and row.thread in s.joined
                    and row.identity == self._identity(row.thread)
                    and row.turn == prediction_turn(s.states.get(row.thread) or {})
                    and not (row.text or row.native or s.requests.get(row.thread) or row.thread in s.editing)
                    and not any(p[0] == 'app' and p[2] in ('thread/revert', 'thread/rollback',
                        'thread/compact/start', 'turn/start', 'thread/sample')
                        and (p[3].get('params') or {}).get('threadId') == row.thread
                        for p in s.router.pending.values()))

    def generate(self, tid, params):
        s = self.sessions
        options = params.get('options')
        if 'options' in params and (not self.configurable or not isinstance(options, dict)
                or set(options) - {'owner', 'parent', 'prompt', 'model', 'effort'}
                or not options.get('owner') or not options.get('prompt') or not valid_prompt(options['prompt'], 16384)
                or 'model' in options and not valid_model_id(options['model'])
                or 'effort' in options and not valid_effort(options['effort'])):
            return {}
        with s.router.lock, s.lock:
            row = self.entries.get(tid)
            if (not row or params.get('generate') is not True or row.token != params.get('predictionId')
                    or row.turn != params.get('sourceTurnId') or not self._eligible(row)):
                return {}
            if row.sampling:
                return {'pending': True}
            if row.attempted or not self.slots.acquire(blocking=False):
                return {}
            row.attempted = row.sampling = True
        try:
            threading.Thread(target=self._sample, args=(row, options), daemon=True, name='composer-prediction').start()
        except RuntimeError:
            self.slots.release()
            self.complete(row, None, mobile=True)
            return {}
        return {'pending': True}

    def _sample(self, row, options=None):
        result = None
        s = self.sessions
        try:
            # The control path's _check_joined_identity can detach a temporarily
            # unloaded thread. A draft may only observe it and silently decline.
            if not s.client.is_loaded(row.thread):
                return
            read = s.client.request('thread/read', {'threadId': row.thread, 'includeTurns': False})
            thread = read.get('thread') if isinstance(read, dict) else None
            if not isinstance(thread, dict) or thread.get('id') != row.thread:
                return
            status = thread.get('status') or {}
            if (not isinstance(status, dict) or status.get('type') != 'idle'
                    or status.get('activeFlags') or _identity(thread) != row.identity):
                return
            def matches():
                if not options:
                    return True
                state = s.states.get(row.thread) or {}
                return (options['owner'] == codex_account_identity(s.home, row.identity[0])
                        and options.get('parent') == parent_model(state)
                        and (state.get('latestCollaborationMode') or {}).get('mode') != 'plan')

            params = {
                'threadId': row.thread, 'expectedTurnId': row.turn,
                'turnTrigger': 'mobile_composer_suggestion', 'disableMcp': True,
                'prompt': options['prompt'] if options else custom_prompt(),
            }
            if options:
                params.update({key: options[key] for key in ('model', 'effort') if key in options})
            packet = s.router.request_packet('thread/sample', params, 25,
                                             before_send=lambda: self._eligible(row) and matches())
            if matches():
                result = response_result('thread/sample', params, packet)
        except AppServerError:
            pass
        finally:
            self.slots.release()
            self.complete(row, result, mobile=True)
