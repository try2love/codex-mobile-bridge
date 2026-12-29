"""Antigravity side questions belong to the original cascade, unlike a fork or a subagent."""
from pathlib import Path
import uuid

from bridge.clients.errors import BridgeUnavailable, ResumePreflightBlocked
from .model import gateway_id


PARENT = 'CORTEX_TRAJECTORY_TYPE_CASCADE'
CHILD = 'CORTEX_TRAJECTORY_TYPE_SIDE_QUESTION'
UNVERIFIED = '无法核验侧边聊天的主会话和项目，请在 Antigravity 中检查'


def _valid(value):
    try:
        return isinstance(value, str) and str(uuid.UUID(value)) == value
    except ValueError:
        return False


def parent_refs(summary):
    meta = summary.get('trajectoryMetadata')
    return [source[key] for source in (summary, meta) if isinstance(source, dict)
            for key in ('parentCascadeId', 'parentConversationId') if source.get(key)]


def index(summaries):
    """Keep the minimum evidence needed for an unambiguous, source-local relationship."""
    owners, parents, children = {}, {}, {}
    if not isinstance(summaries, dict):
        return {}, {}
    for cid, row in summaries.items():
        if not isinstance(row, dict):
            continue
        annotations = row.get('annotations') or {}
        if not isinstance(annotations, dict):
            continue
        ids = annotations.get('sideQuestionCascadeIds')
        if not isinstance(ids, list) and row.get('trajectoryType') not in (PARENT, CHILD):
            continue
        if not _valid(cid):
            continue
        if isinstance(ids, list):
            for child in ids:
                if _valid(child):
                    owners.setdefault(child, set()).add(cid)
        meta = row.get('trajectoryMetadata')
        if not isinstance(meta, dict) or annotations.get('archived') or row.get('killed'):
            continue
        workspace = {k: meta[k] for k in ('workspaceUris', 'workspace_uris', 'workspaces') if k in meta}
        steps = row.get('stepCount')
        if type(steps) is not int or steps <= 0 or not workspace:
            continue
        if row.get('trajectoryType') == PARENT and not parent_refs(row):
            parents[cid] = workspace
        elif row.get('trajectoryType') == CHILD:
            children[cid] = {'workspace': workspace, 'stepCount': steps,
                             'idle': row.get('status') == 'CASCADE_RUN_STATUS_IDLE' and not any(
                                 row.get(k) for k in ('notFullyIdle', 'waitingSteps', 'subagentWaitingSteps',
                                                      'hasActiveChildren', 'hasRunningSubagents', 'backgroundTaskCount'))}
    for child in owners:
        parents.pop(child, None)
    result = {}
    for child, claims in owners.items():
        if len(claims) != 1 or child not in children:
            continue
        parent = next(iter(claims))
        if parent not in parents or any(ref != parent for ref in parent_refs(summaries[child])):
            continue
        titles = summaries[parent]['annotations'].get('sideQuestionTitles')
        title = titles.get(child) if isinstance(titles, dict) else None
        result[child] = {**children[child], 'parent': parent,
                         'title': title.strip()[:160] if isinstance(title, str) and title.strip() else '侧边聊天'}
    return parents, result


def _workspace(cli, parent, parents):
    if (not parent or not parent.get('runtimeKnown') or parent['surfaceDirKey'] != 'app'
            or parent.get('archived') or not parent.get('cwd') or parent['nativeId'] not in parents):
        return None
    try:
        path = Path(parent['cwd'])
        if path.is_absolute() and path.is_dir():
            path = path.resolve()
            if cli._workspace_declarations_match(parents[parent['nativeId']], path, path.as_uri(), include_workspaces=True):
                return path
    except (ValueError, OSError, RuntimeError):
        pass
    return None


def binding(cli, store, row, *, evidence=None):
    """Only a validated App child may borrow the parent's project, never its send target."""
    if row.get('surfaceDirKey') != 'app' or row.get('archived'):
        return None
    parents, children = cli.side_chat_index() if evidence is None else evidence
    child = children.get(row['nativeId'])
    if not child:
        return None
    parent = store.resolve_session(gateway_id('app', child['parent']))
    path = _workspace(cli, parent, parents)
    if (not path or parent['surfaceRoot'] != row['surfaceRoot'] or
            not cli._workspace_declarations_match(child['workspace'], path, path.as_uri(), include_workspaces=True)):
        return None
    if evidence is not None and cli._summary_db_workspace(
            Path(parent['surfaceRoot']), parent['nativeId'], path, path.as_uri()) is not True:
        return None
    return {**row, 'cwd': parent['cwd'], 'projectId': parent['projectId'], 'projectName': parent['projectName'],
            'title': child['title'], 'stepCount': child['stepCount'], 'status': 'idle' if child['idle'] else 'active',
            'sideChatParent': {'id': parent['id'], 'title': parent['title']}}


def can_create(cli, row):
    return _workspace(cli, row, cli.side_chat_index()[0]) is not None


def _pair(cli, parent, identity):
    summaries = cli.call_ls_rpc('GetAllCascadeTrajectories', {}, surface='app', expected_identity=identity)
    parents, children = index(summaries.get('trajectorySummaries') or {})
    path = _workspace(cli, parent, parents)
    if not path or cli._summary_db_workspace(Path(parent['surfaceRoot']), parent['nativeId'], path, path.as_uri()) is not True:
        raise ResumePreflightBlocked(UNVERIFIED)
    return path, children


def listing(cli, parent):
    path, children = _pair(cli, parent, cli.source_identity('app'))
    return {'chats': [{'id': gateway_id('app', cid), 'title': item['title'], 'host': 'local'}
                      for cid, item in children.items() if item['parent'] == parent['nativeId']
                      and cli._workspace_declarations_match(item['workspace'], path, path.as_uri(), include_workspaces=True)]}


def start(cli, parent, identity):
    path, _ = _pair(cli, parent, identity)
    cid = str(uuid.uuid4())
    result = cli.call_ls_rpc('StartCascade', {
        'cascadeId': cid, 'source': 'CORTEX_TRAJECTORY_SOURCE_CASCADE_CLIENT',
        'trajectoryType': CHILD, 'baseTrajectoryIdentifier': {'cascadeId': parent['nativeId']},
    }, surface='app', expected_identity=identity)
    cli._invalidate_trajectories_cache('app')
    if result.get('cascadeId') != cid or ('projectEnvInfo' in result and not cli._workspace_declarations_match(
            result['projectEnvInfo'], path, path.as_uri(), include_workspaces=True)):
        raise BridgeUnavailable(UNVERIFIED)
    # The parent only lists the question after its first message. Check the
    # new trajectory itself before submitting anything to the new ID.
    trajectory = cli.call_ls_rpc('GetCascadeTrajectory', {'cascadeId': cid}, surface='app',
                                 expected_identity=identity).get('trajectory')
    refs = trajectory.get('parentReferences') if isinstance(trajectory, dict) else None
    if (not isinstance(refs, list) or len(refs) != 1 or not isinstance(refs[0], dict)
            or refs[0].get('conversationId') != parent['nativeId'] or refs[0].get('trajectoryType') != PARENT
            or trajectory.get('cascadeId') != cid or trajectory.get('trajectoryType') != CHILD
            or not cli._workspace_declarations_match(trajectory.get('metadata'), path, path.as_uri(), include_workspaces=True)):
        raise BridgeUnavailable(UNVERIFIED)
    return cid
