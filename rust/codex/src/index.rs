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
            reads: Arc::new(Semaphore::new(4)),
            cursor_key,
            diagnostics_home_source: DiscoveryHomeSource::Provided,
        }
    }

    pub fn with_discovery_home_source(mut self, source: DiscoveryHomeSource) -> Self {
        self.diagnostics_home_source = source;
        self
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
        let home = self.home.clone();
        let runtime =
            tokio::task::spawn_blocking(move || super::runtime::LocalRuntime::discover(home))
                .await??;
        let connected = runtime
            .connect_existing(std::time::Duration::from_secs(5))
            .await?;
        let crate::runtime::ConnectedRuntime { client, owner } = connected;
        if require_owner && owner.is_none() {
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
        let home = self.home.clone();
        let runtime =
            tokio::task::spawn_blocking(move || super::runtime::LocalRuntime::discover(home))
                .await??;
        let connected = runtime
            .connect_existing(std::time::Duration::from_secs(5))
            .await?;
        let crate::runtime::ConnectedRuntime { client, owner } = connected;
        let owner = owner.context("Codex quota requires a verified native runtime owner")?;
        runtime.verify_owner(&client, &owner).await?;
        let snapshot = crate::identity::read_quota_with(&client).await;
        let connection_alive = client.is_connected();
        let owner_check = runtime.verify_owner(&client, &owner).await;
        client.close().await;
        owner_check?;
        ensure!(
            connection_alive,
            "Codex app-server disconnected while reading quota"
        );
        snapshot
    }

    pub async fn profile_snapshot(&self) -> Result<crate::identity::CodexProfileSnapshot> {
        let _permit = self
            .reads
            .clone()
            .try_acquire_owned()
            .context("Codex read queue full")?;
        let home = self.home.clone();
        let runtime =
            tokio::task::spawn_blocking(move || super::runtime::LocalRuntime::discover(home))
                .await??;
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
        self.read_model_catalog(super::catalog::CatalogScope::Account)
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

    /// Keep the checked rollout, native image bytes and file I/O in the same bounded read.
    pub async fn history_image<T: Send + 'static>(
        &self,
        thread: Uuid,
        source: super::ImageLocator,
        read: impl FnOnce(&bridge_domain::HistoryImage, Option<&str>) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let key = self.cursor_key;
        self.read(move |index| {
            let (session, path) = index.thread(thread)?;
            let result = super::history::read_image(
                &index.root,
                &session,
                path.clone(),
                &key,
                &source,
                read,
            )?;
            ensure!(
                index.thread(thread)? == (session, path),
                "history owner changed"
            );
            Ok(result)
        })
        .await
    }

    async fn read_detail<const CHARS: usize>(
        &self,
        thread: Uuid,
        cursor: String,
        version: String,
        offset: usize,
    ) -> Result<HistoryDetail> {
        let cursor_key = self.cursor_key;
        self.read(move |index| {
            let (session, path) = index.thread(thread)?;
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
            let cwd = PathBuf::from(&session.cwd).canonicalize()?;
            let cwd = cwd
                .to_str()
                .context("Codex 工作目录无法无损表示")?
                .to_owned();
            let provenance = ThreadProvenance {
                thread_id: session.id,
                source: session.source,
                provider: session.model_provider,
                cwd: CanonicalPath::new(
                    cwd,
                    if cfg!(windows) {
                        PathFlavor::Windows
                    } else {
                        PathFlavor::Posix
                    },
                )?,
            };
            provenance.validate_for_observation()?;
            Ok(provenance)
        })
        .await
    }

    async fn observe_loaded(&self, thread: Uuid) -> Result<SessionObservation> {
        ensure!(!thread.is_nil(), "thread ID cannot be nil");
        if !self
            .home
            .join("app-server-control")
            .join("app-server-control.sock")
            .exists()
        {
            return Ok(SessionObservation::not_loaded("runtimeNotRunning"));
        }
        let home = self.home.clone();
        let runtime =
            tokio::task::spawn_blocking(move || super::runtime::LocalRuntime::discover(home))
                .await??;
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
        ensure!(!thread.is_nil(), "thread ID cannot be nil");
        if !self
            .home
            .join("app-server-control")
            .join("app-server-control.sock")
            .exists()
        {
            return Ok(None);
        }
        let home = self.home.clone();
        let runtime =
            tokio::task::spawn_blocking(move || super::runtime::LocalRuntime::discover(home))
                .await??;
        super::live::read_loaded_active_turn_id(
            &runtime,
            thread,
            std::time::Duration::from_secs(5),
            std::time::Duration::from_secs(5),
        )
        .await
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
}

#[async_trait]
impl ModelCatalogReader for Codex {
    async fn models(&self, thread: Uuid) -> Result<bridge_domain::ModelCatalog> {
        let (cwd, provider) = self
            .read(move |index| {
                let (session, _) = index.thread(thread)?;
                let cwd = PathBuf::from(session.cwd).canonicalize()?;
                ensure!(cwd.is_dir(), "Codex 模型目录工作路径不可用");
                Ok((cwd, session.model_provider))
            })
            .await?;
        self.read_model_catalog(super::catalog::CatalogScope::Session {
            cwd: &cwd,
            provider: &provider,
        })
        .await
    }
}

impl Codex {
    async fn read_model_catalog(
        &self,
        scope: super::catalog::CatalogScope<'_>,
    ) -> Result<bridge_domain::ModelCatalog> {
        let _permit = self.reads.try_acquire().context("Codex read queue full")?;
        let home = self.home.clone();
        let runtime =
            tokio::task::spawn_blocking(move || super::runtime::LocalRuntime::discover(home))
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
        let cwd = self
            .read(move |index| {
                let (session, _) = index.thread(thread)?;
                let cwd = PathBuf::from(session.cwd).canonicalize()?;
                ensure!(cwd.is_dir(), "Codex Skill 工作路径不可用");
                Ok(cwd)
            })
            .await?;
        let home = self.home.clone();
        let runtime =
            tokio::task::spawn_blocking(move || super::runtime::LocalRuntime::discover(home))
                .await??;
        let connected = runtime
            .connect_existing(std::time::Duration::from_secs(5))
            .await?;
        let client = connected.client;
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(60),
            super::catalog::read_skills_with(&client, &cwd, &query, offset, limit, &ids, refresh),
        )
        .await
        .context("Codex Skill catalog read timed out");
        client.close().await;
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
        ensure!(search.query.chars().count() <= 200, "query too long");
        ensure!((1..=100).contains(&limit), "invalid session page size");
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
        let mut statement = self.db.prepare(&format!("SELECT * FROM ({}) WHERE origin IS NOT NULL AND archived=?1 AND (?2 IS NULL OR origin=?2)
            AND (instr(lower(caption),lower(?3)) OR instr(lower(cwd),lower(?3))) ORDER BY updated_at DESC,id DESC LIMIT ?4 OFFSET ?5",self.projection))?;
        let mut rows = statement.query(params![
            search.archived,
            filter,
            search.query,
            i64::from(limit) + 1,
            search.offset
        ])?;
        let mut sessions = Vec::new();
        while let Some(row) = rows.next()? {
            sessions.push(session(row)?);
        }
        let has_more = sessions.len() > usize::from(limit);
        sessions.truncate(usize::from(limit));
        Ok(Page {
            sessions,
            available_sources,
            has_more,
        })
    }

    fn thread(&self, id: Uuid) -> Result<(DomainSession, PathBuf)> {
        let mut statement = self.db.prepare(&format!(
            "SELECT * FROM ({}) WHERE id=?1 AND origin IS NOT NULL",
            self.projection
        ))?;
        let mut rows = statement.query([id.to_string()])?;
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
