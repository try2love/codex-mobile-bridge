use crate::{LinkError, RemoteLink};
use std::fmt;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PairStatus {
    Waiting,
    Matched,
    Rejected,
}

#[derive(Clone, Debug)]
pub struct RelayEpoch {
    guard_id: Arc<()>,
    value: u64,
}

impl PartialEq for RelayEpoch {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value && Arc::ptr_eq(&self.guard_id, &other.guard_id)
    }
}

impl Eq for RelayEpoch {}

impl RelayEpoch {
    pub fn value(&self) -> u64 {
        self.value
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct RelayAttempt {
    epoch: RelayEpoch,
    sid: String,
    mid: String,
}

impl RelayAttempt {
    pub fn epoch(&self) -> &RelayEpoch {
        &self.epoch
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct RelayHandshakeEvidence {
    pub device_sid: String,
    pub device_mid: String,
    pub authenticated_sid: String,
    pub terminal_sid: String,
    pub pair_status: PairStatus,
    pub window_control_session_id: String,
    pub connection_id: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RelayTermination {
    Kicked,
    Disconnected,
    TimedOut,
    HandshakeRejected,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RelayOwnerError {
    Link(LinkError),
    EpochExhausted,
    StaleAttempt,
    DeviceSidMismatch,
    DeviceMidMismatch,
    AuthenticationDeviceMismatch,
    PairNotMatched,
    InvalidIdentity,
}

impl fmt::Display for RelayOwnerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Link(error) => return error.fmt(formatter),
            Self::EpochExhausted => "ZCode 连接代次已耗尽。",
            Self::StaleAttempt => "ZCode 连接尝试已失效。",
            Self::DeviceSidMismatch => "ZCode 设备 SID 与当前链接不匹配。",
            Self::DeviceMidMismatch => "ZCode 设备 MID 与当前链接不匹配。",
            Self::AuthenticationDeviceMismatch => "ZCode Relay 身份与当前设备不匹配。",
            Self::PairNotMatched => "ZCode Relay 设备尚未完成配对。",
            Self::InvalidIdentity => "ZCode Relay 所有者身份无效。",
        })
    }
}

impl std::error::Error for RelayOwnerError {}

impl From<LinkError> for RelayOwnerError {
    fn from(error: LinkError) -> Self {
        Self::Link(error)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifiedRelayOwner {
    epoch: RelayEpoch,
    sid: String,
    mid: String,
    terminal_sid: String,
    window_control_session_id: String,
    connection_id: String,
}

impl VerifiedRelayOwner {
    pub fn epoch(&self) -> &RelayEpoch {
        &self.epoch
    }

    pub fn sid(&self) -> &str {
        &self.sid
    }

    pub fn mid(&self) -> &str {
        &self.mid
    }

    pub fn terminal_sid(&self) -> &str {
        &self.terminal_sid
    }

    pub fn window_control_session_id(&self) -> &str {
        &self.window_control_session_id
    }

    pub fn connection_id(&self) -> &str {
        &self.connection_id
    }
}

#[derive(Debug)]
pub struct RelayOwnerGuard {
    guard_id: Arc<()>,
    last_epoch: u64,
    pending_epoch: Option<RelayEpoch>,
    owner: Option<VerifiedRelayOwner>,
    termination: Option<(RelayEpoch, RelayTermination)>,
}

impl Default for RelayOwnerGuard {
    fn default() -> Self {
        Self {
            guard_id: Arc::new(()),
            last_epoch: 0,
            pending_epoch: None,
            owner: None,
            termination: None,
        }
    }
}

impl RelayOwnerGuard {
    pub fn begin_attempt(
        &mut self,
        link: &RemoteLink,
        local_mid: &str,
    ) -> Result<RelayAttempt, RelayOwnerError> {
        link.require_local_mid(local_mid)?;
        let epoch = self
            .last_epoch
            .checked_add(1)
            .ok_or(RelayOwnerError::EpochExhausted)?;
        self.last_epoch = epoch;
        let epoch = RelayEpoch {
            guard_id: Arc::clone(&self.guard_id),
            value: epoch,
        };
        self.pending_epoch = Some(epoch.clone());
        self.owner = None;
        self.termination = None;
        Ok(RelayAttempt {
            epoch,
            sid: link.sid.clone(),
            mid: link.mid.clone(),
        })
    }

    pub fn bind(
        &mut self,
        attempt: RelayAttempt,
        evidence: RelayHandshakeEvidence,
    ) -> Result<VerifiedRelayOwner, RelayOwnerError> {
        if self.pending_epoch.as_ref() != Some(&attempt.epoch) {
            return Err(RelayOwnerError::StaleAttempt);
        }

        let result = validate_evidence(&attempt, evidence);
        let owner = match result {
            Ok(owner) => owner,
            Err(error) => {
                self.pending_epoch = None;
                self.termination =
                    Some((attempt.epoch.clone(), RelayTermination::HandshakeRejected));
                return Err(error);
            }
        };

        self.pending_epoch = None;
        self.owner = Some(owner.clone());
        Ok(owner)
    }

    pub fn is_current(&self, owner: &VerifiedRelayOwner) -> bool {
        self.owner.as_ref() == Some(owner)
    }

    pub fn is_pending(&self, attempt: &RelayAttempt) -> bool {
        self.pending_epoch.as_ref() == Some(&attempt.epoch)
    }

    pub fn current_owner(&self) -> Option<&VerifiedRelayOwner> {
        self.owner.as_ref()
    }

    pub fn terminate(&mut self, epoch: &RelayEpoch, reason: RelayTermination) -> bool {
        let is_pending = self.pending_epoch.as_ref() == Some(epoch);
        let is_owner = self
            .owner
            .as_ref()
            .is_some_and(|owner| &owner.epoch == epoch);
        if !is_pending && !is_owner {
            return false;
        }

        self.pending_epoch = None;
        self.owner = None;
        self.termination = Some((epoch.clone(), reason));
        true
    }

    pub fn last_termination(&self) -> Option<(RelayEpoch, RelayTermination)> {
        self.termination.clone()
    }
}

fn validate_evidence(
    attempt: &RelayAttempt,
    evidence: RelayHandshakeEvidence,
) -> Result<VerifiedRelayOwner, RelayOwnerError> {
    if evidence.device_sid != attempt.sid {
        return Err(RelayOwnerError::DeviceSidMismatch);
    }
    if evidence.device_mid != attempt.mid {
        return Err(RelayOwnerError::DeviceMidMismatch);
    }
    if evidence.authenticated_sid != attempt.sid {
        return Err(RelayOwnerError::AuthenticationDeviceMismatch);
    }
    if evidence.pair_status != PairStatus::Matched {
        return Err(RelayOwnerError::PairNotMatched);
    }
    if [
        evidence.device_sid.as_str(),
        evidence.device_mid.as_str(),
        evidence.authenticated_sid.as_str(),
        evidence.terminal_sid.as_str(),
        evidence.window_control_session_id.as_str(),
        evidence.connection_id.as_str(),
    ]
    .iter()
    .any(|value| value.is_empty() || value.trim() != *value)
    {
        return Err(RelayOwnerError::InvalidIdentity);
    }

    Ok(VerifiedRelayOwner {
        epoch: attempt.epoch.clone(),
        sid: attempt.sid.clone(),
        mid: attempt.mid.clone(),
        terminal_sid: evidence.terminal_sid,
        window_control_session_id: evidence.window_control_session_id,
        connection_id: evidence.connection_id,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        PairStatus, RelayHandshakeEvidence, RelayOwnerError, RelayOwnerGuard, RelayTermination,
    };
    use crate::{RemoteLink, parse_link};

    const LINK: &str = "https://zcode.z.ai/remote/v4?sid=selected-device&mid=selected-mid";

    fn link() -> RemoteLink {
        parse_link(LINK).unwrap()
    }

    fn evidence() -> RelayHandshakeEvidence {
        RelayHandshakeEvidence {
            device_sid: "selected-device".to_owned(),
            device_mid: "selected-mid".to_owned(),
            authenticated_sid: "selected-device".to_owned(),
            terminal_sid: "terminal-session".to_owned(),
            pair_status: PairStatus::Matched,
            window_control_session_id: "window-session".to_owned(),
            connection_id: "bridge-connection".to_owned(),
        }
    }

    #[test]
    fn binds_only_matching_device_and_relay_identity() {
        let mut guard = RelayOwnerGuard::default();
        let attempt = guard.begin_attempt(&link(), "selected-mid").unwrap();
        let owner = guard.bind(attempt, evidence()).unwrap();

        assert_eq!(owner.sid(), "selected-device");
        assert_eq!(owner.mid(), "selected-mid");
        assert_eq!(owner.terminal_sid(), "terminal-session");
        assert_eq!(owner.window_control_session_id(), "window-session");
        assert_eq!(owner.connection_id(), "bridge-connection");
        assert!(guard.is_current(&owner));
    }

    #[test]
    fn rejects_a_link_for_another_local_device_before_beginning_an_attempt() {
        let mut guard = RelayOwnerGuard::default();

        assert_eq!(
            guard.begin_attempt(&link(), "different-mid").unwrap_err(),
            RelayOwnerError::Link(crate::LinkError::LocalDeviceMismatch)
        );
        assert!(guard.current_owner().is_none());
    }

    #[test]
    fn rejects_mismatched_sid_mid_authentication_and_unmatched_pairing() {
        for (observed, expected) in [
            (
                RelayHandshakeEvidence {
                    device_sid: "another-device".to_owned(),
                    ..evidence()
                },
                RelayOwnerError::DeviceSidMismatch,
            ),
            (
                RelayHandshakeEvidence {
                    device_mid: "another-mid".to_owned(),
                    ..evidence()
                },
                RelayOwnerError::DeviceMidMismatch,
            ),
            (
                RelayHandshakeEvidence {
                    authenticated_sid: "another-device".to_owned(),
                    ..evidence()
                },
                RelayOwnerError::AuthenticationDeviceMismatch,
            ),
            (
                RelayHandshakeEvidence {
                    pair_status: PairStatus::Waiting,
                    ..evidence()
                },
                RelayOwnerError::PairNotMatched,
            ),
        ] {
            let mut guard = RelayOwnerGuard::default();
            let attempt = guard.begin_attempt(&link(), "selected-mid").unwrap();
            assert_eq!(guard.bind(attempt, observed).unwrap_err(), expected);
            assert!(guard.current_owner().is_none());
        }
    }

    #[test]
    fn a_new_attempt_invalidates_the_old_owner_and_late_attempt() {
        let mut guard = RelayOwnerGuard::default();
        let first_attempt = guard.begin_attempt(&link(), "selected-mid").unwrap();
        let first_epoch = first_attempt.epoch().clone();
        let first_owner = guard.bind(first_attempt, evidence()).unwrap();

        let second_attempt = guard.begin_attempt(&link(), "selected-mid").unwrap();
        assert!(second_attempt.epoch().value() > first_epoch.value());
        assert!(!guard.is_current(&first_owner));
        assert!(guard.current_owner().is_none());

        let stale_attempt = guard.begin_attempt(&link(), "selected-mid").unwrap();
        let current_attempt = guard.begin_attempt(&link(), "selected-mid").unwrap();
        assert_eq!(
            guard.bind(stale_attempt, evidence()).unwrap_err(),
            RelayOwnerError::StaleAttempt
        );
        let current_owner = guard.bind(current_attempt, evidence()).unwrap();
        assert!(guard.is_current(&current_owner));
    }

    #[test]
    fn kicked_disconnect_and_timeout_clear_owner_without_automatic_rebind() {
        for reason in [
            RelayTermination::Kicked,
            RelayTermination::Disconnected,
            RelayTermination::TimedOut,
        ] {
            let mut guard = RelayOwnerGuard::default();
            let attempt = guard.begin_attempt(&link(), "selected-mid").unwrap();
            let epoch = attempt.epoch().clone();
            let owner = guard.bind(attempt, evidence()).unwrap();

            assert!(guard.terminate(&epoch, reason));
            assert!(!guard.is_current(&owner));
            assert!(guard.current_owner().is_none());
            assert_eq!(guard.last_termination(), Some((epoch.clone(), reason)));
            assert!(!guard.terminate(&epoch, reason));
        }
    }

    #[test]
    fn stale_kicked_event_cannot_clear_a_new_owner() {
        let mut guard = RelayOwnerGuard::default();
        let first_attempt = guard.begin_attempt(&link(), "selected-mid").unwrap();
        let first_epoch = first_attempt.epoch().clone();
        let _first_owner = guard.bind(first_attempt, evidence()).unwrap();

        let current_attempt = guard.begin_attempt(&link(), "selected-mid").unwrap();
        let current_owner = guard.bind(current_attempt, evidence()).unwrap();

        assert!(!guard.terminate(&first_epoch, RelayTermination::Kicked));
        assert!(guard.is_current(&current_owner));
        assert_eq!(guard.last_termination(), None);
    }

    #[test]
    fn epochs_from_another_guard_do_not_terminate_this_owner() {
        let mut first_guard = RelayOwnerGuard::default();
        let first_attempt = first_guard.begin_attempt(&link(), "selected-mid").unwrap();
        let first_epoch = first_attempt.epoch().clone();
        let first_owner = first_guard.bind(first_attempt, evidence()).unwrap();

        let mut second_guard = RelayOwnerGuard::default();
        let second_attempt = second_guard.begin_attempt(&link(), "selected-mid").unwrap();
        let second_owner = second_guard.bind(second_attempt, evidence()).unwrap();

        assert!(!second_guard.is_current(&first_owner));
        assert!(!second_guard.terminate(&first_epoch, RelayTermination::Kicked));
        assert!(second_guard.is_current(&second_owner));
    }
}
