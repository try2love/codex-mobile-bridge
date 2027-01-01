//! Saved local Antigravity sessions. The directory owns the session, even when
//! the native source label says CLI inside the App database.
mod accounts;
mod annotation;
mod catalog;
mod clock;
mod commands;
mod hook;
mod interactions;
mod native;
mod quota;
mod side_chat;
mod tasks;
#[cfg(test)]
mod tests;
mod transcript;

pub use accounts::AccountSources;
pub use clock::CompletionProbe;
pub use commands::{Commands, MessageFiles, PreparedMessage, WorkMode, needs_commands};
pub use hook::{HookEvent, HookKind};
pub use interactions::{Interaction, Observation};
pub use native::NativeSession;
pub use side_chat::{SideChat, SideQuestion};
pub use transcript::ImageSource;

use crate::workspace::{bounded_file_bytes, is_link_or_reparse, local_path};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags, limits::Limit};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

const SURFACES: [(&str, &str, &str); 3] = [
    ("app", "Antigravity 2.0", "antigravity"),
    ("ide", "Antigravity IDE", "antigravity-ide"),
    ("cli", "Antigravity CLI", "antigravity-cli"),
];
const DATABASE: &str = "conversation_summaries.db";

#[derive(Clone)]
pub struct Store {
    root: PathBuf,
    side: Option<SideChat>,
}

pub struct Page {
    pub session: Value,
    pub messages: Vec<Value>,
    pub revision: String,
    pub before: Option<String>,
    pub images: Vec<(String, ImageSource)>,
    pub edits: std::collections::HashMap<String, bridge_domain::recorded_edit::EditEvidence>,
    pub completion: Option<CompletionProbe>,
}

struct Session {
    root: PathBuf,
    cid: String,
    summary: Value,
}

impl Session {
    fn image_root(&self, path: &Path, allow_project: bool) -> Option<&Path> {
        let directory = self.root.join("brain").join(&self.cid);
        // Resolve from the surface so the workspace reader also checks brain/
        // and the session directory for symlinks and Windows reparse points.
        if path.starts_with(&directory) {
            return Some(&self.root);
        }
        let project = Path::new(self.summary["cwd"].as_str()?);
        (allow_project
            && self.summary["archived"] == false
            && project.is_absolute()
            && project.parent().is_some()
            && path.starts_with(project))
        .then_some(project)
    }
}

fn present(path: &Path, directory: bool) -> Result<bool> {
    let metadata = match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        result => result?,
    };
    ensure!(
        !is_link_or_reparse(&metadata)
            && if directory {
                metadata.is_dir()
            } else {
                metadata.is_file()
            },
        "Antigravity 路径无效"
    );
    Ok(true)
}

fn database_present(root: &Path) -> Result<bool> {
    if !present(root, true)? || !present(&root.join(DATABASE), false)? {
        return Ok(false);
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        present(&root.join(format!("{DATABASE}{suffix}")), false)?;
    }
    Ok(true)
}

fn checked_bytes(root: &Path, relative: &str, limit: usize) -> Result<Vec<u8>> {
    bounded_file_bytes(root, relative, limit)
        .map_err(anyhow::Error::msg)?
        .context("Antigravity 历史超过读取限制")
}

fn timestamp(raw: &str) -> Option<i64> {
    if let Ok(n) = raw.parse::<f64>() {
        return n
            .is_finite()
            .then_some((if n.abs() >= 1e12 { n } else { n * 1000.0 }) as i64);
    }
    OffsetDateTime::parse(raw, &Rfc3339)
        .ok()
        .map(|t| (t.unix_timestamp_nanos() / 1_000_000) as i64)
}

fn workspace(raw: &str) -> String {
    let uris = serde_json::from_str::<Vec<String>>(raw).unwrap_or_else(|_| vec![raw.to_owned()]);
    // A directory URI can have a trailing slash. Keep the drive root intact.
    uris.iter()
        .find_map(|uri| local_path(uri))
        .map(|path| {
            path.components()
                .collect::<PathBuf>()
                .to_string_lossy()
                .into_owned()
        })
        .unwrap_or_default()
}

fn database(root: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(
        root.join(DATABASE),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NOFOLLOW
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.busy_timeout(Duration::from_millis(250))?;
    db.set_limit(Limit::SQLITE_LIMIT_LENGTH, 4 * 1024 * 1024)?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;
    Ok(db)
}

impl Store {
    pub fn new(home: &Path) -> Self {
        Self {
            root: home.join(".gemini"),
            side: None,
        }
    }

    // Inventory checks directory presence only, never opens a client database.
    pub fn configured(&self) -> bool {
        self.root.is_absolute()
            && present(&self.root, true).unwrap_or(false)
            && SURFACES
                .iter()
                .any(|(_, _, folder)| present(&self.root.join(folder), true).unwrap_or(false))
    }

    fn roots(&self) -> Result<Vec<(&'static str, PathBuf)>> {
        ensure!(self.root.is_absolute(), "用户目录无效");
        let mut roots = Vec::new();
        if present(&self.root, true)? {
            for (key, _, folder) in SURFACES {
                let root = self.root.join(folder);
                if database_present(&root)? {
                    roots.push((key, root));
                }
            }
        }
        Ok(roots)
    }

    fn registered_directories(
        &self,
    ) -> Result<Vec<(&'static str, bridge_platform::LocalDirectoryIdentity)>> {
        self.roots()?
            .into_iter()
            .map(|(key, root)| Ok((key, bridge_platform::inspect_local_directory(&root)?)))
            .collect()
    }

    fn directory_digest(
        roots: &[(&str, bridge_platform::LocalDirectoryIdentity)],
    ) -> Result<String> {
        let mut hash = Sha256::new();
        ensure!(!roots.is_empty(), "未发现本机 Antigravity 会话库");
        for (key, identity) in roots {
            hash.update(serde_json::to_vec(&(
                key,
                &identity.canonical_path,
                &identity.object_id,
            ))?);
        }
        Ok(hex::encode(hash.finalize()))
    }

    pub fn identity(&self) -> Result<String> {
        Self::directory_digest(&self.registered_directories()?)
    }

    fn sessions(&self, target: Option<&str>) -> Result<Vec<Session>> {
        let mut result = Vec::new();
        for (key, root) in self.roots()? {
            let mut db = database(&root)?;
            let tx = db.transaction()?;
            let has_archive:bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversations_fts') WHERE name='archived')",[],|row|row.get(0))?;
            let has_input: bool = tx.query_row(
                "SELECT count(*)=2 FROM pragma_table_info('conversation_summaries')
                 WHERE name IN ('last_user_input_time','last_user_input_step_index')",
                [],
                |row| row.get(0),
            )?;
            let input_columns = if has_input {
                "substr(CAST(last_user_input_time AS TEXT),1,64),last_user_input_step_index"
            } else {
                "NULL,NULL"
            };
            let mut query = tx.prepare(&format!(
                "SELECT conversation_id,substr(coalesce(title,''),1,512),substr(coalesce(preview,''),1,4096),
                 CAST(coalesce(last_modified_time,'') AS TEXT),substr(coalesce(workspace_uris,''),1,16384),
                 coalesce(source,''),coalesce(step_count,0),{input_columns}
                 FROM conversation_summaries WHERE nesting_depth=0 AND coalesce(parent_conversation_id,'')=''
                 ORDER BY last_modified_time DESC,conversation_id LIMIT 300"))?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                let cid: String = row.get(0)?;
                if cid.len() != 36 || Uuid::parse_str(&cid).is_err() {
                    continue;
                }
                let id = gateway_id(key, &cid);
                if target.is_some_and(|value| value != id) {
                    continue;
                }
                let (annotation, archived) = annotation::read(&root, &cid)?;
                let archived = match archived {
                    Some(value)=>value,
                    None if has_archive => tx.query_row("SELECT EXISTS(SELECT 1 FROM conversations_fts WHERE conversation_id=?1 AND archived=1)",[&cid],|r|r.get::<_,bool>(0))?,
                    None=>false,
                };
                let title: String = row.get(1)?;
                let title = annotation.filter(|s| !s.trim().is_empty()).unwrap_or(title);
                let title = if title.trim().is_empty() {
                    let preview: String = row.get(2)?;
                    transcript::user_text(&preview)
                        .lines()
                        .next()
                        .filter(|text| !text.is_empty())
                        .map(|text| text.chars().take(80).collect())
                        .unwrap_or_else(|| format!("聊天 {}", &cid[..8]))
                } else {
                    title.trim().chars().take(512).collect()
                };
                let cwd = workspace(&row.get::<_, String>(4)?);
                let source: String = row.get(5)?;
                let backend = if key == "app" && source == "CORTEX_TRAJECTORY_SOURCE_CLI" {
                    "cli"
                } else {
                    key
                };
                let updated = timestamp(&row.get::<_, String>(3)?).unwrap_or_default();
                let step_count: i64 = row.get(6)?;
                let mut summary = json!({"id":id,"provider":"antigravity","host":"local","backend":backend,"surfaceDirKey":key,
                    "title":title,"updatedAt":updated,"cwd":cwd,"projectId":if cwd.is_empty(){format!("{key}:unassigned")}else{cwd.clone()},
                    "projectName":Path::new(&cwd).file_name().and_then(|s|s.to_str()).unwrap_or("Antigravity"),
                    "stepCount":step_count,"archived":archived,"status":"idle","runtimeKnown":false,
                    "connected":false,"readOnly":true,"capabilities":{"tasks":true,"send":false,"interrupt":false,"approve":false,"rename":false,"archive":false,"unarchive":false}});
                if let Ok(index) = row.get::<_, i64>(8)
                    && (0..step_count).contains(&index)
                    && let Some(start) = row.get::<_, String>(7).ok().as_deref().and_then(timestamp)
                    && start > 0
                {
                    summary["lastUserInputAt"] = json!(start);
                    summary["lastUserInputStepIndex"] = json!(index);
                }
                ensure!(
                    !result.iter().any(|s: &Session| s.summary["id"] == id),
                    "Antigravity 会话归属不唯一"
                );
                result.push(Session {
                    root: root.clone(),
                    cid,
                    summary,
                });
            }
        }
        result.sort_by_key(|session| std::cmp::Reverse(session.summary["updatedAt"].as_i64()));
        Ok(result)
    }

    pub fn list(&self) -> Result<Vec<Value>> {
        Ok(self
            .sessions(None)?
            .into_iter()
            .map(|item| item.summary)
            .collect())
    }

    // Subscriptions use only native file metadata. Transcript bytes are read
    // on demand by the authenticated detail/sync handlers.
    pub fn revision(&self, ids: &[String]) -> Result<u64> {
        self.watched_revision(ids, &[])
    }

    pub fn watched_revision(&self, ids: &[String], agents: &[String]) -> Result<u64> {
        let mut hash = Sha256::new();
        let mut stamp = |path: PathBuf| -> Result<()> {
            hash.update(path.as_os_str().as_encoded_bytes());
            if present(&path, false)? {
                let meta = fs::symlink_metadata(path)?;
                hash.update(meta.len().to_le_bytes());
                hash.update(
                    meta.modified()?
                        .duration_since(std::time::UNIX_EPOCH)?
                        .as_nanos()
                        .to_le_bytes(),
                );
            }
            Ok(())
        };
        for (_, root) in self.roots()? {
            stamp(root.join(DATABASE))?;
            stamp(root.join(format!("{DATABASE}-wal")))?;
        }
        if !ids.is_empty() || !agents.is_empty() {
            for item in self.sessions(None)? {
                if agents.iter().any(|id| item.summary["id"] == *id) {
                    tasks::watch(&item, &mut stamp)?;
                }
                if ids.iter().any(|id| item.summary["id"] == *id) {
                    let mut dir = item.root;
                    let mut exists = true;
                    for component in ["brain", &item.cid, ".system_generated", "logs"] {
                        dir.push(component);
                        if !present(&dir, true)? {
                            exists = false;
                            break;
                        }
                    }
                    if exists {
                        stamp(dir.join("transcript.jsonl"))?;
                        stamp(dir.join("transcript_full.jsonl"))?;
                    }
                }
            }
        }
        Ok(u64::from_le_bytes(hash.finalize()[..8].try_into().unwrap()))
    }

    pub fn management(&self) -> Result<Value> {
        let sessions = self.list()?;
        let mut surfaces = vec![];
        for (key, name, _) in SURFACES {
            let rows: Vec<_> = sessions
                .iter()
                .filter(|row| row["surfaceDirKey"] == key)
                .map(|row| json!({"id":row["id"],"title":row["title"],"archived":row["archived"]}))
                .collect();
            let connected = !rows.is_empty() && self.native_endpoint(key).is_ok();
            surfaces.push(json!({"id":key,"name":name,"connected":connected,"historyAvailable":!rows.is_empty(),"sessions":rows}));
        }
        Ok(json!({"readOnly":true,"enabled":false,"surfaces":surfaces}))
    }

    fn target(&self, id: &str) -> Result<Session> {
        if let Some(side) = self.side.as_ref().filter(|side| side.id() == id) {
            return side.session(self);
        }
        let mut matches = self.sessions(Some(id))?;
        ensure!(matches.len() <= 1, "原生会话不唯一");
        matches.pop().context("找不到本机 Antigravity 会话")
    }

    pub fn project(&self, id: &str) -> Result<PathBuf> {
        let session = self.target(id)?;
        let path = Path::new(session.summary["cwd"].as_str().context("项目目录不可用")?);
        ensure!(
            session.summary["archived"] == false && path.is_absolute() && path.parent().is_some(),
            "项目目录不可用"
        );
        let identity = bridge_platform::inspect_local_directory(path)?;
        let canonical = path.canonicalize()?;
        let checked = bridge_platform::inspect_local_directory(&canonical)?;
        ensure!(checked.object_id == identity.object_id, "项目目录已变化");
        Ok(canonical)
    }

    pub fn page(&self, id: &str, before: Option<&str>, limit: usize) -> Result<Page> {
        let session = self.target(id)?;
        transcript::page(session, before, limit)
    }

    pub fn history_image(
        &self,
        id: &str,
        reference: &str,
        source: &ImageSource,
        allow_project: bool,
    ) -> Result<(String, Vec<u8>)> {
        let session = self.target(id)?;
        let (path, mime) = transcript::image(&session, reference, source)?;
        let root = session
            .image_root(&path, allow_project)
            .context("图片超出会话范围")?;
        let relative = path.strip_prefix(root)?.to_str().context("图片路径无效")?;
        #[cfg(windows)]
        let relative = &relative.replace('\\', "/");
        let bytes = checked_bytes(root, relative, 20 * 1024 * 1024)?;
        let current = self.target(id)?;
        ensure!(
            current.root == session.root && current.summary == session.summary,
            "原生会话已变化"
        );
        Ok((mime, bytes))
    }
}

fn gateway_id(surface: &str, cid: &str) -> String {
    Uuid::new_v5(
        &Uuid::NAMESPACE_URL,
        format!("antigravity:{surface}:{cid}").as_bytes(),
    )
    .to_string()
}
