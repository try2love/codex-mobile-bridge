"""Read-only synchronization over the existing timeline projection."""
import hashlib
import re
import time
from functools import wraps
from itertools import islice

from .stream_json import StoredString, text_length
from .timeline import DETAIL_CHARS, PAGE_BYTES, PROCESS_TEXT_BYTES, Timeline, assistant_output, encoded, process_version

_ITEM = re.compile(r'(?:[0-9a-f]{24}-(?:[0-9]+|error)|process-[0-9a-f]{24})\Z')
_VERSION = re.compile(r'[0-9a-f]{24}\Z')
_RUNNING = {'inProgress', 'active'}
RECENT_SCAN_BYTES = 16 * 1024 * 1024
# Commands and reasoning cost a projection each even when a single collapsed
# process represents hundreds of them. Adaptive pages may stop at an intact
# turn boundary once the source window reaches this size.
RECENT_SCAN_ROWS = 128
CONTEXT_FIELDS = ('contextUsage', 'contextUsageStatus', 'lastPromptContextUsage')


class SyncCursorChanged(ValueError):
    """A validated read cursor no longer belongs to the current projection."""

    code = 'sync_cursor_changed'


def digest(value):
    return hashlib.sha256(encoded(value)).hexdigest()[:24]


def parse_query(query):
    mode = query.get('mode', ['recent'])[0]
    fields = {
        'recent': {'limit', 'turnLimit', 'ifVersion', 'known', 'omitTurn', 'indexOnly', 'heldText', 'frame', 'follow',
                   'resume', 'adaptive', 'tip'},
        'older': {'limit', 'before', 'ifVersion', 'known', 'omitTurn', 'indexOnly', 'adaptive'},
        'range': {'limit', 'start', 'end', 'ifVersion', 'known', 'omitTurn', 'indexOnly'},
        'process': {'key', 'limit', 'before', 'after', 'ifVersion', 'known', 'indexOnly'},
        'body': {'key', 'offset', 'version', 'ifVersion', 'fileIndex', 'fileContext', 'blocks', 'reuse'},
        'watch': {'ifVersion', 'waitMs', 'adaptive'},
    }
    if mode in ('recent', 'older', 'range', 'process'):
        fields[mode].add('prefix')
    if mode in fields and mode != 'watch':
        fields[mode].add('scan')
    if len(query.get('mode', (mode,))) != 1 or mode not in fields or set(query) - fields[mode] - {'mode', 'host', 'entry', 'sessionId', 'side'}:
        raise ValueError('无效同步参数')
    options = {}
    for name in fields[mode] - {'known', 'omitTurn', 'heldText', 'prefix', 'reuse'}:
        if name not in query:
            continue
        values = query[name]
        if len(values) != 1 or not values[0]:
            raise ValueError('无效同步参数')
        value = values[0]
        if name == 'tip':
            match = re.fullmatch(r'(process-[0-9a-f]{24}):([0-9a-f]{24})(?::(0|[1-9][0-9]{0,15}))?', value)
            if 'adaptive' not in query or not match:
                raise ValueError('无效同步参数')
            key, base, order = match.groups()
            value = (key, base)
            if order is not None:
                order = int(order)
                if order > 2 ** 53 - 1:
                    raise ValueError('无效同步参数')
                value += (order,)
        elif name == 'scan':
            if not re.fullmatch(r'[0-9a-f]{32}', value):
                raise ValueError('无效同步续页')
        elif name == 'fileContext':
            if value != '1' or not {'fileIndex', 'version'} <= query.keys():
                raise ValueError('无效同步参数')
            value = 1
        elif name == 'resume':
            if value != '1' or not {'frame', 'follow'} <= query.keys() or 'indexOnly' in query:
                raise ValueError('无效同步窗口')
            value = True
        elif name in ('indexOnly', 'adaptive'):
            if value != '1':
                raise ValueError('无效同步参数')
            value = True
        elif name in ('limit', 'turnLimit', 'offset', 'waitMs', 'fileIndex', 'blocks'):
            if not value.isascii() or not value.isdigit() or len(value) > (16 if name == 'offset' else 9):
                raise ValueError('无效同步参数')
            value = int(value)
            if name == 'offset' and value > 2 ** 53 - 1:
                raise ValueError('无效的正文偏移')
            if name == 'waitMs' and not 0 <= value <= 8000:
                raise ValueError('同步等待超过限制')
            if name == 'limit' and not 1 <= value <= 100:
                raise ValueError('无效同步页大小')
            if name == 'turnLimit' and not 1 <= value <= 25:
                raise ValueError('无效同步回合数')
        elif not (_VERSION if name in ('version', 'ifVersion', 'frame', 'follow') else _ITEM).fullmatch(value):
            if not (name == 'after' and value == 'latest'):
                raise ValueError('无效同步游标')
        options[name] = value
    known = query.get('known', ())
    if len(known) > 100:
        raise ValueError('同步索引超过 100 项')
    if 'known' in fields[mode]:
        options['known'] = {}
        for item in known:
            key, _, version = item.partition(':')
            if not _ITEM.fullmatch(key) or not _VERSION.fullmatch(version) or key in options['known']:
                raise ValueError('无效同步索引')
            options['known'][key] = version
    if 'prefix' in query:
        hints = {}
        for value in query['prefix']:
            match = re.fullmatch(r'([^:]+):([0-9]{1,5}):([0-9a-f]{24}):([0-9]{1,16}):([0-9a-f]{24})(:1)?', value)
            if not match or len(hints) >= 4:
                raise ValueError('无效的正文前缀')
            key, preview, tag, size, full, tail = match.groups()
            if key not in options['known'] or key in hints or not 0 < int(preview) <= min(int(size), DETAIL_CHARS):
                raise ValueError('无效的正文前缀')
            hints[key] = (int(preview), tag, int(size), full, bool(tail))
        options['prefix'] = hints
    if 'blocks' in options:
        if ('version' not in options or 'fileIndex' in options or 'ifVersion' in options
                or options.get('offset', 0) % DETAIL_CHARS or not 1 <= options['blocks'] <= 16):
            raise ValueError('无效的正文块范围')
    if 'reuse' in query:
        reuse = {}
        for value in query['reuse']:
            match = re.fullmatch(r'([0-9]{1,2}):([0-9]{1,5}):([0-9a-f]{24})', value)
            if not match:
                raise ValueError('无效的正文块索引')
            block, count, tag = match.groups()
            if int(block) >= options.get('blocks', 0) or int(block) in reuse or not 0 < int(count) <= DETAIL_CHARS:
                raise ValueError('无效的正文块索引')
            reuse[int(block)] = (int(count), tag)
        options['reuse'] = reuse
    held_text = query.get('heldText', ())
    if len(held_text) > 40 or any(not _VERSION.fullmatch(value) for value in held_text):
        raise ValueError('无效的正文索引')
    if held_text:
        options['heldText'] = frozenset(held_text)
    omit_turns = query.get('omitTurn', ())
    if len(omit_turns) > 100 or any(not t or len(t) > 512 or any(ord(c) < 32 for c in t) for t in omit_turns):
        raise ValueError('无效的跳过回合列表')
    if omit_turns:
        options['omitTurn'] = frozenset(omit_turns)
    required = {'older': {'before'}, 'range': {'start', 'end'}, 'process': {'key'}, 'body': {'key'}}
    if required.get(mode, set()) - options.keys() or 'before' in options and 'after' in options:
        raise ValueError('缺少同步定位参数')
    return mode, options


def primary(row):
    return row.get('role') in ('user', 'assistant')


def cursors(row):
    if row.get('kind') == 'processPage':
        return {'processCursor': row['key']}
    return {'detailCursor': row['key']}


def join_turn_events(rows, *, more):
    """Resolve native start/end events after joining adjacent source pages."""
    result = []
    # A page starting mid-turn can contain unnumbered user supplements. Wait
    # for an older page before assigning identities to this unresolved prefix.
    aligned = not more
    start = None
    first = 0
    for row in rows:
        boundary = row.get('_turnBoundary')
        if boundary == 'start':
            aligned = True
            start = row
            first = len(result)
        elif boundary == 'end':
            aligned = True
            if start and start['turnId'] == row['turnId'] and len(result) > first:
                result[-1]['turnStatus'] = row['turnStatus']
                if row.get('time') is not None:
                    result[-1]['turnCompletedAt'] = row['time']
                if row['turnStatus'] == 'completed':
                    for index in range(len(result) - 1, first - 1, -1):
                        if result[index].get('role') == 'assistant':
                            result[index]['phase'] = 'final_answer'
                            if row.get('forkMessageId'):
                                result[index]['forkMessageId'] = row['forkMessageId']
                            break
            start = None
        elif aligned:
            if start and row.get('turnId') not in (None, start['turnId']):
                start = None
            if start:
                row = dict(row, turnId=start['turnId'])
                if len(result) == first:
                    row.setdefault('turnStatus', 'inProgress')
                    if start.get('time') is not None:
                        row['turnStartedAt'] = start['time']
                if row.get('role') == 'assistant':
                    row.setdefault('phase', 'commentary')
            result.append(row)
    return result


def _projected_recent_turn(timeline, sequence, turn_id):
    # Paging may already have projected this exact sequence in full. Reuse
    # a dense tail only when the page starts at the same original input.
    if (timeline.sequence != sequence or not timeline.conversation or timeline.limit is not None
            or timeline.meta.get('syncWindow')):
        return False
    head = large_recent_start(timeline, adaptive=True)
    if head is None:
        return False
    row = timeline.conversation_rows[head]
    return (row['turnId'] == turn_id
            and len(timeline.rows) - timeline.positions[row['key']] >= RECENT_SCAN_ROWS)


def projection_for_read(timeline, view, mode, options):
    if mode == 'body' and options.get('fileIndex') is None:
        step = timeline.step_window(view, options['key'])
        if step is not None:
            # Rebuild the native key and version as usual without replacing
            # the conversation's recent window or its watch cursor.
            return Timeline(timeline.image_cache, track_changes=False), step
    return timeline, view_for_read(timeline, view, mode, options)


def view_for_read(timeline, view, mode, options):
    """Keep a backfilled history page out of the next live projection."""
    if mode in ('process', 'body'):
        # Detail reads can reuse the exact verified window, but a key outside
        # that window must still be looked up in the full source.
        if not (timeline.meta.get('syncWindow') and timeline.sequence == view['sequence']
                and not needs_older(timeline, mode, options)):
            return view
    elif mode not in ('recent', 'watch') or not options.get('adaptive') or options.get('turnLimit'):
        return view
    turns = view['turns']
    remaining = RECENT_SCAN_ROWS
    start = None
    for i in range(len(turns) - 1, -1, -1):
        turn = turns[i]
        messages = turn['messages']
        if start is not None and len(messages) > remaining:
            if _projected_recent_turn(timeline, view['sequence'], turns[start]['id']):
                return view
            return {**view, 'turns': turns[start:], 'syncWindow': True, 'historyComplete': False}
        remaining -= len(messages)
        if turn.get('itemsComplete') is False:
            break
        user = next((m for m in messages if m['role'] == 'user'), None)
        if (user and user.get('_firstUser', True) and user.get('kind') != 'steeringUserMessage'
                and user.get('interaction') not in ('response', 'steer', 'supplement')
                and user.get('requestId') not in (view.get('goalActivationIds') or ())):
            start = i
    return view


def large_recent_start(timeline, *, adaptive=False, stop=None):
    """Prefer a stable tail to scanning more history to fill the recent quota."""
    # Text length is a lower bound on UTF-8 bytes for sources without offsets.
    dense = adaptive and (len(timeline.rows) >= RECENT_SCAN_ROWS or timeline.meta.get('syncWindow'))
    if (not dense and not timeline.meta.get('syncPageUnavailable')
            and max(timeline.source_chars, timeline.meta.get('syncScanBytes', 0)) < RECENT_SCAN_BYTES):
        return None
    if not (timeline.window_more or timeline.meta.get('historyComplete') is False or dense):
        return None
    source = timeline.conversation_rows
    if not source or stop == 0:
        return None
    start = None
    # Desktop projections rebase orders at the tail. Count the original
    # steps in this interval, using the same coordinates as its input rows.
    end = source[stop]['order'] if stop is not None else timeline.rows[-1]['order'] + 1
    for i in range((len(source) if stop is None else stop) - 1, -1, -1):
        row = source[i]
        # A partial first turn can gain an earlier prompt, a different turn ID
        # or a different process key on the next read. Never publish that gap.
        if timeline.meta.get('syncPartialHead') and row['turnId'] == source[0]['turnId']:
            continue
        if (row['key'] in timeline.initial_users and row.get('kind') != 'steeringUserMessage'
                and row.get('interaction') not in ('response', 'steer', 'supplement')):
            if adaptive and end - row['order'] > RECENT_SCAN_ROWS:
                return i if start is None else start
            start = i
    # Only shorten an older page if the interval before its cursor is dense.
    return start if stop is None else None


def select_page(timeline, mode, limit=20, before=None, start=None, end=None, turnLimit=None, adaptive=False):
    """Return a contiguous projection, including the initial input of a cut turn."""
    source = timeline.conversation_rows
    positions = timeline.conversation_positions
    if mode == 'range':
        first, last = positions.get(start), positions.get(end)
        if first is None or last is None or first > last:
            return [], None, False, False
        # Both anchors were observed in the same projection. A cap means the
        # response is partial, so it cannot prove deletions in the caller's range.
        selected = source[first:last + 1]
        anchors = [i for i, row in enumerate(selected) if primary(row)]
        complete = len(anchors) <= limit
        return selected if complete else selected[:anchors[limit]], None, False, complete

    stop = positions.get(before) if before else len(source)
    if stop is None:
        return [], None, False, False
    default_count = 20 if mode == 'recent' else limit
    anchors = [i for i in range(stop) if primary(source[i])]
    first = anchors[-default_count] if len(anchors) >= default_count else 0
    if mode == 'recent' and turnLimit is not None:
        recent_turns = set(list(dict.fromkeys(row['turnId'] for row in source[:stop]))[-turnLimit:])
        first = next((i for i, row in enumerate(source[:stop]) if row['turnId'] in recent_turns), 0)
    elif mode == 'recent':
        first = max(first, large_recent_start(timeline, adaptive=adaptive) or 0)
    elif adaptive:
        first = max(first, large_recent_start(timeline, adaptive=True, stop=stop) or 0)
    if first and (not before or adaptive):
        first_turn = source[first]['turnId']
        initial = next((i for i, row in enumerate(source[:first])
                        if row['turnId'] == first_turn and row['key'] in timeline.initial_users), None)
        if timeline.meta.get('syncPartialHead') and source[0]['turnId'] == first_turn:
            initial = None
        # Keep the requested quota plus the earlier input. The gap is
        # still pageable at the first counted row.
        extra = source[initial] if initial is not None else None
    else:
        extra = None
    selected = source[first:stop]
    if extra is not None:
        summaries = [row for row in source[initial + 1:first]
                     if row['turnId'] == first_turn and row.get('kind') == 'processPage']
        selected = [extra, *summaries, *selected]
        if adaptive and first - initial == 1 + len(summaries):
            first = initial
    has_more = first > 0 or timeline.window_more or timeline.meta.get('historyComplete') is False or bool(timeline.meta.get('savedHistoryMore'))
    return selected, source[first]['key'] if first < stop and has_more else None, has_more, True


def _bounded_rows(rows):
    # Use stable per-row preview limits even when only a subset of the page
    # needs its body. Long bodies still use the ordinary chunk endpoint.
    result = []
    for row in rows:
        text = row.get('text', '')
        preview = text.encode()[:6000].decode(errors='ignore')
        if preview != text:
            row = {**row, 'text': preview, 'truncated': True}
        result.append(row)
    return result


def _conditional(index, rows, version, known=None, ifVersion=None):
    unchanged = [item['key'] for item in index
                 if ifVersion == version or (known or {}).get(item['key']) == item['version']]
    keys = set(unchanged)
    reused_bytes = sum(len(row.get('text', '').encode('utf-8')) for row in rows if row['key'] in keys)
    return {'version': version, 'notModified': ifVersion == version, 'index': index,
            'unchanged': unchanged, 'rows': [row for row in rows if row['key'] not in keys],
            **({'reusedBytes': reused_bytes} if reused_bytes else {})}


def _text_hash(text, count):
    """Hash the visible Unicode prefix, never a stored leaf's JSON preview."""
    if isinstance(text, StoredString):
        if count == text.chars:
            return text.digest[:24]
        state = hashlib.sha256()
        for start in range(0, count, 256 * 1024):
            state.update(text.slice(start, min(start + 256 * 1024, count)).encode())
        return state.hexdigest()[:24]
    return hashlib.sha256(text[:count].encode()).hexdigest()[:24]


def _reply_prefixes(timeline, page, known, prefix):
    # Hints only suppress bytes on rows already selected by an authorized read.
    # Never reuse interaction metadata, attachment grants or lazy tool sources.
    for row in page['rows']:
        key = row['key']
        if (row.get('role') not in ('user', 'assistant') or key in timeline.detail_sources
                or not (row.get('truncated') or row.get('turnStatus') in _RUNNING or key in (prefix or {}))):
            continue
        text = timeline.details.get(key)
        if not isinstance(text, str):
            continue
        size = text_length(text)
        tag = timeline.text_hashes.get(key) or _text_hash(text, size)
        row['bodyChars'], row['bodyHash'] = size, tag
        hint = (prefix or {}).get(key)
        if not hint:
            continue
        count, head, prior_size, prior_hash, tail = hint
        preview = row.get('text', '')
        if len(preview) < count or _text_hash(preview, count) != head:
            continue
        row['textOffset'] = count
        row['text'] = preview[count:]
        page['reusedBytes'] = page.get('reusedBytes', 0) + len(preview[:count].encode())
        if prior_size <= size and (tag if prior_size == size else _text_hash(text, prior_size)) == prior_hash:
            row['bodyBase'] = known[key]
            # Only ship a small suffix if the reader still holds the last
            # block. Never include bytes already carried in this preview.
            if (tail and row.get('truncated') and not row.get('attachments') and
                    prior_size >= len(preview) and 0 < size - prior_size <= 4096):
                row['bodyTail'] = text.slice(prior_size, size) if isinstance(text, StoredString) else text[prior_size:]
    return page


def pack_recent(result, frame, known, *, confirm_index=False):
    """A running reply often changes just one version in an otherwise identical page.

    Only elide the exact index and turn metadata the reader still holds. Files,
    approval requests, account identity and notification receipts stay current.
    """
    index = result.get('index')
    if not index or result.get('bodySync') != 1 or (result.get('indexOnly') and not confirm_index):
        return result
    turns = result.get('turns', [])
    token = digest([index, turns])
    if not result.get('indexOnly') and frame and known and all(item['key'] in known for item in index):
        prior = [dict(item, version=known[item['key']]) for item in index]
        if digest([prior, turns]) == frame:
            delta = {k: v for k, v in result.items() if k not in ('index', 'turns', 'unchanged')}
            return {**delta, 'frame': token, 'baseFrame': frame}
    return {**result, 'frame': token}


def pack_body(result, options):
    """Resolve links and permissions against the full window before stripping text."""
    if (not options.get('reuse') or result.get('version') != options.get('version')
            or result.get('offset') != options.get('offset', 0) or not result.get('text')):
        return result
    text, pieces, kept, saved = result['text'], [], [], 0
    for start in range(0, len(text), DETAIL_CHARS):
        part = text[start:start + DETAIL_CHARS]
        count, tag = options['reuse'].get(start // DETAIL_CHARS, (0, None))
        if count > len(part) or (count and _text_hash(part, count) != tag):
            count = 0
        kept.append(count)
        saved += len(part[:count].encode())
        pieces.append(part[count:])
    return {**result, 'text': ''.join(pieces), 'kept': kept, 'reusedBytes': saved} if saved else result


def page(timeline, mode, *, known=None, ifVersion=None, omitTurn=(), indexOnly=False, heldText=(), prefix=None, **options):
    if mode == 'range':
        options.setdefault('limit', 100)
    selected, before, has_more, complete = select_page(timeline, mode, **options)
    selected = _bounded_rows(selected)
    # Charge the contiguous page before dropping cached bodies, so cache
    # residency never changes the history boundary.
    costs = [len(encoded(row)) for row in selected]
    size = sum(costs)
    while len(selected) > 1 and size > PAGE_BYTES:
        if mode == 'range':
            selected.pop()
            size -= costs.pop()
            complete = False
        else:
            # A large turn can also be split by the byte cap. Keep its
            # question beside the tail, but point at the contiguous suffix
            # so the next page can still recover the omitted rows.
            keep_input = (options.get('adaptive') and len(selected) > 2
                          and selected[0]['key'] in timeline.initial_users
                          and selected[0]['turnId'] == selected[2]['turnId'])
            cut = 1 if keep_input else 0
            selected.pop(cut)
            size -= costs.pop(cut)
            before, has_more = selected[cut]['key'], True
    rows = [dict(row, id=row['key'], **cursors(row)) for row in selected if row['turnId'] not in omitTurn]
    for row in rows:
        if row.get('role') == 'user':
            row['originalQuestion'] = row['key'] in timeline.initial_users
    index_fields = ('key', 'version', 'role', 'kind', 'turnId', 'turnStatus', 'turnStartedAt', 'turnCompletedAt',
                    'turnCompletionKnown', 'timestamp', 'originalQuestion', 'phase', 'interaction', 'editable', 'forkable',
                    'editMessageId', 'forkMessageId', 'revertMessageId', 'revertStepIndex', 'order',
                    'detailCursor', 'processCursor', 'model', 'effort', 'activityType', 'commandActions', 'sleep')
    index = [{**{key: row[key] for key in index_fields if key in row},
              **({'model': row.get('model'), 'effort': row.get('effort')} if assistant_output(row) else {})}
             for row in rows]
    turns = {}
    for row in rows:
        turn = turns.setdefault(row['turnId'], {'id': row['turnId'], 'status': row.get('turnStatus'), 'processes': []})
        for key, field in (('turnStartedAt', 'startedAt'), ('turnCompletedAt', 'completedAt')):
            if key in row:
                turn[field] = row[key]
        if row.get('originalQuestion') and row.get('timestamp') is not None:
            turn['questionTime'] = row['timestamp']
        if row.get('role') == 'error' and row.get('text'):
            turn['error'] = row['text'][:500]
        if row.get('processCursor'):
            turn['processes'].append({key: row[key] for key in ('key', 'version', 'processCursor', 'order', 'title', 'sleep') if key in row})
    coverage = {'start': selected[0]['key'] if selected else None, 'end': selected[-1]['key'] if selected else None,
                'complete': complete and mode == 'range'}
    # An ordinary recent or older page cannot prove absence. For an exact
    # matched range the caller's known keys are the previously observed members.
    # A collapsed conversation projection omits process children that remain
    # present in the flat source. Absence must be checked against both views.
    candidates = set(known or ()) if coverage['complete'] else set()
    # Orders are relative to the loaded source, so prepending older records
    # may shift them even though the contents of this interval stay identical.
    if mode == 'range' and not selected and timeline.meta.get('syncSourceComplete'):
        candidates = {*list(known or ()), options['start'], options['end']}
    deleted = sorted(k for k in candidates if k not in timeline.conversation_positions and k not in timeline.positions)
    version = digest([[{k: v for k, v in item.items() if k != 'order'} for item in index],
                      list(turns), before, has_more, coverage])
    result = _conditional(index, [] if indexOnly else rows, version, known, ifVersion)
    _reply_prefixes(timeline, result, known, prefix)
    if heldText:
        # The client can reuse a text body proved identical to this authorized
        # row. All metadata and attachment references still come from here.
        for position, row in enumerate(result['rows']):
            text = row.get('text')
            if text and 'textOffset' not in row:
                fingerprint = hashlib.sha256(text.encode()).hexdigest()[:24]
                if fingerprint in heldText:
                    result['rows'][position] = {**{k: v for k, v in row.items() if k != 'text'}, 'textRef': fingerprint}
    meta = {k: v for k, v in timeline.meta.items() if not k.startswith('sync')}
    return {**result,
            **({'indexOnly': True} if indexOnly else {}), 'turns': list(turns.values()),
            'before': before, 'hasMore': has_more, 'range': coverage, 'deleted': deleted,
            'reset': not complete and not index, 'meta': meta}


def needs_file_references(mode, result):
    """Only message text can introduce links. A patch is literal source code."""
    return mode != 'watch' and not (mode == 'body' and ('fileIndex' in result or result.get('notModified')))


def reference_rows(timeline, result):
    """File metadata follows the authorized page, including reused text rows."""
    rows = [timeline.rows[timeline.positions[item['key']]] for item in result['index']
            if item['key'] in timeline.positions]
    if 'processTip' in result:
        rows.extend(timeline.rows[timeline.positions[item['key']]] for item in result['processTip']['page']['index'])
    # Resolve links that span the join without scanning the entire reply.
    for row in result.get('rows', ()):
        if row.get('bodyTail'):
            text = timeline.details[row['key']]
            end = text_length(text)
            start = max(0, end - len(row['bodyTail']) - DETAIL_CHARS)
            rows.append({'key': row['key'], 'role': row['role'],
                         'text': text.slice(start, end) if isinstance(text, StoredString) else text[start:end]})
    return rows


def process(timeline, *, key, before=None, after=None, limit=20, known=None, ifVersion=None, indexOnly=False,
            from_start=False, prefix=None):
    group = timeline.process_groups.get(key)
    if not group:
        raise SyncCursorChanged('过程记录已变化，正在更新')
    if any(cursor and cursor != 'latest' and cursor not in {row['key'] for row in group}
           for cursor in (before, after)):
        raise SyncCursorChanged('过程记录已变化，正在更新')
    latest = not before and (after == 'latest' or not from_start and not after and group[-1].get('turnStatus') in _RUNNING)
    if latest:
        after = 'latest'
    result = timeline.process(timeline.cursor(key), before=before, after=after, limit=limit, sync=True)
    rows = [dict(row, id=row['key'], detailCursor=row['key']) for row in result['rows']]
    index = [{k: v for k, v in row.items() if k not in ('text', 'attachments')} for row in rows]
    if latest and known and result['previous']:
        # Join only the contiguous prefix immediately preceding this latest page.
        # Check the current projection before allowing any cached body to paint.
        # A latest page always ends at the group tail, even at the byte limit.
        first = len(group) - len(rows)
        held = []
        remaining_bytes = PAGE_BYTES - sum(len(encoded(row)) for row in rows)
        while first and known.get(group[first - 1]['key']) == group[first - 1]['version']:
            row = group[first - 1]
            item = {field: row[field] for field in
                    ('key', 'version', 'role', 'kind', 'title', 'toolName', 'activityType', 'commandActions', 'sleep', 'status', 'turnId', 'turnStatus',
                     'phase', 'timestamp', 'interaction', 'originalQuestion', 'turnStartedAt', 'turnCompletedAt', 'turnCompletionKnown', 'model', 'effort', 'agentEvent') if field in row}
            item.update({field: row[field] for field in ('activityInputLength', 'activityOutputOffset') if field in row})
            if assistant_output(row):
                item.update(model=row.get('model'), effort=row.get('effort'))
            item.update(order=row['order'] - group[0]['order'], detailCursor=row['key'])
            remaining_bytes -= len(encoded(item))
            if remaining_bytes < 0:
                break
            held.append(item)
            first -= 1
        if held:
            index = [*reversed(held), *index]
            result['previous'] = group[first]['key'] if first else None
    version = digest([index, result['previous'], result['next']])
    deleted = sorted(set(known or ()) - timeline.positions.keys()) if timeline.meta.get('syncSourceComplete') else []
    page = _conditional(index, [] if indexOnly else rows, version, known, ifVersion)
    return {**_reply_prefixes(timeline, page, known, prefix),
            **({'indexOnly': True} if indexOnly else {}), 'previous': result['previous'], 'next': result['next'], 'hasEarlier': bool(result['previous']),
            'hasMore': bool(result['next']), 'deleted': deleted, 'files': []}


def _process_tip(timeline, result, tip):
    """Combine only new comments on the authorized, current process page."""
    key, base = tip[:2]
    index = result.get('index')
    if (not index or index[-1]['key'] != key or index[-1].get('turnStatus') != 'inProgress'
            or index[-1]['version'] == base or timeline.meta.get('requests')
            or (timeline.meta.get('syncControl') or {}).get('requests')):
        return
    rows = timeline.process_groups.get(key)
    if not rows or len(rows) < 2:
        return
    # Legacy hints prove exactly one append. Only a negotiated order names
    # the end of a possibly longer prefix, relative to this group's start.
    previous = len(rows) - 1
    if len(tip) == 3:
        previous = tip[2] + 1
        if not 0 < previous < len(rows) or rows[previous - 1]['order'] - rows[0]['order'] != tip[2]:
            return
    first = max(0, len(rows) - 20)
    if any(row.get('attachments') or row['key'] in timeline.image_views for row in rows[first:]):
        return
    start = max(previous, first)
    added = len(rows) - start
    for position in range(start, len(rows)):
        row = rows[position]
        if (row['role'] != 'assistant' or row.get('phase') != 'commentary' or not row.get('text')
                or row.get('truncated') or len(row['text'].encode()) > PROCESS_TEXT_BYTES
                or row.get('interaction') or row.get('agentEvent')):
            return
        if len(tip) == 3 and (row['order'] - rows[0]['order'] != position
                              or row.get('turnId') != index[-1]['turnId'] or row.get('turnStatus') != 'inProgress'):
            return
        if added > 1 and (
                row.get('kind') not in (None, 'agentMessage', 'assistantMessage', 'text')
                or row['key'] in timeline.source_attachments or row['key'] in timeline.detail_sources
                or any(field in row for field in ('requestId', 'interaction', 'agentEvent', 'toolName',
                       'activityType', 'activityFiles', 'commandActions', 'sleep', 'activityInputLength',
                       'activityOutputOffset', 'fileSummary'))):
            return
    if process_version(islice(rows, previous)) != base:
        return
    # Do not let process() grow the latest page with older adjacent hints.
    # A gap is fetched later using the same previous cursor as an ordinary read.
    known = {row['key']: row['version'] for row in rows[first:previous]}
    tail = process(timeline, key=key, after='latest', known=known)
    if len(tail['rows']) != added or any(row['truncated'] or not row['text'] for row in tail['rows']):
        return
    wire = {**tail, 'bodySync': 1}
    payload, limit = (tail, 16 * 1024) if added == 1 else (wire, 32 * 1024)
    if len(encoded(payload)) > limit:
        return
    result['processTip'] = {'key': key, 'base': base, 'version': index[-1]['version'], 'page': wire}


def with_file_context(read):
    """Capture immutable edit evidence under the session lock, then resolve it outside."""
    @wraps(read)
    def resolve(self, *args, **options):
        if options.get('sync_mode') != 'body' or 'fileIndex' not in options:
            return read(self, *args, **options)
        pending = []
        result = read(self, *args, **options, _review=pending)
        if not pending:
            return result
        identifier = args[0] if args else options.get('thread_id', options.get('identifier'))
        cache, path, patch = pending[0]
        identity = (result['key'], result['version'], result['fileIndex'])
        context = cache.resolve(identity, path, patch, lambda params: self.workspace(identifier, 'review-snapshot', params))
        return _file_page(result, context, options.get('fileContext'), options.get('offset', 0))
    return resolve


def body(timeline, *, key, offset=0, version=None, ifVersion=None, fileIndex=None, fileContext=None, _review=None, blocks=1, reuse=None):
    position = timeline.positions.get(key)
    if position is None:
        raise SyncCursorChanged('这条内容已更新，正在更新聊天')
    entry = timeline.rows[position]
    if (blocks != 1 or reuse) and version != entry['version']:
        raise SyncCursorChanged('这条内容已更新，正在更新聊天')
    if fileContext is not None and (fileContext != 1 or fileIndex is None or version != entry['version']):
        raise SyncCursorChanged('文件变更已更新，请重新打开')
    if fileIndex is not None:
        detail = timeline.detail(timeline.cursor(key), offset=offset, version=version, fileIndex=fileIndex)
        records = timeline.file_contexts.get(key)
        context = records[fileIndex] if records else None
        if (_review is not None and not context and (fileContext or not detail['offset'])
                and entry['fileSummary']['basis'] == 'net' and version == entry['version']):
            _review.append((timeline.review_cache, entry['fileSummary']['files'][fileIndex]['path'],
                            timeline.file_patches[key][fileIndex]))
            return detail
        return _file_page(detail, context, fileContext, offset)
    if ifVersion == entry['version']:
        detail = timeline.detail(timeline.cursor(key), offset=offset, version=version)
        reused_bytes = len(detail['text'].encode('utf-8'))
        return {'key': key, 'version': ifVersion, 'notModified': True, 'files': [],
                **{field: detail[field] for field in ('activityType', 'commandActions', 'sleep') if field in detail},
                **({'reusedBytes': reused_bytes} if reused_bytes else {})}
    return timeline.detail(timeline.cursor(key), offset=offset, version=version,
                           blocks=blocks if version == entry['version'] else 1)


def _file_page(detail, context, file_context, offset):
    """Line offsets in the omitted rows are independent of raw patch characters."""
    if not file_context:
        if context and detail['offset'] == 0:
            detail['context'] = {field: context[field] for field in ('gaps', 'complete', 'contentKind') if field in context}
        return {**detail, 'files': []}
    lines = context['lines'] if context else ()
    if type(offset) is not int or offset < 0 or (context and offset > len(lines)):
        raise ValueError('无效同步参数')
    rows, size = [], 0
    for line in lines[offset:offset + (20 - offset % 20)]:
        if size + len(line) + 1 > DETAIL_CHARS:
            break
        rows.append(line + '\n')
        size += len(line) + 1
    end = offset + len(rows)
    return {**detail, 'fileContext': 1, 'text': ''.join(rows), 'offset': offset,
            'next': end if end < len(lines) else None, 'available': bool(rows), 'files': []}


def watch_file(path):
    try:
        info = path.stat()
    except OSError:
        return None
    return (info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns)


def wait_for_watch(read, wait_ms, source=None):
    """Recheck a compact source marker before computing another projection."""
    probe, wait, interval = source or (lambda: None, lambda old, delay: time.sleep(delay), 2)
    try:
        before = probe() if wait_ms else None
        deadline = time.monotonic() + wait_ms / 1000
        value = read()
        while value.get('notModified') and (remaining := deadline - time.monotonic()) > 0:
            wait(before, min(remaining, interval))
            after = probe()
            if after is None or after != before:
                value = read()
            before = after
        return {**value, 'waitSupported': True}
    finally:
        if hasattr(wait, 'close'):
            wait.close()


def watch(timeline, *, ifVersion=None, adaptive=False):
    control = timeline.meta.get('syncControl', {key: timeline.meta.get(key) for key in
        ('status', 'connected', 'connecting', 'contextCompacting', 'requests', 'goal', 'access', 'permissionMode', *CONTEXT_FIELDS)})
    if 'composerPrediction' in timeline.meta:
        control = {**control, 'composerPrediction': timeline.meta['composerPrediction']}
    # Prefetch may deliberately include extra turns. It must return the
    # same watch version as a normal recent read of the same head.
    first = max(0, len(timeline.rows) - 20)
    start = large_recent_start(timeline, adaptive=True) if adaptive and len(timeline.rows) > RECENT_SCAN_ROWS else None
    if start:
        first = max(first, timeline.positions[timeline.conversation_rows[start]['key']])
    version = digest([timeline.meta.get('syncSourceRevision'), control,
                      [(row['key'], row['version'], row.get('turnStatus'), row.get('status'), row.get('timestamp'), row.get('model'), row.get('effort'))
                       for row in timeline.rows[first:]]])
    return {'version': version, 'notModified': version == ifVersion}


def read(timeline, mode, **options):
    if mode == 'process':
        result = process(timeline, **options)
        _remember_cursors(timeline, result)
        return {**result, 'bodySync': 1}
    if mode == 'body':
        return body(timeline, **options)
    if mode == 'watch':
        return watch(timeline, **options)
    tip = options.pop('tip', None)
    result = page(timeline, mode, **options)
    result['bodySync'] = 1
    if mode == 'recent':
        result['sourceVersion'] = watch(timeline, adaptive=options.get('adaptive', False))['version']
        if (tip and options.get('adaptive') and not options.get('turnLimit') and not options.get('indexOnly')
                and not options.get('omitTurn') and not result.get('notModified')
                and (options.get('known') or {}).get(tip[0], tip[1]) == tip[1]):
            _process_tip(timeline, result, tip)
    _remember_cursors(timeline, result)
    if 'processTip' in result:
        _remember_cursors(timeline, result['processTip']['page'])
    return result


def _remember_cursors(timeline, page):
    # Keys include their turn in the hash. Keep just the association for
    # recently served rows, never their bodies or an assertion of deletion.
    turns = timeline.cursor_turns
    for row in page.get('index', ()):
        turns[row['key']] = row['turnId']
        turns.move_to_end(row['key'])
    while len(turns) > 512:
        turns.popitem(last=False)


def needs_older(timeline, mode, options):
    """Check whether the loaded source can serve the requested interval."""
    def missing(key):
        # The cursor changed inside a turn already loaded in full. Expanding
        # the prefix cannot recover it. Let the normal cursor check respond.
        return timeline.cursor_turns.get(key) not in timeline.intact_turns

    if mode == 'body':
        position = timeline.positions.get(options['key'])
        if position is None:
            return missing(options['key'])
        # A file summary keeps the same key when only the end of its turn is
        # loaded. Earlier edits can change both the file order and the hunks.
        row = timeline.rows[position]
        return (options.get('fileIndex') is not None and bool(timeline.meta.get('syncPartialHead'))
                and row['turnId'] == timeline.rows[0]['turnId'] and row['version'] != options.get('version'))
    if mode == 'process':
        group = timeline.process_groups.get(options['key'])
        if not group:
            return missing(options['key'])
        return bool(timeline.meta.get('syncPartialHead')) and group[0]['turnId'] == timeline.rows[0]['turnId']
    if mode == 'range':
        absent = [key for key in (options['start'], options['end']) if key not in timeline.conversation_positions]
        return bool(absent) and all(missing(key) for key in absent)
    source = timeline.conversation_rows
    before = options.get('before')
    if before and before not in timeline.conversation_positions:
        return missing(before)
    stop = timeline.conversation_positions.get(before, 0) if before else len(source)
    limit = 20 if mode == 'recent' else options.get('limit', 20)
    if mode == 'recent' and options.get('turnLimit'):
        turns = list(dict.fromkeys(row['turnId'] for row in source))
        return len(turns) < options['turnLimit'] or (
            len(turns) == options['turnLimit'] and bool(timeline.meta.get('syncPartialHead')))
    if mode == 'recent' and large_recent_start(timeline, adaptive=options.get('adaptive', False)) is not None:
        return False
    if mode == 'older' and options.get('adaptive') and large_recent_start(timeline, adaptive=True, stop=stop) is not None:
        return False
    anchors = [row for row in source[:stop] if primary(row)]
    if len(anchors) < limit:
        return True
    first_turn = anchors[-limit]['turnId']
    return bool(source and source[0]['turnId'] == first_turn and
                (timeline.meta.get('syncPartialHead') or
                 not any(row['turnId'] == first_turn and row['key'] in timeline.initial_users
                         for row in source[:stop])))
