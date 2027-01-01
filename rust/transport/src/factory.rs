use crate::{HelperArtifact, HelperTarget, Remote};
use anyhow::{Result, ensure};
use bridge_app::{
    DiscoveryDiagnosticsReader, Library, ModelCatalogReader, RemoteLibrary, RemoteLibraryFactory,
    RemoteWriter, SessionObserver, WslRemoteLibraryFactory, WslRemoteWriterFactory,
};
use bridge_domain::{
    DiscoveryDiagnostics, History, HistoryDetail, HistoryPage, ModelCatalog, Page, Search,
    SessionObservation,
};
use bridge_network::{AttemptOutcome, ConnectionRetry, HostRetryRegistry};
use std::{future::Future, path::Path, sync::Arc};
use uuid::Uuid;

#[derive(Clone)]
pub struct SshRemoteLibraryFactory {
    artifact: HelperArtifact,
    retries: Arc<HostRetryRegistry>,
}

impl SshRemoteLibraryFactory {
    pub fn load_linux_x64_resource(directory: impl AsRef<Path>) -> Result<Self> {
        Ok(Self::from_artifact(HelperArtifact::load_linux_x64(
            directory,
        )?))
    }

    pub fn from_artifact(artifact: HelperArtifact) -> Self {
        Self::with_retries(artifact, Arc::new(HostRetryRegistry::new()))
    }

    pub fn with_retries(artifact: HelperArtifact, retries: Arc<HostRetryRegistry>) -> Self {
        Self { artifact, retries }
    }

    pub fn version(&self) -> &str {
        self.artifact.version()
    }

    pub fn digest(&self) -> &str {
        self.artifact.digest()
    }

    pub fn retry_for(&self, alias: &str) -> Arc<ConnectionRetry> {
        self.retries.connection(alias)
    }

    pub fn wsl_target(&self, distribution: &str, user: &str, codex_home: &str) -> Result<Remote> {
        ensure!(
            self.artifact.target() == HelperTarget::LinuxX64,
            "WSL requires the Linux x64 helper"
        );
        Remote::wsl(
            distribution,
            user,
            codex_home,
            self.artifact.executable(),
            self.artifact.version(),
            self.artifact.digest(),
        )
    }
}

struct BackoffRemoteLibrary {
    remote: Remote,
    retry: Arc<ConnectionRetry>,
}

struct ActiveAttempt {
    retry: Arc<ConnectionRetry>,
    token: bridge_network::AttemptToken,
    finished: bool,
}

impl ActiveAttempt {
    fn begin(retry: &Arc<ConnectionRetry>) -> Result<Self> {
        let token = retry.begin(false).map_err(anyhow::Error::new)?;
        Ok(Self {
            retry: retry.clone(),
            token,
            finished: false,
        })
    }

    fn finish(mut self, outcome: AttemptOutcome) {
        self.finished = true;
        self.retry.finish(self.token, outcome);
    }
}

impl Drop for ActiveAttempt {
    fn drop(&mut self) {
        if !self.finished {
            self.retry
                .finish(self.token, AttemptOutcome::TransportFailure);
        }
    }
}

impl BackoffRemoteLibrary {
    async fn run<T, F>(&self, op: F) -> Result<T>
    where
        F: Future<Output = Result<T>>,
    {
        let attempt = ActiveAttempt::begin(&self.retry)?;
        match op.await {
            Ok(value) => {
                attempt.finish(AttemptOutcome::Success);
                Ok(value)
            }
            Err(error) => {
                let outcome = if is_remote_application_error(&error) {
                    AttemptOutcome::ApplicationError
                } else {
                    AttemptOutcome::TransportFailure
                };
                attempt.finish(outcome);
                Err(error)
            }
        }
    }
}

fn is_remote_application_error(error: &anyhow::Error) -> bool {
    let text = error.to_string();
    matches!(
        text.as_str(),
        "remote list unavailable"
            | "Claude history unavailable"
            | "remote history unavailable"
            | "remote subagents unavailable"
            | "remote history pagination unavailable"
            | "remote history details unavailable"
            | "remote history file patches unavailable"
            | "remote model catalog unavailable"
            | "remote observation unavailable"
            | "remote active turn unavailable"
            | "remote diagnostics unavailable"
    )
}

#[async_trait::async_trait]
impl Library for BackoffRemoteLibrary {
    async fn subagents(
        &self,
        thread: Uuid,
        agent: Option<Uuid>,
    ) -> Result<bridge_domain::subagents::Subagents> {
        self.run(self.remote.subagents(thread, agent)).await
    }

    async fn list(&self, search: Search) -> Result<Page> {
        self.run(self.remote.list(search)).await
    }

    async fn history(&self, thread: Uuid, limit: u16) -> Result<History> {
        self.run(self.remote.history(thread, limit)).await
    }

    async fn history_page(
        &self,
        thread: Uuid,
        before: Option<String>,
        limit: u16,
    ) -> Result<HistoryPage> {
        self.run(self.remote.history_page(thread, before, limit))
            .await
    }

    async fn history_detail(
        &self,
        thread: Uuid,
        key: String,
        version: String,
        offset: usize,
    ) -> Result<HistoryDetail> {
        self.run(self.remote.history_detail(thread, key, version, offset))
            .await
    }

    async fn history_file_patch(
        &self,
        thread: Uuid,
        request: bridge_domain::HistoryFileRequest,
    ) -> Result<bridge_domain::HistoryFilePatch> {
        self.run(self.remote.history_file_patch(thread, request))
            .await
    }
}

#[async_trait::async_trait]
impl ModelCatalogReader for BackoffRemoteLibrary {
    async fn models(&self, thread: Uuid) -> Result<ModelCatalog> {
        self.run(self.remote.models(thread)).await
    }
}

#[async_trait::async_trait]
impl SessionObserver for BackoffRemoteLibrary {
    async fn observe(&self, thread: Uuid) -> Result<SessionObservation> {
        self.run(self.remote.observe(thread)).await
    }

    async fn active_turn_id(&self, thread: Uuid) -> Result<Option<String>> {
        self.run(self.remote.active_turn_id(thread)).await
    }
}

#[async_trait::async_trait]
impl DiscoveryDiagnosticsReader for BackoffRemoteLibrary {
    async fn discovery_diagnostics(&self, thread: Option<Uuid>) -> Result<DiscoveryDiagnostics> {
        self.run(self.remote.discovery_diagnostics(thread)).await
    }
}

#[async_trait::async_trait]
impl RemoteLibraryFactory for SshRemoteLibraryFactory {
    async fn terminal(
        &self,
        alias: &str,
        thread: Uuid,
    ) -> Result<Box<dyn bridge_app::RemoteTerminal>> {
        Ok(Box::new(
            Remote::ssh(alias, &self.artifact)?
                .terminal_channel(thread)
                .await?,
        ))
    }
    async fn claude_read(
        &self,
        alias: &str,
        target: String,
        query: crate::ClaudeRead,
    ) -> Result<crate::ClaudePage> {
        // Malformed client input must never put an otherwise healthy host in backoff.
        crate::claude::validate_request(&query, &target)?;
        let library = BackoffRemoteLibrary {
            remote: Remote::ssh(alias, &self.artifact)?,
            retry: self.retry_for(alias),
        };
        let snapshot = library
            .run(library.remote.claude_read(target, query))
            .await?;
        ensure!(snapshot.windows_directory.is_none(), "unexpected WSL proof");
        Ok(snapshot.page)
    }

    fn helper_digest(&self) -> Option<&str> {
        Some(self.digest())
    }

    fn open(&self, alias: &str) -> Result<Arc<dyn RemoteLibrary>> {
        let remote = Remote::ssh(alias, &self.artifact)?;
        let retry = self.retries.connection(alias);
        Ok(Arc::new(BackoffRemoteLibrary { remote, retry }))
    }
}

impl WslRemoteLibraryFactory for SshRemoteLibraryFactory {
    fn open_wsl(
        &self,
        distribution: &str,
        user: &str,
        codex_home: &str,
    ) -> Result<Arc<dyn RemoteLibrary>> {
        Ok(Arc::new(self.wsl_target(distribution, user, codex_home)?))
    }
}

impl WslRemoteWriterFactory for SshRemoteLibraryFactory {
    fn open_wsl_writer(
        &self,
        distribution: &str,
        user: &str,
        codex_home: &str,
    ) -> Result<Arc<dyn RemoteWriter>> {
        Ok(Arc::new(self.wsl_target(distribution, user, codex_home)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use sha2::Digest;

    #[test]
    fn helper_factory_keeps_the_pinned_version_and_digest() -> Result<()> {
        let root = tempfile::tempdir()?;
        let bytes = b"synthetic-helper";
        let digest = hex::encode(sha2::Sha256::digest(bytes));
        std::fs::write(root.path().join("bridge-remote"), bytes)?;
        std::fs::write(
            root.path().join("bridge-remote.manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "formatVersion":1,
                "version":"0.1.0",
                "platform":"linux",
                "architecture":"x86_64",
                "executable":"bridge-remote",
                "sha256":digest,
                "size":bytes.len()
            }))?,
        )?;
        let factory = SshRemoteLibraryFactory::load_linux_x64_resource(root.path())?;
        assert_eq!(factory.version(), "0.1.0");
        assert_eq!(factory.digest(), digest);
        Ok(())
    }

    #[test]
    fn wsl_library_factory_opens_only_valid_pinned_linux_targets() -> Result<()> {
        let root = tempfile::tempdir()?;
        let bytes = b"synthetic-helper";
        let digest = hex::encode(sha2::Sha256::digest(bytes));
        std::fs::write(root.path().join("bridge-remote"), bytes)?;
        std::fs::write(
            root.path().join("bridge-remote.manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "formatVersion":1,
                "version":"0.1.0",
                "platform":"linux",
                "architecture":"x86_64",
                "executable":"bridge-remote",
                "sha256":digest,
                "size":bytes.len()
            }))?,
        )?;
        let factory = SshRemoteLibraryFactory::load_linux_x64_resource(root.path())?;
        assert!(
            factory
                .open_wsl("Ubuntu-24.04", "alice", "/home/alice/.codex")
                .is_ok()
        );
        assert!(
            factory
                .open_wsl("-Ubuntu", "alice", "/home/alice/.codex")
                .is_err()
        );
        assert!(
            factory
                .open_wsl("Ubuntu", "-root", "/home/alice/.codex")
                .is_err()
        );
        assert!(
            factory
                .open_wsl("Ubuntu", "alice", "relative/.codex")
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn ssh_factory_shares_per_alias_backoff_and_isolates_distinct_hosts() -> Result<()> {
        let root = tempfile::tempdir()?;
        let bytes = b"synthetic-helper";
        let digest = hex::encode(sha2::Sha256::digest(bytes));
        std::fs::write(root.path().join("bridge-remote"), bytes)?;
        std::fs::write(
            root.path().join("bridge-remote.manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "formatVersion":1,
                "version":"0.1.0",
                "platform":"linux",
                "architecture":"x86_64",
                "executable":"bridge-remote",
                "sha256":digest,
                "size":bytes.len()
            }))?,
        )?;
        let factory = SshRemoteLibraryFactory::load_linux_x64_resource(root.path())?;
        let retry_a = factory.retry_for("host-a");
        let token = retry_a.begin(false)?;
        retry_a.finish(token, AttemptOutcome::TransportFailure);
        assert!(factory.retry_for("host-a").check().is_err());
        assert!(factory.retry_for("host-b").check().is_ok());
        Ok(())
    }
}
