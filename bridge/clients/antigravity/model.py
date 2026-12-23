"""Normalize Antigravity transcript.jsonl steps into Bridge timeline messages."""
from datetime import datetime
import difflib
import hashlib
import json
from pathlib import Path
import re
import uuid

from bridge.features.workspace.paths import native_path
from bridge.features.sessions.sleep import end_tool_sleep, project_tool_sleep

_USER_REQUEST_RE = re.compile(r'<USER_REQUEST>\s?(.*?)\s?</USER_REQUEST>', re.DOTALL)
_SYSTEM_TAGS_RE = re.compile(
    r'<(?:ADDITIONAL_METADATA|USER_SETTINGS_CHANGE|EPHEMERAL_MESSAGE)>.*?'
    r'</(?:ADDITIONAL_METADATA|USER_SETTINGS_CHANGE|EPHEMERAL_MESSAGE)>',
    re.DOTALL,
)
_SYSTEM_OPEN_TAG_RE = re.compile(r'(?:^|\n)<SYSTEM_MESSAGE>\s*\n?')
_MOBILE_FOLLOWUP_PREFIX_RE = re.compile(
    r'^\s*(?:Stop hook blocked termination:\s*)?'
    r'(?:手机端发来新追问，请直接继续处理并回复用户：|手機端發來新追問，請直接接續處理並回覆使用者：)\s*\n+(.+)$',
    re.DOTALL,
)

SURFACE_LABELS = {
    'app': 'Antigravity 2.0',
    'ide': 'Antigravity IDE',
    'cli': 'Antigravity CLI',
}


def revert_message_id(step):
    return hashlib.sha256(json.dumps([step.get('step_index'), step.get('content'), step.get('media')],
                                    sort_keys=True, ensure_ascii=False).encode()).hexdigest()

SLASH_NAME = r'[\w-][\w.:-]*'

# These reserve shared composer positions, never authorize native operations.
COMPOSER_PRESENTATION = dict.fromkeys(('models', 'skills', 'permissions', 'attachments', 'plan', 'goal'), True)
PERMISSION_OPTIONS = [
    {'value': 'desktop', 'label': '电脑端处理'},
    {'value': 'mobile-ask', 'label': '手机端审批'},
    {'value': 'auto-allow', 'label': '自动允许'},
]


def gateway_id(surface, conversation_id):
    """Return a deterministic 36-char UUID for a surface + native conversation ID."""
    return str(uuid.uuid5(uuid.NAMESPACE_URL, f'antigravity:{surface}:{conversation_id}'))


def extract_user_text(raw):
    """Strip Antigravity prompt wrappers while preserving exact user input."""
    if not isinstance(raw, str) or not raw:
        return ''
    match = _USER_REQUEST_RE.search(raw)
    if match:
        return match.group(1).strip()
    cleaned = _SYSTEM_TAGS_RE.sub('', raw)
    return cleaned.strip()


def _system_message_content(step):
    """Extract text payload from a SYSTEM_MESSAGE transcript step."""
    if not isinstance(step, dict):
        return ''
    content = step.get('content')
    if not isinstance(content, str) or not content.strip():
        raw_sys = step.get('system_message')
        if isinstance(raw_sys, dict):
            content = raw_sys.get('systemMessage') or raw_sys.get('system_message') or ''
        elif isinstance(raw_sys, str):
            content = raw_sys
        else:
            content = ''
    return content if isinstance(content, str) else ''


def _strip_system_envelope(raw):
    """Strip Antigravity <SYSTEM_MESSAGE> XML preamble and outer wrapper tags."""
    if not isinstance(raw, str):
        return ''
    open_match = _SYSTEM_OPEN_TAG_RE.search(raw)
    if open_match:
        body = raw[open_match.end():]
        stripped_end = body.rstrip()
        if stripped_end.endswith('</SYSTEM_MESSAGE>'):
            body = stripped_end[:-len('</SYSTEM_MESSAGE>')]
        return body.strip()
    text = raw.strip()
    if text.startswith('<SYSTEM_MESSAGE>') and text.endswith('</SYSTEM_MESSAGE>'):
        return text[len('<SYSTEM_MESSAGE>'):-len('</SYSTEM_MESSAGE>')].strip()
    return text


def extract_hook_followup_text(step):
    """Extract clean user follow-up text when a SYSTEM_MESSAGE was injected by CMB Stop hook."""
    if not isinstance(step, dict) or str(step.get('type') or '') != 'SYSTEM_MESSAGE':
        return None
    raw = _system_message_content(step)
    if not raw.strip():
        return None
    body = _strip_system_envelope(raw)
    match = _MOBILE_FOLLOWUP_PREFIX_RE.match(body)
    if not match:
        return None
    text = match.group(1).strip()
    return text or None


def is_user_turn_step(step):
    """Return True if a transcript step starts a user turn (native input or CMB hook follow-up)."""
    if not isinstance(step, dict):
        return False
    return str(step.get('type') or '') == 'USER_INPUT' or extract_hook_followup_text(step) is not None


def _unquote_arg(val):
    """Unwrap JSON-encoded string values (including truncated compact-log strings) inside tool_calls.args."""
    if not isinstance(val, str):
        return val
    text = val.strip()
    if len(text) >= 2 and text[0] == '"':
        if text[-1] == '"':
            try:
                parsed = json.loads(text)
                if isinstance(parsed, str):
                    return parsed
            except ValueError:
                return text[1:-1]
        else:
            # Compact transcript.jsonl truncates long JSON-encoded arg strings before the closing quote.
            for candidate in (text + '"', text[:-1] + '"'):
                try:
                    parsed = json.loads(candidate)
                    if isinstance(parsed, str):
                        return parsed
                except ValueError:
                    pass
            return text[1:].replace('\\n', '\n').replace('\\t', '\t').replace('\\"', '"').replace('\\\\', '\\')
    return text


def _parse_structured_arg(val):
    """Decode JSON-encoded array/object tool arguments when stored as strings."""
    val = _unquote_arg(val)
    if isinstance(val, str):
        text = val.strip()
        if (text.startswith('[') and text.endswith(']')) or (text.startswith('{') and text.endswith('}')):
            try:
                return json.loads(text)
            except ValueError:
                return val
    return val


def _clean_args(args):
    if not isinstance(args, dict):
        return {}
    return {k: _unquote_arg(v) for k, v in args.items()}


def _diff_preview(target, replacement):
    lines = []
    if isinstance(target, str) and target:
        for line in target.splitlines()[:60]:
            lines.append('- ' + line)
    if isinstance(replacement, str) and replacement:
        for line in replacement.splitlines()[:60]:
            lines.append('+ ' + line)
    return '\n'.join(lines)


def _pos_int(value):
    if isinstance(value, bool):
        return None
    if isinstance(value, int) and value >= 1:
        return value
    if isinstance(value, str) and value.strip().isdigit():
        num = int(value.strip())
        return num if num >= 1 else None
    return None


def _diff_hunk(target, replacement, *, start_line=None, max_lines=160):
    """Count changes independently from the size of the display preview."""
    old = target.splitlines() if isinstance(target, str) else []
    new = replacement.splitlines() if isinstance(replacement, str) else []
    if old == new:
        return 0, 0, ''
    # Anchor repeated boilerplate before the matcher suppresses frequent lines.
    # Keep three lines on either side for the unified context.
    first = tail = 0
    common = min(len(old), len(new))
    while first < common and old[first] == new[first]:
        first += 1
    while tail < common - first and old[-1 - tail] == new[-1 - tail]:
        tail += 1
    skip = max(0, first - 3)
    trim = max(0, tail - 3)
    old, new = old[skip:len(old) - trim], new[skip:len(new) - trim]
    offset = (start_line or 1) - 1 + skip

    def span(start, end):
        # An empty unified range points to the line *before* an insertion.
        return f'{offset + start + int(end > start)},{end - start}'

    added = removed = 0
    lines = []
    limit = 2 * max_lines
    truncated = False
    for group in difflib.SequenceMatcher(None, old, new).get_grouped_opcodes(3):
        if len(lines) < limit:
            lines.append(f'@@ -{span(group[0][1], group[-1][2])} +{span(group[0][3], group[-1][4])} @@')
        for tag, a, b, c, d in group:
            if tag != 'equal':
                added += d - c
                removed += b - a
            ranges = [(' ', old, a, b)] if tag == 'equal' else [('-', old, a, b), ('+', new, c, d)]
            for prefix, source, start, end in ranges:
                take = min(end - start, max_lines, limit - len(lines))
                lines.extend(prefix + source[i] for i in range(start, start + take))
                truncated |= take < end - start
    if truncated:
        lines.append('\\ ...（补丁过长，已省略部分内容）')
    return added, removed, '\n'.join(lines)


def _confirmed_edits(steps):
    """A planner call is a proposal. Match only terminal evidence from this page."""
    success = {'DONE', 'SUCCESS', 'SUCCEEDED', 'COMPLETED'}

    def status(item):
        if item.get('error') or item.get('error_message') or item.get('is_error') or item.get('success') is False:
            return 'FAILED'
        return str(item.get('status') or '').upper().removeprefix('CORTEX_STEP_STATUS_')

    confirmed = set()
    pending = []
    for step in steps:
        if not isinstance(step, dict):
            continue
        kind = step.get('type')
        if kind == 'USER_INPUT':
            pending = []
        elif kind == 'PLANNER_RESPONSE':
            pending = []
            calls = step.get('tool_calls')
            if not isinstance(calls, list) or status(step) in ('FAILED', 'ERROR', 'CANCELLED', 'CANCELED', 'DENIED'):
                continue
            for call in calls:
                if not isinstance(call, dict):
                    continue
                pending.append(call)
                if status(call) in success:
                    confirmed.add(id(call))
        elif kind == 'TOOL_RESPONSE' and pending:
            key = step.get('tool_call_id') or step.get('toolCallId')
            matches = [c for c in pending if c.get('id') == key] if key else pending
            if len(matches) != 1:
                continue
            call = matches[0]
            pending.remove(call)
            if status(step) in success and status(call) in success | {'', 'PENDING', 'RUNNING'}:
                confirmed.add(id(call))
            elif status(step):
                confirmed.discard(id(call))
    return confirmed


_EDIT_TOOLS = ('edit_file', 'replace_file_content', 'multi_replace_file_content', 'write_file', 'write_to_file')


def _tool_file_changes(tool_call):
    """Extract normalized per-file diff records from Antigravity edit/write tool calls."""
    if not isinstance(tool_call, dict):
        return []
    name = str(tool_call.get('name') or '')
    if name not in _EDIT_TOOLS:
        return []
    args = _clean_args(tool_call.get('args'))
    path = str(args.get('Path') or args.get('TargetFile') or '').strip()
    if not path:
        return []
    hunks = []
    total_added = 0
    total_removed = 0
    if name in ('edit_file', 'replace_file_content'):
        edits = _parse_structured_arg(args.get('Edits'))
        if isinstance(edits, list) and edits:
            for chunk in edits[:20]:
                if not isinstance(chunk, dict):
                    continue
                added, removed, hunk = _diff_hunk(chunk.get('Target', ''), chunk.get('Replacement', ''))
                if hunk:
                    total_added += added
                    total_removed += removed
                    hunks.append(hunk)
        elif args.get('Edits'):
            return []
        else:
            start = _pos_int(args.get('StartLine'))
            added, removed, hunk = _diff_hunk(
                args.get('Target') or args.get('TargetContent', ''),
                args.get('Replacement') or args.get('ReplacementContent', ''),
                start_line=start,
            )
            if hunk:
                total_added += added
                total_removed += removed
                hunks.append(hunk)
    elif name == 'multi_replace_file_content':
        chunks = _parse_structured_arg(args.get('ReplacementChunks'))
        if isinstance(chunks, list):
            for chunk in chunks[:20]:
                if not isinstance(chunk, dict):
                    continue
                start = _pos_int(chunk.get('StartLine'))
                added, removed, hunk = _diff_hunk(
                    chunk.get('TargetContent', ''), chunk.get('ReplacementContent', ''), start_line=start,
                )
                if hunk:
                    total_added += added
                    total_removed += removed
                    hunks.append(hunk)

    else:
        content = args.get('Content') if args.get('Content') is not None else args.get('CodeContent')
        previous = args.get('OldContent')
        if args.get('IsNewFile') is True:
            previous = ''
        if isinstance(previous, str) and isinstance(content, str):
            added, removed, hunk = _diff_hunk(previous, content, start_line=1)
            if hunk:
                total_added += added
                total_removed += removed
                hunks.append(hunk)
    diff = '\n'.join(hunks)
    if len(diff) > 24000:
        diff = diff[:24000].rsplit('\n', 1)[0] + '\n ...（补丁过长，已截断）'
    if not total_added and not total_removed and not diff:
        return []
    return [{'path': path, 'added': total_added, 'removed': total_removed, 'diff': diff}]


def _preview_lines(text, max_lines=40):
    if not isinstance(text, str) or not text:
        return ''
    lines = text.splitlines()
    preview = '\n'.join(lines[:max_lines])
    if len(lines) > max_lines:
        preview += '\n…'
    return preview


def summarize_tool_title(tool_call):
    """Produce a concise native-style summary title (e.g. 'Ran ...', 'Read ...', 'Edited ...')."""
    if not isinstance(tool_call, dict):
        return '工具调用'
    name = str(tool_call.get('name') or 'tool')
    args = _clean_args(tool_call.get('args'))
    if name == 'run_command':
        summary = str(args.get('toolSummary') or '').strip()
        cmd = str(args.get('CommandLine') or args.get('command') or '').strip()
        if summary:
            return f'Ran {summary}'
        if cmd:
            short_cmd = cmd.splitlines()[0][:60]
            return f'Ran {short_cmd}'
        return 'Ran command'
    if name in ('read_file', 'view_file'):
        raw_path = str(args.get('Path') or args.get('AbsolutePath') or '').strip()
        base = Path(raw_path).name if raw_path else 'file'
        start = args.get('StartLine')
        end = args.get('EndLine')
        if start and end:
            return f'Read {base} (L{start}-{end})'
        return f'Read {base}'
    if name in ('edit_file', 'replace_file_content', 'multi_replace_file_content'):
        raw_path = str(args.get('Path') or args.get('TargetFile') or '').strip()
        base = Path(raw_path).name if raw_path else 'file'
        return f'Edited {base}'
    if name in ('write_file', 'write_to_file'):
        raw_path = str(args.get('Path') or args.get('TargetFile') or '').strip()
        base = Path(raw_path).name if raw_path else 'file'
        return f'Wrote {base}'
    if name == 'update_focus':
        focus = str(args.get('focus') or '').strip()
        return f'Focus: {focus[:60]}' if focus else 'Updated focus'
    if name == 'update_steps':
        steps = _parse_structured_arg(args.get('steps'))
        if isinstance(steps, list) and steps:
            done = sum(1 for item in steps if isinstance(item, dict) and item.get('status') == 'done')
            return f'Updated steps ({done}/{len(steps)})'
        return 'Updated steps'
    if name == 'enter_plan_mode':
        return 'Entered plan mode'
    if name == 'exit_plan_mode':
        return 'Exited plan mode'
    if name == 'swarm':
        action = str(args.get('action') or '').strip()
        target = str(args.get('name') or args.get('title') or '').strip()
        if action and target:
            return f'Swarm {action}: {target[:40]}'
        return f'Swarm {action}' if action else 'Swarm'
    if name == 'post_message':
        return 'Posted to swarm board'
    if name == 'read_board':
        since = args.get('since')
        if since is not None and str(since).strip() != '':
            return f'Read swarm board (since #{str(since).strip()})'
        return 'Read swarm board'
    if name == 'swarm_wait':
        since = args.get('since')
        if since is not None and str(since).strip() != '':
            return f'Waiting on swarm board (since #{str(since).strip()})'
        return 'Waiting on swarm board'
    if name == 'invoke_subagent':
        role = str(args.get('Role') or args.get('TypeName') or '').strip()
        return f'Subagent: {role[:50]}' if role else 'Invoked subagent'
    if name == 'send_message':
        recipient = str(args.get('Recipient') or '').strip()
        return f'Sent message to {recipient[:40]}' if recipient else 'Sent message'
    if name == 'schedule':
        cron = str(args.get('CronExpression') or '').strip()
        if cron:
            return f'Scheduled cron: {cron[:40]}'
        secs = args.get('DurationSeconds')
        if secs is not None and str(secs).strip() != '':
            return f'Scheduled timer ({str(secs).strip()}s)'
        return 'Scheduled task'
    if name == 'manage_task':
        action = str(args.get('Action') or '').strip()
        tid = str(args.get('TaskId') or '').strip()
        if action and tid:
            return f'Task {action}: {tid[:40]}'
        return f'Task {action}' if action else 'Managed task'
    if name == 'search_web':
        query = str(args.get('query') or '').strip()
        return f'Searched web: {query[:50]}' if query else 'Searched web'
    if name == 'call_mcp_tool':
        server = str(args.get('ServerName') or '').strip()
        tool = str(args.get('ToolName') or '').strip()
        if server and tool:
            return f'MCP {server}: {tool}'[:60]
        if tool:
            return f'MCP {tool}'[:60]
        return 'MCP tool'
    if name == 'search_marketplace':
        queries = _parse_structured_arg(args.get('queries'))
        if isinstance(queries, list) and queries:
            return f'Searched marketplace: {", ".join(str(q) for q in queries)[:40]}'
        return 'Searched marketplace'
    if name == 'list_plugin_accounts':
        return 'Listed plugin accounts'
    if name == 'ask_question':
        return 'Asked question'
    summary = str(args.get('toolSummary') or '').strip()
    if summary:
        return f'Ran {summary[:60]}'
    return f'Ran {name}'


def format_tool_call(tool_call):
    """Format a tool_call dictionary into a readable activity block."""
    if not isinstance(tool_call, dict):
        return str(tool_call)
    name = str(tool_call.get('name') or 'tool')
    args = _clean_args(tool_call.get('args'))
    if name == 'list_plugin_accounts':
        return '列出已连接插件账号'
    if not args:
        return name
    if name == 'run_command':
        summary = args.get('toolSummary') or ''
        cmd = args.get('CommandLine') or args.get('command') or ''
        header = f'# {summary}\n' if summary else ''
        return f'{header}$ {cmd}'.strip()
    if name in ('read_file', 'view_file'):
        path = args.get('Path') or args.get('AbsolutePath') or ''
        lines = [f'文件：{path}'] if path else ['文件：未知']
        start, end = args.get('StartLine'), args.get('EndLine')
        if start and end:
            lines.append(f'行范围：L{start}-{end}')
        elif start:
            lines.append(f'起始行：L{start}')
        elif end:
            lines.append(f'结束行：L{end}')
        if args.get('ByteOffset') not in (None, ''):
            lines.append(f"字节偏移：{args['ByteOffset']}")
        return '\n'.join(lines)
    if name in ('edit_file', 'replace_file_content'):
        path = args.get('Path') or args.get('TargetFile') or ''
        raw_edits = args.get('Edits')
        edits = _parse_structured_arg(raw_edits)
        if isinstance(edits, list) and edits:
            parts = [f'文件：{path}']
            for chunk in edits[:10]:
                if isinstance(chunk, dict):
                    diff = _diff_preview(chunk.get('Target', ''), chunk.get('Replacement', ''))
                    if diff:
                        parts.append(diff)
            return '\n\n'.join(part for part in parts if part).strip()
        if isinstance(raw_edits, str) and raw_edits.strip():
            return f'文件：{path}\n{_preview_lines(raw_edits.strip(), 20)}'.strip()
        diff = _diff_preview(args.get('Target') or args.get('TargetContent', ''),
                             args.get('Replacement') or args.get('ReplacementContent', ''))
        return f'文件：{path}\n{diff}'.strip()
    if name == 'multi_replace_file_content':
        path = args.get('TargetFile') or args.get('Path') or ''
        chunks = _parse_structured_arg(args.get('ReplacementChunks'))
        parts = [f'文件：{path}']
        if isinstance(chunks, list):
            for chunk in chunks[:10]:
                if isinstance(chunk, dict):
                    parts.append(_diff_preview(chunk.get('TargetContent', ''), chunk.get('ReplacementContent', '')))
        elif isinstance(chunks, str) and chunks.lstrip().startswith('['):
            parts.append(_preview_lines(chunks.strip(), 20))
        return '\n\n'.join(part for part in parts if part).strip()
    if name in ('write_file', 'write_to_file'):
        path = args.get('Path') or args.get('TargetFile') or ''
        content = str(args.get('Content') or args.get('CodeContent') or '')
        preview = _preview_lines(content, 40)
        return f'写入文件：{path}\n{preview}'.strip()
    if name == 'update_focus':
        focus = str(args.get('focus') or '').strip()
        return focus or name
    if name == 'update_steps':
        steps = _parse_structured_arg(args.get('steps'))
        if isinstance(steps, list) and steps:
            marks = {'done': '[x]', 'in_progress': '[~]', 'pending': '[ ]', 'skipped': '[-]', 'failed': '[!]'}
            lines = []
            for item in steps:
                if isinstance(item, dict):
                    mark = marks.get(str(item.get('status') or 'pending'), '[ ]')
                    title = str(item.get('title') or '').strip()
                    lines.append(f'{mark} {title}'.strip())
            if lines:
                return '\n'.join(lines)
    if name == 'enter_plan_mode':
        reason = str(args.get('reason') or '').strip()
        if reason:
            return _preview_lines(reason, 40)
    if name == 'exit_plan_mode':
        plan = str(args.get('plan') or '').strip()
        if plan:
            return _preview_lines(plan, 60)
    if name == 'post_message':
        text = str(args.get('text') or '').strip()
        if text:
            return text
    if name == 'swarm':
        parts = []
        head = ' '.join(str(args.get(k) or '').strip() for k in ('action', 'name', 'title') if args.get(k))
        if head:
            parts.append(head)
        meta = [f'{k}: {args[k]}' for k in ('workspace', 'model', 'fork', 'n') if args.get(k) not in (None, '')]
        tasks = _parse_structured_arg(args.get('tasks'))
        if isinstance(tasks, list) and tasks:
            meta.append('tasks: ' + ', '.join(str(t) for t in tasks))
        if meta:
            parts.append(' · '.join(meta))
        brief = str(args.get('brief') or '').strip()
        if brief:
            parts.append(_preview_lines(brief, 40))
        if parts:
            return '\n\n'.join(parts)
    if name == 'invoke_subagent':
        meta = [f'{k}: {args[k]}' for k in ('Role', 'TypeName', 'Model') if args.get(k)]
        prompt = str(args.get('Prompt') or '').strip()
        parts = []
        if meta:
            parts.append(' · '.join(meta))
        if prompt:
            parts.append(_preview_lines(prompt, 40))
        if parts:
            return '\n\n'.join(parts)
    if name == 'send_message':
        recipient = str(args.get('Recipient') or '').strip()
        message = str(args.get('Message') or '').strip()
        if recipient or message:
            return (f'To: {recipient}\n{message}' if recipient else message).strip()
    if name == 'schedule':
        parts = []
        if args.get('CronExpression'):
            parts.append(f"Cron: {args['CronExpression']}")
        elif args.get('DurationSeconds') is not None:
            parts.append(f"Duration: {args['DurationSeconds']}s")
        if args.get('TimerCondition'):
            parts.append(f"Condition: {args['TimerCondition']}")
        if args.get('Prompt'):
            parts.append(str(args['Prompt']).strip())
        if parts:
            return '\n'.join(parts)
    if name == 'ask_question':
        questions = _parse_structured_arg(args.get('questions'))
        if isinstance(questions, list) and questions:
            blocks = []
            for idx, q in enumerate(questions, 1):
                if not isinstance(q, dict):
                    continue
                qtext = str(q.get('question') or '').strip()
                opts = q.get('options')
                block = [f'{idx}. {qtext}' if qtext else f'{idx}.']
                if isinstance(opts, list):
                    for opt in opts:
                        if isinstance(opt, str):
                            block.append(f'  - {opt}')
                        elif isinstance(opt, dict):
                            block.append(f"  - {opt.get('text') or opt.get('label') or ''}")
                blocks.append('\n'.join(block))
            if blocks:
                return '\n\n'.join(blocks)
    if name == 'search_web':
        query = str(args.get('query') or '').strip()
        domain = str(args.get('domain') or '').strip()
        if query:
            return f'{query}\nDomain: {domain}'.strip() if domain else query
    if name == 'manage_task':
        lines = []
        if args.get('Action'):
            lines.append(f"操作：{args['Action']}")
        if args.get('TaskId'):
            lines.append(f"任务：{args['TaskId']}")
        if args.get('Input') not in (None, ''):
            lines.append('输入：' + _preview_lines(str(args['Input']), 12))
        if lines:
            return '\n'.join(lines)
    if name == 'call_mcp_tool':
        server = str(args.get('ServerName') or '').strip()
        tool = str(args.get('ToolName') or '').strip()
        header = f'MCP：{server}.{tool}' if (server and tool) else (f'MCP：{tool}' if tool else 'MCP 工具')
        raw_args = _parse_structured_arg(args.get('Arguments'))
        if isinstance(raw_args, dict) and raw_args:
            rendered = _preview_lines(json.dumps(raw_args, ensure_ascii=False, indent=2), 25)
            return f'{header}\n{rendered}'
        if isinstance(raw_args, str) and raw_args.strip():
            return f'{header}\n{_preview_lines(raw_args.strip(), 20)}'
        return header
    if name == 'search_marketplace':
        lines = []
        if args.get('kind'):
            lines.append(f"类型：{args['kind']}")
        queries = _parse_structured_arg(args.get('queries'))
        if isinstance(queries, list) and queries:
            lines.append('关键词：' + ', '.join(str(q) for q in queries))
        elif queries:
            lines.append(f'关键词：{queries}')
        if args.get('limit') not in (None, ''):
            lines.append(f"上限：{args['limit']}")
        if lines:
            return '\n'.join(lines)
    if name == 'read_board':
        if str(args.get('status') or '').strip().lower() == 'true' or args.get('status') is True:
            return '查看协作人员状态'
        seqs = _parse_structured_arg(args.get('seqs'))
        if isinstance(seqs, list) and seqs:
            return '读取指定消息：' + ', '.join(f'#{s}' for s in seqs)
        lines = []
        if args.get('since') not in (None, ''):
            lines.append(f"读取协作板：自 #{args['since']} 起")
        if args.get('limit') not in (None, ''):
            lines.append(f"条数上限：{args['limit']}")
        return '\n'.join(lines) if lines else '读取协作板'
    if name == 'swarm_wait':
        lines = []
        if args.get('since') not in (None, ''):
            lines.append(f"等待协作板：自 #{args['since']} 起")
        mentions = args.get('mentions_only')
        if mentions is not None:
            only = str(mentions).strip().lower() != 'false' if isinstance(mentions, str) else bool(mentions)
            lines.append('监听范围：仅 @提及' if only else '监听范围：全部消息')
        if lines:
            return '\n'.join(lines)
    try:
        return _preview_lines(json.dumps(args, ensure_ascii=False, indent=2), 40)
    except (TypeError, ValueError):
        return str(args)


def _step_error_text(step, default_text):
    err = step.get('error')
    if isinstance(err, dict):
        text = str(err.get('message') or err.get('detail') or err.get('reason') or '').strip()
    elif isinstance(err, str):
        text = err.strip()
    else:
        text = ''
    if not text:
        text = str(step.get('error_message') or step.get('message') or step.get('content') or '').strip()
    if len(text) > 4000:
        text = text[:4000] + '\n…（已截断）'
    return text or default_text


def recorded_planner_model(step):
    model = step.get('model')
    planner = step.get('plannerResponse')
    if (not isinstance(model, str) or not model.strip()) and isinstance(planner, dict):
        model = planner.get('model')
    return model.strip() if isinstance(model, str) else ''


def _media_attachments(step_index, media):
    if not isinstance(media, list):
        return []
    attachments = []
    for idx, item in enumerate(media):
        if not isinstance(item, dict):
            continue
        mime = str(item.get('mime_type') or '')
        uri = str(item.get('uri') or '')
        if not mime.startswith('image/') or not uri:
            continue
        path = native_path(uri)
        name = (path and path.name) or f'image-{idx + 1}.png'
        attachments.append({
            'type': 'image',
            'kind': 'image',
            'name': name,
            '_nativeImage': {'stepIndex': int(step_index), 'mediaIndex': idx},
        })
    return attachments


def _parse_iso_seconds(ts):
    if not isinstance(ts, str) or not ts:
        return None
    text = ts.strip()
    if text.endswith('Z'):
        text = text[:-1] + '+00:00'
    match = re.match(r'^(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})(?:\.(\d+))?([+-]\d{2}:\d{2})?$', text)
    if match:
        base, frac, tz = match.groups()
        micros = (frac or '')[:6].ljust(6, '0')
        text = f'{base}.{micros}{tz or "+00:00"}'
    try:
        return datetime.fromisoformat(text).timestamp()
    except ValueError:
        return None


def compute_turn_fork_points(steps, *, session_active=False):
    """Map each completed native turn's final display turn start to its valid native fork step index."""
    if not isinstance(steps, list) or not steps:
        return {}
    native_user_positions = [
        i for i, st in enumerate(steps)
        if isinstance(st, dict) and str(st.get('type') or '') == 'USER_INPUT'
    ]
    all_turn_positions = [i for i, st in enumerate(steps) if is_user_turn_step(st)]
    last_step_index = None
    for st in reversed(steps):
        if isinstance(st, dict) and isinstance(st.get('step_index'), int):
            last_step_index = st['step_index']
            break
    if last_step_index is None:
        return {}
    points = {}
    if not native_user_positions:
        if not session_active:
            if all_turn_positions:
                tail_start = steps[all_turn_positions[-1]].get('step_index')
                if isinstance(tail_start, int) and last_step_index >= tail_start:
                    points[tail_start] = last_step_index
            else:
                first_idx = next((st.get('step_index') for st in steps if isinstance(st, dict) and isinstance(st.get('step_index'), int)), None)
                if first_idx is not None and last_step_index >= first_idx:
                    points[first_idx] = last_step_index
        return points
    for pos_i, pos in enumerate(native_user_positions):
        next_pos = native_user_positions[pos_i + 1] if pos_i + 1 < len(native_user_positions) else len(steps)
        # Only the final display turn within a native USER_INPUT span ends at a
        # real native turn boundary eligible for ForkConversation.
        span_starts = [p for p in all_turn_positions if pos <= p < next_pos]
        if not span_starts:
            continue
        anchor_turn_start = steps[span_starts[-1]].get('step_index')
        if not isinstance(anchor_turn_start, int):
            continue
        if pos_i + 1 < len(native_user_positions):
            next_user_idx = steps[next_pos].get('step_index')
            if isinstance(next_user_idx, int) and next_user_idx > anchor_turn_start:
                points[anchor_turn_start] = next_user_idx - 1
        elif not session_active and last_step_index >= anchor_turn_start:
            points[anchor_turn_start] = last_step_index
    return points


def advance_turn_status(previous, step):
    """Fold native status without mistaking cleared/unknown steps for recovery."""
    status = str(step.get('status') or 'DONE')
    kind = str(step.get('type') or '')
    if status == 'CLEARED':
        return previous
    if status in ('ERROR', 'FAILED', 'CANCELED', 'CANCELLED') or kind == 'ERROR_MESSAGE':
        return 'failed'
    if kind == 'PLANNER_RESPONSE' and status == 'DONE':
        return 'completed'
    if status in ('RUNNING', 'PENDING', 'IN_PROGRESS') and previous != 'failed':
        return 'inProgress'
    return previous


def advance_turn_completion_known(previous, status, step):
    """Presentation evidence is separate from the legacy notification status."""
    native_status, kind = step.get('status'), step.get('type')
    if native_status == 'CLEARED':
        return previous
    if status == 'failed':
        return previous or kind == 'ERROR_MESSAGE' or native_status in ('ERROR', 'FAILED', 'CANCELED', 'CANCELLED')
    if kind == 'PLANNER_RESPONSE':
        return native_status == 'DONE' and not step.get('tool_calls')
    if kind in ('GENERIC', 'TOOL_RESPONSE') or native_status in ('RUNNING', 'PENDING', 'IN_PROGRESS'):
        return False
    return previous


def normalize_steps(steps, *, session_active=False, turn_fork_points=None,
                    initial_turn_start=None, initial_turn_status='completed', initial_turn_completion_known=False):
    """Convert ordered transcript steps into (messages, turns, context_usage)."""
    messages = []
    turns = []
    current_turn = None
    last_usage = None
    pending_tool_msgs = []
    active_waits = {}
    edit_targets = set()
    confirmed = _confirmed_edits(steps)
    prev_ts = None
    fork_points = (
        dict(turn_fork_points)
        if isinstance(turn_fork_points, dict)
        else compute_turn_fork_points(steps, session_active=session_active)
    )

    def ensure_turn(step_idx, status='completed'):
        nonlocal current_turn
        if current_turn is None:
            if type(initial_turn_start) is int:
                step_idx = initial_turn_start
                status = initial_turn_status
            current_turn = {'turnId': f'turn-{step_idx}', 'status': status, 'messages': [], '_startStep': step_idx,
                            'completionKnown': initial_turn_completion_known if type(initial_turn_start) is int else False,
                            '_fileChanges': {}, '_liveFocus': '', '_liveSteps': []}
            turns.append(current_turn)
        return current_turn

    def append_turn_file_changes(turn, tc):
        changes = _tool_file_changes(tc)
        if not changes:
            return
        bucket = turn.setdefault('_fileChanges', {})
        for item in changes:
            path = native_path(item['path'])
            if path is None:
                continue
            existing = bucket.get(path)
            if existing is None:
                bucket[path] = dict(item)
            else:
                existing['added'] += item['added']
                existing['removed'] += item['removed']
                joined = f"{existing['diff']}\n{item['diff']}"
                if len(joined) > 24000:
                    joined = joined[:24000].rsplit('\n', 1)[0] + '\n ...（补丁过长，已截断）'
                existing['diff'] = joined

    def track_turn_progress(turn, tc):
        if not isinstance(tc, dict):
            return
        name = str(tc.get('name') or '')
        if name == 'update_focus':
            focus = str(_clean_args(tc.get('args')).get('focus') or '').strip()
            if focus:
                turn['_liveFocus'] = focus[:240]
        elif name == 'update_steps':
            raw_steps = _parse_structured_arg(_clean_args(tc.get('args')).get('steps'))
            if isinstance(raw_steps, list):
                valid_statuses = ('done', 'in_progress', 'pending', 'skipped', 'failed')
                normalized = []
                for item in raw_steps[:24]:
                    if not isinstance(item, dict):
                        continue
                    title = str(item.get('title') or '').strip()
                    if not title:
                        continue
                    status_val = str(item.get('status') or 'pending').strip()
                    normalized.append({
                        'title': title[:240],
                        'status': status_val if status_val in valid_statuses else 'pending',
                    })
                if normalized:
                    turn['_liveSteps'] = normalized

    for idx, step in enumerate(steps):
        if not isinstance(step, dict):
            continue
        step_index = step.get('step_index', idx)
        step_type = str(step.get('type') or '')
        step_status = str(step.get('status') or 'DONE')
        step_ts = _parse_iso_seconds(step.get('created_at'))
        if step_ts is not None:
            step_ts *= 1000

        if step.get('_statusOnly') is True:
            if step_type == 'USER_INPUT':
                pending_tool_msgs.clear()
                current_turn = {'turnId': f'turn-{step_index}', 'status': 'completed',
                                'messages': [], '_startStep': step_index, 'completionKnown': False,
                                '_fileChanges': {}, '_liveFocus': '', '_liveSteps': []}
                turns.append(current_turn)
            else:
                turn = ensure_turn(step_index)
                turn['status'] = advance_turn_status(turn['status'], step)
                turn['completionKnown'] = advance_turn_completion_known(turn['completionKnown'], turn['status'], step)
            continue

        followup_text = extract_hook_followup_text(step) if step_type == 'SYSTEM_MESSAGE' else None
        if step_type == 'USER_INPUT' or followup_text is not None:
            pending_tool_msgs.clear()
            edit_targets.clear()
            is_native_user = step_type == 'USER_INPUT'
            text = extract_user_text(step.get('content') or '') if is_native_user else followup_text
            attachments = _media_attachments(step_index, step.get('media')) if is_native_user else []
            msg = {'id': f'step-{step_index}-user', 'role': 'user', 'text': text, 'timestamp': step_ts}
            if is_native_user:
                msg['revertStepIndex'] = step_index
                msg['revertMessageId'] = revert_message_id({**step, 'step_index': step_index})
            if attachments:
                msg['attachments'] = attachments
            current_turn = {'turnId': f'turn-{step_index}', 'status': 'completed', 'messages': [msg], '_startStep': step_index,
                            'completionKnown': False, '_fileChanges': {}, '_liveFocus': '', '_liveSteps': []}
            turns.append(current_turn)
            messages.append(msg)
            if step_ts is not None:
                prev_ts = step_ts
            continue

        turn = ensure_turn(step_index)
        turn['status'] = advance_turn_status(turn['status'], step)
        turn['completionKnown'] = advance_turn_completion_known(turn['completionKnown'], turn['status'], step)

        if step_type == 'PLANNER_RESPONSE':
            pending_tool_msgs.clear()
            active_waits.clear()
            edit_targets.clear()
            in_tok = step.get('input_tokens')
            cache_tok = step.get('cache_read_tokens') or 0
            cache_write_tok = step.get('cache_write_tokens') or 0
            out_tok = step.get('output_tokens') or 0
            if isinstance(in_tok, int) and in_tok >= 0:
                total_used = in_tok + (cache_tok if isinstance(cache_tok, int) else 0)
                last_usage = {
                    'usedTokens': total_used,
                    'contextWindow': None,
                    'measurement': 'session',
                    'outputTokens': out_tok if isinstance(out_tok, int) else 0,
                    'cache': {
                        'inputTokens': in_tok,
                        'cacheReadTokens': cache_tok if isinstance(cache_tok, int) else 0,
                        'cacheWriteTokens': cache_write_tok if isinstance(cache_write_tok, int) else 0,
                    },
                }
            thinking = step.get('thinking')
            if isinstance(thinking, str) and thinking.strip():
                think_title = '思考'
                msg = {
                    'id': f'step-{step_index}-thinking',
                    'role': 'reasoning', 'timestamp': step_ts,
                    'title': think_title,
                    'text': thinking.strip(),
                }
                messages.append(msg)
                turn['messages'].append(msg)

            tool_calls = step.get('tool_calls')
            if isinstance(tool_calls, list):
                for tc_idx, tc in enumerate(tool_calls):
                    if id(tc) in confirmed:
                        append_turn_file_changes(turn, tc)
                    elif (isinstance(tc, dict) and tc.get('name') in _EDIT_TOOLS and not tc.get('status')
                          and not tc.get('error') and tc.get('success') is not False):
                        args = _clean_args(tc.get('args'))
                        path = args.get('Path') or args.get('TargetFile')
                        if isinstance(path, str) and path and len(path) <= 8192:
                            edit_targets.add(path)
                    track_turn_progress(turn, tc)
                    msg = {
                        'id': f'step-{step_index}-tool-{tc_idx}',
                        'role': 'activity', 'timestamp': step_ts,
                        'title': summarize_tool_title(tc),
                        'text': format_tool_call(tc),
                    }
                    msg.update(activityInputLength=len(msg['text']), activityOutputOffset=len(msg['text']))
                    if isinstance(tc, dict) and isinstance(tc.get('status'), str):
                        msg['status'] = tc['status']
                    if isinstance(tc, dict) and isinstance(tc.get('name'), str) and tc['name']:
                        msg['toolName'] = tc['name'][:160]
                        if tc['name'] == 'run_command':
                            project_tool_sleep(msg, tc['name'], _clean_args(tc.get('args')), tc)
                            if msg.get('sleep', {}).get('running') and isinstance(tc.get('id'), str) and tc['id']:
                                active_waits[tc['id']] = msg
                    messages.append(msg)
                    turn['messages'].append(msg)
                    pending_tool_msgs.append(msg)

            content = step.get('content')
            attachments = _media_attachments(step_index, step.get('media'))
            if (isinstance(content, str) and content.strip()) or attachments:
                msg = {
                    'id': f'step-{step_index}-assistant',
                    'role': 'assistant', 'timestamp': step_ts,
                    'text': content.strip() if isinstance(content, str) else '',
                }
                recorded = recorded_planner_model(step)
                if recorded:
                    msg['_recordedModel'] = recorded
                if attachments:
                    msg['attachments'] = attachments
                messages.append(msg)
                turn['messages'].append(msg)
            elif step_status in ('ERROR', 'FAILED'):
                msg = {
                    'id': f'step-{step_index}-error',
                    'role': 'error',
                    'timestamp': step_ts,
                    'text': _step_error_text(step, '模型步骤执行异常'),
                }
                messages.append(msg)
                turn['messages'].append(msg)

        elif step_type in ('GENERIC', 'TOOL_RESPONSE'):
            call_id = step.get('tool_call_id') or step.get('toolCallId')
            if step_type == 'TOOL_RESPONSE' and step_status not in ('RUNNING', 'PENDING', 'IN_PROGRESS'):
                if isinstance(call_id, str) and call_id:
                    end_tool_sleep(active_waits.pop(call_id, None))
                elif len(pending_tool_msgs) == 1:
                    end_tool_sleep(pending_tool_msgs[0])
            content = step.get('content')
            preview = content.strip() if isinstance(content, str) and content.strip() else ''
            if (step_type == 'GENERIC' and edit_targets and step_status == 'DONE' and step_ts
                    and not step.get('error') and step.get('success') is not False):
                turn.setdefault('_editCandidates', []).append((step_index, int(step_ts / 1000), tuple(sorted(edit_targets))))
            if not preview and step_status in ('ERROR', 'FAILED'):
                preview = _step_error_text(step, '')
            if len(preview) > 4000:
                preview = preview[:4000] + '\n…（已截断）'
            attachments = _media_attachments(step_index, step.get('media'))
            if preview or attachments:
                if pending_tool_msgs:
                    target_msg = pending_tool_msgs.pop(0)
                    if preview:
                        target_msg['activityOutputOffset'] = len(target_msg['text']) + len('\n\n--- Output ---\n')
                        target_msg['text'] = f"{target_msg['text']}\n\n--- Output ---\n{preview}".strip()
                    if attachments:
                        target_msg.setdefault('attachments', []).extend(attachments)
                else:
                    msg = {
                        'id': f'step-{step_index}-output',
                        'role': 'activity', 'timestamp': step_ts,
                        'title': '工具输出',
                        'activityType': 'tool-output',
                        'text': preview,
                        'activityInputLength': 0, 'activityOutputOffset': 0,
                    }
                    if attachments:
                        msg['attachments'] = attachments
                    messages.append(msg)
                    turn['messages'].append(msg)

        elif step_type == 'ERROR_MESSAGE':
            msg = {
                'id': f'step-{step_index}-error',
                'role': 'error',
                'timestamp': step_ts,
                'text': _step_error_text(step, '执行出错'),
            }
            messages.append(msg)
            turn['messages'].append(msg)

        elif step_type == 'CHECKPOINT':
            content = step.get('content')
            if isinstance(content, str) and content.strip():
                msg = {
                    'id': f'step-{step_index}-checkpoint',
                    'role': 'activity', 'timestamp': step_ts,
                    'title': '检查点',
                    'activityType': 'checkpoint',
                    'text': content.strip(),
                }
                messages.append(msg)
                turn['messages'].append(msg)

        elif step_type == 'SYSTEM_MESSAGE':
            content = _strip_system_envelope(_system_message_content(step))
            if isinstance(content, str) and content.strip():
                text = content.strip()
                if len(text) > 4000:
                    text = text[:4000] + '\n…（已截断）'
                msg = {
                    'id': f'step-{step_index}-system',
                    'role': 'activity',
                    'kind': 'context',
                    'activityType': 'context',
                    'timestamp': step_ts,
                    'title': '系统消息',
                    'text': text,
                }
                messages.append(msg)
                turn['messages'].append(msg)

        if step_ts is not None:
            prev_ts = step_ts

    if session_active and turns:
        turns[-1]['status'] = 'inProgress'

    for idx_t, turn in enumerate(turns):
        turn_id = turn['turnId']
        is_active_tail = bool(session_active and idx_t == len(turns) - 1)
        turn_status = 'inProgress' if is_active_tail else ('completed' if turn['status'] == 'inProgress' else turn['status'])
        turn['status'] = turn_status
        if is_active_tail:
            turn['completionKnown'] = False
        turn_msgs = turn.get('messages') or []
        # Step timestamps describe individual entries in a potentially partial
        # page. They do not establish the native turn's start or completion.
        assistants = [m for m in turn_msgs if isinstance(m, dict) and m.get('role') == 'assistant']
        for msg in turn_msgs:
            if not isinstance(msg, dict):
                continue
            msg['turnId'] = turn_id
            msg['turnStatus'] = turn_status
            msg['turnCompletionKnown'] = turn['completionKnown']
        for idx_a, msg in enumerate(assistants):
            msg['phase'] = 'final_answer' if (turn_status == 'completed' and idx_a == len(assistants) - 1) else 'commentary'
        start_step = turn.pop('_startStep', None)
        if isinstance(start_step, int):
            turn['sequence'] = start_step
        file_map = turn.pop('_fileChanges', None)
        live_focus = turn.pop('_liveFocus', '')
        live_steps = turn.pop('_liveSteps', [])
        if is_active_tail and (live_focus or live_steps):
            turn['_liveProgress'] = {'focus': live_focus, 'steps': live_steps}
        if not is_active_tail and isinstance(file_map, dict) and file_map:
            changes = list(file_map.values())
            turn['fileChanges'] = changes
            turn['fileChangesBasis'] = 'recorded'
            if turn_msgs:
                turn_msgs[-1]['_turnFileChanges'] = changes
                turn_msgs[-1]['_turnFileChangesBasis'] = 'recorded'
        if is_active_tail or start_step not in fork_points:
            continue
        fork_step = fork_points[start_step]
        if not isinstance(fork_step, int) or fork_step < 0:
            continue
        final_assistant = None
        for msg in turn.get('messages') or []:
            if isinstance(msg, dict) and msg.get('role') == 'assistant':
                final_assistant = msg
        if final_assistant is not None:
            final_assistant['forkMessageId'] = str(fork_step)

    return messages, turns, last_usage
