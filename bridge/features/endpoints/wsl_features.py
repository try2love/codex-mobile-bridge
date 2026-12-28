"""WSL terminal routing and retired-notification boundary."""
import threading
import time
import uuid
from types import SimpleNamespace


class WslFeatures:
    def _init_features(self):
        from bridge.features.endpoints.wsl_terminal import WslTerminals
        self.wsl_terminals = WslTerminals()

    def restart_impact(self):
        impact = {}
        terminals = self.wsl_terminals.manager.active_ids()
        if terminals:
            impact['手机终端'] = terminals
        return impact

    def _close_features(self):
        self.wsl_terminals.close()

    def terminal(self, identifier, owner, action, params):
        with self.write_lock:
            self._require_open()
            return self.wsl_terminals.terminal(self, identifier, owner, action, params)

    def notification_session(self, identifier):
        uuid.UUID(identifier)
        return SimpleNamespace(id=identifier, condition=threading.Condition(),
            state={'id': identifier, 'turns': [], 'threadRuntimeStatus': {'type': 'notLoaded'}},
            connected=False, watched=False, loading=False, notification_probe_until=time.monotonic(),
            error='Python Gateway WSL Codex notifications are retired')

    def release_notification_session(self, session):
        session.watched = False
        return True
