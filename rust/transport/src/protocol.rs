use crate::{ClaudeRead, ClaudeSnapshot, CreationQuery, CreationReply, RemoteCreator};
use anyhow::{Context, Result, ensure};
use bridge_app::{RemoteLibrary, RemoteWriter};
use bridge_domain::{
    Delivery, DiscoveryDiagnostics, DiscoveryPhase, DiscoveryReason, History, HistoryDetail,
    HistoryPage, ModelCatalog, Page, Search, SessionObservation, WslProvider,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::timeout;
use uuid::Uuid;

const VERSION: u16 = 16;
const RESPONSE_LIMIT: u32 = 16 * 1024 * 1024;
const REQUEST_LIMIT: u32 = 64 * 1024;
const MAX_SEND_TEXT_BYTES: usize = 30 * 1024;

mod claude_control;
pub use claude_control::{ClaudeChannel, serve_claude_control};
mod terminal;
pub use terminal::{TerminalChannel, serve_terminal};

#[derive(Deserialize, Serialize)]
#[serde(
    tag = "method",
    content = "params",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum Query {
    Hello,
    ClaudeRead {
        target: String,
        query: ClaudeRead,
    },
    Creation {
        target: [u8; 32],
        operation: CreationQuery,
    },
    WslProfile {
        provider: WslProvider,
        operation: WslProfileOperation,
    },
    List(Search),
    History {
        thread: Uuid,
        limit: u16,
    },
    Subagents {
        thread: Uuid,
        agent: Option<Uuid>,
    },
    ModelCatalog {
        thread: Uuid,
    },
    HistoryPage {
        thread: Uuid,
        before: Option<String>,
        limit: u16,
    },
    HistoryDetail {
        thread: Uuid,
        key: String,
        version: String,
        offset: usize,
    },
    HistoryFilePatch {
        thread: Uuid,
        request: bridge_domain::HistoryFileRequest,
    },
    DiscoveryDiagnostics {
        thread: Option<Uuid>,
    },
    Observe {
        thread: Uuid,
    },
    ActiveTurn {
        thread: Uuid,
    },
    Stop {
        thread: Uuid,
        turn: String,
        request: Uuid,
    },
    Send {
        thread: Uuid,
        request: Uuid,
        text: String,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(
    tag = "kind",
    content = "result",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum Response {
    ClaudeRead(ClaudeSnapshot),
    Creation(CreationReply),
    Hello {
        os: String,
        arch: String,
        version: String,
    },
    WslProfile(WslProfileProof),
    List(Page),
    History(History),
    Subagents(bridge_domain::subagents::Subagents),
    ModelCatalog(ModelCatalog),
    HistoryPage(HistoryPage),
    HistoryDetail(HistoryDetail),
    HistoryFilePatch(bridge_domain::HistoryFilePatch),
    DiscoveryDiagnostics(DiscoveryDiagnostics),
    Observe(SessionObservation),
    ActiveTurn {
        thread: Uuid,
        turn: Option<String>,
    },
    Delivery(Delivery),
    Unavailable,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WslProfileProof {
    pub provider: WslProvider,
    pub user: String,
    pub directory: String,
    pub windows_directory: String,
    pub accounts: Option<WslAccounts>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum WslProfileOperation {
    Register,
    List,
    Models {
        id: String,
        expected_revision: String,
        refresh: bool,
    },
    Change {
        expected_revision: String,
        change: WslAccountChange,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(
    tag = "operation",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum WslAccountChange {
    ImportCurrent {
        expected_identity: String,
    },
    Switch {
        id: String,
        expected_identity: String,
    },
    SaveApi {
        id: Option<String>,
        name: String,
        model: String,
        base_url: String,
        api_key: String,
        auth_scheme: String,
    },
    Rename {
        id: String,
        name: String,
    },
    Delete {
        id: String,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WslAccounts {
    pub revision: String,
    pub rows: Vec<WslAccountSummary>,
    pub identity: Option<String>,
    pub can_capture: bool,
    pub switch_blocker: Option<WslSwitchBlocker>,
    pub restore_only: bool,
    pub catalog: Option<WslCatalog>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum WslCatalog {
    Ready(Vec<bridge_domain::Model>),
    Unavailable,
    Changed,
}

#[derive(Clone, Copy, Deserialize, Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum WslSwitchBlocker {
    Managed,
    Changed,
    Running,
    Override,
    Pending,
    Unknown,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum WslAccountSummary {
    Native {
        active: bool,
    },
    Api {
        id: String,
        name: String,
        model: String,
        base_url: Option<String>,
        auth_scheme: Option<String>,
        model_identity: String,
        active: bool,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Frame<Body> {
    version: u16,
    id: Uuid,
    body: Body,
}

async fn receive<Body: DeserializeOwned>(
    stream: &mut (impl AsyncRead + Unpin),
    maximum: u32,
) -> Result<Option<Frame<Body>>> {
    let mut length = [0u8; 4];
    if stream.read(&mut length[..1]).await? == 0 {
        return Ok(None);
    }
    stream.read_exact(&mut length[1..]).await?;
    let length = u32::from_be_bytes(length);
    ensure!(
        (1..=maximum).contains(&length),
        "invalid remote frame length"
    );
    let mut bytes = vec![0; length as usize];
    stream.read_exact(&mut bytes).await?;
    let frame: Frame<Body> = serde_json::from_slice(&bytes)?;
    ensure!(
        frame.version == VERSION && !frame.id.is_nil(),
        "incompatible remote protocol"
    );
    Ok(Some(frame))
}

async fn send<Body: Serialize>(
    output: &mut (impl AsyncWrite + Unpin),
    id: Uuid,
    body: Body,
    maximum: u32,
) -> Result<()> {
    let bytes = serde_json::to_vec(&Frame {
        version: VERSION,
        id,
        body,
    })?;
    ensure!(bytes.len() <= maximum as usize, "remote frame too large");
    output.write_u32(bytes.len() as u32).await?;
    output.write_all(&bytes).await?;
    output.flush().await?;
    Ok(())
}

fn hello() -> Response {
    Response::Hello {
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        version: env!("CARGO_PKG_VERSION").into(),
    }
}

// Each one-shot helper performs Hello and exactly one request. The callback
// provided by its executable mode determines which operation it may handle.
async fn serve_once(
    mut input: impl AsyncRead + Unpin,
    mut output: impl AsyncWrite + Unpin,
    handle: impl AsyncFnOnce(Query) -> Result<Response>,
) -> Result<()> {
    timeout(Duration::from_secs(20), async {
        let first = receive::<Query>(&mut input, REQUEST_LIMIT)
            .await?
            .context("missing hello")?;
        ensure!(matches!(first.body, Query::Hello), "expected hello");
        send(&mut output, first.id, hello(), RESPONSE_LIMIT).await?;
        let frame = receive::<Query>(&mut input, REQUEST_LIMIT)
            .await?
            .context("missing probe")?;
        let reply = handle(frame.body).await?;
        send(&mut output, frame.id, reply, RESPONSE_LIMIT).await
    })
    .await?
}

pub async fn serve_wsl_profile(
    input: impl AsyncRead + Unpin,
    output: impl AsyncWrite + Unpin,
    probe: impl AsyncFnOnce(WslProvider, WslProfileOperation) -> Result<WslProfileProof>,
) -> Result<()> {
    serve_once(input, output, async move |body| {
        let Query::WslProfile {
            provider,
            operation,
        } = body
        else {
            anyhow::bail!("expected WSL profile probe");
        };
        Ok(probe(provider, operation)
            .await
            .map(Response::WslProfile)
            .unwrap_or(Response::Unavailable))
    })
    .await
}

pub async fn serve_claude_history(
    input: impl AsyncRead + Unpin,
    output: impl AsyncWrite + Unpin,
    read: impl AsyncFnOnce(String, ClaudeRead) -> Result<ClaudeSnapshot>,
) -> Result<()> {
    serve_once(input, output, async move |body| {
        let Query::ClaudeRead { target, query } = body else {
            anyhow::bail!("expected saved Claude history request");
        };
        crate::claude::validate_request(&query, &target)?;
        Ok(read(target, query)
            .await
            .map(Response::ClaudeRead)
            .unwrap_or(Response::Unavailable))
    })
    .await
}

pub async fn serve(
    input: impl AsyncRead + Unpin,
    output: impl AsyncWrite + Unpin,
    library: &dyn RemoteLibrary,
) -> Result<()> {
    serve_with_writer(input, output, library, None).await
}

pub async fn serve_with_writer(
    input: impl AsyncRead + Unpin,
    output: impl AsyncWrite + Unpin,
    library: &dyn RemoteLibrary,
    writer: Option<&dyn RemoteWriter>,
) -> Result<()> {
    serve_with_creator(input, output, library, writer, None).await
}

pub async fn serve_with_creator(
    mut input: impl AsyncRead + Unpin,
    mut output: impl AsyncWrite + Unpin,
    library: &dyn RemoteLibrary,
    writer: Option<&dyn RemoteWriter>,
    creator: Option<&dyn RemoteCreator>,
) -> Result<()> {
    while let Some(frame) = timeout(
        Duration::from_secs(120),
        receive::<Query>(&mut input, REQUEST_LIMIT),
    )
    .await??
    {
        let reply = match frame.body {
            Query::Hello => hello(),
            Query::Creation { target, operation } => match creator {
                Some(creator) if operation.validate().is_ok() => creator
                    .creation(target, operation)
                    .await
                    .map(Response::Creation)
                    .unwrap_or(Response::Unavailable),
                _ => Response::Unavailable,
            },
            Query::WslProfile { .. } | Query::ClaudeRead { .. } => Response::Unavailable,
            Query::List(options) => library
                .list(options)
                .await
                .map(Response::List)
                .unwrap_or(Response::Unavailable),
            Query::History { thread, limit } => library
                .history(thread, limit)
                .await
                .map(Response::History)
                .unwrap_or(Response::Unavailable),
            Query::Subagents { thread, agent } => library
                .subagents(thread, agent)
                .await
                .map(Response::Subagents)
                .unwrap_or(Response::Unavailable),
            Query::ModelCatalog { thread } => library
                .models(thread)
                .await
                .map(Response::ModelCatalog)
                .unwrap_or(Response::Unavailable),
            Query::HistoryPage {
                thread,
                before,
                limit,
            } => library
                .history_page(thread, before, limit)
                .await
                .map(Response::HistoryPage)
                .unwrap_or(Response::Unavailable),
            Query::HistoryDetail {
                thread,
                key,
                version,
                offset,
            } => library
                .history_detail(thread, key, version, offset)
                .await
                .map(Response::HistoryDetail)
                .unwrap_or(Response::Unavailable),
            Query::HistoryFilePatch { thread, request } => {
                if thread.is_nil() || !request.validate() {
                    Response::Unavailable
                } else {
                    library
                        .history_file_patch(thread, request)
                        .await
                        .map(Response::HistoryFilePatch)
                        .unwrap_or(Response::Unavailable)
                }
            }
            Query::DiscoveryDiagnostics { thread } => {
                let diagnostics =
                    library
                        .discovery_diagnostics(thread)
                        .await
                        .unwrap_or_else(|_| {
                            DiscoveryDiagnostics::unavailable(
                                DiscoveryPhase::Store,
                                DiscoveryReason::StoreReadFailed,
                            )
                        });
                Response::DiscoveryDiagnostics(diagnostics)
            }
            Query::Observe { thread } => library
                .observe(thread)
                .await
                .and_then(|observation| sanitize_remote_observation(thread, observation))
                .map(Response::Observe)
                .unwrap_or(Response::Unavailable),
            Query::ActiveTurn { thread } => match library.active_turn_id(thread).await {
                Ok(turn) if !thread.is_nil() && turn.as_deref().is_none_or(valid_turn_id) => {
                    Response::ActiveTurn { thread, turn }
                }
                _ => Response::Unavailable,
            },
            Query::Stop {
                thread,
                turn,
                request,
            } => match writer {
                Some(writer) => writer
                    .stop(thread, turn, request)
                    .await
                    .map(Response::Delivery)
                    .unwrap_or(Response::Unavailable),
                None => Response::Unavailable,
            },
            Query::Send {
                thread,
                request,
                text,
            } => match writer {
                Some(writer)
                    if !thread.is_nil()
                        && !request.is_nil()
                        && !text.trim().is_empty()
                        && text.len() <= MAX_SEND_TEXT_BYTES
                        && !text.chars().any(|character| {
                            character.is_control() && !matches!(character, '\n' | '\t')
                        }) =>
                {
                    writer
                        .send_text(thread, request, text)
                        .await
                        .map(Response::Delivery)
                        .unwrap_or(Response::Unavailable)
                }
                _ => Response::Unavailable,
            },
        };
        timeout(
            Duration::from_secs(10),
            send(&mut output, frame.id, reply, RESPONSE_LIMIT),
        )
        .await??;
    }
    Ok(())
}

fn valid_turn_id(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 256 && !value.chars().any(char::is_control)
}

fn sanitize_remote_observation(
    thread: Uuid,
    observation: SessionObservation,
) -> Result<SessionObservation> {
    if !observation.loaded {
        let reason = match observation.reason.as_deref() {
            Some("runtimeNotRunning") => "runtimeNotRunning",
            Some("notLoaded") | None => "notLoaded",
            _ => anyhow::bail!("remote observation returned an unsupported state"),
        };
        return Ok(SessionObservation::not_loaded(reason));
    }
    ensure!(
        observation.thread_id == Some(thread),
        "remote observation returned a different thread"
    );
    // The local Codex reader can verify its own daemon. Only the helper may
    // use that proof. The wire projection below always discards it.
    ensure!(
        observation.owner_verified != Some(true)
            || observation
                .proxy_generation
                .is_some_and(|generation| generation > 0),
        "verified local owner has no proxy generation"
    );
    ensure!(
        observation.reason.is_none()
            && observation.source.is_some()
            && observation
                .provider
                .as_deref()
                .is_some_and(|provider| !provider.trim().is_empty())
            && observation
                .cwd
                .as_deref()
                .is_some_and(|cwd| !cwd.trim().is_empty()),
        "remote observation metadata is incomplete"
    );
    Ok(SessionObservation {
        loaded: true,
        reason: None,
        thread_id: Some(thread),
        source: observation.source,
        provider: observation.provider,
        cwd: observation.cwd,
        proxy_generation: None,
        owner_verified: Some(false),
        status: observation.status,
    })
}

pub async fn exchange(
    input: &mut (impl AsyncRead + Unpin),
    output: &mut (impl AsyncWrite + Unpin),
    query: Query,
) -> Result<Response> {
    let deadline = if matches!(query, Query::Creation { .. }) {
        120
    } else {
        15
    };
    timeout(Duration::from_secs(deadline), async {
        let id = Uuid::new_v4();
        send(output, id, query, REQUEST_LIMIT).await?;
        let frame = receive::<Response>(input, RESPONSE_LIMIT)
            .await?
            .context("remote helper closed")?;
        ensure!(id == frame.id, "wrong response id");
        Ok(frame.body)
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;
    use bridge_app::{DiscoveryDiagnosticsReader, Library, ModelCatalogReader, SessionObserver};
    use bridge_domain::{
        DiscoveryCounts, DiscoveryHomeSource, DiscoveryReadState, DiscoverySchema, DiscoveryTarget,
        FastMode, Model, ModelSource, SessionObservation, Source,
    };
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };

    struct FakeLibrary {
        calls: Arc<Mutex<Vec<Uuid>>>,
        diagnostics_calls: Arc<Mutex<Vec<Option<Uuid>>>>,
        unavailable: Arc<AtomicBool>,
    }

    impl FakeLibrary {
        fn catalog() -> ModelCatalog {
            ModelCatalog {
                kind: "models".into(),
                models: vec![Model {
                    id: "xmy:日卡/deepseek-v4.1-flash".into(),
                    name: "DeepSeek Flash (日卡)".into(),
                    description: String::new(),
                    efforts: vec!["high".into()],
                    default_effort: Some("high".into()),
                    is_default: true,
                    fast_tier: None,
                    default_service_tier: None,
                }],
                model_source: ModelSource::Magpie,
                current_model: Some("xmy:日卡/deepseek-v4.1-flash".into()),
                current_effort: Some("high".into()),
                model_error: None,
                fast_mode: FastMode { allowed: false },
            }
        }

        fn diagnostics(thread: Option<Uuid>) -> DiscoveryDiagnostics {
            DiscoveryDiagnostics::completed(
                DiscoveryHomeSource::Provided,
                DiscoveryCounts {
                    desktop: 3,
                    cli: 2,
                    ide: 1,
                    other: 1,
                    subagent: 1,
                    visible: 4,
                    archived: 2,
                },
                DiscoverySchema {
                    originator: true,
                    source: true,
                    thread_source: true,
                    rollout_path: true,
                },
                thread.map(|_| DiscoveryTarget {
                    found: false,
                    origin: None,
                    archived: None,
                    reason: DiscoveryReason::Missing,
                    read: DiscoveryReadState::Unavailable,
                }),
            )
        }
    }

    #[async_trait::async_trait]
    impl Library for FakeLibrary {
        async fn subagents(
            &self,
            _thread: Uuid,
            _agent: Option<Uuid>,
        ) -> Result<bridge_domain::subagents::Subagents> {
            anyhow::bail!("unused")
        }

        async fn list(&self, _search: Search) -> Result<Page> {
            anyhow::bail!("unused")
        }

        async fn history(&self, _thread: Uuid, _limit: u16) -> Result<History> {
            anyhow::bail!("unused")
        }

        async fn history_page(
            &self,
            _thread: Uuid,
            _before: Option<String>,
            _limit: u16,
        ) -> Result<HistoryPage> {
            anyhow::bail!("unused")
        }

        async fn history_detail(
            &self,
            _thread: Uuid,
            _key: String,
            _version: String,
            _offset: usize,
        ) -> Result<HistoryDetail> {
            anyhow::bail!("unused")
        }
    }

    #[async_trait::async_trait]
    impl ModelCatalogReader for FakeLibrary {
        async fn models(&self, thread: Uuid) -> Result<ModelCatalog> {
            self.calls.lock().unwrap().push(thread);
            if self.unavailable.load(Ordering::Acquire) {
                anyhow::bail!("catalog unavailable")
            }
            Ok(Self::catalog())
        }
    }

    #[async_trait::async_trait]
    impl SessionObserver for FakeLibrary {
        async fn observe(&self, thread: Uuid) -> Result<SessionObservation> {
            if self.unavailable.load(Ordering::Acquire) {
                anyhow::bail!("observation unavailable")
            }
            Ok(SessionObservation {
                loaded: true,
                reason: None,
                thread_id: Some(thread),
                source: Some(Source::Cli),
                provider: Some("magpie".into()),
                cwd: Some("/remote/project".into()),
                proxy_generation: Some(42),
                owner_verified: Some(false),
                status: Some("idle".into()),
            })
        }

        async fn active_turn_id(&self, thread: Uuid) -> Result<Option<String>> {
            if self.unavailable.load(Ordering::Acquire) {
                anyhow::bail!("active turn unavailable")
            }
            anyhow::ensure!(!thread.is_nil(), "thread cannot be nil");
            Ok(Some("turn-current".into()))
        }
    }

    #[async_trait::async_trait]
    impl DiscoveryDiagnosticsReader for FakeLibrary {
        async fn discovery_diagnostics(
            &self,
            thread: Option<Uuid>,
        ) -> Result<DiscoveryDiagnostics> {
            self.diagnostics_calls.lock().unwrap().push(thread);
            if self.unavailable.load(Ordering::Acquire) {
                anyhow::bail!("private diagnostic failure at /remote/private/path")
            }
            Ok(Self::diagnostics(thread))
        }
    }

    struct FakeRemoteWriter {
        calls: Arc<Mutex<Vec<(Uuid, String, Uuid)>>>,
        send_calls: Arc<Mutex<Vec<(Uuid, Uuid, String)>>>,
    }

    #[async_trait::async_trait]
    impl RemoteWriter for FakeRemoteWriter {
        async fn stop(&self, thread: Uuid, turn: String, request: Uuid) -> Result<Delivery> {
            self.calls.lock().unwrap().push((thread, turn, request));
            Ok(Delivery::Accepted)
        }

        async fn send_text(&self, thread: Uuid, request: Uuid, text: String) -> Result<Delivery> {
            anyhow::ensure!(!thread.is_nil() && !request.is_nil() && text == "fixture message");
            self.send_calls
                .lock()
                .unwrap()
                .push((thread, request, text));
            Ok(Delivery::Accepted)
        }
    }

    fn fake_library() -> FakeLibrary {
        FakeLibrary {
            calls: Arc::new(Mutex::new(Vec::new())),
            diagnostics_calls: Arc::new(Mutex::new(Vec::new())),
            unavailable: Arc::new(AtomicBool::new(false)),
        }
    }

    #[tokio::test]
    async fn stop_query_is_forwarded_to_writer_with_typed_delivery() -> Result<()> {
        let thread = Uuid::new_v4();
        let turn = "turn-verified".to_owned();
        let request = Uuid::new_v4();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let writer = FakeRemoteWriter {
            calls: calls.clone(),
            send_calls: Arc::new(Mutex::new(Vec::new())),
        };
        let library = fake_library();
        let (client, server) = tokio::io::duplex(16 * 1024);
        let (mut client_reader, mut client_writer) = tokio::io::split(client);
        let (server_reader, server_writer) = tokio::io::split(server);
        let serving = tokio::spawn(async move {
            serve_with_writer(server_reader, server_writer, &library, Some(&writer)).await
        });

        assert!(matches!(
            exchange(
                &mut client_reader,
                &mut client_writer,
                Query::Stop {
                    thread,
                    turn: turn.clone(),
                    request,
                },
            )
            .await?,
            Response::Delivery(Delivery::Accepted)
        ));
        assert_eq!(*calls.lock().unwrap(), vec![(thread, turn, request)]);

        drop(client_reader);
        drop(client_writer);
        serving.await??;
        Ok(())
    }

    #[tokio::test]
    async fn send_query_is_forwarded_once_with_a_typed_delivery() -> Result<()> {
        let thread = Uuid::new_v4();
        let request = Uuid::new_v4();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let send_calls = Arc::new(Mutex::new(Vec::new()));
        let writer = FakeRemoteWriter {
            calls,
            send_calls: send_calls.clone(),
        };
        let library = fake_library();
        let (client, server) = tokio::io::duplex(16 * 1024);
        let (mut client_reader, mut client_writer) = tokio::io::split(client);
        let (server_reader, server_writer) = tokio::io::split(server);
        let serving = tokio::spawn(async move {
            serve_with_writer(server_reader, server_writer, &library, Some(&writer)).await
        });

        assert!(matches!(
            exchange(
                &mut client_reader,
                &mut client_writer,
                Query::Send {
                    thread,
                    request,
                    text: "fixture message".into(),
                },
            )
            .await?,
            Response::Delivery(Delivery::Accepted)
        ));
        assert_eq!(
            *send_calls.lock().unwrap(),
            vec![(thread, request, "fixture message".into())]
        );

        drop(client_reader);
        drop(client_writer);
        serving.await??;
        Ok(())
    }

    #[tokio::test]
    async fn stop_query_without_writer_returns_unavailable() -> Result<()> {
        let library = fake_library();
        let (client, server) = tokio::io::duplex(16 * 1024);
        let (mut client_reader, mut client_writer) = tokio::io::split(client);
        let (server_reader, server_writer) = tokio::io::split(server);
        let serving =
            tokio::spawn(async move { serve(server_reader, server_writer, &library).await });

        assert!(matches!(
            exchange(
                &mut client_reader,
                &mut client_writer,
                Query::Stop {
                    thread: Uuid::new_v4(),
                    turn: "turn-verified".into(),
                    request: Uuid::new_v4(),
                },
            )
            .await?,
            Response::Unavailable
        ));

        drop(client_reader);
        drop(client_writer);
        serving.await??;
        Ok(())
    }

    #[tokio::test]
    async fn read_only_helper_cannot_enumerate_creation_projects_or_start_a_thread() -> Result<()> {
        let library = fake_library();
        let (client, server) = tokio::io::duplex(16 * 1024);
        let (mut reader, mut writer) = tokio::io::split(client);
        let (input, output) = tokio::io::split(server);
        let serving = tokio::spawn(async move { serve(input, output, &library).await });
        for operation in [
            CreationQuery::Projects {},
            CreationQuery::Create {
                request: Uuid::new_v4(),
                project: "b".repeat(64),
                title: String::new(),
                selection: bridge_domain::CreationSelection {
                    model: "fixture".to_owned(),
                    effort: None,
                    manual_model: false,
                    manual_effort: false,
                    model_catalog_identity: "1".repeat(64),
                },
            },
        ] {
            operation.validate()?;
            let query = Query::Creation {
                target: [5; 32],
                operation,
            };
            assert!(matches!(
                exchange(&mut reader, &mut writer, query).await?,
                Response::Unavailable
            ));
        }
        drop(reader);
        drop(writer);
        serving.await??;
        Ok(())
    }

    #[tokio::test]
    async fn send_query_without_writer_or_with_invalid_message_is_unavailable() -> Result<()> {
        let library = fake_library();
        let (client, server) = tokio::io::duplex(16 * 1024);
        let (mut client_reader, mut client_writer) = tokio::io::split(client);
        let (server_reader, server_writer) = tokio::io::split(server);
        let serving =
            tokio::spawn(async move { serve(server_reader, server_writer, &library).await });

        assert!(matches!(
            exchange(
                &mut client_reader,
                &mut client_writer,
                Query::Send {
                    thread: Uuid::new_v4(),
                    request: Uuid::new_v4(),
                    text: "fixture message".into(),
                },
            )
            .await?,
            Response::Unavailable
        ));

        drop(client_reader);
        drop(client_writer);
        serving.await??;
        Ok(())
    }

    #[tokio::test]
    async fn send_query_rejects_payloads_that_cannot_fit_the_bounded_frame() -> Result<()> {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let writer = FakeRemoteWriter {
            calls: Arc::new(Mutex::new(Vec::new())),
            send_calls: calls.clone(),
        };
        let library = fake_library();
        let (client, server) = tokio::io::duplex(128 * 1024);
        let (mut client_reader, mut client_writer) = tokio::io::split(client);
        let (server_reader, server_writer) = tokio::io::split(server);
        let serving = tokio::spawn(async move {
            serve_with_writer(server_reader, server_writer, &library, Some(&writer)).await
        });
        for text in [
            "invalid\u{0000}control".to_owned(),
            "x".repeat(30 * 1024 + 1),
        ] {
            let result = exchange(
                &mut client_reader,
                &mut client_writer,
                Query::Send {
                    thread: Uuid::new_v4(),
                    request: Uuid::new_v4(),
                    text,
                },
            )
            .await;
            assert!(matches!(result, Err(_) | Ok(Response::Unavailable)));
        }
        assert!(calls.lock().unwrap().is_empty());
        drop(client_reader);
        drop(client_writer);
        serving.await??;
        Ok(())
    }

    #[tokio::test]
    async fn previous_protocol_version_is_rejected() -> Result<()> {
        let frame = Frame {
            version: VERSION - 1,
            id: Uuid::new_v4(),
            body: Query::Hello,
        };
        let bytes = serde_json::to_vec(&frame)?;
        let (mut reader, mut writer) = tokio::io::duplex(1024);
        writer.write_u32(bytes.len() as u32).await?;
        writer.write_all(&bytes).await?;
        drop(writer);
        assert!(receive::<Query>(&mut reader, REQUEST_LIMIT).await.is_err());
        Ok(())
    }

    #[tokio::test]
    async fn helper_observation_active_turn_diagnostics_and_writes_use_typed_contract() -> Result<()>
    {
        let thread = Uuid::new_v4();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let diagnostics_calls = Arc::new(Mutex::new(Vec::new()));
        let unavailable = Arc::new(AtomicBool::new(false));
        let library = FakeLibrary {
            calls: calls.clone(),
            diagnostics_calls: diagnostics_calls.clone(),
            unavailable: unavailable.clone(),
        };
        let (client, server) = tokio::io::duplex(256 * 1024);
        let (mut client_reader, mut client_writer) = tokio::io::split(client);
        let (server_reader, server_writer) = tokio::io::split(server);
        let serving =
            tokio::spawn(async move { serve(server_reader, server_writer, &library).await });

        assert!(matches!(
            exchange(&mut client_reader, &mut client_writer, Query::Hello).await?,
            Response::Hello { .. }
        ));
        match exchange(
            &mut client_reader,
            &mut client_writer,
            Query::Observe { thread },
        )
        .await?
        {
            Response::Observe(observation) => {
                assert!(observation.loaded);
                assert_eq!(observation.thread_id, Some(thread));
                assert_eq!(observation.owner_verified, Some(false));
                assert_eq!(observation.proxy_generation, None);
                assert_eq!(observation.status.as_deref(), Some("idle"));
            }
            _ => panic!("remote observation response was not typed"),
        }
        assert!(matches!(
            exchange(
                &mut client_reader,
                &mut client_writer,
                Query::ActiveTurn { thread },
            )
            .await?,
            Response::ActiveTurn {
                thread: observed,
                turn: Some(ref value),
            } if observed == thread && value == "turn-current"
        ));
        match exchange(
            &mut client_reader,
            &mut client_writer,
            Query::ModelCatalog { thread },
        )
        .await?
        {
            Response::ModelCatalog(catalog) => {
                assert_eq!(catalog.model_source, ModelSource::Magpie);
                assert_eq!(catalog.models[0].id, "xmy:日卡/deepseek-v4.1-flash");
                assert_eq!(
                    catalog.current_model.as_deref(),
                    Some("xmy:日卡/deepseek-v4.1-flash")
                );
            }
            _ => panic!("remote model catalog response was not typed"),
        }
        let diagnostics = match exchange(
            &mut client_reader,
            &mut client_writer,
            Query::DiscoveryDiagnostics {
                thread: Some(thread),
            },
        )
        .await?
        {
            Response::DiscoveryDiagnostics(diagnostics) => diagnostics,
            _ => panic!("remote diagnostics response was not typed"),
        };
        assert_eq!(diagnostics, FakeLibrary::diagnostics(Some(thread)));
        let diagnostics_wire = serde_json::to_value(&diagnostics)?;
        assert!(diagnostics_wire.get("path").is_none());
        assert!(diagnostics_wire.get("body").is_none());

        unavailable.store(true, Ordering::Release);
        assert!(matches!(
            exchange(
                &mut client_reader,
                &mut client_writer,
                Query::Observe { thread },
            )
            .await?,
            Response::Unavailable
        ));
        assert!(matches!(
            exchange(
                &mut client_reader,
                &mut client_writer,
                Query::ModelCatalog { thread },
            )
            .await?,
            Response::Unavailable
        ));
        let diagnostics = match exchange(
            &mut client_reader,
            &mut client_writer,
            Query::DiscoveryDiagnostics {
                thread: Some(thread),
            },
        )
        .await?
        {
            Response::DiscoveryDiagnostics(diagnostics) => diagnostics,
            _ => panic!("diagnostics errors must use a typed sanitized outcome"),
        };
        assert_eq!(
            diagnostics,
            DiscoveryDiagnostics::unavailable(
                DiscoveryPhase::Store,
                DiscoveryReason::StoreReadFailed,
            )
        );
        let diagnostics_wire = serde_json::to_string(&diagnostics)?;
        assert!(!diagnostics_wire.contains("private diagnostic failure"));
        assert!(!diagnostics_wire.contains("/remote/private/path"));
        assert_eq!(*calls.lock().unwrap(), vec![thread, thread]);
        assert_eq!(
            *diagnostics_calls.lock().unwrap(),
            vec![Some(thread), Some(thread)]
        );

        drop(client_reader);
        drop(client_writer);
        serving.await??;
        Ok(())
    }

    #[tokio::test]
    async fn older_helper_frames_are_rejected_after_protocol_upgrade() -> Result<()> {
        for version in 1..VERSION {
            let (client, server) = tokio::io::duplex(16 * 1024);
            let (client_reader, mut client_writer) = tokio::io::split(client);
            let (server_reader, server_writer) = tokio::io::split(server);
            let library = FakeLibrary {
                calls: Arc::new(Mutex::new(Vec::new())),
                diagnostics_calls: Arc::new(Mutex::new(Vec::new())),
                unavailable: Arc::new(AtomicBool::new(false)),
            };
            let serving =
                tokio::spawn(async move { serve(server_reader, server_writer, &library).await });
            let bytes = serde_json::to_vec(&Frame {
                version,
                id: Uuid::new_v4(),
                body: Query::Hello,
            })?;
            client_writer.write_u32(bytes.len() as u32).await?;
            client_writer.write_all(&bytes).await?;
            client_writer.flush().await?;
            drop(client_writer);
            drop(client_reader);
            assert!(serving.await?.is_err(), "accepted v{version} frame");
        }
        Ok(())
    }

    #[test]
    fn remote_observation_checks_identity_and_strips_local_owner_proof() {
        let thread = Uuid::new_v4();
        let mut observation = SessionObservation {
            loaded: true,
            reason: None,
            thread_id: Some(Uuid::new_v4()),
            source: Some(Source::Cli),
            provider: Some("openai".into()),
            cwd: Some("/remote/project".into()),
            proxy_generation: None,
            owner_verified: Some(false),
            status: Some("idle".into()),
        };
        assert!(sanitize_remote_observation(thread, observation.clone()).is_err());
        observation.thread_id = Some(thread);
        observation.owner_verified = Some(true);
        assert!(sanitize_remote_observation(thread, observation.clone()).is_err());
        observation.proxy_generation = Some(1);
        let projected = sanitize_remote_observation(thread, observation).unwrap();
        assert_eq!(projected.status.as_deref(), Some("idle"));
        assert_eq!(projected.owner_verified, Some(false));
        assert!(projected.proxy_generation.is_none());
    }

    #[test]
    fn active_turn_identity_validation_rejects_ambiguous_values() {
        assert!(valid_turn_id("turn-1"));
        assert!(!valid_turn_id(""));
        assert!(!valid_turn_id("  "));
        assert!(!valid_turn_id("turn\n1"));
        assert!(!valid_turn_id(&"x".repeat(257)));
    }
}
