//! A rename belongs to an existing interactive owner. A successful control
//! response has no title. Confirm the native event on the original history file.
use super::{ClaudeCliRuntime, ClaudeRuntimeStatus, ControlRequest};
use crate::{ClaudeCliStore, ClaudeControlSnapshot, control::validate_title};
use anyhow::{Result, ensure};
use bridge_platform::verified_path::file_identity_from_handle;
use serde_json::Value;
use std::time::Duration;
use tokio::time::{Instant, sleep};
use uuid::Uuid;

pub(super) fn supported(initialization: &Value) -> bool {
    initialization["capabilities"]
        .as_array()
        .is_some_and(|items| items.iter().any(|item| item == "ui_surface_v1"))
        && initialization["commands"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item["name"] == "rename"))
}

impl ClaudeCliRuntime {
    pub fn can_rename(&self, snapshot: &ClaudeControlSnapshot) -> bool {
        self.rename_supported
            && self.status() == ClaudeRuntimeStatus::Idle
            && self.matches_snapshot(snapshot)
    }

    /// False means the operation was rejected before submission. After dispatch,
    /// every failure must retain the caller's unknown receipt.
    pub async fn rename_session(
        &self,
        store: &ClaudeCliStore,
        before: &ClaudeControlSnapshot,
        operation: Uuid,
        title: &str,
    ) -> Result<bool> {
        if validate_title(title).is_err() || !self.can_rename(before) {
            return Ok(false);
        }
        let title = title.trim();
        let id = &before.target.session.id;
        self.control(
            self.owner_generation,
            operation,
            ControlRequest::Rename {
                session_id: self.session_id,
                title: title.to_owned(),
            },
        )
        .await?;
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let store = store.clone();
            let id = id.clone();
            let read = tokio::task::spawn_blocking(move || store.control_snapshot(&id)).await?;
            match read {
                Ok(current) => {
                    // The CLI may append a mode, title or cost row while we read.
                    // Compare both open handles after the append, not their old timestamps.
                    ensure!(
                        before.scope == current.scope
                            && self.can_rename(&current)
                            && file_identity_from_handle(
                                &before.history,
                                &before.history.metadata()?
                            )? == file_identity_from_handle(
                                &current.history,
                                &current.history.metadata()?
                            )?,
                        "Claude 会话或历史文件已更换"
                    );
                    if current.custom_title() == Some(title) {
                        return Ok(true);
                    }
                }
                Err(error) if error.is::<crate::HistoryChanged>() => (),
                Err(error) => return Err(error),
            }
            ensure!(Instant::now() < deadline, "Claude 改名结果尚未确认");
            sleep(Duration::from_millis(100)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rename_requires_both_current_native_capabilities() {
        let mut init = json!({"commands":[{"name":"rename"}], "capabilities":["ui_surface_v1"]});
        assert!(supported(&init));
        init["capabilities"] = json!([]);
        assert!(!supported(&init));
        init["capabilities"] = json!(["ui_surface_v1"]);
        init["commands"] = json!(["rename"]);
        assert!(!supported(&init));
        for title in [" ", "new\nname", "name\u{7f}", &"字".repeat(121)] {
            assert!(validate_title(title).is_err());
        }
    }
}
