"""Verified Antigravity step results for file review and native undo."""
import hashlib
import json

from bridge.features.workspace.paths import file_uri_path, native_path
from bridge.features.sessions.file_changes import incomplete_edit, merge_changes
from .model import extract_user_text, revert_message_id
from .store import parse_timestamp

# GetCascadeTrajectorySteps is bounded to 1 MiB by the transport. Never fetch a
# full trajectory just to fill in a missing display field.
REVIEW_STEPS = 64
_LINE_TYPES = {'UNIFIED_DIFF_LINE_TYPE_INSERT': '+', 'UNIFIED_DIFF_LINE_TYPE_DELETE': '-',
               'UNIFIED_DIFF_LINE_TYPE_UNCHANGED': ' '}


def _mapping(value):
    return value if isinstance(value, dict) else {}


def _matches(raw, index, created):
    meta = _mapping(raw.get('metadata'))
    source_index = _mapping(meta.get('sourceTrajectoryStepInfo')).get('stepIndex', index)
    return (type(source_index) is int and index == source_index
            and created > 0 and int(parse_timestamp(meta.get('createdAt'))) == created)


def completed_response(raw, index, created):
    if (isinstance(raw, dict) and raw.get('type') == 'CORTEX_STEP_TYPE_PLANNER_RESPONSE'
            and raw.get('status') == 'CORTEX_STEP_STATUS_DONE' and _matches(raw, index, created)):
        meta = _mapping(raw.get('metadata'))
        if parse_timestamp(meta.get('completedAt')) >= parse_timestamp(meta.get('createdAt')):
            return meta.get('completedAt')


def native_change(raw):
    """Take the diff from a finished native edit, never from its proposal or the workspace."""
    action = _mapping(raw.get('codeAction'))
    result = _mapping(action.get('actionResult'))
    if (raw.get('type') != 'CORTEX_STEP_TYPE_CODE_ACTION' or raw.get('status') != 'CORTEX_STEP_STATUS_DONE'
            or action.get('isArtifactFile') or incomplete_edit(raw, action, result)):
        return None
    edit = _mapping(result.get('edit'))
    uri = edit.get('absoluteUri')
    if not isinstance(uri, str) or not uri or len(uri) > 8192:
        return None
    path = file_uri_path(uri, allow_unc=True)
    if not path or not path.name:
        return None
    diff = _mapping(edit.get('diff'))
    start = diff.get('startLine', 0)
    unified = _mapping(diff.get('unifiedDiff'))
    lines = unified.get('lines')
    if not isinstance(lines, list) or type(start) is not int or start < 0 or incomplete_edit(edit, diff, unified):
        return None
    added = removed = context = 0
    patch = []
    for line in lines:
        if not isinstance(line, dict) or incomplete_edit(line):
            return None
        kind, text = line.get('type'), line.get('text', '')
        if not isinstance(kind, str) or kind not in _LINE_TYPES or not isinstance(text, str):
            return None
        prefix = _LINE_TYPES[kind]
        parts = text.split('\n')
        if prefix == '+':
            added += len(parts)
        elif prefix == '-':
            removed += len(parts)
        else:
            context += len(parts)
        patch.extend(prefix + part for part in parts)
    if not (added or removed):
        return None
    old, new = removed + context, added + context
    header = f'@@ -{start + bool(old)},{old} +{start + bool(new)},{new} @@'
    return {'path': str(path), 'added': added, 'removed': removed, 'diff': '\n'.join([header, *patch])}


def matched_changes(candidates, offset, raw_steps):
    """Require agreement on step position, timestamp and editor target."""
    changes = {}
    for index, created, paths in candidates:
        if not 0 <= index - offset < len(raw_steps):
            continue
        raw = _mapping(raw_steps[index - offset])
        if not _matches(raw, index, created):
            continue
        change = native_change(raw)
        if change and native_path(change['path']) in map(native_path, paths):
            changes[index] = change
    return changes


def apply_changes(page, changes):
    """Project verified edits once into detail and the timeline's per-turn carry row."""
    for turn in page['turns']:
        candidates = turn.pop('_editCandidates', ())
        messages = turn.get('messages') or []
        if not candidates or not messages or turn.get('status') == 'inProgress':
            continue
        edits = merge_changes([*turn.get('fileChanges', ()), *(changes.get(index) for index, _, _ in candidates)])
        if edits:
            turn['fileChanges'] = edits
            turn['fileChangesBasis'] = 'recorded'
            # Cached pages store independent copies of messages and turns.
            for group in (messages, page['messages']):
                for message in reversed(group):
                    if message.get('id') == messages[-1].get('id'):
                        message['_turnFileChanges'] = turn['fileChanges']
                        message['_turnFileChangesBasis'] = 'recorded'
                        break


def revision(steps, native_count, updated_at, owner):
    digest = hashlib.sha256()
    digest.update(json.dumps([native_count, updated_at, owner], sort_keys=True).encode())
    for value in steps:
        digest.update(json.dumps(value, sort_keys=True, ensure_ascii=False).encode('utf-8'))
        digest.update(b'\n')
    return digest.hexdigest()


def preview(steps, raw_steps, count, version):
    """Only a recognized, complete suffix can describe the selected undo scope."""
    anchor = steps[0]
    index = anchor['step_index']
    complete = type(count) is int and bool(raw_steps) and len(raw_steps) == count - index
    files = {}
    prompts = sum(step.get('type') == 'USER_INPUT' for step in steps)
    if complete:
        first = _mapping(raw_steps[0])
        if (first.get('type') != 'CORTEX_STEP_TYPE_USER_INPUT'
                or not _matches(first, index, int(parse_timestamp(anchor.get('created_at'))))):
            raise ValueError('原消息已变化或不属于该会话，请刷新后重新选择')
        native_text = _mapping(first.get('userInput')).get('userResponse')
        if (isinstance(native_text, str) and not anchor.get('truncated_fields')
                and native_text.strip() != extract_user_text(anchor.get('content'))):
            raise ValueError('原消息已变化或不属于该会话，请刷新后重新选择')
        prompts = 0
        for offset, raw in enumerate(raw_steps):
            raw = _mapping(raw)
            kind = raw.get('type')
            prompts += kind == 'CORTEX_STEP_TYPE_USER_INPUT'
            position = _mapping(_mapping(raw.get('metadata')).get('sourceTrajectoryStepInfo')).get('stepIndex')
            if (not isinstance(kind, str) or not kind.startswith('CORTEX_STEP_TYPE_')
                    or (position is not None and position != index + offset)):
                complete = False
                continue
            if kind != 'CORTEX_STEP_TYPE_CODE_ACTION' or _mapping(raw.get('codeAction')).get('isArtifactFile'):
                continue
            change = native_change(raw)
            if not change:
                complete = False
                continue
            path = native_path(change['path'])
            item = files.setdefault(path, {'name': path.name, 'added': 0, 'removed': 0})
            item['added'] += change['added']
            item['removed'] += change['removed']
    return {'stepIndex': index, 'messageId': revert_message_id(anchor), 'revision': version,
            'laterPrompts': max(0, prompts - 1), 'files': list(files.values())[:12],
            'fileCount': len(files), 'complete': complete}
