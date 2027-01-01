use anyhow::{Context, Result, ensure};
use bridge_domain::{
    DiscoveryCounts, DiscoveryDiagnostics, DiscoveryHomeSource, DiscoveryOrigin,
    DiscoveryReadState, DiscoveryReason, DiscoverySchema, DiscoveryTarget,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub(super) fn inspect(
    home: &Path,
    thread: Option<Uuid>,
    home_source: DiscoveryHomeSource,
) -> Result<DiscoveryDiagnostics> {
    let root = home.canonicalize().context("Codex 数据目录不可用")?;
    ensure!(root.is_dir(), "Codex 数据目录不是文件夹");
    let database = latest_database(&root)?;
    let db = Connection::open_with_flags(
        &database,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.busy_timeout(std::time::Duration::from_millis(500))?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;

    let columns = table_columns(&db)?;
    ensure!(
        columns.contains("id"),
        "Codex thread index lacks its id column"
    );
    let schema = DiscoverySchema {
        originator: columns.contains("originator"),
        source: columns.contains("source"),
        thread_source: columns.contains("thread_source"),
        rollout_path: columns.contains("rollout_path"),
    };
    let origin = origin_expression(&columns);
    let archived = column(&columns, "archived");
    let aggregate = format!(
        "SELECT
            COUNT(CASE WHEN origin = 'desktop' THEN 1 END),
            COUNT(CASE WHEN origin = 'cli' THEN 1 END),
            COUNT(CASE WHEN origin = 'ide' THEN 1 END),
            COUNT(CASE WHEN origin = 'other' THEN 1 END),
            COUNT(CASE WHEN origin = 'subagent' THEN 1 END),
            COUNT(CASE WHEN is_archived = 0 AND origin IN ('desktop', 'cli', 'ide') THEN 1 END),
            COUNT(CASE WHEN is_archived = 1 THEN 1 END)
         FROM (
            SELECT {origin} AS origin,
                   CASE WHEN COALESCE({archived}, 0) THEN 1 ELSE 0 END AS is_archived
            FROM threads
         )"
    );
    let counts = db.query_row(&aggregate, [], |row| {
        Ok(DiscoveryCounts {
            desktop: row.get::<_, i64>(0)? as u64,
            cli: row.get::<_, i64>(1)? as u64,
            ide: row.get::<_, i64>(2)? as u64,
            other: row.get::<_, i64>(3)? as u64,
            subagent: row.get::<_, i64>(4)? as u64,
            visible: row.get::<_, i64>(5)? as u64,
            archived: row.get::<_, i64>(6)? as u64,
        })
    })?;

    let target = match thread {
        Some(thread) => Some(inspect_target(&db, &root, &columns, thread)?),
        None => None,
    };

    Ok(DiscoveryDiagnostics::completed(
        home_source,
        counts,
        schema,
        target,
    ))
}

fn latest_database(home: &Path) -> Result<PathBuf> {
    let database = home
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
        .context("Codex database not found")?;
    Ok(database.path())
}

fn table_columns(db: &Connection) -> Result<HashSet<String>> {
    let mut statement = db.prepare("PRAGMA table_info(threads)")?;
    let columns = statement
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<HashSet<_>>>()?;
    ensure!(!columns.is_empty(), "Codex thread index is unavailable");
    Ok(columns)
}

fn column(columns: &HashSet<String>, name: &'static str) -> &'static str {
    if columns.contains(name) { name } else { "NULL" }
}

// A daemon can retain the first Bridge client's originator on subsequent
// connections. Only an explicit CLI thread from that client is attachable.
pub(super) fn origin_expression(columns: &HashSet<String>) -> String {
    let originator = column(columns, "originator");
    let source = column(columns, "source");
    let thread_source = column(columns, "thread_source");
    // An absent column in older databases is different from a saved NULL.
    let bridge_clients = if columns.contains("thread_source") {
        "'codex-mobile-bridge-rust', 'codex-mobile-bridge-cli'"
    } else {
        "'codex-mobile-bridge-rust'"
    };
    format!(
        "CASE
            WHEN {thread_source} = 'subagent'
                 OR {source} LIKE '%\"subagent\"%' THEN 'subagent'
            WHEN {originator} = 'codex_vscode' THEN 'ide'
            WHEN {originator} IN ({bridge_clients}) AND {source} = 'vscode' THEN
                 CASE WHEN {thread_source} = 'cli' THEN 'cli'
                      WHEN {thread_source} IS NULL THEN 'desktop'
                      ELSE 'other' END
            WHEN {thread_source} = 'cli'
                 AND {originator} IN ('Codex Desktop', 'codex_work_desktop', 'codex_mobile_bridge') THEN 'cli'
            WHEN {originator} IN ('Codex Desktop', 'codex_work_desktop', 'codex_mobile_bridge')
                 OR ({originator} IS NULL AND {source} = 'vscode') THEN 'desktop'
            WHEN {originator} IN ('codex-tui', 'codex_cli_rs', 'codex_exec',
                                  'codex-mobile-bridge-cli', 'codex_mobile_bridge_wsl')
                 OR ({originator} IS NULL AND {source} = 'cli') THEN 'cli'
            ELSE 'other'
         END"
    )
}

fn inspect_target(
    db: &Connection,
    home: &Path,
    columns: &HashSet<String>,
    thread: Uuid,
) -> Result<DiscoveryTarget> {
    let origin = origin_expression(columns);
    let archived = column(columns, "archived");
    let rollout_path = column(columns, "rollout_path");
    let query = format!(
        "SELECT {origin} AS origin,
                CASE WHEN COALESCE({archived}, 0) THEN 1 ELSE 0 END AS archived,
                {rollout_path} AS rollout_path
         FROM threads WHERE id = ?1 LIMIT 1"
    );
    let row = db
        .query_row(&query, params![thread.to_string()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, bool>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })
        .optional()?;
    let Some((origin, archived, rollout_path)) = row else {
        return Ok(DiscoveryTarget {
            found: false,
            origin: None,
            archived: None,
            reason: DiscoveryReason::Missing,
            read: DiscoveryReadState::Unavailable,
        });
    };

    let origin = match origin.as_str() {
        "desktop" => DiscoveryOrigin::Desktop,
        "cli" => DiscoveryOrigin::Cli,
        "ide" => DiscoveryOrigin::Ide,
        "subagent" => DiscoveryOrigin::Subagent,
        _ => DiscoveryOrigin::Other,
    };
    let reason = match origin {
        DiscoveryOrigin::Subagent => DiscoveryReason::Subagent,
        DiscoveryOrigin::Other => DiscoveryReason::UnsupportedOrigin,
        DiscoveryOrigin::Desktop | DiscoveryOrigin::Cli | DiscoveryOrigin::Ide => {
            match rollout_path.as_deref() {
                Some(path) if !path.is_empty() => inspect_rollout(home, path),
                _ => DiscoveryReason::RolloutMissing,
            }
        }
    };
    let read = if reason == DiscoveryReason::Readable {
        DiscoveryReadState::Ready
    } else {
        DiscoveryReadState::Unavailable
    };

    Ok(DiscoveryTarget {
        found: true,
        origin: Some(origin),
        archived: Some(archived),
        reason,
        read,
    })
}

fn inspect_rollout(home: &Path, stored_path: &str) -> DiscoveryReason {
    inspect_rollout_with(home, stored_path, |path, byte| {
        let mut file = File::open(path)?;
        file.read(byte).map(|_| ())
    })
}

fn inspect_rollout_with(
    home: &Path,
    stored_path: &str,
    read_probe: impl FnOnce(&Path, &mut [u8]) -> io::Result<()>,
) -> DiscoveryReason {
    let candidate = Path::new(stored_path);
    if !candidate.is_absolute() {
        return DiscoveryReason::RolloutOutsideHome;
    }
    let resolved = match candidate.canonicalize() {
        Ok(path) => path,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return DiscoveryReason::RolloutMissing;
        }
        Err(_) => return DiscoveryReason::RolloutUnreadable,
    };
    let allowed = [home.join("sessions"), home.join("archived_sessions")]
        .into_iter()
        .filter_map(|base| base.canonicalize().ok())
        .any(|base| resolved != base && resolved.starts_with(base));
    if !allowed {
        return DiscoveryReason::RolloutOutsideHome;
    }
    match fs::metadata(&resolved) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return DiscoveryReason::RolloutMissing,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return DiscoveryReason::RolloutMissing;
        }
        Err(_) => return DiscoveryReason::RolloutUnreadable,
    }
    let mut byte = [0_u8; 1];
    match read_probe(&resolved, &mut byte) {
        Ok(()) => DiscoveryReason::Readable,
        Err(_) => DiscoveryReason::RolloutUnreadable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::ErrorKind;
    use tempfile::TempDir;

    struct Fixture {
        home: TempDir,
        database: PathBuf,
    }

    impl Fixture {
        fn new(schema: &str) -> Result<Self> {
            let home = tempfile::tempdir()?;
            fs::create_dir(home.path().join("sessions"))?;
            fs::create_dir(home.path().join("archived_sessions"))?;
            let database = home.path().join("state_test.sqlite");
            let db = Connection::open(&database)?;
            db.execute_batch(schema)?;
            drop(db);
            Ok(Self { home, database })
        }

        fn insert(&self, values: (&str, &str, &str, &str, i64, Option<&str>)) -> Result<()> {
            let db = Connection::open(&self.database)?;
            db.execute(
                "INSERT INTO threads(id, originator, source, thread_source, archived, rollout_path)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![values.0, values.1, values.2, values.3, values.4, values.5],
            )?;
            Ok(())
        }

        fn inspect(&self, thread: Option<Uuid>) -> Result<DiscoveryDiagnostics> {
            inspect(self.home.path(), thread, DiscoveryHomeSource::Provided)
        }
    }

    const FULL_SCHEMA: &str = "CREATE TABLE threads(
        id TEXT PRIMARY KEY,
        originator TEXT,
        source TEXT,
        thread_source TEXT,
        archived INTEGER,
        rollout_path TEXT
    )";

    fn full_fixture() -> Result<Fixture> {
        Fixture::new(FULL_SCHEMA)
    }

    #[test]
    fn daemon_first_client_does_not_override_the_thread_source() -> Result<()> {
        let fixture = full_fixture()?;
        let db = Connection::open(&fixture.database)?;
        for client in ["codex-mobile-bridge-rust", "codex-mobile-bridge-cli"] {
            for source in [None, Some("cli"), Some("subagent"), Some("unexpected")] {
                db.execute(
                    "INSERT INTO threads(id, originator, source, thread_source, archived)
                     VALUES (?1, ?2, 'vscode', ?3, 0)",
                    params![Uuid::new_v4().to_string(), client, source],
                )?;
            }
        }
        let counts = fixture.inspect(None)?.counts.context("counts missing")?;
        assert_eq!(
            (counts.desktop, counts.cli, counts.subagent, counts.other),
            (2, 2, 2, 2)
        );
        let old = Fixture::new(
            "CREATE TABLE threads(id TEXT,originator TEXT,source TEXT,archived INTEGER)",
        )?;
        Connection::open(&old.database)?.execute(
            "INSERT INTO threads VALUES ('legacy','codex-mobile-bridge-cli','vscode',0)",
            [],
        )?;
        let legacy = old.inspect(None)?.counts.context("legacy counts missing")?;
        assert_eq!((legacy.desktop, legacy.cli), (0, 1));
        Ok(())
    }

    #[test]
    fn aggregates_origins_subagents_visibility_and_archived_counts() -> Result<()> {
        let fixture = full_fixture()?;
        fixture.insert(("desktop", "Codex Desktop", "vscode", "user", 0, None))?;
        fixture.insert(("cli", "codex_exec", "exec", "user", 0, None))?;
        fixture.insert(("ide", "codex_vscode", "vscode", "user", 0, None))?;
        fixture.insert(("subagent-source", "", "{\"subagent\":{}}", "user", 0, None))?;
        fixture.insert(("subagent-column", "", "", "subagent", 0, None))?;
        fixture.insert(("other", "unknown-provider", "other", "user", 0, None))?;
        fixture.insert(("archived", "Codex Desktop", "vscode", "user", 1, None))?;

        let result = fixture.inspect(None)?;
        let counts = result.counts.context("counts missing")?;
        assert_eq!(counts.desktop, 2);
        assert_eq!(counts.cli, 1);
        assert_eq!(counts.ide, 1);
        assert_eq!(counts.other, 1);
        assert_eq!(counts.subagent, 2);
        assert_eq!(counts.visible, 3);
        assert_eq!(counts.archived, 1);
        assert_eq!(result.home_source, Some(DiscoveryHomeSource::Provided));
        assert_eq!(
            result.schema,
            Some(DiscoverySchema {
                originator: true,
                source: true,
                thread_source: true,
                rollout_path: true,
            })
        );
        Ok(())
    }

    #[test]
    fn missing_optional_columns_are_reported_and_aggregate_safely() -> Result<()> {
        let fixture = Fixture::new(
            "CREATE TABLE threads(id TEXT PRIMARY KEY, originator TEXT, archived INTEGER)",
        )?;
        let db = Connection::open(&fixture.database)?;
        db.execute(
            "INSERT INTO threads(id, originator, archived) VALUES ('desktop', 'Codex Desktop', 0)",
            [],
        )?;
        drop(db);

        let result = fixture.inspect(None)?;
        assert_eq!(
            result.schema,
            Some(DiscoverySchema {
                originator: true,
                source: false,
                thread_source: false,
                rollout_path: false,
            })
        );
        let counts = result.counts.context("counts missing")?;
        assert_eq!(counts.desktop, 1);
        assert_eq!(counts.visible, 1);
        assert_eq!(counts.archived, 0);
        Ok(())
    }

    #[test]
    fn target_reports_missing_subagent_and_other_origins() -> Result<()> {
        let fixture = full_fixture()?;
        const SUBAGENT_ID: &str = "00000000-0000-0000-0000-000000000001";
        const OTHER_ID: &str = "00000000-0000-0000-0000-000000000002";
        fixture.insert((SUBAGENT_ID, "", "", "subagent", 0, None))?;
        fixture.insert((OTHER_ID, "unknown", "other", "user", 0, None))?;

        let missing = fixture
            .inspect(Some(Uuid::new_v4()))?
            .target
            .context("target missing")?;
        assert!(!missing.found);
        assert_eq!(missing.origin, None);
        assert_eq!(missing.archived, None);
        assert_eq!(missing.reason, DiscoveryReason::Missing);
        assert_eq!(missing.read, DiscoveryReadState::Unavailable);

        let subagent = fixture
            .inspect(Some(Uuid::parse_str(SUBAGENT_ID)?))?
            .target
            .context("subagent target missing")?;
        assert_eq!(subagent.origin, Some(DiscoveryOrigin::Subagent));
        assert_eq!(subagent.reason, DiscoveryReason::Subagent);
        let other = fixture
            .inspect(Some(Uuid::parse_str(OTHER_ID)?))?
            .target
            .context("other target missing")?;
        assert_eq!(other.origin, Some(DiscoveryOrigin::Other));
        assert_eq!(other.reason, DiscoveryReason::UnsupportedOrigin);
        Ok(())
    }

    #[test]
    fn target_reports_subagent_other_and_rollout_path_states() -> Result<()> {
        let fixture = full_fixture()?;
        let readable_path = fixture.home.path().join("sessions/readable.jsonl");
        fs::write(&readable_path, b"fixture content that must not be returned")?;
        let archived_path = fixture.home.path().join("archived_sessions/archived.jsonl");
        fs::write(&archived_path, b"archived fixture")?;
        let outside = fixture.home.path().parent().unwrap().join("outside.jsonl");
        fs::write(&outside, b"outside")?;
        let missing_path = fixture.home.path().join("sessions/missing.jsonl");
        fixture.insert((
            "00000000-0000-0000-0000-000000000001",
            "",
            "",
            "subagent",
            0,
            Some(readable_path.to_str().unwrap()),
        ))?;
        fixture.insert((
            "00000000-0000-0000-0000-000000000002",
            "unknown",
            "other",
            "user",
            0,
            Some(readable_path.to_str().unwrap()),
        ))?;
        fixture.insert((
            "00000000-0000-0000-0000-000000000003",
            "Codex Desktop",
            "vscode",
            "user",
            0,
            None,
        ))?;
        fixture.insert((
            "00000000-0000-0000-0000-000000000004",
            "Codex Desktop",
            "vscode",
            "user",
            0,
            Some(outside.to_str().unwrap()),
        ))?;
        fixture.insert((
            "00000000-0000-0000-0000-000000000005",
            "Codex Desktop",
            "vscode",
            "user",
            0,
            Some(missing_path.to_str().unwrap()),
        ))?;
        fixture.insert((
            "00000000-0000-0000-0000-000000000006",
            "codex_exec",
            "exec",
            "user",
            0,
            Some(readable_path.to_str().unwrap()),
        ))?;
        fixture.insert((
            "00000000-0000-0000-0000-000000000007",
            "Codex Desktop",
            "vscode",
            "user",
            1,
            Some(archived_path.to_str().unwrap()),
        ))?;

        let check = |id: &str| -> Result<DiscoveryTarget> {
            fixture
                .inspect(Some(Uuid::parse_str(id)?))?
                .target
                .context("target missing")
        };
        let subagent = check("00000000-0000-0000-0000-000000000001")?;
        assert_eq!(subagent.origin, Some(DiscoveryOrigin::Subagent));
        assert_eq!(subagent.reason, DiscoveryReason::Subagent);
        let other = check("00000000-0000-0000-0000-000000000002")?;
        assert_eq!(other.origin, Some(DiscoveryOrigin::Other));
        assert_eq!(other.reason, DiscoveryReason::UnsupportedOrigin);
        assert_eq!(
            check("00000000-0000-0000-0000-000000000003")?.reason,
            DiscoveryReason::RolloutMissing
        );
        assert_eq!(
            check("00000000-0000-0000-0000-000000000004")?.reason,
            DiscoveryReason::RolloutOutsideHome
        );
        assert_eq!(
            check("00000000-0000-0000-0000-000000000005")?.reason,
            DiscoveryReason::RolloutMissing
        );
        let readable = check("00000000-0000-0000-0000-000000000006")?;
        assert_eq!(readable.reason, DiscoveryReason::Readable);
        assert_eq!(readable.read, DiscoveryReadState::Ready);
        assert_eq!(readable.archived, Some(false));
        let serialized = serde_json::to_string(&fixture.inspect(Some(Uuid::parse_str(
            "00000000-0000-0000-0000-000000000006",
        )?))?)?;
        assert!(!serialized.contains(readable_path.to_str().unwrap()));
        assert!(!serialized.contains("fixture content that must not be returned"));
        let archived = check("00000000-0000-0000-0000-000000000007")?;
        assert_eq!(archived.reason, DiscoveryReason::Readable);
        assert_eq!(archived.archived, Some(true));
        Ok(())
    }

    #[test]
    fn target_unreadable_rollout_is_unavailable_without_exposing_path() -> Result<()> {
        let fixture = full_fixture()?;
        let rollout = fixture.home.path().join("sessions/protected.jsonl");
        fs::write(&rollout, b"private content")?;
        let result =
            inspect_rollout_with(fixture.home.path(), rollout.to_str().unwrap(), |_, _| {
                Err(io::Error::new(ErrorKind::PermissionDenied, "fixture"))
            });
        assert_eq!(result, DiscoveryReason::RolloutUnreadable);
        Ok(())
    }

    #[test]
    fn relative_rollout_paths_are_rejected() -> Result<()> {
        let fixture = full_fixture()?;
        assert_eq!(
            inspect_rollout(fixture.home.path(), "sessions/relative.jsonl"),
            DiscoveryReason::RolloutOutsideHome
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_rollout_cannot_escape_home() -> Result<()> {
        use std::os::unix::fs::symlink;

        let fixture = full_fixture()?;
        let outside = fixture
            .home
            .path()
            .parent()
            .unwrap()
            .join("symlink-target.jsonl");
        fs::write(&outside, b"outside")?;
        let link = fixture.home.path().join("sessions/linked.jsonl");
        symlink(&outside, &link)?;
        assert_eq!(
            inspect_rollout(fixture.home.path(), link.to_str().unwrap()),
            DiscoveryReason::RolloutOutsideHome
        );
        Ok(())
    }
}
