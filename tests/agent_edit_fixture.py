"""Synthetic native tool records shared by adapter and browser tests."""
import json
from pathlib import Path

from bridge.clients.antigravity.model import normalize_steps
from bridge.clients.claude.model import transcript
from bridge.clients.deepseek.adapter import messages
from bridge.clients.zcode.adapter import project_snapshot


PATH = 'src/名字.py'
HUNK = {'oldStart': 12, 'oldLines': 2, 'newStart': 12, 'newLines': 2, 'lines': [' context', '-before', '+after']}


def claude(result=None, error=False, name='Edit', **options):
    args = {'file_path': PATH, 'old_string': 'before', 'new_string': 'after', **options}
    return [
        {'type': 'user', 'uuid': 'user', 'message': {'content': 'edit'}},
        {'type': 'assistant', 'uuid': 'a', 'message': {'content': [
            {'type': 'tool_use', 'name': name, 'id': 'edit-1', 'input': args}]}},
        {'type': 'user', 'uuid': 'b', 'toolUseResult': result, 'message': {'content': [
            {'type': 'tool_result', 'tool_use_id': 'edit-1', 'is_error': error, 'content': 'receipt'}]}},
        {'type': 'assistant', 'uuid': 'done', 'message': {'stop_reason': 'end_turn', 'content': 'done'}},
    ]


def harness(meta, failed=False, name='edit'):
    data = [('turn/start', {}), ('user/message', {'content': 'edit'}),
            ('tool/call', {'name': name, 'step': 0, 'callId': 'id', 'arguments': json.dumps(
                {'file_path': PATH, 'old_string': 'proposal', 'new_string': 'wrong', 'content': 'created'})}),
            ('tool/result', {'step': 0, 'message': {'source': {'kind': 'tool', 'callId': 'id'}, 'isError': failed},
                             'meta': meta}), ('assistant/message', {'content': 'done'}),
            ('turn/end', {'reason': {'kind': 'completed'}})]
    return [{'event': {'type': kind, 'seq': i, 'data': dict(value, turn=2)}} for i, (kind, value) in enumerate(data)]


def zcode(status='success', **display):
    rows = [{'rowId': 1, 'kind': 'turnHeader', 'turnId': 't', 'state': 'completedSuccess'},
            {'rowId': 2, 'kind': 'userInput', 'turnId': 't', 'visibility': 'visible', 'text': 'edit'},
            {'rowId': 3, 'kind': 'toolCall', 'turnId': 't', 'visibility': 'visible', 'toolName': 'edit',
             'toolCallId': 't1', 'status': status, 'inputText': '{}', 'output': {'text': 'done', 'display': {
                 'kind': 'file_diff', 'filePath': PATH, 'structuredPatch': [HUNK], 'additions': 1, 'deletions': 1, **display}}},
            {'rowId': 4, 'kind': 'assistantText', 'turnId': 't', 'visibility': 'visible', 'text': 'done'}]
    return project_snapshot({'sessionId': 's', 'revision': 1, 'seq': 1, 'logEpoch': 'e', 'control': {'activeWorks': []},
                             'pendingInteractions': [], 'queue': {'items': []}, 'rows': {'totalCount': 4, 'window': rows}},
                            str(Path.cwd()))['messages']


def agent_edits(provider):
    if provider == 'claude':
        return transcript(claude({'filePath': PATH, 'structuredPatch': [HUNK]}))
    if provider == 'deepseek':
        return messages(harness({'diffs': [{'path': PATH, 'oldText': 'before', 'newText': 'after'}]}))
    if provider == 'zcode':
        return zcode()
    if provider == 'antigravity':
        return normalize_steps([
            {'type': 'USER_INPUT', 'content': 'edit'},
            {'type': 'PLANNER_RESPONSE', 'tool_calls': [{'id': 'e', 'name': 'edit_file', 'status': 'DONE',
                'args': {'Path': PATH, 'Target': 'before', 'Replacement': 'after'}}]},
            {'type': 'PLANNER_RESPONSE', 'content': 'done'},
        ])[0]
    raise ValueError('Unsupported test provider')
