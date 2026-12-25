class BridgeUnavailable(ValueError):
    """The desktop adapter is disconnected or cannot confirm an operation."""


class HistoryReadLimit(BridgeUnavailable):
    """The next whole history record cannot fit a bounded read."""


class HistoryPageTooLarge(HistoryReadLimit):
    """A paged, read-only reply exceeded the connector's transport limit."""


class TaskStateUnavailable(ValueError):
    """No task evidence; distinct from known busy tasks or ambiguous processes."""

    def __init__(self, message, *, ssh_host=None):
        super().__init__(message)
        self.ssh_host = ssh_host


class TaskAuditIncomplete(ValueError):
    """The task audit timed out; strict lifecycle callers must still reject it."""


class ResumePreflightBlocked(BridgeUnavailable):
    """A native operation was rejected before dispatch or process startup."""


class DesktopInternalError(BridgeUnavailable):
    """The desktop connector failed internally; retryable, not a bad request."""
