"""Idle time starts after both the last reader and the last active task."""

SESSION_IDLE_SECONDS = 300
PROXY_IDLE_SECONDS = 600


class IdleLease:
    def __init__(self):
        self.busy = False
        self.last_settled = 0

    def observe(self, now, busy):
        if self.busy and not busy:
            self.last_settled = now
        self.busy = busy

    def expired(self, now, touched):
        return not self.busy and now - max(touched, self.last_settled) >= SESSION_IDLE_SECONDS
