use bridge_codex::CodexIdentityKind;
use bridge_domain::{
    CanonicalPath, DaemonProcessIdentity, ModelSource, PathFlavor, RuntimeOwnerIdentity,
    RuntimeSocketIdentity,
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Controller {
    NativeCodex,
    CcSwitch,
    Magpie,
    External,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ProfileOrigin {
    OfficialNativeCodex,
    CcSwitch,
    Magpie,
    External,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ProfileStatus {
    Ready,
    Unavailable,
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ProfileEvidence {
    status: Option<ProfileStatus>,
    identity: Option<CodexIdentityKind>,
    origin: Option<ProfileOrigin>,
    controller: Option<Controller>,
    name: Option<String>,
    provider: Option<String>,
    model_source: Option<ModelSource>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ConfigEvidence {
    owner: Option<Controller>,
    home: Option<CanonicalPath>,
    profile: Option<String>,
    digest_before: Option<[u8; 32]>,
    digest_after: Option<[u8; 32]>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SavedAccountOwner {
    BridgePrivateArchive,
    External,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SavedAccountKind {
    NativeChatGpt,
    Api,
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct TargetEvidence {
    owner: Option<SavedAccountOwner>,
    kind: Option<SavedAccountKind>,
    account_id: Option<String>,
    credential_fingerprint: Option<[u8; 32]>,
    home: Option<CanonicalPath>,
    profile: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ThreadStatus {
    Idle,
    NotLoaded,
    Active,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RequestState {
    CompleteEmpty,
    CompleteWithRequests,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BackgroundState {
    CompleteEmpty,
    CompleteWithTasks,
    Incomplete,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum GoalState {
    None,
    Paused,
    Blocked,
    UsageLimited,
    BudgetLimited,
    Complete,
    Active,
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ThreadEvidence {
    status: Option<ThreadStatus>,
    requests: Option<RequestState>,
    active_flags: Option<u32>,
    active_turns: Option<u32>,
    background: Option<BackgroundState>,
    goal: Option<GoalState>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct InventoryRead {
    complete: Option<bool>,
    threads: Option<BTreeMap<String, ThreadEvidence>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct SwitchEvidence {
    owner_before: Option<RuntimeOwnerIdentity>,
    owner_after: Option<RuntimeOwnerIdentity>,
    profile_before: ProfileEvidence,
    profile_after: ProfileEvidence,
    config: ConfigEvidence,
    target: TargetEvidence,
    inventory_before: InventoryRead,
    inventory_after: InventoryRead,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Preflighted {
    target_account_id: String,
    target_fingerprint: [u8; 32],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Rejection {
    OwnerUnavailable,
    OwnerChanged,
    ProfileUnsupported,
    ConfigUnbound,
    TargetUnbound,
    InventoryUnstable,
    InventoryIncomplete,
}

fn evaluate(evidence: &SwitchEvidence) -> Result<Preflighted, Rejection> {
    let owner_before = evidence
        .owner_before
        .as_ref()
        .ok_or(Rejection::OwnerUnavailable)?;
    let owner_after = evidence
        .owner_after
        .as_ref()
        .ok_or(Rejection::OwnerUnavailable)?;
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
        return Err(Rejection::ProfileUnsupported);
    }
    let profile = &evidence.profile_before;
    if profile.status != Some(ProfileStatus::Ready)
        || profile.identity != Some(CodexIdentityKind::Chatgpt)
        || profile.origin != Some(ProfileOrigin::OfficialNativeCodex)
        || profile.controller != Some(Controller::NativeCodex)
        || profile.name.as_deref().is_none_or(str::is_empty)
        || profile.provider.as_deref() != Some("openai")
        || profile.model_source != Some(ModelSource::Codex)
    {
        return Err(Rejection::ProfileUnsupported);
    }

    let Some(config_home) = evidence.config.home.as_ref() else {
        return Err(Rejection::ConfigUnbound);
    };
    if evidence.config.owner != Some(Controller::NativeCodex)
        || config_home != &owner_before.codex_home
        || evidence.config.profile.as_deref() != profile.name.as_deref()
        || evidence.config.digest_before.is_none()
        || evidence.config.digest_before != evidence.config.digest_after
    {
        return Err(Rejection::ConfigUnbound);
    }

    let Some(account_id) = evidence.target.account_id.as_deref() else {
        return Err(Rejection::TargetUnbound);
    };
    let Some(target_fingerprint) = evidence.target.credential_fingerprint else {
        return Err(Rejection::TargetUnbound);
    };
    if evidence.target.owner != Some(SavedAccountOwner::BridgePrivateArchive)
        || evidence.target.kind != Some(SavedAccountKind::NativeChatGpt)
        || evidence.target.home.as_ref() != Some(&owner_before.codex_home)
        || evidence.target.profile.as_deref() != profile.name.as_deref()
        || !valid_account_id(account_id)
        || target_fingerprint == [0; 32]
    {
        return Err(Rejection::TargetUnbound);
    }

    if evidence.inventory_before != evidence.inventory_after {
        return Err(Rejection::InventoryUnstable);
    }
    if !inventory_is_complete_and_idle(&evidence.inventory_before) {
        return Err(Rejection::InventoryIncomplete);
    }

    Ok(Preflighted {
        target_account_id: account_id.to_owned(),
        target_fingerprint,
    })
}

fn inventory_is_complete_and_idle(inventory: &InventoryRead) -> bool {
    let Some(true) = inventory.complete else {
        return false;
    };
    let Some(threads) = inventory.threads.as_ref() else {
        return false;
    };
    threads.iter().all(|(id, thread)| {
        !id.is_empty()
            && matches!(
                thread.status,
                Some(ThreadStatus::Idle | ThreadStatus::NotLoaded)
            )
            && thread.requests == Some(RequestState::CompleteEmpty)
            && thread.active_flags == Some(0)
            && thread.active_turns == Some(0)
            && thread.background == Some(BackgroundState::CompleteEmpty)
            && matches!(
                thread.goal,
                Some(
                    GoalState::None
                        | GoalState::Paused
                        | GoalState::Blocked
                        | GoalState::UsageLimited
                        | GoalState::BudgetLimited
                        | GoalState::Complete
                )
            )
    })
}

fn valid_account_id(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner() -> RuntimeOwnerIdentity {
        let home = CanonicalPath::new(r"C:\fixture\codex", PathFlavor::Windows).unwrap();
        let executable = CanonicalPath::new(r"C:\fixture\codex.exe", PathFlavor::Windows).unwrap();
        RuntimeOwnerIdentity {
            codex_home: home.clone(),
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

    fn empty_inventory() -> InventoryRead {
        InventoryRead {
            complete: Some(true),
            threads: Some(BTreeMap::new()),
        }
    }

    fn idle_thread() -> ThreadEvidence {
        ThreadEvidence {
            status: Some(ThreadStatus::Idle),
            requests: Some(RequestState::CompleteEmpty),
            active_flags: Some(0),
            active_turns: Some(0),
            background: Some(BackgroundState::CompleteEmpty),
            goal: Some(GoalState::None),
        }
    }

    fn evidence() -> SwitchEvidence {
        let owner = owner();
        let home = owner.codex_home.clone();
        let inventory = InventoryRead {
            complete: Some(true),
            threads: Some(BTreeMap::from([("thread-fixture".into(), idle_thread())])),
        };
        SwitchEvidence {
            owner_before: Some(owner.clone()),
            owner_after: Some(owner),
            profile_before: ProfileEvidence {
                status: Some(ProfileStatus::Ready),
                identity: Some(CodexIdentityKind::Chatgpt),
                origin: Some(ProfileOrigin::OfficialNativeCodex),
                controller: Some(Controller::NativeCodex),
                name: Some("fixture-profile".into()),
                provider: Some("openai".into()),
                model_source: Some(ModelSource::Codex),
            },
            profile_after: ProfileEvidence {
                status: Some(ProfileStatus::Ready),
                identity: Some(CodexIdentityKind::Chatgpt),
                origin: Some(ProfileOrigin::OfficialNativeCodex),
                controller: Some(Controller::NativeCodex),
                name: Some("fixture-profile".into()),
                provider: Some("openai".into()),
                model_source: Some(ModelSource::Codex),
            },
            config: ConfigEvidence {
                owner: Some(Controller::NativeCodex),
                home: Some(home.clone()),
                profile: Some("fixture-profile".into()),
                digest_before: Some([1; 32]),
                digest_after: Some([1; 32]),
            },
            target: TargetEvidence {
                owner: Some(SavedAccountOwner::BridgePrivateArchive),
                kind: Some(SavedAccountKind::NativeChatGpt),
                account_id: Some("a".repeat(32)),
                credential_fingerprint: Some([2; 32]),
                home: Some(home.clone()),
                profile: Some("fixture-profile".into()),
            },
            inventory_before: inventory.clone(),
            inventory_after: inventory,
        }
    }

    #[test]
    fn synthetic_verified_native_chatgpt_profile_and_stable_idle_inventory_preflight() {
        let preflight = evaluate(&evidence()).unwrap();

        assert_eq!(preflight.target_account_id, "a".repeat(32));
        assert_eq!(preflight.target_fingerprint, [2; 32]);

        let mut not_loaded = evidence();
        not_loaded
            .inventory_before
            .threads
            .as_mut()
            .unwrap()
            .insert(
                "not-loaded-thread".into(),
                ThreadEvidence {
                    status: Some(ThreadStatus::NotLoaded),
                    ..idle_thread()
                },
            );
        not_loaded.inventory_after = not_loaded.inventory_before.clone();
        assert!(evaluate(&not_loaded).is_ok());
    }

    #[test]
    fn incomplete_or_changed_full_owner_identity_is_rejected() {
        let mut missing = evidence();
        missing.owner_before = None;
        assert_eq!(evaluate(&missing), Err(Rejection::OwnerUnavailable));

        let mut changed = evidence();
        changed.owner_after.as_mut().unwrap().daemon.pid += 1;
        changed
            .owner_after
            .as_mut()
            .unwrap()
            .socket
            .native_mut()
            .unwrap()
            .peer_pid += 1;
        assert_eq!(evaluate(&changed), Err(Rejection::OwnerChanged));

        let mut invalid = evidence();
        invalid
            .owner_after
            .as_mut()
            .unwrap()
            .daemon
            .user_identity
            .clear();
        assert_eq!(evaluate(&invalid), Err(Rejection::OwnerUnavailable));
    }

    #[test]
    fn external_and_unknown_profiles_are_rejected() {
        for controller in [
            Controller::CcSwitch,
            Controller::Magpie,
            Controller::External,
            Controller::Unknown,
        ] {
            let mut sample = evidence();
            sample.profile_before.controller = Some(controller);
            sample.profile_after.controller = Some(controller);
            assert_eq!(evaluate(&sample), Err(Rejection::ProfileUnsupported));
        }

        for (identity, origin, provider, source) in [
            (
                CodexIdentityKind::Api,
                ProfileOrigin::OfficialNativeCodex,
                "openai",
                ModelSource::Codex,
            ),
            (
                CodexIdentityKind::External,
                ProfileOrigin::Magpie,
                "magpie",
                ModelSource::Magpie,
            ),
            (
                CodexIdentityKind::Chatgpt,
                ProfileOrigin::External,
                "openai",
                ModelSource::Api,
            ),
        ] {
            let mut sample = evidence();
            for profile in [&mut sample.profile_before, &mut sample.profile_after] {
                profile.identity = Some(identity.clone());
                profile.origin = Some(origin);
                profile.provider = Some(provider.into());
                profile.model_source = Some(source);
            }
            assert_eq!(evaluate(&sample), Err(Rejection::ProfileUnsupported));
        }

        for origin in [ProfileOrigin::CcSwitch, ProfileOrigin::Unknown] {
            let mut sample = evidence();
            sample.profile_before.origin = Some(origin);
            sample.profile_after.origin = Some(origin);
            assert_eq!(evaluate(&sample), Err(Rejection::ProfileUnsupported));
        }

        for status in [ProfileStatus::Unavailable, ProfileStatus::Unknown] {
            let mut sample = evidence();
            sample.profile_before.status = Some(status);
            sample.profile_after.status = Some(status);
            assert_eq!(evaluate(&sample), Err(Rejection::ProfileUnsupported));
        }

        let mut changed_profile = evidence();
        changed_profile.profile_after.provider = Some("changed-provider".into());
        assert_eq!(
            evaluate(&changed_profile),
            Err(Rejection::ProfileUnsupported)
        );
    }

    #[test]
    fn config_and_saved_target_must_have_explicit_matching_ownership() {
        let mut wrong_config_owner = evidence();
        wrong_config_owner.config.owner = Some(Controller::CcSwitch);
        assert_eq!(evaluate(&wrong_config_owner), Err(Rejection::ConfigUnbound));

        let mut changed_config = evidence();
        changed_config.config.digest_after = Some([3; 32]);
        assert_eq!(evaluate(&changed_config), Err(Rejection::ConfigUnbound));

        for owner in [SavedAccountOwner::External, SavedAccountOwner::Unknown] {
            let mut sample = evidence();
            sample.target.owner = Some(owner);
            assert_eq!(evaluate(&sample), Err(Rejection::TargetUnbound));
        }

        for kind in [SavedAccountKind::Api, SavedAccountKind::Unknown] {
            let mut sample = evidence();
            sample.target.kind = Some(kind);
            assert_eq!(evaluate(&sample), Err(Rejection::TargetUnbound));
        }

        let mut malformed_target = evidence();
        malformed_target.target.credential_fingerprint = None;
        assert_eq!(evaluate(&malformed_target), Err(Rejection::TargetUnbound));

        let mut wrong_home = evidence();
        wrong_home.target.home =
            Some(CanonicalPath::new(r"C:\fixture\other-codex", PathFlavor::Windows).unwrap());
        assert_eq!(evaluate(&wrong_home), Err(Rejection::TargetUnbound));

        let mut wrong_profile = evidence();
        wrong_profile.target.profile = Some("another-profile".into());
        assert_eq!(evaluate(&wrong_profile), Err(Rejection::TargetUnbound));
    }

    #[test]
    fn inventory_requires_two_identical_complete_idle_reads() {
        let mut incomplete = evidence();
        incomplete.inventory_before.complete = None;
        incomplete.inventory_after.complete = None;
        assert_eq!(evaluate(&incomplete), Err(Rejection::InventoryIncomplete));

        let mut changed = evidence();
        changed.inventory_after = empty_inventory();
        assert_eq!(evaluate(&changed), Err(Rejection::InventoryUnstable));

        for thread in [
            ThreadEvidence {
                status: Some(ThreadStatus::Active),
                ..idle_thread()
            },
            ThreadEvidence {
                status: Some(ThreadStatus::Unknown),
                ..idle_thread()
            },
            ThreadEvidence {
                requests: Some(RequestState::CompleteWithRequests),
                ..idle_thread()
            },
            ThreadEvidence {
                requests: Some(RequestState::Unknown),
                ..idle_thread()
            },
            ThreadEvidence {
                active_flags: None,
                ..idle_thread()
            },
            ThreadEvidence {
                active_turns: Some(1),
                ..idle_thread()
            },
            ThreadEvidence {
                background: Some(BackgroundState::Incomplete),
                ..idle_thread()
            },
            ThreadEvidence {
                background: Some(BackgroundState::CompleteWithTasks),
                ..idle_thread()
            },
            ThreadEvidence {
                background: Some(BackgroundState::Unknown),
                ..idle_thread()
            },
            ThreadEvidence {
                goal: Some(GoalState::Unknown),
                ..idle_thread()
            },
            ThreadEvidence {
                goal: Some(GoalState::Active),
                ..idle_thread()
            },
        ] {
            let mut sample = evidence();
            let threads = sample.inventory_before.threads.as_mut().unwrap();
            threads.insert("thread-fixture".into(), thread);
            sample.inventory_after = sample.inventory_before.clone();
            assert_eq!(evaluate(&sample), Err(Rejection::InventoryIncomplete));
        }

        for goal in [
            GoalState::Paused,
            GoalState::Blocked,
            GoalState::UsageLimited,
            GoalState::BudgetLimited,
            GoalState::Complete,
        ] {
            let mut sample = evidence();
            let threads = sample.inventory_before.threads.as_mut().unwrap();
            threads.insert(
                "thread-fixture".into(),
                ThreadEvidence {
                    goal: Some(goal),
                    ..idle_thread()
                },
            );
            sample.inventory_after = sample.inventory_before.clone();
            assert!(evaluate(&sample).is_ok());
        }
    }
}
