"""Recover omitted lines only from a snapshot belonging to this exact edit."""
import hashlib
import re
from collections import OrderedDict
from threading import Lock

from .file_changes import context_record
from .store import git_diff_path


_HUNK = re.compile(r'@@ -(\d{1,9})(?:,(\d{1,9}))? \+(\d{1,9})(?:,(\d{1,9}))? @@.*')
_INDEX = re.compile(r'index ([a-f0-9]{40})\.\.([a-f0-9]{40})(?: [0-7]{6})?')
_LIMIT = 512 * 1024


def _matches(text, oid):
    data = text.encode('utf-8')
    return hashlib.sha1(b'blob %d\0' % len(data) + data).hexdigest() == oid


def snapshot_context(diff, text, *, after=False, other_oid=None):
    """Walk both coordinate systems. An unverified gap is never filled."""
    if not isinstance(text, str) or len(text) > _LIMIT or len(diff) > 2 * _LIMIT or '\0' in text:
        return None
    source = text.split('\n')
    source = [line + '\n' for line in source[:-1]] + ([source[-1]] if source[-1] else [])
    rows = diff.removesuffix('\n').split('\n')
    gaps, other = [], []
    at = pos = 0
    while at < len(rows):
        match = _HUNK.fullmatch(rows[at])
        if not match:
            return None
        at += 1
        counts = [int(match[i] or 1) for i in (2, 4)]
        start = [int(match[i]) - int(count > 0) for i, count in zip((1, 3), counts)]
        gap = start[after] - pos
        if gap < 0 or gap != start[not after] - len(other) or pos + gap > len(source):
            return None
        gaps.append(source[pos:pos + gap])
        other.extend(gaps[-1])
        pos += gap
        while at < len(rows) and not rows[at].startswith('@@ '):
            line = rows[at]
            if not line or line[0] not in ' +-':
                return None
            at += 1
            block = line[1:]
            if at < len(rows) and rows[at] == '\\ No newline at end of file':
                at += 1
            else:
                block += '\n'
            present = (line[0] != '+', line[0] != '-')
            if present[after]:
                if pos >= len(source) or (source[pos] != block if other_oid else
                                          source[pos].rstrip('\r\n') != block.rstrip('\r\n')):
                    return None
                pos += 1
            if present[not after]:
                other.append(block)
            counts[0] -= present[0]
            counts[1] -= present[1]
        if any(counts):
            return None
    gaps.append(source[pos:])
    other.extend(gaps[-1])
    if other_oid and not _matches(''.join(other), other_oid):
        return None
    return context_record([[row.removesuffix('\n').removesuffix('\r') for row in group] for group in gaps], True)


def _from_net(path, patch, load):
    # The native turn tracker supplies full Git blob ids. Abbreviations,
    # ambiguous paths, renames and independent tool snippets cannot prove this.
    if (not isinstance(patch, str) or len(patch) > 2 * _LIMIT or not path or ':' in path or '\\' in path
            or any(p in ('', '.', '..') or p.casefold() == '.git' for p in path.split('/'))):
        return None
    header, marker, body = patch.partition('\n@@ ')
    if not marker:
        return None
    lines = header.split('\n')
    if len(lines) != 4 or not lines[2].startswith('--- ') or not lines[3].startswith('+++ '):
        return None
    left, right = (line[4:].removesuffix('\t') for line in lines[2:])
    if (lines[0] != f'diff --git {left} {right}' or git_diff_path(left) != 'a/' + path
            or git_diff_path(right) != 'b/' + path or not path.isprintable()):
        return None
    ids = _INDEX.fullmatch(lines[1])
    if not ids or ids[1] == ids[2]:
        return None
    try:
        text = load({'path': path, 'before': ids[1], 'after': ids[2]})
    except (ValueError, RuntimeError, OSError):
        return None
    if not isinstance(text, str) or len(text) > _LIMIT:
        return None
    after = _matches(text, ids[2])
    if not after and not _matches(text, ids[1]):
        return None
    return snapshot_context('@@ ' + body, text, after=after, other_oid=ids[1 if after else 2])


class ReviewCache:
    """Small per-session cache so expanding the next lines never repeats SSH."""
    def __init__(self):
        self.entries = OrderedDict()
        self.lock = Lock()

    def resolve(self, identity, path, patch, load):
        with self.lock:
            if identity in self.entries:
                self.entries.move_to_end(identity)
                return self.entries[identity]
        result = _from_net(path, patch, load)
        if result:
            with self.lock:
                self.entries[identity] = result
                if len(self.entries) > 2:
                    self.entries.popitem(last=False)
        return result
