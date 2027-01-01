mod completions;
mod subagents;
pub use completions::CompletionScanner;

use anyhow::{Context, Result, ensure};
use async_trait::async_trait;
use bridge_app::{Library, ModelCatalogReader, SkillCatalogReader};
use bridge_domain::{
    CanonicalPath, DiscoveryDiagnostics, DiscoveryHomeSource, History, HistoryDetail, HistoryPage,
    Page, PathFlavor, Search, Session as DomainSession, SessionObservation, SkillCatalog, Source,
    ThreadProvenance,
};
use rusqlite::{Connection, OpenFlags, Row, params};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Semaphore;
use uuid::Uuid;

#[derive(Clone)]
pub struct Codex {
    home: PathBuf,
    account_source: Source,
    reads: Arc<Semaphore>,
    cursor_key: [u8; 32],
    diagnostics_home_source: DiscoveryHomeSource,
}

impl Codex {
    /// An independent home must own its index. Only project the path override
    /// from config.toml, never any of the provider or account settings.
    pub fn configured_sqlite_home(bytes: &[u8]) -> Result<Option<String>> {
        #[derive(serde::Deserialize)]
        struct IndexConfig {
            sqlite_home: Option<String>,
        }
        let config: IndexConfig = toml::from_str(std::str::from_utf8(bytes)?)
            .context("无法读取所选目录的 config.toml")?;
        Ok(config.sqlite_home.filter(|s| !s.is_empty()))
    }

    pub fn new(home: PathBuf) -> Self {
        let mut cursor_key = [0; 32];
        cursor_key[..16].copy_from_slice(Uuid::new_v4().as_bytes());
        cursor_key[16..].copy_from_slice(Uuid::new_v4().as_bytes());
        Self::with_history_cursor_key(home, cursor_key)
    }

    pub fn with_history_cursor_key(home: PathBuf, cursor_key: [u8; 32]) -> Self {
        Self {
            home,
            account_source: Source::Cli,
            reads: Arc::new(Semaphore::new(4)),
            cursor_key,
            diagnostics_home_source: DiscoveryHomeSource::Provided,
        }
    }

    pub fn with_discovery_home_source(mut self, source: DiscoveryHomeSource) -> Self {
        self.diagnostics_home_source = source;
        self
    }

    /// The caller selects its account surface; session reads use index provenance.
    /// A Desktop account never falls back to a separate native daemon.
    pub fn with_account_source(mut self, source: Source) -> Self {
        self.account_source = source;
        self
    }

    async fn account_runtime(&self) -> Result<super::runtime::LocalRuntime> {
        let home = self.home.clone();
        let source = self.account_source;
        tokio::task::spawn_blocking(move || {
            super::runtime::LocalRuntime::discover_for_source(home, source)
        })
        .await?
    }

    pub async fn identity_snapshot(&self) -> Result<crate::identity::CodexIdentitySnapshot> {
        self.read_identity(false).await
    }

    pub async fn verified_identity_snapshot(
        &self,
    ) -> Result<crate::identity::CodexIdentitySnapshot> {
        self.read_identity(true).await
    }

    async fn read_identity(
        &self,
        require_owner: bool,
    ) -> Result<crate::identity::CodexIdentitySnapshot> {
        let _permit = self
            .reads
            .clone()
            .try_acquire_owned()
            .context("Codex read queue full")?;
        let runtime = self.account_runtime().await?;
        let connected = runtime
            .connect_existing(std::time::Duration::from_secs(5))
            .await?;
        let crate::runtime::ConnectedRuntime { client, owner } = connected;
        if (require_owner || self.account_source == Source::Desktop) && owner.is_none() {
            client.close().await;
            anyhow::bail!("无法核验独立 Codex 实例的原生运行时身份");
        }
        let snapshot = crate::identity::read_with(&client).await;
        let connection_alive = client.is_connected();
        let owner_check = if let Some(owner) = owner.as_ref() {
            runtime.verify_owner(&client, owner).await
        } else {
            Ok(())
        };
        client.close().await;
        owner_check?;
        ensure!(
            connection_alive,
            "Codex app-server disconnected while reading the active identity"
        );
        snapshot
    }

    pub async fn quota_snapshot(&self) -> Result<crate::identity::CodexQuotaSnapshot> {
        let _permit = self
            .reads
            .clone()
            .try_acquire_owned()
            .context("Codex read queue full")?;
        let runtime = self.account_runtime().await?;
        let connected = runtime
            .connect_existing(std::time::Duration::from_secs(5))
            .await?;
        let crate::runtime::ConnectedRuntime { client, owner } = connected;
        let result = async {
            let owner = owner.context("Codex quota requires a verified native runtime owner")?;
            runtime.verify_owner(&client, &owner).await?;
            let snapshot = crate::identity::read_quota_with(&client).await?;
            runtime.verify_owner(&client, &owner).await?;
            ensure!(
                client.is_connected(),
                "Codex app-server disconnected while reading quota"
            );
            Ok(snapshot)
        }
        .await;
        client.close().await;
        result
    }

    pub async fn profile_snapshot(&self) -> Result<crate::identity::CodexProfileSnapshot> {
        let _permit = self
            .reads
            .clone()
            .try_acquire_owned()
            .context("Codex read queue full")?;
        let runtime = self.account_runtime().await?;
        let connected = runtime
            .connect_existing(std::time::Duration::from_secs(5))
            .await?;
        let crate::runtime::ConnectedRuntime { client, owner } = connected;
        let snapshot = crate::identity::read_profile_with(&client).await;
        let connection_alive = client.is_connected();
        let owner_verified = owner.is_some();
        let owner_check = if let Some(owner) = owner.as_ref() {
            runtime.verify_owner(&client, owner).await
        } else {
            Ok(())
        };
        client.close().await;
        owner_check?;
        ensure!(
            connection_alive,
            "Codex app-server disconnected while reading the active profile"
        );
        let mut snapshot = snapshot?;
        snapshot.owner_verified = owner_verified;
        Ok(snapshot)
    }

    pub async fn account_model_catalog(&self) -> Result<bridge_domain::ModelCatalog> {
        self.read_model_catalog(super::catalog::CatalogScope::Account, self.account_source)
            .await
    }

    pub async fn sessions(
        &self,
        query: String,
        offset: u32,
        archived: bool,
    ) -> Result<bridge_domain::Page> {
        self.sessions_page(query, offset, archived, 100).await
    }

    pub async fn sessions_page(
        &self,
        query: String,
        offset: u32,
        archived: bool,
        limit: u16,
    ) -> Result<bridge_domain::Page> {
        ensure!((1..=100).contains(&limit), "invalid session page size");
        let search = Search {
            query,
            offset,
            archived,
            source: None,
        };
        self.read(move |index| index.list_page(search, limit)).await
    }

    /// The web sidebar replaces each host's prefix when loading more. Apply
    /// pins before taking the SQL window so old matches can reach page one.
    pub async fn sidebar(
        &self,
        mut search: Search,
        prefix: bool,
        pinned: Vec<Uuid>,
    ) -> Result<bridge_domain::Page> {
        let mut limit = 100;
        if prefix {
            limit += i64::from(search.offset);
            search.offset = 0;
        }
        self.read(move |index| index.ordered_page(search, limit, &pinned))
            .await
    }

    /// Only directories from CLI origins are candidates for a new CLI thread.
    pub async fn cli_project_directories(&self) -> Result<Vec<String>> {
        self.read(|index| {
            let query = format!(
                "SELECT cwd FROM ({}) WHERE origin='cli' AND length(cwd) BETWEEN 1 AND 4096
                 GROUP BY cwd ORDER BY MAX(updated_at) DESC, cwd LIMIT 200",
                index.projection
            );
            let mut statement = index.db.prepare(&query)?;
            let paths = statement.query_map([], |row| row.get(0))?;
            Ok(paths.collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .await
    }

    pub async fn history_page(
        &self,
        thread: Uuid,
        before: Option<String>,
        limit: u16,
    ) -> Result<bridge_domain::HistoryPage> {
        <Self as Library>::history_page(self, thread, before, limit).await
    }

    // The mobile sync contract uses a larger scalar window than native detail and SSH.
    pub const SYNC_BODY_CHARS: usize = 16_000;

    pub async fn sync_body(
        &self,
        thread: Uuid,
        cursor: String,
        version: String,
        offset: usize,
    ) -> Result<HistoryDetail> {
        self.read_detail::<{ Self::SYNC_BODY_CHARS }>(thread, cursor, version, offset)
            .await
    }

    /// One verified native read for the bounded window used by the workbench.
    pub async fn sync_body_window(
        &self,
        thread: Uuid,
        cursor: String,
        version: String,
        offset: usize,
        blocks: usize,
    ) -> Result<HistoryDetail> {
        anyhow::ensure!((1..=16).contains(&blocks), "invalid body window");
        let mut detail = self
            .read_detail::<{ Self::SYNC_BODY_CHARS * 16 }>(thread, cursor, version, offset)
            .await?;
        let limit = Self::SYNC_BODY_CHARS * blocks;
        if let Some((byte, _)) = detail.text.char_indices().nth(limit) {
            detail.text.truncate(byte);
            detail.next = Some(offset + limit);
        }
        Ok(detail)
    }

    /// Keep the checked rollout, native image bytes and file I/O in the same bounded read.
    pub async fn history_image<T: Send + 'static>(
        &self,
        thread: Uuid,
        mut source: super::ImageLocator,
        read: impl FnOnce(&bridge_domain::HistoryImage, Option<&str>) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let key = self.cursor_key;
        self.read(move |index| {
            let original = index.thread(thread)?;
            let mut original_cursor = source.cursor.clone();
            let (session, path) = match index.branch(&original.0, &original.1)? {
                Some(branch) => branch.record(&key, &mut source.cursor)?,
                None => original.clone(),
            };
            let result = super::history::read_image(
                &index.root,
                &session,
                path.clone(),
                &key,
                &source,
                read,
            )?;
            ensure!(index.thread(thread)? == original, "history owner changed");
            let current = match index.branch(&original.0, &original.1)? {
                Some(branch) => branch.record(&key, &mut original_cursor)?,
                None => original,
            };
            ensure!(
                current == (session, path) && original_cursor == source.cursor,
                "history origin changed"
            );
            Ok(result)
        })
        .await
    }

    async fn read_detail<const CHARS: usize>(
        &self,
        thread: Uuid,
        mut cursor: String,
        version: String,
        offset: usize,
    ) -> Result<HistoryDetail> {
        let cursor_key = self.cursor_key;
        self.read(move |index| {
            let (session, path) = index.thread(thread)?;
            let (session, path) = match index.branch(&session, &path)? {
                Some(branch) => branch.record(&cursor_key, &mut cursor)?,
                None => (session, path),
            };
            super::history::detail::<CHARS>(
                &index.root,
                session,
                path,
                &cursor,
                &version,
                offset,
                &cursor_key,
            )
        })
        .await
    }

    pub async fn model_catalog(&self, thread: Uuid) -> Result<bridge_domain::ModelCatalog> {
        <Self as ModelCatalogReader>::models(self, thread).await
    }

    pub async fn discovery_diagnostics(
        &self,
        thread: Option<Uuid>,
    ) -> Result<DiscoveryDiagnostics> {
        let permit = self
            .reads
            .clone()
            .try_acquire_owned()
            .context("Codex read queue full")?;
        let home = self.home.clone();
        let home_source = self.diagnostics_home_source;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            super::diagnostics::inspect(&home, thread, home_source)
        })
        .await?
    }

    pub async fn remote_hosts(&self) -> Result<Vec<super::remote_hosts::ManagedSshHost>> {
        let permit = self
            .reads
            .clone()
            .try_acquire_owned()
            .context("Codex read queue full")?;
        let home = self.home.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            super::remote_hosts::load(&home)
        })
        .await?
    }

    /// Match the same sources as the sidebar, including searches and archived pages.
    pub async fn activity_sessions(&self, threads: Vec<Uuid>) -> Result<Vec<DomainSession>> {
        ensure!(threads.len() <= 500, "too many activity sessions");
        self.read(move |index| {
            let mut statement = index.db.prepare(&format!(
                "SELECT listed.* FROM json_each(?1) AS requested
                 JOIN ({}) AS listed ON listed.id=requested.value
                 WHERE listed.origin IS NOT NULL ORDER BY requested.key LIMIT 500",
                index.projection
            ))?;
            let mut rows = statement.query([serde_json::to_string(&threads)?])?;
            let mut sessions = Vec::new();
            while let Some(row) = rows.next()? {
                sessions.push(session(row)?);
            }
            Ok(sessions)
        })
        .await
    }

    pub async fn revisions(&self, threads: Vec<Uuid>) -> Result<Vec<Option<u64>>> {
        self.read(move |index| {
            let mut stamps = vec![Some(index.database_stamp()?)];
            for thread in threads {
                stamps.push(index.rollout_stamp(thread).ok());
            }
            Ok(stamps)
        })
        .await
    }

    pub async fn provenance(&self, thread: Uuid) -> Result<ThreadProvenance> {
        self.read(move |index| {
            let (session, _) = index.thread(thread)?;
            thread_provenance(session)
        })
        .await
    }

    pub(crate) async fn verify_archive_state(
        &self,
        expected: &ThreadProvenance,
        native_path: &str,
        archived: bool,
    ) -> Result<()> {
        let expected = expected.clone();
        let native_path = PathBuf::from(native_path);
        self.read(move |index| {
            let (session, path) = index.thread_in_state(expected.thread_id, Some(archived))?;
            ensure!(
                thread_provenance(session)? == expected,
                "Codex 归档会话归属已变化"
            );
            ensure!(
                path.is_absolute() && path == native_path,
                "Codex 归档路径与索引不符"
            );
            let path = super::history::checked_path(&index.root, path)?;
            let directory = if archived {
                "archived_sessions"
            } else {
                "sessions"
            };
            ensure!(
                path.starts_with(index.root.join(directory)),
                "Codex 会话文件与归档状态不符"
            );
            super::history::open_rollout(&path, expected.thread_id)?;
            Ok(())
        })
        .await
    }

    async fn observe_loaded(&self, thread: Uuid) -> Result<SessionObservation> {
        let Some(runtime) = self.existing_runtime(thread).await? else {
            return Ok(SessionObservation::not_loaded("runtimeNotRunning"));
        };
        let Some(observation) = super::live::read_loaded_thread(
            &runtime,
            self,
            thread,
            std::time::Duration::from_secs(5),
            std::time::Duration::from_secs(5),
        )
        .await?
        else {
            return Ok(SessionObservation::not_loaded("notLoaded"));
        };
        let status = observation
            .raw_thread
            .get("status")
            .and_then(|value| value.get("type"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        Ok(SessionObservation::loaded(
            &observation.provenance,
            observation.proxy_generation,
            observation.owner.is_some(),
            status,
        ))
    }

    pub async fn observe(&self, thread: Uuid) -> Result<SessionObservation> {
        self.observe_loaded(thread).await
    }

    pub async fn active_turn_id(&self, thread: Uuid) -> Result<Option<String>> {
        let Some(runtime) = self.existing_runtime(thread).await? else {
            return Ok(None);
        };
        super::live::read_loaded_active_turn_id(
            &runtime,
            thread,
            std::time::Duration::from_secs(5),
            std::time::Duration::from_secs(5),
        )
        .await
    }

    async fn existing_runtime(&self, thread: Uuid) -> Result<Option<super::runtime::LocalRuntime>> {
        use super::runtime::LocalRuntime;
        ensure!(!thread.is_nil(), "thread ID cannot be nil");
        if !LocalRuntime::supports_live_source(&self.home, Source::Cli)
            && !LocalRuntime::supports_live_source(&self.home, Source::Desktop)
        {
            return Ok(None);
        }
        let source = self.provenance(thread).await?.source;
        if !LocalRuntime::supports_live_source(&self.home, source) {
            return Ok(None);
        }
        let home = self.home.clone();
        tokio::task::spawn_blocking(move || LocalRuntime::discover_for_source(home, source))
            .await?
            .map(Some)
    }

    async fn read<Output: Send + 'static>(
        &self,
        operation: impl FnOnce(Index) -> Result<Output> + Send + 'static,
    ) -> Result<Output> {
        let permit = self
            .reads
            .clone()
            .try_acquire_owned()
            .context("Codex read queue full")?;
        let home = self.home.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            operation(Index::open(&home)?)
        })
        .await?
    }
}

#[async_trait]
impl bridge_app::SessionObserver for Codex {
    async fn observe(&self, thread: Uuid) -> Result<SessionObservation> {
        Codex::observe(self, thread).await
    }

    async fn active_turn_id(&self, thread: Uuid) -> Result<Option<String>> {
        Codex::active_turn_id(self, thread).await
    }
}

#[async_trait]
impl bridge_app::DiscoveryDiagnosticsReader for Codex {
    async fn discovery_diagnostics(&self, thread: Option<Uuid>) -> Result<DiscoveryDiagnostics> {
        Codex::discovery_diagnostics(self, thread).await
    }
}

#[async_trait]
impl Library for Codex {
    async fn subagents(
        &self,
        thread: Uuid,
        agent: Option<Uuid>,
    ) -> Result<bridge_domain::subagents::Subagents> {
        self.read(move |index| index.subagents(thread, agent)).await
    }

    async fn list(&self, search: Search) -> Result<Page> {
        self.read(move |index| index.list(search)).await
    }

    async fn history(&self, thread: Uuid, limit: u16) -> Result<History> {
        self.read(move |index| {
            let (session, path) = index.thread(thread)?;
            if let Some(branch) = index.branch(&session, &path)? {
                return branch.load(&index.root, limit);
            }
            super::history::load(&index.root, session, path, limit)
        })
        .await
    }

    async fn history_page(
        &self,
        thread: Uuid,
        before: Option<String>,
        limit: u16,
    ) -> Result<HistoryPage> {
        let cursor_key = self.cursor_key;
        self.read(move |index| {
            let (session, path) = index.thread(thread)?;
            if let Some(branch) = index.branch(&session, &path)? {
                return branch.page(&index.root, &cursor_key, before.as_deref(), limit);
            }
            super::history::page(
                &index.root,
                session,
                path,
                before.as_deref(),
                limit,
                &cursor_key,
            )
        })
        .await
    }

    async fn history_detail(
        &self,
        thread: Uuid,
        key: String,
        version: String,
        offset: usize,
    ) -> Result<HistoryDetail> {
        self.read_detail::<{ super::history::TEXT_DETAIL_CHARS }>(thread, key, version, offset)
            .await
    }

    async fn history_file_patch(
        &self,
        thread: Uuid,
        mut request: bridge_domain::HistoryFileRequest,
    ) -> Result<bridge_domain::HistoryFilePatch> {
        ensure!(request.validate(), "invalid history file request");
        let cursor_key = self.cursor_key;
        self.read(move |index| {
            let (mut session, mut path) = index.thread(thread)?;
            if let Some(branch) = index.branch(&session, &path)? {
                // All edits of a turn belong to one physical rollout.
                for (i, source) in request.sources.iter_mut().enumerate() {
                    let (owner, file) = branch.record(&cursor_key, &mut source.cursor)?;
                    ensure!(
                        i == 0 || session.id == owner.id && path == file,
                        "mixed fork sources"
                    );
                    session = owner;
                    path = file;
                }
            }
            super::history::files::read(&index.root, session, path, request, &cursor_key)
        })
        .await
    }
}

#[async_trait]
impl ModelCatalogReader for Codex {
    async fn models(&self, thread: Uuid) -> Result<bridge_domain::ModelCatalog> {
        let (cwd, provider, source) = self
            .read(move |index| {
                let (session, _) = index.thread(thread)?;
                let cwd = PathBuf::from(session.cwd).canonicalize()?;
                ensure!(cwd.is_dir(), "Codex 模型目录工作路径不可用");
                Ok((cwd, session.model_provider, session.source))
            })
            .await?;
        self.read_model_catalog(
            super::catalog::CatalogScope::Session {
                cwd: &cwd,
                provider: &provider,
            },
            source,
        )
        .await
    }
}

impl Codex {
    async fn read_model_catalog(
        &self,
        scope: super::catalog::CatalogScope<'_>,
        source: Source,
    ) -> Result<bridge_domain::ModelCatalog> {
        let _permit = self.reads.try_acquire().context("Codex read queue full")?;
        let home = self.home.clone();
        let runtime = tokio::task::spawn_blocking(move || {
            super::runtime::LocalRuntime::discover_for_source(home, source)
        })
        .await??;
        let connected = runtime
            .connect_existing(std::time::Duration::from_secs(5))
            .await?;
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(60),
            read_connected_catalog(&runtime, &connected, scope),
        )
        .await;
        connected.client.close().await;
        result.context("Codex model catalog read timed out")?
    }
}

async fn read_connected_catalog(
    runtime: &crate::LocalRuntime,
    connected: &crate::ConnectedRuntime,
    scope: super::catalog::CatalogScope<'_>,
) -> Result<bridge_domain::ModelCatalog> {
    let crate::ConnectedRuntime { client, owner } = connected;
    if matches!(scope, super::catalog::CatalogScope::Account) {
        let verified = owner
            .as_ref()
            .context("Codex 账号模型目录需要已核验的运行时身份")?;
        runtime.verify_owner(client, verified).await?;
    }
    let active = super::catalog::read_active_catalog_config(client, scope)
        .await
        .context("读取 Codex 模型目录认证配置失败")?;
    Ok(read_prepared_catalog(runtime, connected, &active).await?.0)
}

pub(crate) async fn read_prepared_catalog(
    runtime: &crate::LocalRuntime,
    connected: &crate::ConnectedRuntime,
    active: &crate::catalog::CatalogConfig,
) -> Result<(bridge_domain::ModelCatalog, Option<[u8; 32]>)> {
    let crate::ConnectedRuntime { client, owner } = connected;
    let environment_names = active.environment_names();
    let environment = if environment_names.is_empty() {
        None
    } else {
        let snapshot = match owner.as_ref() {
            Some(owner) => runtime
                .read_verified_environment(client, owner, &environment_names)
                .await
                .map(super::catalog::VerifiedEnvironment::Values)
                .unwrap_or_else(|_| {
                    super::catalog::VerifiedEnvironment::Unavailable(
                        "无法核验 Codex 守护进程启动环境，请在原生 Codex 中检查 API 接入".into(),
                    )
                }),
            None => super::catalog::VerifiedEnvironment::Unavailable(
                "无法核验 Codex 守护进程启动环境，请在原生 Codex 中检查 API 接入".into(),
            ),
        };
        Some(snapshot)
    };
    let expected_environment_digest = environment.as_ref().and_then(|snapshot| match snapshot {
        super::catalog::VerifiedEnvironment::Values(values) => Some(environment_digest(values)),
        super::catalog::VerifiedEnvironment::Unavailable(_) => None,
    });
    let mut result =
        super::catalog::read_catalog(client, active, runtime.home(), environment.as_ref()).await?;
    if let (Some(expected), Some(owner)) = (expected_environment_digest, owner.as_ref()) {
        let current = runtime
            .read_verified_environment(client, owner, &environment_names)
            .await
            .ok()
            .map(|values| environment_digest(&values));
        if current != Some(expected) {
            result.models.clear();
            result.model_error = Some("Codex 当前认证环境已变化，请刷新模型目录".into());
        }
    }
    if let Some(owner) = owner {
        runtime.verify_owner(client, owner).await?;
    }
    Ok((result, expected_environment_digest))
}

fn environment_digest(values: &std::collections::BTreeMap<String, String>) -> [u8; 32] {
    let mut digest = Sha256::new();
    for (name, value) in values {
        digest.update(name.as_bytes());
        digest.update([0]);
        digest.update(value.as_bytes());
        digest.update([0]);
    }
    digest.finalize().into()
}

#[async_trait]
impl SkillCatalogReader for Codex {
    async fn skills(
        &self,
        thread: Uuid,
        query: String,
        offset: u32,
        limit: u16,
        ids: Vec<String>,
        refresh: bool,
    ) -> Result<SkillCatalog> {
        let (cwd, source) = self
            .read(move |index| {
                let (session, _) = index.thread(thread)?;
                let cwd = PathBuf::from(session.cwd).canonicalize()?;
                ensure!(cwd.is_dir(), "Codex Skill 工作路径不可用");
                Ok((cwd, session.source))
            })
            .await?;
        let home = self.home.clone();
        let runtime = tokio::task::spawn_blocking(move || {
            super::runtime::LocalRuntime::discover_for_source(home, source)
        })
        .await??;
        let connected = runtime
            .connect_existing(std::time::Duration::from_secs(5))
            .await?;
        let result = tokio::time::timeout(std::time::Duration::from_secs(60), async {
            let owner = connected
                .owner
                .as_ref()
                .context("Codex Skill 目录需要已核验的运行时身份")?;
            runtime.verify_owner(&connected.client, owner).await?;
            let result = super::catalog::read_skills_with(
                &connected.client,
                &cwd,
                &query,
                offset,
                limit,
                &ids,
                refresh,
            )
            .await?;
            runtime.verify_owner(&connected.client, owner).await?;
            ensure!(
                connected.client.is_connected(),
                "Codex Skill 读取期间连接中断"
            );
            Ok(result)
        })
        .await
        .context("Codex Skill catalog read timed out");
        connected.client.close().await;
        result?
    }
}

struct Index {
    root: PathBuf,
    database: PathBuf,
    db: Connection,
    projection: String,
    columns: std::collections::HashSet<String>,
}

fn source(value: &str) -> Result<Source> {
    match value {
        "desktop" => Ok(Source::Desktop),
        "cli" => Ok(Source::Cli),
        "ide" => Ok(Source::Ide),
        _ => anyhow::bail!("unknown Codex source"),
    }
}

fn thread_provenance(session: DomainSession) -> Result<ThreadProvenance> {
    let cwd = PathBuf::from(session.cwd).canonicalize()?;
    let provenance = ThreadProvenance {
        thread_id: session.id,
        source: session.source,
        provider: session.model_provider,
        cwd: CanonicalPath::new(
            cwd.to_str().context("Codex 工作目录无法无损表示")?,
            if cfg!(windows) {
                PathFlavor::Windows
            } else {
                PathFlavor::Posix
            },
        )?,
    };
    provenance.validate_for_observation()?;
    Ok(provenance)
}

fn session(row: &Row<'_>) -> Result<DomainSession> {
    Ok(DomainSession {
        id: Uuid::parse_str(&row.get::<_, String>("id")?)?,
        title: row.get("caption")?,
        cwd: row.get("cwd")?,
        source: source(&row.get::<_, String>("origin")?)?,
        model_provider: row.get("provider")?,
        updated_at: row.get("updated_at")?,
    })
}

impl Index {
    fn branch(
        &self,
        session: &DomainSession,
        path: &Path,
    ) -> Result<Option<super::history::branch::Branch>> {
        super::history::branch::Branch::open(&self.root, session, path, |id| self.thread(id))
    }

    fn stamp(path: &Path) -> Result<u64> {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let metadata = path.metadata()?;
        let mut hash = DefaultHasher::new();
        (path, metadata.len(), metadata.modified()?).hash(&mut hash);
        Ok(hash.finish())
    }

    fn database_stamp(&self) -> Result<u64> {
        let mut wal = self.database.as_os_str().to_owned();
        wal.push("-wal");
        Ok(Self::stamp(&self.database)? ^ Self::stamp(Path::new(&wal)).unwrap_or_default())
    }

    fn rollout_stamp(&self, thread: Uuid) -> Result<u64> {
        let (_, path) = self.thread(thread)?;
        let path = super::history::checked_path(&self.root, path)?;
        Self::stamp(&path)
    }

    fn open(home: &Path) -> Result<Self> {
        let root = home.canonicalize()?;
        let database = root
            .read_dir()?
            .filter_map(Result::ok)
            .filter(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                name.starts_with("state_")
                    && name.ends_with(".sqlite")
                    && entry.file_type().is_ok_and(|kind| kind.is_file())
            })
            .max_by_key(|entry| entry.metadata().and_then(|meta| meta.modified()).ok())
            .context("Codex database not found")?
            .path();
        let db = Connection::open_with_flags(
            &database,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        db.busy_timeout(std::time::Duration::from_millis(500))?;
        db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;
        let columns = db
            .prepare("PRAGMA table_info(threads)")?
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<rusqlite::Result<std::collections::HashSet<_>>>()?;
        let field = |name: &'static str| if columns.contains(name) { name } else { "NULL" };
        let origin = super::diagnostics::origin_expression(&columns);
        let name = field("name");
        let provider = field("model_provider");
        let projection = format!(
            "SELECT id, cwd, archived, rollout_path, updated_at,
            coalesce(nullif({name},''),nullif(title,''),'未命名聊天') AS caption,
            coalesce({provider},'') AS provider,
            nullif(nullif({origin},'other'),'subagent') AS origin FROM threads"
        );
        Ok(Self {
            root,
            database,
            db,
            projection,
            columns,
        })
    }

    fn list(&self, search: Search) -> Result<Page> {
        self.list_page(search, 100)
    }

    fn list_page(&self, search: Search, limit: u16) -> Result<Page> {
        ensure!((1..=100).contains(&limit), "invalid session page size");
        self.ordered_page(search, i64::from(limit), &[])
    }

    fn ordered_page(&self, search: Search, limit: i64, pinned: &[Uuid]) -> Result<Page> {
        ensure!(search.query.chars().count() <= 200, "query too long");
        let mut statement = self.db.prepare(&format!("SELECT DISTINCT origin FROM ({}) WHERE origin IS NOT NULL AND archived=?1 ORDER BY origin", self.projection))?;
        let available_sources = statement
            .query_map([search.archived], |row| row.get::<_, String>(0))?
            .map(|value| source(&value?))
            .collect::<Result<_>>()?;
        let filter = search.source.map(|item| match item {
            Source::Desktop => "desktop",
            Source::Cli => "cli",
            Source::Ide => "ide",
        });
        let priority = if pinned.is_empty() {
            ""
        } else {
            "(id IN (SELECT value FROM json_each(?6))) DESC,"
        };
        let mut statement = self.db.prepare(&format!(
            "SELECT * FROM ({}) WHERE origin IS NOT NULL AND archived=?1 AND (?2 IS NULL OR origin=?2)
             AND (instr(lower(caption),lower(?3)) OR instr(lower(cwd),lower(?3)))
             ORDER BY {priority} updated_at DESC,id DESC LIMIT ?4 OFFSET ?5",
            self.projection
        ))?;
        let pins = serde_json::to_string(pinned)?;
        let bindings = params![
            search.archived,
            filter,
            search.query,
            limit + 1,
            search.offset,
            pins
        ];
        let mut rows = statement.query(&bindings[..statement.parameter_count()])?;
        let mut sessions = Vec::new();
        while let Some(row) = rows.next()? {
            sessions.push(session(row)?);
        }
        let limit = usize::try_from(limit)?;
        let has_more = sessions.len() > limit;
        sessions.truncate(limit);
        Ok(Page {
            sessions,
            available_sources,
            has_more,
        })
    }

    fn thread(&self, id: Uuid) -> Result<(DomainSession, PathBuf)> {
        self.thread_in_state(id, None)
    }

    fn thread_in_state(
        &self,
        id: Uuid,
        archived: Option<bool>,
    ) -> Result<(DomainSession, PathBuf)> {
        let mut statement = self.db.prepare(&format!(
            "SELECT * FROM ({}) WHERE id=?1 AND origin IS NOT NULL AND (?2 IS NULL OR archived=?2)",
            self.projection
        ))?;
        let mut rows = statement.query(params![id.to_string(), archived])?;
        let row = rows.next()?.context("thread not found")?;
        Ok((
            session(row)?,
            PathBuf::from(row.get::<_, String>("rollout_path")?),
        ))
    }
}

#[cfg(test)]
mod observation_tests {
    use super::*;

    #[tokio::test]
    async fn missing_runtime_socket_is_reported_without_runtime_discovery() -> Result<()> {
        let home = tempfile::tempdir()?;
        let codex = Codex::new(home.path().to_path_buf());
        let observation = codex.observe(Uuid::new_v4()).await?;
        assert!(!observation.loaded);
        assert_eq!(observation.reason.as_deref(), Some("runtimeNotRunning"));
        assert!(observation.thread_id.is_none());
        Ok(())
    }
}
