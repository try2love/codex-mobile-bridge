use super::{Console, StdRwLock};
use bridge_zcode::{MonitoredRelay, RelayOwnerGuard, RelayTermination};
use serde_json::{Value, json};
use tauri::Emitter;
use tokio::sync::{Mutex, MutexGuard};

pub(super) struct Connection {
    pub(super) reader: MonitoredRelay,
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    login: bridge_storage::ZcodeLoginWriteGuard,
}

impl Connection {
    fn bound(&self, console: &Console) -> bool {
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        if self
            .login
            .verify_current(&bridge_storage::zcode_login_path(console.directory.root()))
            .is_err()
        {
            return false;
        }
        let owner = self.reader.owner();
        !self.reader.is_closed()
            && console
                .zcode_official_read_link(Value::Null)
                .is_ok_and(|link| link["sid"] == owner.sid() && link["mid"] == owner.mid())
    }
}

async fn invalidate(
    slot: &mut Option<Connection>,
    guard: &Mutex<RelayOwnerGuard>,
    app: &StdRwLock<Option<tauri::AppHandle>>,
    reason: RelayTermination,
) {
    let Some(connection) = slot.take() else {
        return;
    };
    let generation = connection.reader.relay_generation();
    guard
        .lock()
        .await
        .terminate(connection.reader.owner().epoch(), reason);
    drop(connection);
    if let Ok(slot) = app.read()
        && let Some(app) = slot.as_ref()
    {
        let _ = app.emit_to(
            "main",
            "bridge:events",
            json!({"zcodeDisconnected": generation}),
        );
    }
}

impl Console {
    pub(super) async fn current_zcode_relay(&self) -> MutexGuard<'_, Option<Connection>> {
        let mut slot = self.zcode_relay.lock().await;
        self.check_zcode_binding(&mut slot).await;
        slot
    }

    pub(super) async fn check_zcode_binding(&self, slot: &mut Option<Connection>) {
        let Some(connection) = slot.as_ref() else {
            return;
        };
        if !connection.bound(self)
            || !self
                .zcode_owner_guard
                .lock()
                .await
                .is_current(connection.reader.owner())
        {
            invalidate(
                slot,
                &self.zcode_owner_guard,
                &self.live_event_app,
                RelayTermination::Disconnected,
            )
            .await;
        }
    }

    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    pub(super) async fn monitor_zcode_relay(
        &self,
        relay: bridge_zcode::VerifiedAgentRelay,
        login: bridge_storage::ZcodeLoginWriteGuard,
    ) -> anyhow::Result<()> {
        use bridge_zcode::RelayRpcError;
        use std::sync::Arc;

        let (reader, monitor) = relay.monitor();
        let generation = reader.relay_generation();
        let mut slot = self.zcode_relay.lock().await;
        *slot = Some(Connection { reader, login });
        self.check_zcode_binding(&mut slot).await;
        anyhow::ensure!(
            slot.is_some(),
            bridge_zcode::RemoteHistoryError::RelayChanged
        );

        let relay = Arc::downgrade(&self.zcode_relay);
        let guard = Arc::clone(&self.zcode_owner_guard);
        let app = Arc::clone(&self.live_event_app);
        tokio::spawn(self.lifecycle.run(async move {
            let reason = match monitor.await {
                RelayRpcError::Kicked => RelayTermination::Kicked,
                RelayRpcError::Timeout | RelayRpcError::HeartbeatTimeout => {
                    RelayTermination::TimedOut
                }
                _ => RelayTermination::Disconnected,
            };
            if let Some(relay) = relay.upgrade() {
                let mut slot = relay.lock().await;
                // A late termination from the old socket must not close a new connection.
                if slot
                    .as_ref()
                    .is_some_and(|current| current.reader.relay_generation() == generation)
                {
                    invalidate(&mut slot, &guard, &app, reason).await;
                }
            }
            Ok(())
        }));
        Ok(())
    }
}
