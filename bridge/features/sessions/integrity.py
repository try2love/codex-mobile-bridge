"""Reconcile late owner snapshots without substituting a saved control state."""
from typing import NamedTuple, Optional

from .model import is_reply, items_array, normalize_state, ordered_turns
from .store import HISTORY_TURN_LIMIT


class TailCheck:
    """Per live connection. All changes are under the session condition."""

    def __init__(self, binding=None):
        self.binding = binding
        self.revision = None
        self.hints = ()
        self.edge = None
        self.partial = False
        self.pending = False
        self.waiting = False
        self.checked = None
        self.retry_after = 0
        self.replies = {}
        self.unverified = 0

    def checked_state(self, state):
        self.checked = disagreements(state, self.hints, self.replies, partial=self.partial)
        previous = self.unverified
        # Missing length alone is a reason to check, not a visible failure.
        self.unverified = len(self.checked.gaps) + len(self.checked.short) if self.checked else 0
        return previous != self.unverified

    def observe(self, status):
        revision = status['revision']
        if self.revision == revision:
            return False
        old = self.revision
        self.revision = revision
        self.hints = status.get('recentTurns', ())
        self.partial = status.get('recentPartial', False)
        self.checked = None
        self.waiting = self.pending
        # A replaced, truncated or rewritten source cannot attest an old
        # display body. Retain an overlay only across an actual append.
        append = (isinstance(old, list) and isinstance(revision, list)
                  and len(old) == len(revision) == 5 and old[:2] == revision[:2]
                  and type(old[2]) is int and type(revision[2]) is int and old[2] < revision[2])
        verified = append and self.edge and self.edge == status.get('previousEdge')
        self.edge = status.get('edge')
        if self.replies and (not verified or any(h.get('status') == 'rollback' for h in self.hints)):
            self.replies = {}
            return True
        return False

    def retain(self, state):
        if self.replies:
            if state.get('requests') or (state.get('threadRuntimeStatus') or {}).get('activeFlags'):
                self.checked = None
                self.replies = {}
                return
            ids = {t.get('turnId') for t in ordered_turns(state)
                   if t.get('status') in ('completed', 'inProgress')}
            self.replies = {tid: pair for tid, pair in self.replies.items() if tid in ids}


def observed_turns(state):
    return ordered_turns(state)[-HISTORY_TURN_LIMIT:]


def recovery_depth(turns, hints, wanted):
    """Stop at the earliest matching turn even if the observed windows differ."""
    depth = 2
    for rows, key in ((turns, 'turnId'), (hints, 'id')):
        for offset, row in enumerate(reversed(rows), 1):
            if row.get(key) in wanted:
                depth = max(depth, offset)
    return depth


class Disagreement(NamedTuple):
    last: Optional[str]
    status: str
    turns: tuple
    gaps: tuple
    short: tuple


def disagreements(state, recent, recovered=(), *, partial=False):
    """Return a native refresh reason and the observed turns worth checking.

    Saved progress can prompt a read. It never determines whether a session is
    busy, which requests are actionable, or whether a turn is still present.
    """
    status = state.get('threadRuntimeStatus') or {}
    active = status.get('type') == 'active'
    turns = observed_turns(state)
    current = {t.get('turnId'): t for t in turns}
    last = turns[-1].get('turnId') if turns else None
    hints = {h['id']: h for h in recent if h.get('id')}
    uncertain, gaps, short = [], [], []
    mismatch = False
    if recent:
        tip = recent[-1]
        # A saved tail can be behind the current live turn. Only ask about
        # a completely unseen ID once, never append a turn from that hint.
        mismatch = tip.get('status') in ('rollback', 'unknown') or (
            tip.get('id') not in current and (not active or last in hints))
        # An unseen ID bracketed by two live anchors warrants a native
        # recheck. It never grants permission to add a discarded turn.
        anchors = [i for i, tid in enumerate(hints) if tid in current]
        if len(anchors) > 1 and not any(h.get('status') == 'rollback' for h in recent):
            gaps = [tid for tid in list(hints)[anchors[0]:anchors[-1]] if tid not in current]
    for turn in turns:
        tid = turn.get('turnId')
        if not tid or tid == 'history':
            continue
        hint = hints.get(tid, {})
        if turn.get('status') == 'inProgress':
            if tid != last or not active or hint.get('status') in ('completed', 'interrupted'):
                uncertain.append(tid)
                mismatch = True
        elif turn.get('status') == 'completed':
            if tid == last and active and hint.get('status') == 'completed':
                mismatch = True
            if tid in recovered or turn.get('_itemsComplete') is True:
                continue
            items = items_array(turn.get('items'))
            reply = next((i for i in reversed(items) if is_reply(i)), None)
            text = reply['text'] if reply else ''
            if partial and not hint and (tid != last or reply):
                uncertain.append(tid)
            elif hint.get('replyChars', 0) > getattr(text, 'chars', len(text)):
                uncertain.append(tid)
                short.append((tid, getattr(text, 'chars', len(text))))
            elif (not reply and 'replyChars' not in hint and (hint.get('status') == 'completed'
                  or not items or all(i.get('type') == 'userMessage' for i in items))):
                uncertain.append(tid)
    if mismatch or uncertain or gaps:
        return Disagreement(last, status['type'], tuple(uncertain), tuple(gaps), tuple(short))
    return None


def saved_replies(saved, expected, wanted):
    """Only exact native turns from the same provider and workspace may contribute text."""
    if not saved or (saved.get('id'), saved.get('modelProvider'), saved.get('cwd')) != expected:
        return {}
    rows = [t for t in ordered_turns(saved) if t.get('turnId') in wanted and not t.get('_unverifiedOrigin')]
    if not rows or len({t['turnId'] for t in rows}) != len(rows):
        return {}
    view = normalize_state({'id': saved['id'], 'turns': rows}, False, process_bodies=False)
    result = {}
    for turn in view['turns']:
        if turn['status'] != 'completed':
            continue
        messages = turn['messages']
        answers = [m for m in messages if m.get('role') == 'assistant' and m.get('text')
                   and m.get('kind') in ('agentMessage', 'assistantMessage')
                   and m.get('phase') in (None, 'final_answer') and not m.get('questions')]
        inputs = [m for m in messages if m['role'] == 'user']
        if len(answers) == 1 and len(inputs) == 1:
            # Never copy upload references, native actions, links or metadata
            # from a saved item into a live owner's state.
            fields = ('id', 'role', 'kind', 'text', 'phase', 'timestamp', 'status', '_syntheticId')
            result[turn['id']] = tuple({k: m[k] for k in fields if k in m} for m in (inputs[0], answers[0]))
    return result


def apply_replies(turns, replies, raw):
    """Overlay presentation text only; never edit the patch base or re-add removed turns."""
    used = set()
    if not replies:
        return used
    present = {t['turnId']: t for t in ordered_turns(raw) if t.get('turnId') in replies}
    for turn in turns:
        tid = turn['id']
        if tid not in present or turn['status'] != 'completed' or present[tid].get('_itemsComplete') is True:
            continue
        prompt, answer = replies[tid]
        messages = turn['messages']
        inputs = [m for m in messages if m['role'] == 'user']
        if inputs:
            if len(inputs) != 1 or not inputs[0].get('text') or inputs[0]['text'] != prompt.get('text'):
                continue
            if (not prompt.get('_syntheticId') and not inputs[0].get('_syntheticId')
                    and inputs[0].get('id') != prompt.get('id')):
                continue
        elif items_array(present[tid].get('items')):
            continue
        existing = next((m for m in reversed(messages) if m['role'] == 'assistant'
                         and m.get('phase') in (None, 'final_answer')), None)
        if existing:
            if (existing.get('id') and existing['id'] == answer.get('id') and not answer.get('_syntheticId')
                    and answer['text'] != existing.get('text')
                    and answer['text'].startswith(existing.get('text') or '')):
                existing['text'] = answer['text']
                existing['forkable'] = False
                used.add(tid)
        elif not any(m.get('id') == answer.get('id') for m in messages):
            if not inputs:
                # Do not grant edit authority from an old persisted input.
                turn['actionable'] = False
                messages.append(dict(prompt))
            messages.append(dict(answer, forkable=False))
            used.add(tid)
    return used


def applicable_replies(state, replies):
    rows = [t for t in observed_turns(state) if t.get('turnId') in replies]
    if not rows:
        return {}
    preview = normalize_state({'id': state['id'], 'turns': rows}, False, process_bodies=False)['turns']
    used = apply_replies(preview, replies, state)
    return {k: replies[k] for k in used}
