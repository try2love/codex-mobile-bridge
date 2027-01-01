mod agent_handshake;
mod bootstrap;
pub mod history;
mod history_db;
pub use history_db::SavedHistoryStore;
mod http;
mod link;
mod login;
mod owner;
pub mod presentation;
mod relay;
mod relay_rpc;
pub mod remote_history;
pub mod reply_metadata;
pub mod snapshot;

pub use bootstrap::{BootstrapError, BootstrappedRelay, RemoteWorkspace};
pub use history::{
    SavedDetailOptions, SavedHistoryCursor, SavedHistoryError, SavedHistorySnapshot,
    SavedListCapabilities, SavedMessageRow, SavedSession, SavedSessionCapabilities,
    SavedSessionDetail, SavedSessionsList, TaskIndexRow, TranscriptPartRow, TranscriptSessionRow,
    VerifiedHistoryPaths, same_cwd, verify_history_paths, verify_index_only_path,
};
pub use http::{HttpError, OfficialHttp, OfficialJwt, TerminalTicket};
pub use link::{LinkError, RemoteLink, parse_link};
pub use login::{
    AuthorizationReceipt, AuthorizationRequest, BrowserSession, LocalStorageReceipt,
    LoginChallenge, LoginError, LoginFlowGuard,
};
pub use owner::{
    PairStatus, RelayAttempt, RelayEpoch, RelayHandshakeEvidence, RelayOwnerError, RelayOwnerGuard,
    RelayTermination, VerifiedRelayOwner,
};
pub use presentation::{
    ComposerCapabilities, ComposerPresentation, MAX_ATTACHMENT_BYTES, NativeImageRef,
    SavedAttachment, composer_presentation, map_attachments, parse_artifact_reference,
    valid_image_source,
};
pub use relay::{RelayConnection, RelayConnector, RelayError, RelaySocket};
pub use relay_frames::{
    AckFrameAssembler, FrameError, FrameOutcome, RelayAck, RelayChecksum, RelayFrame,
    RelayFrameEncoder, RelayIdentity,
};
pub use relay_rpc::{RelayRpcError, RelayRpcSession};
pub mod relay_frames;
pub use remote_history::{
    MonitoredRelay, REMOTE_HISTORY_PAGE_LIMIT, RemoteHistoryCursor, RemoteHistoryError,
    RemoteHistoryMessage, RemoteHistoryOptions, RemoteHistoryPage, RemoteProject, RemoteSession,
    RemoteSessionsSnapshot,
};
pub use reply_metadata::{
    ModelUsageRecord, ReplyMetadata, TranscriptMessageRow, resolve_reply_models,
};
pub mod rpc_codec;
pub use snapshot::{SendModes, detached_session, project_snapshot};

#[cfg(test)]
mod bootstrap_tests;
pub use agent_handshake::{AgentHandshakeError, AgentV4Hello, VerifiedAgentRelay};
