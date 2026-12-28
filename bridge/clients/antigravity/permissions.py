"""Conversation overrides and the last locally observed permission policy."""
from bridge.clients.errors import BridgeUnavailable, ResumePreflightBlocked
from . import side_chats


PRESETS = {
    'native-request-review': 'AGENT_PERMISSION_PRESET_REQUEST_REVIEW',
    'native-auto': 'AGENT_PERMISSION_PRESET_AUTO',
    'native-turbo': 'AGENT_PERMISSION_PRESET_TURBO',
    'native-inherit': 'AGENT_PERMISSION_PRESET_UNSPECIFIED',
}
LABELS = {
    'native-request-review': ('Request Review', '在沙箱中运行命令，敏感操作前先征求确认。'),
    'native-auto': ('Auto', '自动判断是否允许运行命令。'),
    'native-turbo': ('Turbo', '不受限制地运行所有命令。'),
    'native-inherit': ('跟随设置', '移除此会话的覆盖，使用项目或本机设置。'),
}
_MODES = {preset: key for key, preset in PRESETS.items()}
_LOCAL_TYPES = {side_chats.PARENT, side_chats.CHILD}


def override(annotations):
    if not isinstance(annotations, dict):
        return ''
    value = annotations.get('permissionPreset', annotations.get('permission_preset', PRESETS['native-inherit']))
    return _MODES.get(value, '') if isinstance(value, str) else ''


def last_policy(entries):
    """Keep only the effective preset and policy restrictions. Never forward grants."""
    for entry in reversed(entries if isinstance(entries, list) else []):
        planner = entry.get('plannerConfig') if isinstance(entry, dict) else None
        tool = planner.get('toolConfig') if isinstance(planner, dict) else None
        if not isinstance(tool, dict):
            continue
        config = tool.get('permissionConfig')
        if not isinstance(config, dict) or config.get('permissionsV2') is not True:
            break
        preset = config.get('effectivePermissionPreset')
        mode = _MODES.get(preset) if isinstance(preset, str) else None
        if not mode or mode == 'native-inherit':
            break
        enterprise = config.get('enterpriseConfig', {})
        locked = (config.get('adminControlsApplied', False) is not False or not isinstance(enterprise, dict)
                  or bool(enterprise.get('adminControlsApplicable')) or bool(enterprise.get('agentControls')))
        return {'lastMode': mode, 'locked': locked}
    return {}


def presentation(value, policy):
    inherited = value == 'native-inherit'
    mode = policy.get('lastMode', 'native-inherit') if inherited else value
    label = LABELS[mode][0] if mode in LABELS else '本地权限'
    return {'mode': mode, 'label': label, 'inherited': inherited}


def _read(cli, cid, identity):
    result = cli.call_ls_rpc('GetAllCascadeTrajectories', {}, surface='app', expected_identity=identity)
    summaries = result.get('trajectorySummaries')
    row = summaries.get(cid) if isinstance(summaries, dict) else None
    if not isinstance(row, dict) or not isinstance(row.get('trajectoryType'), str) or row['trajectoryType'] not in _LOCAL_TYPES:
        raise BridgeUnavailable('无法核验当前会话的本地权限，请在 Antigravity 中查看')
    annotations = row.get('annotations', {})
    meta = row.get('trajectoryMetadata', {})
    if (not isinstance(annotations, dict) or annotations.get('archived') or row.get('killed')
            or not isinstance(meta, dict)
            or (row['trajectoryType'] == side_chats.PARENT and side_chats.parent_refs(row))):
        raise BridgeUnavailable('无法核验当前会话的本地权限，请在 Antigravity 中查看')
    return override(annotations), row['trajectoryType'] == side_chats.CHILD


def access(cli, cid, body):
    requested = body.get('mode')
    writing = 'mode' in body
    if writing and (not isinstance(requested, str) or requested not in PRESETS):
        raise ResumePreflightBlocked('不支持的会话权限')
    try:
        identity = cli.source_identity('app')
        result = cli.call_ls_rpc('GetCascadeTrajectoryGeneratorMetadata', {'cascadeId': cid},
                                 surface='app', expected_identity=identity)
        policy = last_policy(result.get('generatorMetadata'))
        current, side = _read(cli, cid, identity)
    except (OSError, ValueError, BridgeUnavailable) as exc:
        if writing:
            raise ResumePreflightBlocked('无法核验当前会话的本地权限，请在 Antigravity 中查看') from exc
        return {'title': '本地权限', 'options': [], 'notice': '无法核验当前会话的本地权限，请在 Antigravity 中查看'}
    notice = ''
    if side:
        notice = '侧边聊天使用原生继承权限。'
    elif not current or not policy or policy['locked']:
        notice = '当前会话权限由 Antigravity 管理，请在电脑端核对'
    if writing:
        if notice:
            raise ResumePreflightBlocked(notice)
        if requested != current:
            if requested != 'native-request-review' and body.get('confirmed') is not True:
                raise ResumePreflightBlocked('请先确认此会话的权限变更')
            cli.update_annotations(cid, permission_preset=PRESETS[requested], expected_identity=identity)
            current, side = _read(cli, cid, identity)
            if side or current != requested:
                raise BridgeUnavailable('权限设置尚未确认，请在 Antigravity 中核对后再操作')
    state = presentation(current, policy)
    options = [{'value': key, 'label': label, 'description': description,
                'disabled': bool(notice), 'requiresConfirmation': key != 'native-request-review'}
               for key, (label, description) in LABELS.items()
               if key != 'native-inherit' or (current and not state['inherited'])]
    return {'status': 'accepted', 'title': '本地权限', **state, 'options': options,
            **({'originHint': '显示最近一轮使用的权限，下一轮按原生设置执行。'} if state['inherited'] else {}),
            **({'notice': notice} if notice else {})}
