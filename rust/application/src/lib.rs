pub mod cli_release;
mod codec;
pub mod compaction;
pub mod display_metadata;
pub mod identity;
pub mod normalization;
pub mod organization;
pub mod pins;
pub mod question_skips;

pub use compaction::{CompactCommands, CompactionReceipt, CompactionStatus};
pub use display_metadata::{
    DisplayChange, DisplayChangeKind, DisplayGroupItem, DisplayMetadata, DisplaySnapshot,
    NativeRenameDispatchOutcome, NativeRenameResult, NativeTitleObservation, RenameCommands,
    SessionDisplayRow, confirm_native_title,
};
pub use identity::{ProjectRootFlavor, ProjectRootKey, project_root_key, same_cwd, same_rpc_cwd};
pub use normalization::{
    CatalogModelEntry, ContextUsageSummary, CreationModelCatalog, CreationModelRequest,
    DesktopFileAttachment, QuestionReply, RecordedTurnLabel, ValidatedCreationModel,
    async_question_id, attachment_prompt, desktop_file_attachments, is_transient_turn_failure,
    normalize_context_usage, normalize_permission_mode, normalize_reasoning_summary,
    question_replies, resolve_turn_model_and_effort, user_display_text, validate_creation_model,
};
pub use organization::{
    NativeListPage, NativeSidebarRpc, NativeThreadSummary, OrganizationChoice,
    OrganizationCommandInput, OrganizationCommands, OrganizationKind, OrganizationMutation,
    OrganizationNotSent, OrganizationSnapshot, ThreadExecutionIdentity, organization,
    validate_change,
};
pub use pins::{
    MAX_PIN_REVISION, PinResult, PinSyncVersion, SessionPins, paginate_with_bridge_pins,
};
pub use question_skips::{
    ASYNC_QUESTION_METHOD, PendingInteractionRequest, PendingQuestionItem, QuestionSkips,
    question_skip_key, question_skips_file_name,
};

use anyhow::{Result, ensure};
use async_trait::async_trait;
use bridge_domain::{
    CodexOwnerIdentity, Delivery, DiscoveryDiagnostics, History, HistoryDetail, HistoryPage,
    ModelCatalog, Operation, Page, Search, SessionObservation, SkillCatalog,
};
use std::sync::Arc;
use uuid::Uuid;

#[async_trait]
pub trait Library: Send + Sync {
    async fn list(&self, search: Search) -> Result<Page>;
    async fn history(&self, thread: Uuid, limit: u16) -> Result<History>;
    async fn subagents(
        &self,
        thread: Uuid,
        agent: Option<Uuid>,
    ) -> Result<bridge_domain::subagents::Subagents>;
    async fn history_page(
        &self,
        thread: Uuid,
        before: Option<String>,
        limit: u16,
    ) -> Result<HistoryPage>;
    async fn history_detail(
        &self,
        thread: Uuid,
        key: String,
        version: String,
        offset: usize,
    ) -> Result<HistoryDetail>;
    async fn history_file_patch(
        &self,
        _thread: Uuid,
        _request: bridge_domain::HistoryFileRequest,
    ) -> Result<bridge_domain::HistoryFilePatch> {
        anyhow::bail!("history file patches unavailable")
    }
}

#[async_trait]
pub trait ModelCatalogReader: Send + Sync {
    async fn models(&self, thread: Uuid) -> Result<ModelCatalog>;
}

#[async_trait]
pub trait SkillCatalogReader: Send + Sync {
    async fn skills(
        &self,
        thread: Uuid,
        query: String,
        offset: u32,
        limit: u16,
        ids: Vec<String>,
        refresh: bool,
    ) -> Result<SkillCatalog>;
}

#[async_trait]
pub trait SessionObserver: Send + Sync {
    async fn observe(&self, thread: Uuid) -> Result<SessionObservation>;

    async fn active_turn_id(&self, _thread: Uuid) -> Result<Option<String>> {
        anyhow::bail!("active turn observation is unavailable")
    }
}

#[async_trait]
pub trait DiscoveryDiagnosticsReader: Send + Sync {
    async fn discovery_diagnostics(&self, thread: Option<Uuid>) -> Result<DiscoveryDiagnostics>;
}

pub trait RemoteLibrary:
    Library + ModelCatalogReader + SessionObserver + DiscoveryDiagnosticsReader
{
}

impl<T: Library + ModelCatalogReader + SessionObserver + DiscoveryDiagnosticsReader> RemoteLibrary
    for T
{
}

#[async_trait]
pub trait RemoteTerminal: Send + Sync {
    async fn request(
        &mut self,
        action: bridge_domain::terminal::Action,
    ) -> Result<bridge_domain::terminal::Reply>;
    async fn close(&mut self) -> Result<()>;
}

#[async_trait]
pub trait RemoteLibraryFactory: Send + Sync {
    fn open(&self, alias: &str) -> Result<Arc<dyn RemoteLibrary>>;

    async fn terminal(&self, _alias: &str, _thread: Uuid) -> Result<Box<dyn RemoteTerminal>> {
        anyhow::bail!("remote terminal unavailable")
    }

    async fn claude_read(
        &self,
        _alias: &str,
        _target: String,
        _query: bridge_domain::claude::ClaudeRead,
    ) -> Result<bridge_domain::claude::ClaudePage> {
        anyhow::bail!("remote Claude history is unavailable")
    }

    fn helper_digest(&self) -> Option<&str> {
        None
    }
}

#[async_trait]
pub trait RemoteWriter: Send + Sync {
    async fn stop(&self, thread: Uuid, turn: String, request: Uuid) -> Result<Delivery>;
    async fn send_text(&self, thread: Uuid, request: Uuid, text: String) -> Result<Delivery>;
}

pub trait WslRemoteLibraryFactory: Send + Sync {
    fn open_wsl(
        &self,
        distribution: &str,
        user: &str,
        codex_home: &str,
    ) -> Result<Arc<dyn RemoteLibrary>>;
}

pub trait WslRemoteWriterFactory: Send + Sync {
    fn open_wsl_writer(
        &self,
        distribution: &str,
        user: &str,
        codex_home: &str,
    ) -> Result<Arc<dyn RemoteWriter>>;
}

#[async_trait]
pub trait WslDistributionInventory: Send + Sync {
    fn supported(&self) -> bool;
    async fn running_distributions(&self) -> Result<Vec<String>>;
}

pub trait Receipts: Send + Sync {
    fn reserve(
        &self,
        owner: &CodexOwnerIdentity,
        id: Uuid,
        operation: &Operation,
    ) -> Result<Option<Delivery>>;
    fn finish(&self, owner: &CodexOwnerIdentity, id: Uuid, outcome: Delivery) -> Result<()>;
}

#[derive(Debug)]
pub enum DispatchFailure {
    NotSent(anyhow::Error),
    Unknown(anyhow::Error),
}

#[async_trait]
pub trait LiveSession: Send + Sync {
    async fn owner(&self) -> Result<CodexOwnerIdentity>;
    async fn dispatch(
        &self,
        expected: &CodexOwnerIdentity,
        id: Uuid,
        operation: Operation,
    ) -> std::result::Result<Delivery, DispatchFailure>;
}

pub async fn submit(
    live: &dyn LiveSession,
    receipts: &dyn Receipts,
    expected: &CodexOwnerIdentity,
    id: Uuid,
    operation: Operation,
) -> Result<Delivery> {
    ensure!(!id.is_nil(), "invalid request identity");
    expected.validate()?;
    let operation = match operation {
        Operation::Rename { title } => {
            let title = title.trim().to_owned();
            ensure!(
                !title.is_empty()
                    && title.chars().count() <= 120
                    && !title.chars().any(char::is_control),
                "会话名称必须为 1 至 120 个字符且不能包含控制字符"
            );
            Operation::Rename { title }
        }
        Operation::Send {
            text,
            work_mode,
            mut skills,
            references,
            attachments,
        } => {
            ensure!(skills.len() <= 8, "最多选择 8 个 Skill");
            ensure!(attachments.len() <= 10, "每条消息最多添加 10 个不同附件");
            let mut attachment_ids = std::collections::HashSet::new();
            let mut attachment_bytes = 0_u64;
            for attachment in &attachments {
                ensure!(
                    uuid::Uuid::parse_str(&attachment.id).is_ok()
                        && attachment_ids.insert(attachment.id.as_str()),
                    "附件标识无效或重复"
                );
                ensure!(
                    attachment.path.starts_with('/')
                        || attachment.path.as_bytes().get(1) == Some(&b':'),
                    "附件路径无效"
                );
                ensure!(
                    attachment.sha256.len() == 64
                        && attachment
                            .sha256
                            .bytes()
                            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
                    "附件摘要无效"
                );
                ensure!(
                    attachment.size > 0 && attachment.size <= 20 * 1024 * 1024,
                    "附件大小无效"
                );
                attachment_bytes = attachment_bytes.saturating_add(attachment.size);
            }
            ensure!(
                attachment_bytes <= 100 * 1024 * 1024,
                "每条消息的附件总计不能超过 100 MB"
            );
            skills.sort();
            skills.dedup();
            Operation::Send {
                text,
                work_mode,
                skills,
                references,
                attachments,
            }
        }
        Operation::ContinueTask { turn } => {
            ensure!(
                bridge_domain::valid_codex_turn_id(&turn),
                "invalid continuation target"
            );
            Operation::ContinueTask { turn }
        }
        Operation::AnswerAsyncQuestion {
            request_id,
            question_ids,
            answers,
        } => {
            ensure!(
                !request_id.trim().is_empty()
                    && request_id.len() <= 1_024
                    && !request_id.chars().any(char::is_control),
                "异步问题请求标识无效"
            );
            ensure!(
                !question_ids.is_empty() && question_ids.len() <= 32,
                "异步问题集合无效"
            );
            let unique_ids = question_ids
                .iter()
                .collect::<std::collections::HashSet<_>>();
            ensure!(
                unique_ids.len() == question_ids.len()
                    && question_ids.iter().all(|id| {
                        !id.trim().is_empty()
                            && id.len() <= 512
                            && !id.chars().any(char::is_control)
                    }),
                "异步问题标识无效或重复"
            );
            ensure!(
                answers.len() == question_ids.len()
                    && question_ids.iter().all(|id| answers.contains_key(id)),
                "请回答所有当前问题"
            );
            ensure!(
                answers.values().all(|answer| {
                    !answer.trim().is_empty() && answer.chars().count() <= 20_000
                }),
                "每个异步问题答案必须为 1 至 20,000 个字符"
            );
            Operation::AnswerAsyncQuestion {
                request_id,
                question_ids,
                answers,
            }
        }
        operation => operation,
    };
    ensure!(live.owner().await? == *expected, "session owner changed");
    if let Some(previous) = receipts.reserve(expected, id, &operation)? {
        return Ok(previous);
    }
    let outcome = match live.dispatch(expected, id, operation).await {
        Ok(outcome) => outcome,
        Err(DispatchFailure::NotSent(_)) => Delivery::Rejected,
        Err(DispatchFailure::Unknown(_)) => Delivery::Unknown,
    };
    if outcome != Delivery::Unknown {
        receipts.finish(expected, id, outcome)?;
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bridge_domain::{
        CanonicalPath, CodexOwnerIdentity, DaemonProcessIdentity, Delivery, PathFlavor,
        RuntimeOwnerIdentity, RuntimeSocketIdentity, Source, ThreadProvenance,
    };
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    struct FakeLive {
        owner: Mutex<CodexOwnerIdentity>,
        deliveries: Mutex<Vec<std::result::Result<Delivery, DispatchFailure>>>,
        dispatches: AtomicUsize,
    }

    #[async_trait]
    impl LiveSession for FakeLive {
        async fn owner(&self) -> Result<CodexOwnerIdentity> {
            Ok(self.owner.lock().unwrap().clone())
        }

        async fn dispatch(
            &self,
            expected: &CodexOwnerIdentity,
            _id: Uuid,
            _operation: Operation,
        ) -> std::result::Result<Delivery, DispatchFailure> {
            if *self.owner.lock().unwrap() != *expected {
                return Err(DispatchFailure::NotSent(anyhow::anyhow!(
                    "session owner changed"
                )));
            }
            self.dispatches.fetch_add(1, Ordering::SeqCst);
            self.deliveries.lock().unwrap().remove(0)
        }
    }

    #[derive(Default)]
    struct FakeReceipts {
        outcomes: Mutex<std::collections::HashMap<Uuid, Delivery>>,
        operations: Mutex<Vec<Operation>>,
        reservations: AtomicUsize,
        finishes: AtomicUsize,
    }

    impl Receipts for FakeReceipts {
        fn reserve(
            &self,
            _owner: &CodexOwnerIdentity,
            id: Uuid,
            operation: &Operation,
        ) -> Result<Option<Delivery>> {
            self.reservations.fetch_add(1, Ordering::SeqCst);
            self.operations.lock().unwrap().push(operation.clone());
            let mut outcomes = self.outcomes.lock().unwrap();
            match outcomes.entry(id) {
                std::collections::hash_map::Entry::Occupied(previous) => Ok(Some(*previous.get())),
                std::collections::hash_map::Entry::Vacant(pending) => {
                    pending.insert(Delivery::Unknown);
                    Ok(None)
                }
            }
        }

        fn finish(&self, _owner: &CodexOwnerIdentity, id: Uuid, outcome: Delivery) -> Result<()> {
            self.finishes.fetch_add(1, Ordering::SeqCst);
            self.outcomes.lock().unwrap().insert(id, outcome);
            Ok(())
        }
    }

    fn owner() -> CodexOwnerIdentity {
        let path = |value: &str| CanonicalPath::new(value, PathFlavor::Posix).unwrap();
        let executable = path("/home/fixture/.codex/codex");
        let home = path("/home/fixture/.codex");
        let socket = path("/home/fixture/.codex/app-server-control/app-server-control.sock");
        CodexOwnerIdentity {
            thread: ThreadProvenance {
                thread_id: Uuid::from_u128(1),
                source: Source::Cli,
                provider: "openai".into(),
                cwd: path("/work/project"),
            },
            runtime: RuntimeOwnerIdentity {
                codex_home: home,
                selected_executable: executable.clone(),
                selected_version: "1.0.0".into(),
                daemon: DaemonProcessIdentity {
                    pid: 4321,
                    creation_token: "creation-1".into(),
                    image: executable,
                    user_identity: "S-1-5-21-fixture".into(),
                },
                socket: RuntimeSocketIdentity {
                    path: socket,
                    peer_pid: 4321,
                }
                .into(),
            },
            proxy_generation: 7,
        }
    }

    fn operation() -> Operation {
        Operation::Send {
            text: "fixture prompt".into(),
            work_mode: None,
            skills: vec![],
            references: vec![],
            attachments: vec![],
        }
    }

    fn async_question_operation(
        question_ids: Vec<String>,
        answers: std::collections::BTreeMap<String, String>,
    ) -> Operation {
        Operation::AnswerAsyncQuestion {
            request_id: "async:turn:item".into(),
            question_ids,
            answers,
        }
    }

    #[tokio::test]
    async fn async_question_answers_require_exact_nonempty_bounded_values_before_reservation() {
        let first = "[\"request_user_input_async\",\"item\",0]".to_owned();
        let second = "[\"request_user_input_async\",\"item\",1]".to_owned();
        let invalid = [
            async_question_operation(
                vec![first.clone(), second.clone()],
                std::collections::BTreeMap::from([(first.clone(), "one".into())]),
            ),
            async_question_operation(
                vec![first.clone()],
                std::collections::BTreeMap::from([
                    (first.clone(), "one".into()),
                    (second.clone(), "two".into()),
                ]),
            ),
            async_question_operation(
                vec![first.clone()],
                std::collections::BTreeMap::from([(first.clone(), "  ".into())]),
            ),
            async_question_operation(
                vec![first.clone()],
                std::collections::BTreeMap::from([(first.clone(), "x".repeat(20_001))]),
            ),
        ];
        for operation in invalid {
            let live = FakeLive {
                owner: Mutex::new(owner()),
                deliveries: Mutex::new(vec![Ok(Delivery::Accepted)]),
                dispatches: AtomicUsize::new(0),
            };
            let receipts = FakeReceipts::default();
            assert!(
                submit(&live, &receipts, &owner(), Uuid::new_v4(), operation)
                    .await
                    .is_err()
            );
            assert_eq!(receipts.reservations.load(Ordering::SeqCst), 0);
            assert_eq!(live.dispatches.load(Ordering::SeqCst), 0);
        }
    }

    #[tokio::test]
    async fn owner_change_is_rejected_before_reserving_or_dispatching() -> Result<()> {
        let mut current = owner();
        current.proxy_generation += 1;
        let live = FakeLive {
            owner: Mutex::new(current),
            deliveries: Mutex::new(vec![Ok(Delivery::Accepted)]),
            dispatches: AtomicUsize::new(0),
        };
        let receipts = FakeReceipts::default();

        assert!(
            submit(&live, &receipts, &owner(), Uuid::new_v4(), operation())
                .await
                .is_err()
        );
        assert_eq!(receipts.reservations.load(Ordering::SeqCst), 0);
        assert_eq!(live.dispatches.load(Ordering::SeqCst), 0);
        Ok(())
    }

    #[tokio::test]
    async fn known_terminal_receipt_does_not_dispatch_again() -> Result<()> {
        let live = FakeLive {
            owner: Mutex::new(owner()),
            deliveries: Mutex::new(vec![Ok(Delivery::Accepted)]),
            dispatches: AtomicUsize::new(0),
        };
        let receipts = FakeReceipts::default();
        let id = Uuid::new_v4();
        receipts
            .outcomes
            .lock()
            .unwrap()
            .insert(id, Delivery::Accepted);

        assert_eq!(
            submit(&live, &receipts, &owner(), id, operation()).await?,
            Delivery::Accepted
        );
        assert_eq!(live.dispatches.load(Ordering::SeqCst), 0);
        assert_eq!(receipts.finishes.load(Ordering::SeqCst), 0);
        Ok(())
    }

    #[tokio::test]
    async fn send_skills_are_sorted_and_deduplicated_before_receipt_reservation() -> Result<()> {
        let live = FakeLive {
            owner: Mutex::new(owner()),
            deliveries: Mutex::new(vec![Ok(Delivery::Accepted)]),
            dispatches: AtomicUsize::new(0),
        };
        let receipts = FakeReceipts::default();

        assert_eq!(
            submit(
                &live,
                &receipts,
                &owner(),
                Uuid::new_v4(),
                Operation::Send {
                    text: "hello".into(),
                    work_mode: None,
                    skills: vec!["b".into(), "a".into(), "b".into()],
                    references: vec![],
                    attachments: vec![],
                },
            )
            .await?,
            Delivery::Accepted
        );
        assert!(matches!(
            receipts.operations.lock().unwrap().as_slice(),
            [Operation::Send { skills, .. }] if skills == &["a", "b"]
        ));
        Ok(())
    }

    #[tokio::test]
    async fn send_references_remain_bound_to_the_reserved_operation() -> Result<()> {
        let live = FakeLive {
            owner: Mutex::new(owner()),
            deliveries: Mutex::new(vec![Ok(Delivery::Accepted)]),
            dispatches: AtomicUsize::new(0),
        };
        let receipts = FakeReceipts::default();
        let reference = bridge_domain::WorkspaceReference {
            name: "brief.txt".into(),
            path: "/work/project/brief.txt".into(),
            kind: "file".into(),
            size: Some(5),
            image: None,
        };

        assert_eq!(
            submit(
                &live,
                &receipts,
                &owner(),
                Uuid::new_v4(),
                Operation::Send {
                    text: "inspect".into(),
                    work_mode: None,
                    skills: vec![],
                    references: vec![reference.clone()],
                    attachments: vec![],
                },
            )
            .await?,
            Delivery::Accepted
        );
        assert!(matches!(
            receipts.operations.lock().unwrap().as_slice(),
            [Operation::Send { references, .. }] if references == &[reference]
        ));
        Ok(())
    }

    #[tokio::test]
    async fn unknown_outcome_remains_pending_and_is_never_replayed() -> Result<()> {
        let live = FakeLive {
            owner: Mutex::new(owner()),
            deliveries: Mutex::new(vec![Err(DispatchFailure::Unknown(anyhow::anyhow!(
                "response lost"
            )))]),
            dispatches: AtomicUsize::new(0),
        };
        let receipts = FakeReceipts::default();
        let id = Uuid::new_v4();

        assert_eq!(
            submit(&live, &receipts, &owner(), id, operation()).await?,
            Delivery::Unknown
        );
        assert_eq!(
            submit(&live, &receipts, &owner(), id, operation()).await?,
            Delivery::Unknown
        );
        assert_eq!(live.dispatches.load(Ordering::SeqCst), 1);
        assert_eq!(receipts.finishes.load(Ordering::SeqCst), 0);
        Ok(())
    }

    #[tokio::test]
    async fn unknown_rename_outcome_is_not_dispatched_again() -> Result<()> {
        let live = FakeLive {
            owner: Mutex::new(owner()),
            deliveries: Mutex::new(vec![Err(DispatchFailure::Unknown(anyhow::anyhow!(
                "thread/name/set response lost"
            )))]),
            dispatches: AtomicUsize::new(0),
        };
        let receipts = FakeReceipts::default();
        let id = Uuid::new_v4();
        let rename = Operation::Rename {
            title: "  Release notes  ".into(),
        };

        assert_eq!(
            submit(&live, &receipts, &owner(), id, rename.clone()).await?,
            Delivery::Unknown
        );
        assert_eq!(
            submit(&live, &receipts, &owner(), id, rename).await?,
            Delivery::Unknown
        );
        assert_eq!(live.dispatches.load(Ordering::SeqCst), 1);
        assert_eq!(receipts.finishes.load(Ordering::SeqCst), 0);
        assert!(receipts.operations.lock().unwrap().iter().all(|operation| {
            matches!(operation, Operation::Rename { title } if title == "Release notes")
        }));
        Ok(())
    }

    #[tokio::test]
    async fn invalid_rename_title_is_rejected_before_reservation() {
        let too_long = "x".repeat(121);
        for title in ["", " \t ", "bad\nname", too_long.as_str()] {
            let live = FakeLive {
                owner: Mutex::new(owner()),
                deliveries: Mutex::new(vec![Ok(Delivery::Accepted)]),
                dispatches: AtomicUsize::new(0),
            };
            let receipts = FakeReceipts::default();
            assert!(
                submit(
                    &live,
                    &receipts,
                    &owner(),
                    Uuid::new_v4(),
                    Operation::Rename {
                        title: title.into()
                    },
                )
                .await
                .is_err()
            );
            assert_eq!(receipts.reservations.load(Ordering::SeqCst), 0);
            assert_eq!(live.dispatches.load(Ordering::SeqCst), 0);
        }
    }

    #[tokio::test]
    async fn known_not_sent_failure_is_terminal_and_not_dispatched_again() -> Result<()> {
        let live = FakeLive {
            owner: Mutex::new(owner()),
            deliveries: Mutex::new(vec![Err(DispatchFailure::NotSent(anyhow::anyhow!(
                "thread became active"
            )))]),
            dispatches: AtomicUsize::new(0),
        };
        let receipts = FakeReceipts::default();
        let id = Uuid::new_v4();

        assert_eq!(
            submit(&live, &receipts, &owner(), id, operation()).await?,
            Delivery::Rejected
        );
        assert_eq!(
            submit(&live, &receipts, &owner(), id, operation()).await?,
            Delivery::Rejected
        );
        assert_eq!(live.dispatches.load(Ordering::SeqCst), 1);
        assert_eq!(receipts.finishes.load(Ordering::SeqCst), 1);
        Ok(())
    }
}
