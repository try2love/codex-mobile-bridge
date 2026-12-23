"""Private, per-turn edit evidence. These functions never read workspace paths."""
import difflib

from bridge.features.workspace.paths import native_path


def valid_path(value):
    return isinstance(value, str) and 0 < len(value) <= 8192 and bool(value.strip()) and '\x00' not in value


def incomplete_edit(*records):
    """A failure or truncation at any level overrides a positive tool status."""
    return any(record.get('error') or record.get('isError') or record.get('is_error')
               or record.get('success') is False or record.get('truncated')
               for record in records if isinstance(record, dict))


def same_target(path, requested, cwd=None):
    """Compare native names lexically, never resolve a path in today's workspace."""
    if not valid_path(path) or not valid_path(requested):
        return False
    left, right = native_path(path), native_path(requested)
    if left is None or right is None:
        return False
    if left == right:
        return True
    if not valid_path(cwd) or left.is_absolute() == right.is_absolute():
        return False
    base = native_path(cwd)
    absolute, relative = (left, right) if left.is_absolute() else (right, left)
    return (base is not None and base.is_absolute() and not relative.anchor and '..' not in relative.parts
            and absolute == base / relative)


def diff_hunk(target, replacement, *, start_line=None, gaps=None):
    """Only the UI paginates an applied edit. Do not truncate the stored hunks."""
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
    original = old
    skip = max(0, first - 3)
    trim = max(0, tail - 3)
    old, new = old[skip:len(old) - trim], new[skip:len(new) - trim]
    offset = (start_line or 1) - 1 + skip

    def span(start, end):
        # An empty unified range points to the line *before* an insertion.
        return f'{offset + start + int(end > start)},{end - start}'

    added = removed = 0
    lines = []
    previous = 0
    for group in difflib.SequenceMatcher(None, old, new).get_grouped_opcodes(3):
        if gaps is not None:
            gaps.append(original[previous:skip + group[0][1]])
            previous = skip + group[-1][2]
        # An applied snippet establishes the contents, not its position in
        # the file. Only number whole files or explicitly located edits.
        if start_line is not None:
            lines.append(f'@@ -{span(group[0][1], group[-1][2])} +{span(group[0][3], group[-1][4])} @@')
        else:
            lines.append('@@ @@')
        for tag, a, b, c, d in group:
            if tag == 'equal':
                lines.extend(' ' + line for line in old[a:b])
            else:
                added += d - c
                removed += b - a
                lines.extend('-' + line for line in old[a:b])
                lines.extend('+' + line for line in new[c:d])
    if gaps is not None:
        gaps.append(original[previous:])
    return added, removed, '\n'.join(lines)


def context_record(gaps, complete):
    """Unchanged rows omitted from a single edit. No file path or new authority."""
    counts = [len(group) for group in gaps]
    if not complete and not any(counts):
        return None
    if len(counts) > 2048 or sum(counts) > 50000:
        return None
    lines = [line for group in gaps for line in group]
    if any('\0' in line or len(line) >= 16000 for line in lines):
        return None
    if sum(map(len, lines)) + len(lines) > 512 * 1024:
        return None
    return {'gaps': counts, 'complete': complete, 'lines': lines}


def text_change(path, before, after, start_line=None, *, whole=False):
    if not valid_path(path) or not isinstance(before, str) or not isinstance(after, str):
        return None
    gaps = []
    added, removed, diff = diff_hunk(before, after, start_line=start_line, gaps=gaps)
    if diff:
        change = {'path': path, 'added': added, 'removed': removed, 'diff': diff}
        context = context_record(gaps, whole and start_line == 1)
        if context:
            change['_context'] = context
        return change


def structured_change(path, hunks):
    """Accept whole native unified hunks only, including zero-length ranges."""
    if not valid_path(path) or not isinstance(hunks, list):
        return None
    patch = []
    added = removed = 0
    for hunk in hunks:
        if not isinstance(hunk, dict) or incomplete_edit(hunk) or not isinstance(hunk.get('lines'), list):
            return None
        spans = [hunk.get(field) for field in ('oldStart', 'oldLines', 'newStart', 'newLines')]
        if any(type(value) is not int or value < 0 for value in spans):
            return None
        old, left, new, right = spans
        patch.append(f'@@ -{old},{left} +{new},{right} @@')
        for line in hunk['lines']:
            if not isinstance(line, str) or '\n' in line or not line:
                return None
            if line.startswith('+'):
                right -= 1
                added += 1
            elif line.startswith('-'):
                left -= 1
                removed += 1
            elif line.startswith(' '):
                left -= 1
                right -= 1
            elif line != '\\ No newline at end of file':
                return None
            patch.append(line)
        if left or right:
            return None
    if added or removed:
        return {'path': path, 'added': added, 'removed': removed, 'diff': '\n'.join(patch)}


def merge_changes(changes):
    """Preserve first-seen order and all edits to a file, without quadratic joins."""
    files = {}
    for change in changes:
        if (not isinstance(change, dict) or not valid_path(change.get('path'))
                or not isinstance(change.get('diff'), str) or not change['diff']
                or any(type(change.get(k)) is not int or change[k] < 0 for k in ('added', 'removed'))):
            continue
        path = change['path']
        key = native_path(path)
        if key is None:
            continue
        row = files.setdefault(key, {'path': path, 'added': 0, 'removed': 0, 'parts': []})
        row['added'] += change['added']
        row['removed'] += change['removed']
        # Consecutive edits need not share a baseline. Never stitch their
        # surrounding lines into an invented single version of the file.
        if row['parts']:
            row.pop('_context', None)
        elif change.get('_context'):
            row['_context'] = change['_context']
        row['parts'].append(change['diff'])
    for row in files.values():
        row['diff'] = '\n'.join(row.pop('parts'))
    return list(files.values())


# A tool and its receipt can be on different native pages. Only join inside
# the same reconstructed turn. Neither the call nor the receipt grants access.
PRIVATE_FIELDS = ('_turnFileChanges', '_turnFileChangesBasis', '_editCall', '_editResult')


def recorded_changes(messages):
    pending = {}
    changes = []
    for message in messages:
        if (message.get('role') == 'user' and message.get('interaction') not in ('response', 'steer', 'supplement')
                and message.get('kind') != 'steeringUserMessage'):
            pending.clear()
        call = message.get('_editCall')
        if call:
            identity = call['id']
            pending[identity] = None if identity in pending else call
        result = message.get('_editResult')
        if result:
            # Keep consumed IDs in this turn so overlapping pages and repeated
            # events cannot count the same edit twice.
            call = pending.get(result['id'])
            pending[result['id']] = None
            if not call or not result.get('success'):
                continue
            if result.get('source') and result['source'] != call.get('source'):
                continue
            if result.get('path') and call.get('path') and not same_target(result['path'], call['path'], call.get('cwd')):
                continue
            if result.get('changes') is not None:
                changes.extend(change for change in result['changes'] if change and
                               (not call.get('path') or same_target(change['path'], call['path'], call.get('cwd'))))
            elif result.get('created') and call.get('create') is not None:
                changes.append(text_change(result.get('path') or call.get('path'), '', call['create'], 1, whole=True))
            else:
                changes.extend(call.get('changes', ()))
        changes.extend(message.get('_turnFileChanges') or ())
    return merge_changes(changes)
