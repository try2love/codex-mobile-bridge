use super::*;
use std::fs;

fn fixture() -> Result<(tempfile::TempDir, String, Value)> {
    let root = tempfile::tempdir()?;
    let config = json!({"origin":"https://cloud.example.test", "login":"synthetic",
        "account_id":Uuid::new_v4(), "gateway_id":Uuid::new_v4(), "enabled":true});
    let id = serde_json::from_value::<Config>(config.clone())?.id()?;
    let data = json!({"version":1, "generation":7, "profiles":{&id:{"config":config,
        "connection_enabled":false, "connection_generation":7}}});
    fs::write(root.path().join("cloud-profiles.json"), data.to_string())?;
    #[cfg(target_os = "macos")]
    crate::replace(
        &root.path().join("cloud-vault.json"),
        &serde_json::to_vec(&json!({&id:"gateway-v1"}))?,
    )?;
    Ok((root, id, config))
}

#[test]
fn status_checks_exact_identity_and_never_revives_removed_accounts() -> Result<()> {
    let (dir, id, config) = fixture()?;
    let root = dir.path();
    let index = root.join("cloud-profiles.json");
    let single = root.join("cloud-account.json");
    fs::write(&single, config.to_string())?;
    let state = status(root)?;
    let row = &state["profiles"][0];
    assert_eq!(row["profile_id"], id);
    assert_eq!(row["runtime"]["state"], "disabled");
    assert_eq!(row["enabled"], false);
    assert_eq!(row["connection_generation"], 7);
    assert!(!root.join("cloud-account.lock.lock").exists());
    let data = fs::read_to_string(&index)?;
    fs::write(&index, data.replace(&id, &"0".repeat(64)))?;
    assert!(status(root).is_err());
    fs::write(&index, r#"{"version":1,"generation":8,"profiles":{}}"#)?;
    assert_eq!(status(root)?["profiles"], json!([]));
    fs::write(&index, b"null")?;
    assert!(status(root).is_err());
    fs::remove_file(index)?;
    assert_eq!(status(root)?["profiles"][0]["connection_generation"], 1);
    assert_eq!(status(root)?["profiles"][0]["enabled"], true);
    Ok(())
}

#[test]
fn expiry_cache_requires_scope_gateway_and_a_complete_server_receipt() -> Result<()> {
    let (dir, id, config) = fixture()?;
    let root = dir.path();
    let folder = root.join("cloud-profiles").join(&id);
    fs::create_dir_all(&folder)?;
    let file = folder.join("cloud-entitlement.json");
    let grant = json!({"required":true,"active":true,"server_time":"2026-12-31T10:00:00Z",
        "expires_at":"2026-12-31T10:01:00Z","access_token":"must-not-leak"});
    let mut cache =
        json!({"scope":id,"gateway_id":config["gateway_id"],"checked_at":1,"entitlement":grant});
    fs::write(&file, cache.to_string())?;
    let result = status(root)?;
    assert_eq!(result["profiles"][0]["entitlement"]["active"], false);
    assert!(!result.to_string().contains("must-not-leak"));
    cache["gateway_id"] = json!(Uuid::new_v4());
    fs::write(&file, cache.to_string())?;
    assert!(status(root)?["profiles"][0]["entitlement"].is_null());
    cache["gateway_id"] = config["gateway_id"].clone();
    cache["entitlement"] = Value::Null;
    cache["code"] = json!("service_status_unavailable");
    fs::write(&file, cache.to_string())?;
    let failed = status(root)?;
    assert!(failed["profiles"][0]["entitlement"].is_null());
    assert_eq!(
        failed["profiles"][0]["entitlement_error"],
        "service_status_unavailable"
    );
    let mut missing = grant;
    missing["expires_at"] = Value::Null;
    assert!(
        serde_json::from_value::<Entitlement>(missing.clone())?
            .checked(0.0)
            .is_err()
    );
    missing["required"] = json!(false);
    assert!(
        serde_json::from_value::<Entitlement>(missing)?
            .checked(0.0)?
            .active
    );
    Ok(())
}

#[test]
fn expiry_refresh_persists_only_the_selected_display_and_discards_late_receipts() -> Result<()> {
    let (dir, id, _) = fixture()?;
    let root = dir.path();
    let registry = root.join("cloud-profiles.json");
    let (_, other_id, other) = fixture()?;
    let mut accounts: Value = serde_json::from_slice(&fs::read(&registry)?)?;
    accounts["profiles"][&other_id] = json!({"config":other, "connection_enabled":true,
        "connection_generation":6});
    fs::write(&registry, accounts.to_string())?;
    let before = fs::read(&registry)?;
    let open = || ExpiryCheck::open(root.into(), id.clone(), 7);
    let grant = |server_time: &str, expires_at: &str| {
        Ok(serde_json::from_value::<Entitlement>(json!({
            "required":true, "active":true, "server_time":server_time,
            "expires_at":expires_at, "access_token":"discard-me"
        }))?)
    };
    let check = open()?;
    assert!(open().is_err());
    check.finish(grant("2026-12-31T05:00:00Z", "2035-03-24T08:41:35Z"))?;
    drop(check);
    let file = root
        .join("cloud-profiles")
        .join(&id)
        .join("cloud-entitlement.json");
    let first = fs::read_to_string(&file)?;
    assert!(!first.contains("discard-me"));
    let display = || -> Result<Value> {
        Ok(status(root)?["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["profile_id"] == id)
            .unwrap()
            .clone())
    };
    let profile = display()?;
    assert_eq!(profile["entitlement"]["expires_at"], "2035-03-24T08:41:35Z");
    assert_eq!(profile["runtime"]["state"], "disabled");
    assert_eq!(profile["connection_generation"], 7);
    open()?.finish(grant("2026-12-31T12:00:00+08:00", "2036-01-01T00:00:00Z"))?;
    assert_eq!(fs::read_to_string(&file)?, first);
    open()?.finish(grant("2026-12-31T06:00:00Z", "2028-01-01T00:00:00Z"))?;
    assert_eq!(
        display()?["entitlement"]["expires_at"],
        "2028-01-01T00:00:00Z"
    );
    assert!(!root.join("cloud-profiles").join(other_id).exists());
    assert_eq!(fs::read(&registry)?, before);
    let pending = open()?;
    let latest = fs::read(&file)?;
    fs::write(&registry, r#"{"version":1,"generation":8,"profiles":{}}"#)?;
    assert!(pending.finish(Err(anyhow::anyhow!("late error"))).is_err());
    assert_eq!(fs::read(file)?, latest);
    Ok(())
}

#[test]
#[cfg(unix)]
fn expiry_writes_reject_a_linked_parent_and_a_replaced_root() -> Result<()> {
    use std::os::unix::fs::symlink;
    let (dir, id, _) = fixture()?;
    let outside = tempfile::tempdir()?;
    let root = dir.path();
    let profiles = root.join("cloud-profiles");
    let check = ExpiryCheck::open(root.into(), id.clone(), 7)?;
    symlink(outside.path(), &profiles)?;
    assert!(check.finish(Err(anyhow::anyhow!("failed"))).is_err());
    assert!(!outside.path().join(&id).exists());
    fs::remove_file(&profiles)?;
    drop(check);
    let check = ExpiryCheck::open(root.into(), id, 7)?;
    let original = outside.path().join("original");
    fs::rename(root, &original)?;
    fs::create_dir(root)?;
    fs::copy(
        original.join("cloud-profiles.json"),
        root.join("cloud-profiles.json"),
    )?;
    assert!(check.finish(Err(anyhow::anyhow!("late"))).is_err());
    assert!(!profiles.exists());
    Ok(())
}

#[test]
fn failed_expiry_replaces_legacy_display_with_scoped_error_until_retry() -> Result<()> {
    let (dir, id, config) = fixture()?;
    let root = dir.path();
    fs::remove_file(root.join("cloud-profiles.json"))?;
    fs::write(root.join("cloud-account.json"), config.to_string())?;
    let open = || ExpiryCheck::open(root.into(), id.clone(), 1);
    let legacy = root.join("cloud-entitlement.json");
    let grant = json!({"required":true, "active":true, "server_time":"2026-12-31T05:00:00Z",
        "expires_at":"2035-03-24T08:41:35Z"});
    let initial = json!({"scope":id, "gateway_id":config["gateway_id"], "checked_at":1,
        "entitlement":grant})
    .to_string();
    fs::write(&legacy, &initial)?;
    assert!(status(root)?["profiles"][0]["entitlement"].is_object());
    assert!(
        open()?
            .finish(Err(anyhow::anyhow!("private detail")))
            .is_err()
    );
    let failed = status(root)?;
    assert!(failed["profiles"][0]["entitlement"].is_null());
    assert_eq!(
        failed["profiles"][0]["entitlement_error"],
        "service_status_unavailable"
    );
    assert_eq!(fs::read_to_string(legacy)?, initial);
    open()?.finish(Ok(serde_json::from_value(grant)?))?;
    let retried = status(root)?;
    assert_eq!(retried["profiles"][0]["entitlement"]["active"], true);
    assert!(retried["profiles"][0]["entitlement_error"].is_null());
    Ok(())
}

#[test]
fn rejects_stale_generation_or_untrusted_origins_before_vault_access() -> Result<()> {
    let (dir, id, _) = fixture()?;
    assert!(ExpiryCheck::open(dir.path().into(), id, 6).is_err());
    for invalid in [
        "http://example.test",
        "https://user@example.test",
        "https://example.test/path",
        "https://example.test:443",
        "https://example.test:0",
        "https://example.test#fragment",
    ] {
        assert!(exact_origin(invalid).is_err());
    }
    Ok(())
}

#[cfg(windows)]
#[test]
fn windows_scoped_expiry_rotates_once_and_retains_device_authority() -> Result<()> {
    use windows_sys::Win32::Security::Credentials::{
        CRED_PERSIST_SESSION, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredWriteW,
    };
    struct Cleanup(Vec<u16>);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            unsafe {
                CredDeleteW(self.0.as_ptr(), CRED_TYPE_GENERIC, 0);
            }
        }
    }
    let (dir, id, config) = fixture()?;
    let root = dir.path();
    let index = root.join("cloud-profiles.json");
    let prior = fs::read(&index)?;
    let target = format!("{id}@{}", session::service(root)?);
    let mut name: Vec<_> = target.encode_utf16().chain([0]).collect();
    let mut user: Vec<_> = id.encode_utf16().chain([0]).collect();
    let secret = json!({"origin":config["origin"],"account_id":config["account_id"],"gateway_id":config["gateway_id"],
        "device_token":"synthetic-device", "control_private":"synthetic-control", "access_token":"old-access",
        "refresh_token":"old-refresh", "access_deadline":0});
    let mut blob: Vec<_> = secret.to_string().encode_utf16().collect();
    let record = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: name.as_mut_ptr(),
        UserName: user.as_mut_ptr(),
        CredentialBlobSize: (blob.len() * 2) as u32,
        CredentialBlob: blob.as_mut_ptr().cast(),
        Persist: CRED_PERSIST_SESSION,
        ..Default::default()
    };
    // This test uses a random temporary directory and random account id, never a user's profile.
    ensure!(
        unsafe { CredWriteW(&record, 0) } != 0,
        "无法创建临时云账号夹具"
    );
    let _cleanup = Cleanup(name);
    let open = || ExpiryCheck::open(root.into(), id.clone(), 7)?.session();
    let mut session = open()?;
    assert!(open().is_err());
    let attempt = session.begin_refresh(false)?.unwrap();
    drop(session);
    let mut session = open()?;
    assert!(session.begin_refresh(false).is_err());
    assert!(session.begin_refresh(true)?.unwrap().as_slice() == attempt.as_slice());
    let mut receipt = json!({"account":{"id":Uuid::new_v4()},"access_token":"renewed-access",
        "refresh_token":"renewed-refresh","expires_in":900});
    let now = std::time::SystemTime::now();
    assert!(
        session
            .finish_refresh(&serde_json::to_vec(&receipt)?, now)
            .is_err()
    );
    receipt["account"]["id"] = config["account_id"].clone();
    session.finish_refresh(&serde_json::to_vec(&receipt)?, now)?;
    drop(session);
    let mut current = open()?;
    assert!(current.begin_refresh(false)?.is_none());
    assert!(current.access()? == "renewed-access");
    assert_eq!(fs::read(&index)?, prior);
    assert!(!status(root)?.to_string().contains("synthetic-device"));
    drop(current);
    let check = ExpiryCheck::open(root.into(), id, 7)?;
    fs::write(index, r#"{"version":1,"generation":8,"profiles":{}}"#)?;
    assert!(check.session().is_err());
    Ok(())
}
