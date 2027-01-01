use bridge_codex::{
    CodexIdentityKind, CodexIdentitySnapshot, CodexIdleObservation, CodexProfileSnapshot,
};
use bridge_domain::{ModelSource, RuntimeOwnerIdentity};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Rejection {
    OwnerUnavailable,
    OwnerChanged,
    ProfileChanged,
    IdentityChanged,
    ExternalControllerDetected,
    ProfileUnsupported,
    IdentityUnsupported,
    TargetUnbound,
    InventoryIncomplete,
}

impl Rejection {
    pub(crate) fn status(self) -> &'static str {
        match self {
            Self::OwnerUnavailable
            | Self::OwnerChanged
            | Self::ProfileChanged
            | Self::IdentityChanged
            | Self::InventoryIncomplete => "unknown",
            Self::ExternalControllerDetected
            | Self::ProfileUnsupported
            | Self::IdentityUnsupported
            | Self::TargetUnbound => "blocked",
        }
    }

    pub(crate) fn reason_code(self) -> &'static str {
        match self {
            Self::OwnerUnavailable => "codex_owner_unavailable",
            Self::OwnerChanged => "codex_owner_changed",
            Self::ProfileChanged => "codex_profile_changed",
            Self::IdentityChanged => "codex_identity_changed",
            Self::ExternalControllerDetected => "external_controller_detected",
            Self::ProfileUnsupported => "codex_profile_unsupported",
            Self::IdentityUnsupported => "codex_identity_unsupported",
            Self::TargetUnbound => "target_credentials_unavailable",
            Self::InventoryIncomplete => "codex_idle_unknown",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct PreflightEvidence<'a> {
    pub(crate) account_id: &'a str,
    pub(crate) target_verified: bool,
    pub(crate) owner_before: Option<&'a RuntimeOwnerIdentity>,
    pub(crate) owner_after: Option<&'a RuntimeOwnerIdentity>,
    pub(crate) profile_before: &'a CodexProfileSnapshot,
    pub(crate) profile_after: &'a CodexProfileSnapshot,
    pub(crate) identity_before: &'a CodexIdentitySnapshot,
    pub(crate) identity_after: &'a CodexIdentitySnapshot,
    pub(crate) idle_observation: Option<CodexIdleObservation>,
}

pub(crate) fn evaluate(evidence: &PreflightEvidence<'_>) -> Result<(), Rejection> {
    let owner_before = evidence.owner_before.ok_or(Rejection::OwnerUnavailable)?;
    let owner_after = evidence.owner_after.ok_or(Rejection::OwnerUnavailable)?;
    owner_before
        .validate()
        .map_err(|_| Rejection::OwnerUnavailable)?;
    owner_after
        .validate()
        .map_err(|_| Rejection::OwnerUnavailable)?;
    if owner_before != owner_after {
        return Err(Rejection::OwnerChanged);
    }
    if evidence.profile_before != evidence.profile_after {
        return Err(Rejection::ProfileChanged);
    }
    if evidence.identity_before != evidence.identity_after {
        return Err(Rejection::IdentityChanged);
    }

    let profile = evidence.profile_before;
    if let Some(rejection) = profile_rejection(profile) {
        return Err(rejection);
    }
    let identity = evidence.identity_before;
    if let Some(rejection) = identity_rejection(identity) {
        return Err(rejection);
    }
    if identity.profile != profile.profile {
        return Err(Rejection::IdentityUnsupported);
    }
    if !evidence.target_verified || !valid_account_id(evidence.account_id) {
        return Err(Rejection::TargetUnbound);
    }
    if evidence.idle_observation.is_none() {
        return Err(Rejection::InventoryIncomplete);
    }

    Ok(())
}

pub(crate) fn profile_rejection(profile: &CodexProfileSnapshot) -> Option<Rejection> {
    if profile
        .profile
        .as_deref()
        .is_some_and(|name| name.eq_ignore_ascii_case("cc-switch"))
        || profile.model_source == ModelSource::Magpie
    {
        return Some(Rejection::ExternalControllerDetected);
    }
    if profile.status != "ready"
        || profile.source != "codex-app-server"
        || profile.provider != "openai"
        || profile.model_source != ModelSource::Codex
        || !profile.owner_verified
        || !profile.read_only
        || profile.token_accessed
        || profile.config_write
        || profile
            .profile
            .as_deref()
            .is_some_and(|name| !safe_profile_label(name))
    {
        return Some(Rejection::ProfileUnsupported);
    }
    None
}

pub(crate) fn identity_rejection(identity: &CodexIdentitySnapshot) -> Option<Rejection> {
    if identity.status != "ready"
        || identity.kind != CodexIdentityKind::Chatgpt
        || identity.provider != "openai"
    {
        return Some(Rejection::IdentityUnsupported);
    }
    None
}

fn valid_account_id(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn safe_profile_label(value: &str) -> bool {
    !value.is_empty()
        && value.chars().count() <= 200
        && !value
            .chars()
            .any(|character| character.is_control() || matches!(character as u32, 47 | 92 | 58))
        && !matches!(value, "." | "..")
}

#[cfg(test)]
mod tests {
    use super::*;
    use bridge_domain::{CanonicalPath, DaemonProcessIdentity, PathFlavor, RuntimeSocketIdentity};

    fn owner() -> RuntimeOwnerIdentity {
        let home = CanonicalPath::new(r"C:\fixture\codex", PathFlavor::Windows).unwrap();
        let executable = CanonicalPath::new(r"C:\fixture\codex.exe", PathFlavor::Windows).unwrap();
        RuntimeOwnerIdentity {
            codex_home: home,
            selected_executable: executable.clone(),
            selected_version: "1.2.3-fixture".into(),
            daemon: DaemonProcessIdentity {
                pid: 4242,
                creation_token: "fixture-process-generation".into(),
                image: executable,
                user_identity: "sid:S-1-5-21-fixture".into(),
            },
            socket: RuntimeSocketIdentity {
                path: CanonicalPath::new(
                    r"C:\fixture\codex\app-server-control\app-server-control.sock",
                    PathFlavor::Windows,
                )
                .unwrap(),
                peer_pid: 4242,
            }
            .into(),
        }
    }

    fn profile() -> CodexProfileSnapshot {
        CodexProfileSnapshot {
            status: "ready",
            profile: Some("fixture-profile".into()),
            provider: "openai".into(),
            model: Some("gpt-5".into()),
            source: "codex-app-server",
            model_source: ModelSource::Codex,
            owner_verified: true,
            read_only: true,
            token_accessed: false,
            config_write: false,
        }
    }

    fn identity() -> CodexIdentitySnapshot {
        CodexIdentitySnapshot {
            status: "ready".into(),
            kind: CodexIdentityKind::Chatgpt,
            name: "Fixture Account".into(),
            email: None,
            workspace_fingerprint: Some([1; 32]),
            plan_type: None,
            profile: Some("fixture-profile".into()),
            provider: "openai".into(),
            model: Some("gpt-5".into()),
        }
    }

    fn evidence<'a>(
        owner: &'a RuntimeOwnerIdentity,
        profile: &'a CodexProfileSnapshot,
        identity: &'a CodexIdentitySnapshot,
        account_id: &'a str,
    ) -> PreflightEvidence<'a> {
        PreflightEvidence {
            account_id,
            target_verified: true,
            owner_before: Some(owner),
            owner_after: Some(owner),
            profile_before: profile,
            profile_after: profile,
            identity_before: identity,
            identity_after: identity,
            idle_observation: Some(CodexIdleObservation {
                loaded_thread_count: 2,
            }),
        }
    }

    #[test]
    fn admits_only_stable_verified_native_chatgpt_idle_evidence() {
        let owner = owner();
        let profile = profile();
        let identity = identity();
        let account_id = "a".repeat(32);
        assert_eq!(
            evaluate(&evidence(&owner, &profile, &identity, &account_id)),
            Ok(())
        );
    }

    #[test]
    fn rejects_missing_changed_or_invalid_owner() {
        let owner = owner();
        let profile = profile();
        let identity = identity();
        let account_id = "a".repeat(32);
        let base = evidence(&owner, &profile, &identity, &account_id);
        let missing = PreflightEvidence {
            owner_before: None,
            ..base
        };
        assert_eq!(evaluate(&missing), Err(Rejection::OwnerUnavailable));

        let mut changed_owner = owner.clone();
        changed_owner.daemon.pid += 1;
        changed_owner.socket.native_mut().unwrap().peer_pid += 1;
        let changed = PreflightEvidence {
            owner_after: Some(&changed_owner),
            ..base
        };
        assert_eq!(evaluate(&changed), Err(Rejection::OwnerChanged));

        let mut invalid_owner = owner.clone();
        invalid_owner.daemon.user_identity.clear();
        let invalid = PreflightEvidence {
            owner_after: Some(&invalid_owner),
            ..base
        };
        assert_eq!(evaluate(&invalid), Err(Rejection::OwnerUnavailable));
    }

    #[test]
    fn rejects_profile_identity_target_and_idle_drift() {
        let owner = owner();
        let profile = profile();
        let identity = identity();
        let account_id = "a".repeat(32);
        let base = evidence(&owner, &profile, &identity, &account_id);
        let mut external_profile = profile.clone();
        external_profile.model_source = ModelSource::Magpie;
        let external = PreflightEvidence {
            profile_before: &external_profile,
            profile_after: &external_profile,
            ..base
        };
        assert_eq!(
            evaluate(&external),
            Err(Rejection::ExternalControllerDetected)
        );

        let mut cc_switch_profile = profile.clone();
        cc_switch_profile.profile = Some("CC-SWITCH".into());
        let cc_switch = PreflightEvidence {
            profile_before: &cc_switch_profile,
            profile_after: &cc_switch_profile,
            ..base
        };
        assert_eq!(
            evaluate(&cc_switch),
            Err(Rejection::ExternalControllerDetected)
        );

        let mutations: [fn(&mut CodexProfileSnapshot); 7] = [
            |sample: &mut CodexProfileSnapshot| sample.status = "unavailable",
            |sample: &mut CodexProfileSnapshot| sample.provider = "magpie".into(),
            |sample: &mut CodexProfileSnapshot| sample.source = "external",
            |sample: &mut CodexProfileSnapshot| sample.owner_verified = false,
            |sample: &mut CodexProfileSnapshot| sample.read_only = false,
            |sample: &mut CodexProfileSnapshot| sample.token_accessed = true,
            |sample: &mut CodexProfileSnapshot| sample.config_write = true,
        ];
        for mutate in mutations {
            let mut unsupported_profile = profile.clone();
            mutate(&mut unsupported_profile);
            let unsupported = PreflightEvidence {
                profile_before: &unsupported_profile,
                profile_after: &unsupported_profile,
                ..base
            };
            assert_eq!(evaluate(&unsupported), Err(Rejection::ProfileUnsupported));
        }

        let mut changed_profile = profile.clone();
        changed_profile.model = Some("changed-model".into());
        let changed = PreflightEvidence {
            profile_after: &changed_profile,
            ..base
        };
        assert_eq!(evaluate(&changed), Err(Rejection::ProfileChanged));

        let mut unsupported_identity = identity.clone();
        unsupported_identity.kind = CodexIdentityKind::Api;
        let unsupported = PreflightEvidence {
            identity_before: &unsupported_identity,
            identity_after: &unsupported_identity,
            ..base
        };
        assert_eq!(evaluate(&unsupported), Err(Rejection::IdentityUnsupported));

        let identity_mutations: [fn(&mut CodexIdentitySnapshot); 2] = [
            |sample: &mut CodexIdentitySnapshot| sample.status = "unavailable".into(),
            |sample: &mut CodexIdentitySnapshot| sample.provider = "magpie".into(),
        ];
        for mutate in identity_mutations {
            let mut unsupported_identity = identity.clone();
            mutate(&mut unsupported_identity);
            let unsupported = PreflightEvidence {
                identity_before: &unsupported_identity,
                identity_after: &unsupported_identity,
                ..base
            };
            assert_eq!(evaluate(&unsupported), Err(Rejection::IdentityUnsupported));
        }

        let mut mismatched_identity = identity.clone();
        mismatched_identity.profile = Some("another-profile".into());
        let mismatched = PreflightEvidence {
            identity_before: &mismatched_identity,
            identity_after: &mismatched_identity,
            ..base
        };
        assert_eq!(evaluate(&mismatched), Err(Rejection::IdentityUnsupported));

        let mut changed_identity = identity.clone();
        changed_identity.model = Some("changed-model".into());
        let changed = PreflightEvidence {
            identity_after: &changed_identity,
            ..base
        };
        assert_eq!(evaluate(&changed), Err(Rejection::IdentityChanged));

        let unverified = PreflightEvidence {
            target_verified: false,
            ..base
        };
        assert_eq!(evaluate(&unverified), Err(Rejection::TargetUnbound));

        let malformed_id = evidence(&owner, &profile, &identity, "not-an-id");
        assert_eq!(evaluate(&malformed_id), Err(Rejection::TargetUnbound));

        let no_idle = PreflightEvidence {
            idle_observation: None,
            ..base
        };
        assert_eq!(evaluate(&no_idle), Err(Rejection::InventoryIncomplete));
    }
}
