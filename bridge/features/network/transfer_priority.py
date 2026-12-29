"""Briefly yield file data to foreground work on the same authenticated login."""

import threading
import time
from dataclasses import dataclass, field


@dataclass
class _Turn:
    until: float
    pending: int = 0
    done: threading.Event = field(default_factory=threading.Event)


class TransferPriority:
    def __init__(self):
        self.lock = threading.Lock()
        self.active = {}

    def begin(self, owner):
        with self.lock:
            turn = self.active.get(owner)
            if turn is None:
                turn = self.active[owner] = _Turn(time.monotonic() + .2)
            turn.pending += 1

        def release():
            with self.lock:
                turn.pending -= 1
                if not turn.pending:
                    self.active.pop(owner)
                    turn.done.set()

        return release

    def before_block(self, owner):
        with self.lock:
            turn = self.active.get(owner)
        # Never hold a gateway lock while waiting. All overlapping operations
        # share one deadline, including when an Agent takes minutes to answer.
        remaining = turn.until - time.monotonic() if turn else 0
        if remaining <= 0:
            return False
        turn.done.wait(remaining)
        return True
