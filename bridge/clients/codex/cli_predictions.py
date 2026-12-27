"""Explicit samples for an already joined, local CLI thread. Never start, reload or resume it."""
import hashlib
import json

from bridge.features.accounts.draft_identity import codex_account_identity
from bridge.features.sessions.model import prediction_turn
from bridge.features.sessions.suggestions import CHANGED, custom_prompt
from .app_server import AppServerError
from .composer_predictions import _suggestion
from .prediction_options import configurable_sample, parent_model


def bind(cli, provider):
    if not cli.alias and configurable_sample(getattr(cli.client, 'server_info', None)):
        try:
            return codex_account_identity(cli.home, provider)
        except (ValueError, AttributeError, TypeError, OSError):
            pass


def connection(meta):
    return hashlib.sha256(meta['connectionToken'].encode()).hexdigest()


def hint(state):
    token = state.get('_sampleConnection')
    if not token or (state.get('latestCollaborationMode') or {}).get('mode') == 'plan':
        return None
    turn = prediction_turn(state)
    if not turn or turn in state.get('_restrictedSamples', ()):
        return None
    key = [token, state.get('id'), turn, state.get('modelProvider'), state.get('cwd'), parent_model(state)]
    reference = hashlib.sha256(json.dumps(key).encode()).hexdigest()[:24]
    return {'id': reference, 'sourceTurnId': turn, 'status': 'available', 'options': 1}


def sample(cli, tid, reference, settings, account, preferences, catalog):
    turn = reference['sourceTurnId']
    client = cli.client
    process = client.process

    def current():
        with cli.lock:
            state = cli.states.get(tid) or {}
            meta = cli.metadata.get(tid) or {}
            provider = state.get('modelProvider')
            if (not process or process is not client.process or cli.joined.get(tid) is not process
                    or not meta.get('sampleOwner') or meta['sampleOwner'] != bind(cli, provider)
                    or cli.requests.get(tid) or hint(state) != reference
                    or connection(meta) != state.get('_sampleConnection')
                    or turn in meta.get('restrictedSamples', ())):
                raise ValueError(CHANGED)
            return {k: state.get(k) for k in ('modelProvider', 'latestModel', 'latestCollaborationMode', 'cwd')}

    state = current()
    options = (preferences.resolve(settings, state, account(), catalog)
               if settings is not None else {'prompt': custom_prompt()})
    params = {'threadId': tid, 'expectedTurnId': turn, 'turnTrigger': 'mobile_composer_suggestion',
              'disableMcp': True, **{k: options[k] for k in ('prompt', 'model', 'effort') if k in options}}
    if settings is not None and settings.get('account') != account():
        raise ValueError(CHANGED)
    try:
        thread = client.request('thread/read', {'threadId': tid, 'includeTurns': False},
                                expected_process=process).get('thread') or {}
        status = thread.get('status') or {}
        if (thread.get('id') != tid or thread.get('modelProvider') != state['modelProvider']
                or thread.get('cwd') != state['cwd'] or status.get('type') != 'idle' or status.get('activeFlags')):
            raise ValueError(CHANGED)
        current()
        result = client.request('thread/sample', params, timeout=25, expected_process=process)
        current()
        return _suggestion(result, turn)
    except AppServerError:
        raise ValueError('暂时无法生成输入建议') from None
