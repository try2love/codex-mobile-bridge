//! Keep the legacy identity comparison local. Only presentation fields cross stdout.
use super::open_regular;
use anyhow::{Context, Result, ensure};
use bridge_domain::WslProvider;
use bridge_transport::{WslAccountChange, WslAccountSummary, WslAccounts, WslProfileOperation};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{File, Metadata, OpenOptions},
    io::{ErrorKind, Read},
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawFd,
    },
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

const LIMIT: u64 = 2 * 1024 * 1024;
const STORE: &str = ".codex-mobile-bridge-accounts";
mod catalog;
mod edit;
mod native;
mod runtime;
mod switch;
mod transaction;
use transaction::Transaction;

fn open_directory(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
}

fn pinned(directory: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd()))
}

fn read_file(path: &Path, uid: u32) -> Result<Option<Zeroizing<Vec<u8>>>> {
    let file = match open_regular(path) {
        Err(error)
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == ErrorKind::NotFound) =>
        {
            return Ok(None);
        }
        result => result?,
    };
    let metadata = file.metadata()?;
    ensure!(metadata.uid() == uid && metadata.len() <= LIMIT && metadata.nlink() == 1);
    let mut data = Zeroizing::new(Vec::new());
    file.take(LIMIT + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 == metadata.len());
    Ok(Some(data))
}

fn digest(bytes: Vec<u8>) -> String {
    format!("{:x}", Sha256::digest(Zeroizing::new(bytes).as_slice()))
}

fn applied_identity(root: &Path, uid: u32, provider: WslProvider) -> Result<String> {
    native::NativeFiles::read(root, uid, provider)?.identity()
}

fn row_identity(row: &Value) -> Result<String> {
    let fields: BTreeMap<_, _> = row
        .as_object()
        .context("invalid WSL account")?
        .iter()
        .filter(|(key, _)| key.as_str() != "name")
        .collect();
    Ok(digest(serde_json::to_vec_pretty(&fields)?))
}

fn text(row: &Value, field: &str, limit: usize) -> Result<String> {
    let value = row[field].as_str().context("missing account metadata")?;
    ensure!(
        !value.trim().is_empty()
            && value.chars().count() <= limit
            && !value.chars().any(char::is_control)
    );
    Ok(value.into())
}

fn open_store(home: &File) -> Result<Option<File>> {
    let store = match open_directory(&pinned(home).join(STORE)) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        result => result?,
    };
    let metadata = store.metadata()?;
    ensure!(metadata.uid() == home.metadata()?.uid() && metadata.mode() & 0o077 == 0);
    Ok(Some(store))
}

fn same_directory(a: &Metadata, b: &Metadata) -> bool {
    a.dev() == b.dev() && a.ino() == b.ino() && a.uid() == b.uid()
}

fn snapshot(home: &File, provider: WslProvider) -> Result<(Value, String)> {
    let info = home.metadata()?;
    let mut revision = Sha256::new();
    revision.update(info.dev().to_le_bytes());
    revision.update(info.ino().to_le_bytes());
    revision.update(serde_json::to_vec(&provider)?);
    let bytes = match open_store(home)? {
        Some(store) => read_file(&pinned(&store).join("store.json"), info.uid())?,
        None => None,
    };
    let saved = if let Some(data) = bytes {
        revision.update(data.as_slice());
        serde_json::from_slice(&data)?
    } else {
        json!({"version":1,"activeId":null,"accounts":[]})
    };
    Ok((saved, format!("{:x}", revision.finalize())))
}

pub(super) async fn access(
    directory: &Path,
    expected: &Metadata,
    provider: WslProvider,
    operation: WslProfileOperation,
) -> Result<WslAccounts> {
    let home = open_directory(directory)?;
    ensure!(same_directory(expected, &home.metadata()?));
    let uid = expected.uid();
    if let WslProfileOperation::Models {
        id,
        expected_revision,
        ..
    } = &operation
    {
        return catalog::fetch(&home, directory, provider, id, expected_revision).await;
    }
    if let WslProfileOperation::Change {
        expected_revision,
        change,
    } = operation
    {
        let (mut transaction, mut saved) =
            Transaction::begin(&home, directory, provider, expected_revision)?;
        summaries(&saved, &home, uid, provider)?;
        match change {
            WslAccountChange::ImportCurrent { expected_identity } => {
                switch::capture(&mut transaction, saved, &expected_identity)?;
            }
            WslAccountChange::Switch {
                id,
                expected_identity,
            } => {
                switch::select(
                    &mut transaction,
                    saved,
                    &id,
                    &expected_identity,
                    runtime::blocker,
                )?;
            }
            edit => {
                ensure!(saved.get("pendingSwitch").is_none(), "incomplete switch");
                edit::apply(&mut saved, edit)?;
                summaries(&saved, &home, uid, provider)?;
                transaction.commit(&saved)?;
            }
        }
    }
    let (saved, revision) = snapshot(&home, provider)?;
    let rows = summaries(&saved, &home, uid, provider)?;
    let status = switch::inspect(&home, directory, provider, &saved);
    Ok(WslAccounts {
        revision,
        rows,
        identity: status.identity,
        can_capture: status.can_capture,
        switch_blocker: status.blocker,
        restore_only: status.restore_only,
        catalog: None,
    })
}

fn summaries(
    saved: &Value,
    home: &File,
    uid: u32,
    provider: WslProvider,
) -> Result<Vec<WslAccountSummary>> {
    ensure!(saved["version"] == 1);
    ensure!(
        saved
            .get("wslProvider")
            .is_none_or(|value| value == &json!(provider)),
        "WSL account provider changed"
    );
    let rows = saved["accounts"]
        .as_array()
        .context("invalid WSL accounts")?;
    ensure!(rows.len() <= 512);
    let active = if saved.get("pendingSwitch").is_some() {
        None
    } else {
        match (
            saved["activeId"].as_str(),
            saved["appliedIdentity"].as_str(),
        ) {
            (Some(id), Some(expected))
                if expected == applied_identity(&pinned(home), uid, provider)? =>
            {
                Some(id)
            }
            _ => None,
        }
    };
    let mut summaries = Vec::new();
    if saved["native"]
        .as_object()
        .is_some_and(|files| !files.is_empty())
    {
        summaries.push(WslAccountSummary::Native {
            active: active == Some("native"),
        });
    }
    let mut ids = HashSet::new();
    for row in rows {
        let id = text(row, "id", 32)?;
        ensure!(
            row["kind"] == "api"
                && id.len() == 32
                && id
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                && ids.insert(id.clone())
        );
        let model_identity = row_identity(row)?;
        let selected = active == Some(&id) && saved["appliedAccountIdentity"] == model_identity;
        let base_url = row["baseUrl"]
            .as_str()
            .filter(|url| edit::valid_url(url))
            .map(String::from);
        let auth_scheme = row["authScheme"]
            .as_str()
            .filter(|s| matches!(*s, "bearer" | "x-api-key"))
            .map(String::from);
        summaries.push(WslAccountSummary::Api {
            id,
            name: text(row, "name", 80)?,
            model: text(row, "model", 200)?,
            base_url,
            auth_scheme,
            model_identity,
            active: selected,
        });
    }
    Ok(summaries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };

    async fn list(home: &Path, uid: u32, provider: WslProvider) -> Result<Vec<WslAccountSummary>> {
        let metadata = home.metadata()?;
        ensure!(uid == metadata.uid());
        Ok(access(home, &metadata, provider, WslProfileOperation::List)
            .await?
            .rows)
    }

    #[tokio::test]
    async fn writes_check_directory_lock_revision_and_preserve_legacy_settings() -> Result<()> {
        use bridge_transport::WslAccountChange;
        let temp = tempfile::tempdir()?;
        let home = temp.path();
        let metadata = home.metadata()?;
        let provider = WslProvider::Claude;
        fs::write(home.join("settings.json"), "unchanged")?;
        let first = access(home, &metadata, provider, WslProfileOperation::List).await?;
        let save = || WslProfileOperation::Change {
            expected_revision: first.revision.clone(),
            change: WslAccountChange::SaveApi {
                id: None,
                name: "Test".into(),
                model: "fixture".into(),
                api_key: "EXAMPLE_KEY".into(),
                base_url: "https://example.invalid/v1".into(),
                auth_scheme: "x-api-key".into(),
            },
        };
        let lock = open_directory(home)?;
        lock.try_lock()?;
        assert!(access(home, &metadata, provider, save()).await.is_err());
        assert!(!home.join(STORE).exists());
        drop(lock);
        let created = access(home, &metadata, provider, save()).await?;
        assert_eq!(created.rows.len(), 1);
        assert!(!serde_json::to_string(&created)?.contains("EXAMPLE_KEY"));
        let path = home.join(STORE).join("store.json");
        let bytes = fs::read(&path)?;
        assert_eq!(path.metadata()?.mode() & 0o777, 0o600);
        assert_eq!(home.join(STORE).metadata()?.mode() & 0o777, 0o700);
        assert!(access(home, &metadata, provider, save()).await.is_err());
        assert_eq!(fs::read(&path)?, bytes);
        let mut store: Value = serde_json::from_slice(&bytes)?;
        let id = store["accounts"][0]["id"].as_str().unwrap().to_owned();
        let change = |revision| WslProfileOperation::Change {
            expected_revision: revision,
            change: WslAccountChange::Rename {
                id: id.clone(),
                name: "New".into(),
            },
        };
        let legacy_lock = OpenOptions::new()
            .read(true)
            .write(true)
            .open(home.join(STORE).join("lock"))?;
        legacy_lock.try_lock()?;
        assert!(
            access(home, &metadata, provider, change(created.revision.clone()))
                .await
                .is_err()
        );
        assert_eq!(fs::read(&path)?, bytes);
        drop(legacy_lock);
        store["native"] = json!({".credentials.json": "private-snapshot"});
        fs::write(&path, store.to_string())?;
        assert!(
            access(home, &metadata, provider, change(created.revision))
                .await
                .is_err()
        );
        let reread = access(home, &metadata, provider, WslProfileOperation::List).await?;
        access(home, &metadata, provider, change(reread.revision)).await?;
        let changed: Value = serde_json::from_slice(&fs::read(&path)?)?;
        assert_eq!(changed["native"], store["native"]);
        assert_eq!(changed["accounts"][0]["key"], "EXAMPLE_KEY");
        assert_eq!(changed["accounts"][0]["name"], "New");
        assert_eq!(fs::read(home.join("settings.json"))?, b"unchanged");
        Ok(())
    }

    #[tokio::test]
    async fn saved_rows_require_matching_file_and_account_identity_and_expose_no_secrets()
    -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path();
        let uid = home.metadata()?.uid();
        let provider = WslProvider::Codex;
        assert!(list(home, uid, provider).await?.is_empty());
        let store = home.join(".codex-mobile-bridge-accounts");
        fs::create_dir(&store)?;
        fs::set_permissions(&store, fs::Permissions::from_mode(0o700))?;
        fs::write(home.join("config.toml"), "fixture")?;
        let row = json!({"name":"工作", "model":"example", "key":"SECRET_KEY", "kind":"api",
            "baseUrl":"https://token@private.invalid", "id":"a".repeat(32)});
        let mut saved = json!({"version":1,"native":{"auth.json":"SECRET_NATIVE"},"accounts":[row],
            "activeId":row["id"], "appliedAccountIdentity":row_identity(&row)?,
            "appliedIdentity":applied_identity(home,uid,provider)?});
        let path = store.join("store.json");
        fs::write(&path, saved.to_string())?;
        let rows = list(home, uid, provider).await?;
        assert!(matches!(
            rows[1],
            WslAccountSummary::Api { active: true, .. }
        ));
        let rendered = serde_json::to_string(&rows)?;
        assert!(!rendered.contains("SECRET") && !rendered.contains("private.invalid"));
        saved["accounts"][0]["key"] = json!("changed");
        fs::write(&path, saved.to_string())?;
        assert!(matches!(
            list(home, uid, provider).await?[1],
            WslAccountSummary::Api { active: false, .. }
        ));
        saved["accounts"][0] = row;
        fs::write(&path, saved.to_string())?;
        fs::write(home.join("auth.json"), "external change")?;
        assert!(matches!(
            list(home, uid, provider).await?[1],
            WslAccountSummary::Api { active: false, .. }
        ));
        fs::set_permissions(&store, fs::Permissions::from_mode(0o755))?;
        assert!(list(home, uid, provider).await.is_err());
        fs::set_permissions(&store, fs::Permissions::from_mode(0o700))?;
        fs::rename(&path, store.join("other"))?;
        symlink(store.join("other"), &path)?;
        assert!(list(home, uid, provider).await.is_err());
        Ok(())
    }
}
