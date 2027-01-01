use super::{native::NativeFiles, pinned, row_identity, runtime, transaction::Transaction};
use anyhow::{Context, Result, ensure};
use bridge_domain::WslProvider;
use bridge_transport::WslSwitchBlocker as Blocker;
use serde_json::{Value, json};
use std::{fs::File, os::unix::fs::MetadataExt, path::Path};

pub(super) struct Status {
    pub identity: Option<String>,
    pub blocker: Option<Blocker>,
    pub can_capture: bool,
    pub restore_only: bool,
}

pub(super) fn inspect(
    home: &File,
    directory: &Path,
    provider: WslProvider,
    saved: &Value,
) -> Status {
    let mut status = Status {
        identity: None,
        blocker: Some(Blocker::Unknown),
        can_capture: false,
        restore_only: saved.get("pendingSwitch").is_some(),
    };
    let root = pinned(home);
    let Ok(metadata) = home.metadata() else {
        return status;
    };
    let Ok(files) = NativeFiles::read(&root, metadata.uid(), provider) else {
        return status;
    };
    status.identity = files.identity().ok();
    let Ok(restore_only) = verify_baseline(&files, provider, saved) else {
        status.blocker = Some(Blocker::Changed);
        return status;
    };
    if !restore_only && files.check_configuration(provider, &root).is_err() {
        status.blocker = Some(Blocker::Managed);
        return status;
    }
    status.can_capture = saved["native"].is_null()
        && saved["activeId"].is_null()
        && files.check_capture(provider, &root).is_ok();
    status.blocker = runtime::blocker(provider, directory);
    status
}

// On interruption only an explicit restore to the native image is allowed.
// Every file must still match one of the two recorded generations.
fn verify_baseline(files: &NativeFiles, provider: WslProvider, saved: &Value) -> Result<bool> {
    if saved["native"].is_null() {
        ensure!(saved["activeId"].is_null() && saved.get("pendingSwitch").is_none());
        return Ok(false);
    }
    let original = NativeFiles::decode(provider, &saved["native"])?;
    if let Some(pending) = saved.get("pendingSwitch") {
        let hashes = files.hashes();
        for name in files.names() {
            ensure!(
                ["before", "after"]
                    .iter()
                    .any(|phase| pending[*phase].get(name) == hashes.get(name))
            );
        }
        return Ok(true);
    }
    ensure!(saved["appliedIdentity"] == files.identity()?);
    let active = saved["activeId"]
        .as_str()
        .context("missing active account")?;
    if active == "native" {
        ensure!(original == *files);
    } else {
        ensure!(saved["appliedAccountIdentity"] == row_identity(account(saved, active)?)?);
    }
    Ok(false)
}

fn account<'a>(saved: &'a Value, id: &str) -> Result<&'a Value> {
    saved["accounts"]
        .as_array()
        .context("missing accounts")?
        .iter()
        .find(|row| row["id"] == id && row["kind"] == "api")
        .context("unknown WSL account")
}

fn save_original(saved: &mut Value, files: &NativeFiles, identity: &str) {
    saved["native"] = files.encode();
    saved["activeId"] = json!("native");
    saved["appliedIdentity"] = json!(identity);
    saved["appliedAccountIdentity"] = Value::Null;
}

pub(super) fn capture(tx: &mut Transaction<'_>, mut saved: Value, identity: &str) -> Result<()> {
    ensure!(
        saved["native"].is_null()
            && saved["activeId"].is_null()
            && saved.get("pendingSwitch").is_none()
    );
    let before = tx.native()?;
    ensure!(before.identity()? == identity);
    before.check_capture(tx.provider, &pinned(tx.home))?;
    save_original(&mut saved, &before, identity);
    ensure!(before == tx.native()?);
    tx.commit(&saved)
}

pub(super) fn select(
    tx: &mut Transaction<'_>,
    mut saved: Value,
    id: &str,
    identity: &str,
    mut blocker: impl FnMut(WslProvider, &Path) -> Option<Blocker>,
) -> Result<()> {
    let before = tx.native()?;
    ensure!(before.identity()? == identity, "stale native configuration");
    let recovering = verify_baseline(&before, tx.provider, &saved)?;
    ensure!(!recovering || id == "native");
    ensure!(recovering || saved["activeId"] != id, "already selected");
    let root = pinned(tx.home);
    if !recovering {
        before.check_configuration(tx.provider, &root)?;
    }
    if saved["native"].is_null() {
        ensure!(id != "native");
        save_original(&mut saved, &before, identity);
    }
    let original = NativeFiles::decode(tx.provider, &saved["native"])?;
    original.check_configuration(tx.provider, &root)?;
    let (after, account_identity) = if id == "native" {
        (original, Value::Null)
    } else {
        let row = account(&saved, id)?;
        (
            original.prepare(tx.provider, row)?,
            json!(row_identity(row)?),
        )
    };
    after.check_configuration(tx.provider, &root)?;
    let after_identity = after.identity()?;
    ensure!(blocker(tx.provider, tx.directory).is_none());
    ensure!(tx.native()? == before);
    let mut pending = saved.clone();
    pending["pendingSwitch"] = json!({"before": before.hashes(), "after": after.hashes()});
    tx.commit(&pending)?;

    let mut current = before.clone();
    let mut written = Vec::new();
    let result = (|| -> Result<()> {
        for name in before.names() {
            if before.get(name) == after.get(name) {
                continue;
            }
            ensure!(blocker(tx.provider, tx.directory).is_none());
            tx.write_file(name, &current, &after)?;
            written.push(name);
            current.copy_from(&after, name);
        }
        ensure!(blocker(tx.provider, tx.directory).is_none());
        ensure!(tx.native()? == after);
        let mut completed = saved.clone();
        completed
            .as_object_mut()
            .context("invalid saved accounts")?
            .remove("pendingSwitch");
        completed["activeId"] = json!(id);
        completed["appliedIdentity"] = json!(after_identity);
        completed["appliedAccountIdentity"] = account_identity;
        tx.commit(&completed)
    })();
    if result.is_err() && tx.check().is_ok_and(|stored| stored == pending) {
        // Never undo someone else's edits or roll back a committed switch whose
        // acknowledgement was lost. An ambiguous result keeps the recovery record.
        for name in written.into_iter().rev() {
            if blocker(tx.provider, tx.directory).is_some() {
                break;
            }
            let observed = tx.native()?;
            if observed.get(name) == after.get(name) {
                tx.write_file(name, &observed, &before)?;
            }
        }
        if tx.native()? == before {
            tx.commit(&saved)?;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wsl_profile::accounts::{STORE, open_directory, snapshot};
    use std::{fs, os::unix::fs::DirBuilderExt};

    const PROVIDER: WslProvider = WslProvider::Codex;
    const ACCOUNT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const AUTH: &[u8] = br#"{"auth_mode":"chatgpt","tokens":{"access_token":"fixture-original"}}"#;
    const CONFIG: &str = r#"# retained comment
model_provider = "fixture"

[model_providers.fixture]
name = "Fixture"
base_url = "https://previous.invalid/v1"
wire_api = "responses"
experimental_bearer_token = "fixture-static"

[model_providers.fixture.http_headers]
Authorization = "Bearer fixture-static"
"#;

    fn fixture(config: &str) -> Result<tempfile::TempDir> {
        let temp = tempfile::tempdir()?;
        let directory = temp.path();
        fs::write(directory.join("auth.json"), AUTH)?;
        fs::write(directory.join("config.toml"), config)?;
        let store = directory.join(STORE);
        fs::DirBuilder::new().mode(0o700).create(&store)?;
        fs::write(
            store.join("store.json"),
            serde_json::to_vec(&json!({
                "version": 1,
                "activeId": null,
                "accounts": [{"kind": "api", "id": ACCOUNT, "name": "Test", "model": "fixture-model",
                    "baseUrl": "https://next.invalid/v1", "key": "fixture-api", "authScheme": "bearer"}]
            }))?,
        )?;
        Ok(temp)
    }

    fn run_switch(
        directory: &Path,
        id: &str,
        blocker: impl FnMut(WslProvider, &Path) -> Option<Blocker>,
    ) -> Result<()> {
        let home = open_directory(directory)?;
        let (_, revision) = snapshot(&home, PROVIDER)?;
        let (mut tx, saved) = Transaction::begin(&home, directory, PROVIDER, revision)?;
        let identity = tx.native()?.identity()?;
        select(&mut tx, saved, id, &identity, blocker)
    }

    #[test]
    fn switches_custom_provider_without_forwarding_old_auth_and_restores_exact_bytes() -> Result<()>
    {
        let temp = fixture(CONFIG)?;
        let directory = temp.path();
        run_switch(directory, ACCOUNT, |_, _| None)?;
        let config = fs::read_to_string(directory.join("config.toml"))?;
        let parsed = config.parse::<toml_edit::DocumentMut>()?;
        assert_eq!(parsed["model_provider"].as_str(), Some("fixture"));
        assert_eq!(parsed["model"].as_str(), Some("fixture-model"));
        assert_eq!(
            parsed["model_providers"]["fixture"]["base_url"].as_str(),
            Some("https://next.invalid/v1")
        );
        assert!(!config.contains("fixture-static") && !config.contains("previous.invalid"));
        let auth: Value = serde_json::from_slice(&fs::read(directory.join("auth.json"))?)?;
        assert_eq!(
            auth,
            json!({"auth_mode": "apikey", "OPENAI_API_KEY": "fixture-api"})
        );
        let home = open_directory(directory)?;
        let (saved, _) = snapshot(&home, PROVIDER)?;
        assert_eq!(saved["activeId"], ACCOUNT);
        assert!(saved.get("pendingSwitch").is_none());
        run_switch(directory, "native", |_, _| None)?;
        assert_eq!(fs::read(directory.join("auth.json"))?, AUTH);
        assert_eq!(fs::read(directory.join("config.toml"))?, CONFIG.as_bytes());
        let (saved, _) = snapshot(&home, PROVIDER)?;
        assert_eq!(saved["activeId"], "native");
        assert!(saved.get("pendingSwitch").is_none());
        Ok(())
    }

    #[test]
    fn switches_builtin_openai_without_defining_a_reserved_provider() -> Result<()> {
        let original = r#"model = "old-model"

[model_providers.unrelated]
name = "Unrelated"
base_url = "https://unrelated.invalid/v1"
wire_api = "responses"
"#;
        let temp = fixture(original)?;
        let directory = temp.path();
        run_switch(directory, ACCOUNT, |_, _| None)?;
        let config = fs::read_to_string(directory.join("config.toml"))?;
        let parsed = config.parse::<toml_edit::DocumentMut>()?;
        assert_eq!(parsed["model_provider"].as_str(), Some("openai"));
        assert_eq!(
            parsed["openai_base_url"].as_str(),
            Some("https://next.invalid/v1")
        );
        assert!(parsed["model_providers"].get("openai").is_none());
        assert_eq!(
            parsed["model_providers"]["unrelated"]["name"].as_str(),
            Some("Unrelated")
        );
        run_switch(directory, "native", |_, _| None)?;
        assert_eq!(fs::read(directory.join("auth.json"))?, AUTH);
        assert_eq!(
            fs::read(directory.join("config.toml"))?,
            original.as_bytes()
        );
        Ok(())
    }

    #[test]
    fn interrupted_switch_requires_explicit_restore_and_preserves_external_edits() -> Result<()> {
        let temp = fixture(CONFIG)?;
        let directory = temp.path();
        let mut checks = 0;
        let result = run_switch(directory, ACCOUNT, |_, _| {
            checks += 1;
            (checks >= 3).then_some(Blocker::Running)
        });
        assert!(result.is_err());
        let auth = directory.join("auth.json");
        let partial = fs::read(&auth)?;
        assert_ne!(partial, AUTH);
        assert_eq!(fs::read(directory.join("config.toml"))?, CONFIG.as_bytes());
        let home = open_directory(directory)?;
        let (pending, revision) = snapshot(&home, PROVIDER)?;
        assert!(pending["pendingSwitch"].is_object());
        assert!(inspect(&home, directory, PROVIDER, &pending).restore_only);
        assert!(run_switch(directory, ACCOUNT, |_, _| None).is_err());

        fs::write(&auth, b"external fixture change")?;
        let status = inspect(&home, directory, PROVIDER, &pending);
        assert!(status.restore_only);
        assert_eq!(status.blocker, Some(Blocker::Changed));
        assert!(!status.can_capture);
        assert!(run_switch(directory, "native", |_, _| None).is_err());
        assert_eq!(fs::read(&auth)?, b"external fixture change");
        assert_eq!(snapshot(&home, PROVIDER)?.1, revision);

        fs::write(&auth, &partial)?;
        run_switch(directory, "native", |_, _| None)?;
        assert_eq!(fs::read(auth)?, AUTH);
        assert_eq!(fs::read(directory.join("config.toml"))?, CONFIG.as_bytes());
        let (saved, _) = snapshot(&home, PROVIDER)?;
        assert_eq!(saved["activeId"], "native");
        assert!(saved.get("pendingSwitch").is_none());
        Ok(())
    }
}
