# Adapted from 2389859005/coding-mobile (MIT), commit 7a8f003. See LICENSE.coding-mobile.
"""Translate Desktop's session/SDK messages without publishing raw configuration."""
import uuid
import json
import re
from bridge.clients.errors import BridgeUnavailable
from bridge.clients.file_mentions import display_file_mentions
from bridge.features.sessions.file_changes import incomplete_edit, structured_change, text_change, valid_path
from bridge.features.sessions.review_context import snapshot_context
from bridge.clients.claude.history import local_command_text
from bridge.features.sessions.stream_json import StoredString, as_text, has_stored_text, join_text, json_body, text_length
from bridge.features.sessions.sleep import end_tool_sleep, project_tool_sleep
from bridge.features.sessions.timing import turn_clock

NAMESPACE = uuid.UUID('6b9ab66b-a02a-4074-a7d6-fde5a3115173')
EMPTY_RETRY = '[Your previous response had no visible output. Please continue and produce a user-visible response.]'


def gateway_id(surface, native_id):
    return str(uuid.uuid5(NAMESPACE, surface + ':' + native_id))


def catalog_alias(identifier):
    """Desktop can append one context marker to a catalog model ID."""
    if isinstance(identifier, str) and identifier.endswith('[1m]'):
        base = identifier[:-4]
        if base and not base.endswith('[1m]'):
            return {'source': identifier, 'id': base}
    return None


def same_selection(requested, observed, offered):
    if requested == observed:
        return True
    alias = catalog_alias(observed)
    return (alias is not None and requested == alias['id']
            and requested in offered and observed not in offered)


def rows(value):
    if isinstance(value, list):
        return [x for x in value if isinstance(x, dict)]
    if isinstance(value, dict):
        for key in ('sessions', 'messages', 'transcript'):
            if isinstance(value.get(key), list):
                return rows(value[key])
    raise ValueError('Claude 返回了不支持的数据结构，需要更新适配器')


def session(surface, raw):
    if not isinstance(raw, dict):
        raise BridgeUnavailable('Claude 未返回会话数据，请确认 Claude Desktop 连接已初始化')
    native = raw.get('sessionId')
    if not isinstance(native, str) or not native:
        raise ValueError('Claude 会话缺少 sessionId')
    lifecycle = raw.get('lifecycleState', '')
    active = raw.get('turnRunning') is True or raw.get('isRunning') is True or lifecycle in ('running', 'initializing')
    runtime_known = (type(raw.get('turnRunning')) is bool or type(raw.get('isRunning')) is bool
                     or lifecycle in ('running', 'initializing'))
    requests = []
    for item in raw.get('pendingToolPermissions') or []:
        if not isinstance(item, dict):
            continue
        rid = item.get('requestId', item.get('id'))
        if isinstance(rid, str):
            raw_input = item.get('input')
            requests.append({'id': rid, 'tool': item.get('toolName', '工具'),
                             'input': raw_input if isinstance(raw_input, dict) else {},
                             'needsInput': item.get('toolName') == 'AskUserQuestion'})
    folders = [value for value in raw.get('userSelectedFolders') or [] if isinstance(value, str)]
    alias = catalog_alias(raw.get('model')) if surface in ('code', 'cowork') else None
    return {'id': gateway_id(surface, native), 'nativeId': native, 'backend': surface, 'mode': surface,
            **({'modelCatalogAlias': alias} if alias else {}),
            'host': 'local', 'title': raw.get('title') or '未命名 Claude 会话',
            'cwd': raw.get('originCwd') or raw.get('cwd') or '', 'model': raw.get('model'),
            'folders': folders,
            'effort': raw.get('effort', raw.get('effortLevel')),
            'permissionMode': raw.get('permissionMode') or 'desktop',
            'updatedAt': raw.get('lastActivityAt', raw.get('createdAt', 0)),
            'archived': bool(raw.get('isArchived') or lifecycle == 'archived'),
            'status': 'active' if active else 'idle', 'runtimeKnown': runtime_known, 'error': bool(raw.get('error')),
            'requests': requests}


def respond_answers(pending_input, raw_answers, *, error_cls=ValueError):
    """校验并映射 AskUserQuestion 回答，防止 null 或非字典触发未捕获异常。"""
    # 原生请求的 input 或客户端传入的 answers 可能为 None / 非字典，提前收敛为可读业务错误。
    if not isinstance(pending_input, dict):
        raise error_cls('原生提问格式无效，请刷新后重试或拒绝本次操作')
    updated = dict(pending_input)
    questions = updated.get('questions')
    if (not isinstance(questions, list) or not questions or any(
            not isinstance(question, dict) or not isinstance(question.get('question'), str) or
            not question['question'].strip() for question in questions)):
        raise error_cls('原生提问格式无效，请刷新后重试或拒绝本次操作')
    answers = {} if raw_answers is None else raw_answers
    if not isinstance(answers, dict):
        raise error_cls('请回答每一项问题')
    mapped = {}
    for index, question in enumerate(questions):
        key = str(question.get('id') or question.get('question') or index)
        entry = answers.get(key)
        values = entry.get('answers') if isinstance(entry, dict) else None
        if not isinstance(values, list) or not values or any(not isinstance(v, str) or not v.strip() for v in values):
            raise error_cls('请回答每一项问题')
        mapped[question.get('question') or key] = ', '.join(values)
    updated['answers'] = mapped
    return updated


def api_retry_notice(events):
    """Only report the most recent primary retry. The provider message can contain secrets."""
    for event in reversed(events):
        if not _primary_event(event):
            continue
        if event.get('type') in ('user', 'assistant', 'result'):
            break
        if event.get('type') == 'system' and event.get('subtype') == 'api_error':
            error = event.get('error')
            status = error.get('status') if isinstance(error, dict) else None
            if type(status) is int and 400 <= status <= 599:
                return f'模型服务请求失败（HTTP {status}）'
            return '模型服务请求失败'
    return ''


def is_api_error(event):
    message = event.get('message')
    return (event.get('isApiErrorMessage') is True or
            isinstance(message, dict) and message.get('isApiErrorMessage') is True)


def _primary_event(event):
    return event.get('parent_tool_use_id') is None and not any(event.get(key) is True for key in (
        'isSidechain', 'isSyntheticResult', 'isSynthetic', 'isMeta', 'isCompactSummary'))


def turns(value):
    """Use native terminal result IDs, never infer success from an idle session.

    Code and Cowork keep user-to-cycle pairing internally. The result UUID is
    their stable terminal event identity; pairing it with the latest user
    message would misidentify queued or steered prompts.
    """
    result = {}
    for event in rows(value):
        if event.get('type') != 'result' or not _primary_event(event):
            continue
        identifier = event.get('uuid')
        if not isinstance(identifier, str) or not identifier.strip():
            continue
        subtype = event.get('subtype')
        if event.get('is_error') is True or isinstance(subtype, str) and subtype.startswith('error_'):
            status = 'failed'
        elif subtype == 'success' and event.get('is_error') is False and event.get('num_turns') != 0:
            status = 'completed'
        else:
            continue
        result[identifier] = {'turnId': identifier, 'status': status}
    return list(result.values())


def _edit_call(name, identifier, params):
    if has_stored_text(params):
        return None  # A preview must not serve as file-change evidence.
    path = params.get('file_path')
    if not valid_path(path):
        return None
    call = {'id': identifier, 'path': path}
    if name == 'Write':
        call['create'] = params.get('content')
    else:
        edits = params.get('edits') if name == 'MultiEdit' else [params]
        # replace_all doesn't say how many matches were actually replaced.
        if isinstance(edits, list) and all(isinstance(e, dict) and not e.get('replace_all') for e in edits):
            call['changes'] = [text_change(path, e.get('old_string'), e.get('new_string')) for e in edits]
    return call


def _edit_result(block, evidence):
    identifier = block['tool_use_id']
    receipt = {'id': identifier, 'success': block.get('is_error') is False}
    if not isinstance(evidence, dict) or ('is_error' in block and not receipt['success']):
        return receipt
    if incomplete_edit(evidence) or has_stored_text(evidence):
        return {'id': identifier, 'success': False}
    path = evidence.get('filePath') or evidence.get('file_path')
    if ('filePath' in evidence or 'file_path' in evidence or evidence.get('type') == 'create') and not valid_path(path):
        return {'id': identifier, 'success': False}
    if valid_path(path):
        receipt['path'] = path
    if evidence.get('structuredPatch'):
        # Some native serializers omit false. A complete result hunk still
        # proves the edit, but a proposal or ordinary result text cannot.
        change = structured_change(path, evidence['structuredPatch'])
        if change and isinstance(evidence.get('originalFile'), str):
            context = snapshot_context(change['diff'], evidence['originalFile'])
            if context:
                change['_context'] = context
        receipt.update(changes=[change], success=bool(change))
    elif evidence.get('type') == 'create':
        receipt['created'] = True
    elif isinstance(evidence.get('originalFile'), str) and isinstance(evidence.get('content'), str):
        receipt['changes'] = [text_change(path, evidence['originalFile'], evidence['content'], 1, whole=True)]
    return receipt


def transcript(value):
    result = []
    command_chain = {}
    tasks = {}
    task_creations = {}
    tool_calls = {}
    answer = None
    def task_snapshot():
        return [dict(task) for task in tasks.values()]
    for index, event in enumerate(rows(value)):
        command = local_command_text(event, command_chain)
        if event.get('type') == 'system' and event.get('subtype') == 'turn_duration':
            # Bind the native elapsed time to its explicit parent only. A
            # queued prompt or an unrelated subagent result is not a clock.
            if (answer and _primary_event(event) and not event.get('isVirtual') and event.get('parentUuid') == answer['uuid']
                    and event.get('sessionId') == answer.get('sessionId')):
                clock = turn_clock(completed=event.get('timestamp'), duration=event.get('durationMs'))
                if clock:
                    result[-1].update(clock, turnStatus='completed', turnCompletionKnown=True, phase='final_answer')
            answer = None
            continue
        answer = None
        if event.get('isSynthetic') is True or event.get('isMeta') is True:
            continue
        kind = event.get('type')
        message = event.get('message') if isinstance(event.get('message'), dict) else event
        if kind == 'system' and event.get('subtype') == 'compact_boundary':
            event_id = event.get('uuid') or message.get('id') or gateway_id('compact', json.dumps(event, sort_keys=True))
            result.append({'id': str(event_id), 'eventId': str(event_id), 'role': 'activity', 'kind': 'contextCompaction',
                           'title': '上下文已压缩', 'text': '', 'status': 'completed',
                           **({'timestamp': event['timestamp']} if event.get('timestamp') is not None else {})})
            continue
        role = message.get('role', kind)
        if role not in ('user', 'assistant'):
            continue
        if role == 'assistant' and kind in (None, 'assistant') and is_api_error(event):
            content = message.get('content', [])
            if isinstance(content, str):
                error_text = content
            elif isinstance(content, list):
                error_text = join_text([block['text'] for block in content if isinstance(block, dict)
                                       and block.get('type') == 'text' and isinstance(block.get('text'), str)])
            else:
                error_text = ''
            # Do not surface the raw error envelope or turn a nested failure into a parent outcome.
            event_id = event.get('uuid') or message.get('id') or str(index)
            failure = {'id': str(event_id) + ':error', 'eventId': str(event_id), 'role': 'error', 'kind': 'error',
                       'text': error_text if isinstance(error_text, StoredString) else error_text.strip() or '模型调用失败'}
            if event.get('timestamp') is not None:
                failure['timestamp'] = event['timestamp']
            if _primary_event(event) and not any(event.get(key) for key in (
                    'isVirtual', 'is_virtual', 'truncated', 'cut_for_size')):
                failure['status'] = 'failed'
            result.append(failure)
            continue
        content = command if command is not None else message.get('content', [])
        blocks = [{'type': 'text', 'text': content}] if isinstance(content, str) else content
        if not isinstance(blocks, list):
            continue
        first_part = len(result)
        # This envelope belongs to one result only. Parallel results must
        # still match their own tool_use_id and never share another's diff.
        primary = (_primary_event(event) and not event.get('isVirtual') and not event.get('is_virtual')
                   and not event.get('cut_for_size') and not incomplete_edit(event, message))
        evidence = event.get('toolUseResult', event.get('tool_use_result'))
        if evidence and sum(isinstance(b, dict) and b.get('type') == 'tool_result' for b in blocks) != 1:
            evidence = None
        texts = []
        text_part = 0
        reply_label = {key: message[key] for key in ('model', 'effort') if isinstance(message.get(key), str)}
        event_id=event.get('uuid') or message.get('id') or str(index)
        def flush():
            nonlocal text_part
            if texts:
                result.append({'id':str(event_id)+':text:'+str(text_part), 'eventId':str(event_id), 'role':role,'text':join_text(texts),
                               **reply_label})
                text_part += 1
                texts.clear()
        for part,block in enumerate(blocks):
            if not isinstance(block, dict):
                continue
            if block.get('type') in ('text', 'input_text', 'output_text'):
                texts.append(as_text(block.get('text', '')))
            elif block.get('type') == 'tool_use':
                flush();name=str(block.get('name','工具'));params=block.get('input',{})
                title=name;body='';task_changed=False
                if isinstance(params,dict):
                    title=params.get('description') or params.get('subject') or name
                    body=json_body(params)
                    if name == 'TodoWrite':
                        tasks={str(i):{'content':str(t.get('content') or t.get('subject') or ''),'status':t.get('status','pending')} for i,t in enumerate(params.get('todos',[])) if isinstance(t,dict)}
                        body='\n'.join(('✓ ' if t['status']=='completed' else '◌ ')+t['content'] for t in tasks.values()) or body
                        task_changed=True
                    elif name == 'TaskCreate':
                        key='pending:'+str(block.get('id',str(event_id)+':'+str(part)))
                        tasks[key]={'content':str(params.get('subject') or params.get('description') or ''),'status':'pending'}
                        task_creations[str(block.get('id'))]=key;task_changed=True
                    elif name == 'TaskUpdate':
                        key=str(params.get('taskId',''))
                        if key:
                            if params.get('status')=='deleted':tasks.pop(key,None)
                            else:
                                task=tasks.setdefault(key,{'content':params.get('subject') or '任务 '+key,'status':'pending'})
                                if params.get('subject'):task['content']=params['subject']
                                if params.get('status'):task['status']=params['status']
                            task_changed=True
                result.append({'id':str(event_id)+':tool:'+str(part),'role':'activity','kind':'step','title':title,'text':body or name,'status':block.get('status',''), 'tool':name,
                               **({'toolName':name[:160]} if isinstance(block.get('name'), str) and block['name'] else {}),
                               'activityInputLength':text_length(body or name), 'activityOutputOffset':text_length(body or name), **({'tasks':task_snapshot()} if task_changed else {})})
                project_tool_sleep(result[-1], name, params, block)
                if isinstance(block.get('id'), str) and block['id']:
                    tool_calls[block['id']] = result[-1]
                if isinstance(params,dict) and name in ('Write','Edit','MultiEdit'):
                    if (primary and role == 'assistant' and isinstance(block.get('id'), str) and block['id']
                            and not incomplete_edit(block)):
                        edit = _edit_call(name, block['id'], params)
                        if edit:
                            edit['source'] = event.get('uuid')
                            edit['cwd'] = event.get('cwd')
                            result[-1]['_editCall'] = edit
                    content=params.get('content')
                    if content is None and 'new_string' in params and not has_stored_text(params):
                        content='\n'.join('-'+s for s in str(params.get('old_string','')).splitlines())+'\n'+'\n'.join('+'+s for s in str(params['new_string']).splitlines())
                    if name == 'MultiEdit' and isinstance(params.get('edits'), list) and not has_stored_text(params):
                        content='\n\n'.join('\n'.join('-'+s for s in str(e.get('old_string','')).splitlines())+'\n'+'\n'.join('+'+s for s in str(e.get('new_string','')).splitlines()) for e in params['edits'] if isinstance(e,dict))
                    if content is not None:result.append({'id':str(event_id)+':code:'+str(part),'role':'activity','kind':'code','activityType':'file-edit','title':params.get('file_path','文件变更'),'language':'diff' if name!='Write' else '', 'changeType':'write' if name=='Write' else 'edit', 'text':as_text(content)})
            elif block.get('type') == 'tool_result':
                flush();content=block.get('content','')
                if isinstance(content,list):content=join_text([as_text(b.get('text','')) for b in content if isinstance(b,dict)])
                call = tool_calls.get(block.get('tool_use_id')) if isinstance(block.get('tool_use_id'), str) else None
                status = 'failed' if block.get('is_error') is True else 'completed' if block.get('is_error') is False else None
                if call is not None and status:
                    call['status'] = status
                end_tool_sleep(call, block.get('completedAtMs'))
                created=task_creations.pop(str(block.get('tool_use_id')),None)
                if created in tasks:
                    if block.get('is_error'):tasks.pop(created)
                    else:
                        match=re.search(r'Task\s+#?(\d+)\s+created',str(content),re.I)
                        try:raw=json.loads(content);native=(raw.get('task') or raw).get('id') if isinstance(raw,dict) else None
                        except (ValueError,TypeError,AttributeError):native=None
                        key=str(native or (match.group(1) if match else ''))
                        if key:tasks[key]=tasks.pop(created)
                receipt = None
                if (primary and role == 'user' and isinstance(block.get('tool_use_id'), str) and block['tool_use_id']
                        and not incomplete_edit(block) and (call is None or call.get('_editCall'))):
                    receipt = _edit_result(block, evidence)
                    receipt['source'] = event.get('sourceToolAssistantUUID')
                if content or receipt:result.append({'id':str(event_id)+':result:'+str(part),'role':'activity','kind':'step','title':'执行结果','text':as_text(content or ''),
                                          **({'_editResult':receipt} if receipt else {}),
                                          **({'status':status} if status else {}),
                                          'activityInputLength':0, 'activityOutputOffset':0,
                                          **({'toolName':call['toolName']} if call is not None and call.get('toolName') else {'activityType':'tool-output'}), **({'tasks':task_snapshot()} if created else {})})
            elif block.get('type') in ('image', 'input_image'):
                flush()
                source = block.get('imageRef') or ({'event': event.get('uuid') or message.get('id'), 'part': part}
                    if event.get('uuid') or message.get('id') else None)
                result.append({'id':str(event_id)+':image:'+str(part),'role':role,'text':'',
                    'attachments':[{'type':'image','name':'图片', **({'_nativeImage':source} if source else {})}]})
            elif block.get('type') == 'thinking_summary':
                flush()
                summary=block.get('text') or block.get('summary')
                if summary:result.append({'id':str(event_id)+':thinking:'+str(part),'role':'reasoning','kind':'reasoning','title':'思考摘要','text':as_text(summary), **reply_label})
        flush()
        if (role == 'assistant' and _primary_event(event) and not event.get('isVirtual')
                and isinstance(event.get('uuid'), str) and event['uuid'] and len(result) > first_part
                and result[-1].get('role') == 'assistant' and message.get('stop_reason') in (None, 'end_turn')):
            answer = event
        # One native event can contain multiple text/image/tool blocks.
        for row in result[first_part:]:
            if row['role'] == 'user' and isinstance(event.get('sourceToolAssistantUUID'), str) and any(
                    isinstance(block, dict) and block.get('type') == 'tool_result' for block in blocks):
                row['interaction'] = 'response'
            if row['role'] == 'assistant' and message.get('stop_reason') in ('tool_use', 'end_turn'):
                row['phase'] = 'commentary' if message['stop_reason'] == 'tool_use' else 'final_answer'
        for row in result[first_part:]:
            if row['role'] in ('user', 'assistant'):
                if event.get('timestamp') is not None:
                    row['timestamp'] = event['timestamp']
                break
    for message in result:
        if not isinstance(message.get('text'), StoredString):
            display_file_mentions(message)
    return result


def history_image(value, source):
    if (not isinstance(source, dict) or not isinstance(source.get('event'), str)
            or type(source.get('part')) is not int or not 0 <= source['part'] < 4096):
        raise ValueError('图片引用无效')
    for event in rows(value):
        message = event.get('message') if isinstance(event.get('message'), dict) else event
        if (event.get('uuid') or message.get('id')) != source['event']:
            continue
        content = message.get('content')
        if not isinstance(content, list) or source['part'] >= len(content):
            break
        block = content[source['part']]
        if not isinstance(block, dict) or block.get('type') not in ('image', 'input_image'):
            break
        image = block.get('source') or {}
        if isinstance(image, dict) and image.get('type') == 'base64':
            return {'mediaType': image.get('media_type'), 'data': image.get('data')}
        url = block.get('image_url') or block.get('url')
        if isinstance(url, dict):
            url = url.get('url')
        if isinstance(url, StoredString):
            from bridge.features.workspace.uploads import MAX_FILE
            url = url.read(((MAX_FILE + 2) // 3) * 4 + 128)
        match = re.fullmatch(r'data:(image/(?:png|jpeg|gif|webp));base64,(.*)', url) if isinstance(url, str) else None
        if match:
            return {'mediaType': match[1], 'data': match[2]}
        break
    raise ValueError('原生历史中未找到可预览图片')


def transcript_notice(value):
    """Explain an unresolved engine retry without presenting it as a reply."""
    waiting = False
    for event in rows(value):
        message = event.get('message') if isinstance(event.get('message'), dict) else event
        content = message.get('content', [])
        content = [{'type':'text','text':content}] if isinstance(content,str) else content
        text = '\n'.join(b.get('text','') for b in content if isinstance(b,dict) and b.get('type') == 'text') if isinstance(content,list) else ''
        if event.get('isSynthetic') is True and text.strip() == EMPTY_RETRY:
            waiting = True
        elif text.strip() and not event.get('isSynthetic') and not event.get('isMeta'):
            waiting = False
    return 'Claude 暂未生成可见正文，正在由桌面端重试；无需重复发送。' if waiting else ''
