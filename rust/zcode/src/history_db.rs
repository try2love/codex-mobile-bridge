//! The two ZCode databases belong to the same native profile. Keep the read
//! transaction open only for one bounded projection, including its reply labels.
use crate::history::{
    SavedDetailOptions, SavedHistoryError as Error, SavedHistorySnapshot, SavedSession,
    SavedSessionDetail, SavedSessionsList, TaskIndexRow, TranscriptPartRow, TranscriptSessionRow,
    VerifiedHistoryPaths, verify_history_paths,
};
use crate::reply_metadata::{ModelUsageRecord, TranscriptMessageRow};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, params};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use url::Url;

type Result<T> = std::result::Result<T, Error>;
const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_ROWS: usize = 4096;

impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
        Self::DatabaseUnavailable
    }
}

#[derive(Clone)]
pub struct SavedHistoryStore {
    home: PathBuf,
}

impl SavedHistoryStore {
    pub fn new(home: PathBuf) -> Self {
        Self { home }
    }

    fn paths(&self) -> Result<VerifiedHistoryPaths> {
        if !self.home.is_absolute() || self.home.to_str().is_none() {
            return Err(Error::PathChanged);
        }
        verify_history_paths(&self.home)?.ok_or(Error::DatabaseUnavailable)
    }

    pub fn revision(&self) -> Result<String> {
        let paths = self.paths()?;
        let mut digest = Sha256::new();
        for db in [paths.index_db, paths.transcript_db] {
            // A read may update the shared-memory reader marks, but only the main
            // database and its journal/WAL can change committed content.
            for suffix in ["", "-wal", "-journal"] {
                let mut name = db.as_os_str().to_owned();
                name.push(suffix);
                digest.update(name.as_encoded_bytes());
                let meta = match fs::symlink_metadata(name) {
                    Err(e) if !suffix.is_empty() && e.kind() == std::io::ErrorKind::NotFound => {
                        continue;
                    }
                    Ok(meta) if meta.is_file() => meta,
                    _ => return Err(Error::PathChanged),
                };
                digest.update(meta.len().to_le_bytes());
                let modified = meta.modified().map_err(|_| Error::PathChanged)?;
                digest.update(
                    modified
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_err(|_| Error::PathChanged)?
                        .as_nanos()
                        .to_le_bytes(),
                );
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    digest.update(meta.dev().to_le_bytes());
                    digest.update(meta.ino().to_le_bytes());
                }
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    digest.update(meta.creation_time().to_le_bytes());
                }
            }
        }
        Ok(format!("{:x}", digest.finalize()))
    }

    pub fn list(&self) -> Result<SavedSessionsList> {
        self.read(None, |_, snapshot| Ok(snapshot.saved_sessions()))
    }

    pub fn target(&self, id: &str) -> Result<SavedSession> {
        self.read(Some(id), |_, snapshot| snapshot.saved_target(id))
    }

    pub fn detail(&self, id: &str, options: &SavedDetailOptions) -> Result<SavedSessionDetail> {
        self.read(Some(id), |db, mut snapshot| {
            let session = snapshot.saved_target(id)?;
            if !session.index_only {
                read_page(db, &mut snapshot, id, options)?;
            }
            snapshot.saved_detail(id, options)
        })
    }

    fn read<T>(
        &self,
        id: Option<&str>,
        project: impl FnOnce(&Connection, SavedHistorySnapshot) -> Result<T>,
    ) -> Result<T> {
        let paths = self.paths()?;
        let revision = self.revision()?;
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NOFOLLOW
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut connection = Connection::open_with_flags(&paths.index_db, flags)?;
        connection.busy_timeout(Duration::from_millis(200))?;
        connection.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;
        let mut transcript =
            Url::from_file_path(&paths.transcript_db).map_err(|_| Error::PathChanged)?;
        transcript.set_query(Some("mode=ro"));
        connection.execute("ATTACH DATABASE ?1 AS cli", [transcript.as_str()])?;
        let db = connection.transaction()?;
        let mut snapshot = read_tasks(&db, id)?;
        snapshot.revision = Some(revision.clone());
        let value = project(&db, snapshot)?;
        if revision != self.revision()? {
            return Err(Error::HistoryChanged);
        }
        Ok(value)
    }
}

fn read_tasks(db: &Connection, id: Option<&str>) -> Result<SavedHistorySnapshot> {
    let mut query = db.prepare(
        "SELECT t.task_id, t.title, t.workspace_path, t.updated_at, t.archived, t.model,
                c.id, c.directory, c.time_deleted
         FROM tasks t LEFT JOIN cli.session c ON c.id=t.task_id
         WHERE t.deleted=0 AND t.host_id='local' AND t.provider='glm'
           AND t.workspace_identity IS NULL AND (?1 IS NULL OR t.task_id=?1)
         ORDER BY t.updated_at DESC LIMIT ?2",
    )?;
    let mut snapshot = SavedHistorySnapshot::default();
    let mut rows = query.query(params![id, MAX_ROWS as i64 + 1])?;
    let mut ids = HashSet::new();
    let mut bytes = 0;
    while let Some(row) = rows.next()? {
        let key: String = row.get(0)?;
        if key.is_empty()
            || key.len() > 256
            || key.chars().any(char::is_control)
            || !ids.insert(key.clone())
            || ids.len() > MAX_ROWS
        {
            return Err(Error::DatabaseUnavailable);
        }
        for column in [0, 1, 2, 5, 6, 7] {
            if let rusqlite::types::ValueRef::Text(text) = row.get_ref(column)? {
                bytes += text.len();
            }
        }
        if bytes > MAX_BYTES {
            return Err(Error::DatabaseUnavailable);
        }
        let workspace_path: Option<String> = row.get(2)?;
        if workspace_path
            .as_deref()
            .is_none_or(|cwd| !Path::new(cwd).is_absolute())
        {
            continue;
        }
        snapshot.tasks.push(TaskIndexRow {
            task_id: key.clone(),
            title: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
            workspace_path,
            updated_at: row.get(3)?,
            archived: row.get(4)?,
            model: row.get(5)?,
            deleted: false,
            host_id: "local".into(),
            provider: "glm".into(),
            workspace_identity: None,
        });
        if let Some(native) = row.get::<_, Option<String>>(6)? {
            if native != key {
                return Err(Error::SessionNotFound);
            }
            snapshot.sessions.push(TranscriptSessionRow {
                id: native,
                directory: row.get(7)?,
                time_deleted: row.get(8)?,
            });
        }
    }
    Ok(snapshot)
}

fn bounded_json(row: &Row<'_>, column: usize, bytes: &mut usize) -> Result<Value> {
    let raw = row
        .get_ref(column)?
        .as_bytes()
        .map_err(|_| Error::TranscriptUnavailable)?;
    *bytes += raw.len();
    if *bytes > MAX_BYTES {
        return Err(Error::TranscriptUnavailable);
    }
    serde_json::from_slice(raw).map_err(|_| Error::TranscriptUnavailable)
}

fn read_page(
    db: &Connection,
    snapshot: &mut SavedHistorySnapshot,
    id: &str,
    opts: &SavedDetailOptions,
) -> Result<()> {
    let limit = opts.history_limit.unwrap_or(40).clamp(1, 100);
    let mut bytes = 0;
    // The anchor belongs to the same session. Only its ordering fields matter.
    let before = opts.history_before.as_deref().filter(|s| !s.is_empty());
    if let Some(anchor) = before {
        let (sequence, time_created) = db
            .query_row(
                "SELECT sequence,time_created FROM cli.message WHERE session_id=?1 AND id=?2",
                params![id, anchor],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or(Error::HistoryChanged)?;
        snapshot.messages.push(TranscriptMessageRow {
            id: anchor.into(),
            session_id: id.into(),
            sequence,
            time_created,
            data: Value::Null,
        });
    }
    // Skip hidden records before LIMIT. The snapshot projector also applies its
    // visibility rules before it builds public messages and process rows.
    let mut query = db.prepare(
        "SELECT m.id,m.sequence,m.time_created,m.data
         FROM cli.message m
         WHERE m.session_id=?1
           AND (?2 IS NULL OR (m.sequence,m.time_created,m.id)<
               (SELECT sequence,time_created,id FROM cli.message WHERE session_id=?1 AND id=?2))
           AND json_extract(m.data,'$.role') IN ('user','assistant')
           AND json_extract(m.data,'$.semantics.uiVisibility')='visible'
           AND coalesce(json_extract(m.data,'$.synthetic'),0)=0
           AND ((json_extract(m.data,'$.role')='user' AND
                 (CASE WHEN json_type(m.data,'$.metadata.conversationInputIntent.attachments')='array'
                       THEN json_array_length(m.data,'$.metadata.conversationInputIntent.attachments')
                       ELSE json_array_length(m.data,'$.metadata.inputIntent.attachmentRefs') END)>0)
                OR EXISTS (SELECT 1 FROM cli.part p WHERE p.session_id=m.session_id AND p.message_id=m.id
                     AND (json_extract(p.data,'$.type')='text' OR
                         (?3 AND json_extract(m.data,'$.role')='assistant' AND json_extract(p.data,'$.type') IN ('reasoning','tool')))
                     AND coalesce(json_extract(p.data,'$.synthetic'),0)=0
                     AND coalesce(json_extract(p.data,'$.ignored'),0)=0
                     AND coalesce(json_extract(p.data,'$.metadata.visibility'),'visible')='visible'))
         ORDER BY m.sequence DESC,m.time_created DESC,m.id DESC LIMIT ?4")?;
    let mut records = query.query(params![id, before, opts.history_sync, limit as i64 + 1])?;
    let mut keys = Vec::new();
    while let Some(row) = records.next()? {
        let key: String = row.get(0)?;
        if key.is_empty() || key.len() > 512 || keys.contains(&key) {
            return Err(Error::TranscriptUnavailable);
        }
        keys.push(key.clone());
        snapshot.messages.push(TranscriptMessageRow {
            id: key,
            session_id: id.into(),
            sequence: row.get(1)?,
            time_created: row.get(2)?,
            data: bounded_json(row, 3, &mut bytes)?,
        });
    }
    if keys.is_empty() {
        return Ok(());
    }
    let keys = serde_json::to_string(&keys).map_err(|_| Error::TranscriptUnavailable)?;
    let mut parts = db.prepare(
        "SELECT id,message_id,sequence,time_created,data FROM cli.part
         WHERE session_id=?1 AND message_id IN (SELECT value FROM json_each(?2))
           AND json_extract(data,'$.type') IN ('text','tool','reasoning')
           AND coalesce(json_extract(data,'$.synthetic'),0)=0
           AND coalesce(json_extract(data,'$.ignored'),0)=0
           AND coalesce(json_extract(data,'$.metadata.visibility'),'visible')='visible'
         LIMIT ?3",
    )?;
    let mut records = parts.query(params![id, keys, MAX_ROWS as i64 + 1])?;
    while let Some(row) = records.next()? {
        if snapshot.parts.len() == MAX_ROWS {
            return Err(Error::TranscriptUnavailable);
        }
        snapshot.parts.push(TranscriptPartRow {
            id: row.get(0)?,
            session_id: id.into(),
            message_id: row.get(1)?,
            sequence: row.get(2)?,
            time_created: row.get(3)?,
            data: bounded_json(row, 4, &mut bytes)?,
        });
    }
    read_reply_metadata(db, snapshot, id, &keys, &mut bytes)
}

fn read_reply_metadata(
    db: &Connection,
    snapshot: &mut SavedHistorySnapshot,
    id: &str,
    keys: &str,
    bytes: &mut usize,
) -> Result<()> {
    // A parent can be outside this page or model-only. Fetch only model fields,
    // never its text, parts or uiVisibility.
    let mut parents=db.prepare(
        "SELECT p.id,json_object('role','user','modelSelection',json_extract(p.data,'$.modelSelection'),
                                   'model',json_extract(p.data,'$.model'))
         FROM cli.message p WHERE p.session_id=?1 AND json_extract(p.data,'$.role')='user'
         AND p.id IN (SELECT json_extract(m.data,'$.parentID') FROM cli.message m
                     WHERE m.session_id=?1 AND m.id IN (SELECT value FROM json_each(?2)))")?;
    let mut rows = parents.query(params![id, keys])?;
    while let Some(row) = rows.next()? {
        let parent: String = row.get(0)?;
        if !snapshot.messages.iter().any(|m| m.id == parent) {
            snapshot.messages.push(TranscriptMessageRow {
                id: parent,
                session_id: id.into(),
                data: bounded_json(row, 1, bytes)?,
                ..Default::default()
            });
        }
    }
    let columns: i64 = db.query_row(
        "SELECT count(*) FROM pragma_table_info('model_usage','cli') WHERE name IN
         ('session_id','turn_id','assistant_message_id','model_id','variant','status','completed_at','attempt_index')",
        [], |row| row.get(0),
    )?;
    if columns == 8 {
        let mut query = db.prepare(
            "SELECT turn_id,assistant_message_id,model_id,variant,completed_at,attempt_index
             FROM cli.model_usage WHERE session_id=?1 AND status='completed'
             AND assistant_message_id IN (SELECT value FROM json_each(?2)) LIMIT ?3",
        )?;
        let rows = query
            .query_map(params![id, keys, MAX_ROWS as i64 + 1], |r| {
                Ok(ModelUsageRecord {
                    session_id: id.into(),
                    turn_id: r.get(0)?,
                    assistant_message_id: r.get(1)?,
                    model_id: r.get(2)?,
                    variant: r.get(3)?,
                    status: Some("completed".into()),
                    completed_at: r.get(4)?,
                    attempt_index: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if rows.len() > MAX_ROWS {
            return Err(Error::TranscriptUnavailable);
        }
        snapshot.model_usage = Some(rows);
    }
    Ok(())
}
