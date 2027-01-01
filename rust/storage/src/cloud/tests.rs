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

#[test]
fn web_grants_preserve_saved_scope_and_reject_stale_or_damaged_records() -> Result<()> {
    let (dir, id, config) = fixture()?;
    let root = dir.path();
    assert_eq!(web_access(root, &id, 7)?, WebAccess::default());
    let accounts = AccountStore::open(root)?;
    assert!(AccountStore::open(root).is_err());
    assert!(accounts.set_web_access(&id, 6, 0, true).is_err());
    let permitted = accounts.set_web_access(&id, 7, 0, true)?;
    assert_eq!(
        permitted,
        WebAccess {
            allowed: true,
            revision: 1
        }
    );
    assert!(accounts.set_web_access(&id, 7, 0, false).is_err());
    assert_eq!(web_access(root, &id, 7)?, permitted);
    let file = root.join("cloud-web-access.json");
    let saved: Value = serde_json::from_slice(&fs::read(&file)?)?;
    assert_eq!(
        saved[format!("{id}:{}", config["gateway_id"].as_str().unwrap())]["allowed"],
        true
    );
    let other = Uuid::new_v4().to_string();
    assert_eq!(web::state(root, &id, &other)?, WebAccess::default());
    assert_eq!(
        accounts.set_web_access(&id, 7, 1, false)?,
        WebAccess {
            allowed: false,
            revision: 2
        }
    );
    for damaged in [
        "{",
        "[]",
        r#"{"unknown":{"allowed":true,"revision":9007199254740992}}"#,
    ] {
        fs::write(&file, damaged)?;
        assert!(web_access(root, &id, 7).is_err());
        assert!(accounts.set_web_access(&id, 7, 2, true).is_err());
        let view = status(root)?;
        assert_eq!(view["profiles"][0]["web_access"]["allowed"], false);
        assert_eq!(
            view["profiles"][0]["web_access"]["error"],
            "web_access_storage_error"
        );
    }
    Ok(())
}

#[test]
fn mobile_pairing_needs_local_approval_and_uncertain_or_revoked_access_stays_closed() -> Result<()>
{
    use base64::{Engine, engine::general_purpose::STANDARD};
    let (dir, id, config) = fixture()?;
    let root = dir.path();
    let mut accounts = AccountStore::open(root)?;
    accounts.set_enabled(&id, 7, true)?;
    let mut binding = MobileBinding {
        id: Uuid::new_v4(),
        gateway_id: Uuid::parse_str(config["gateway_id"].as_str().unwrap())?,
        installation_id: Uuid::new_v4(),
        gateway_public_key: STANDARD.encode([9; 32]),
        mobile_public_key: STANDARD.encode([7; 32]),
        status: "pending".into(),
        access_revision: 0,
        device_revoked: false,
        device_name: "Phone".into(),
        mobile_online: true,
        replaces_binding_id: String::new(),
    };
    assert!(
        accounts
            .begin_mobile_access(&id, 8, &binding, true, 0, false)
            .is_err()
    );
    let proof = accounts.mobile_proof(
        &id,
        8,
        &binding,
        &STANDARD.encode([5; 32]),
        "Synthetic phone",
        "synthetic safety code",
    )?;
    let repeated = accounts.mobile_proof(
        &id,
        8,
        &binding,
        &STANDARD.encode([5; 32]),
        "Synthetic phone",
        "synthetic safety code",
    )?;
    assert_eq!(proof["scan_token"], repeated["scan_token"]);
    assert!(
        accounts
            .mobile_proof(
                &id,
                8,
                &binding,
                &STANDARD.encode([6; 32]),
                "Synthetic phone",
                "other"
            )
            .is_err()
    );
    let view = accounts.mobile_directory(&id, 8, std::slice::from_ref(&binding))?;
    assert_eq!(view["devices"][0]["proof_verified"], true);
    assert_eq!(view["devices"][0]["allowed"], false);
    let (_, operation) = accounts.begin_mobile_access(&id, 8, &binding, true, 0, true)?;
    drop(accounts);
    assert!(mobile_permission(root, &id, 8, &binding).is_err());
    binding.status = "active".into();
    binding.access_revision = 1;
    let accounts = AccountStore::open(root)?;
    accounts.finish_mobile_access(&id, 8, &binding, operation, true, 0)?;
    drop(accounts);
    assert!(mobile_permission(root, &id, 8, &binding).is_ok());
    let accounts = AccountStore::open(root)?;
    assert!(
        accounts
            .begin_mobile_access(&id, 8, &binding, false, 0, false)
            .is_err()
    );
    let (_, closing) = accounts.begin_mobile_access(&id, 8, &binding, false, 1, false)?;
    drop(accounts);
    assert!(mobile_permission(root, &id, 8, &binding).is_err());
    let accounts = AccountStore::open(root)?;
    assert!(
        accounts
            .finish_mobile_access(&id, 8, &binding, operation, true, 0)
            .is_err()
    );
    binding.status = "disabled".into();
    binding.access_revision = 2;
    accounts.finish_mobile_access(&id, 8, &binding, closing, false, 1)?;
    assert_eq!(
        accounts.mobile_directory(&id, 8, std::slice::from_ref(&binding))?["devices"][0]["allowed"],
        false
    );
    let mut changed = binding.clone();
    changed.mobile_public_key = STANDARD.encode([8; 32]);
    assert!(
        accounts
            .begin_mobile_access(&id, 8, &changed, true, 2, false)
            .is_err()
    );
    Ok(())
}

#[cfg(windows)]
#[test]
fn account_enrollment_keeps_identity_and_keys_across_relogin_and_logout() -> Result<()> {
    use windows_sys::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CredDeleteW};
    struct Cleanup(Vec<u16>);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            unsafe {
                CredDeleteW(self.0.as_ptr(), CRED_TYPE_GENERIC, 0);
            }
        }
    }
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let account = Uuid::new_v4();
    let origin = "https://relay.example.test";
    let id = hex::encode(Sha256::digest(format!("{origin}\0{account}")));
    let _cleanup = Cleanup(
        format!("{id}@{}", session::service(root)?)
            .encode_utf16()
            .chain([0])
            .collect(),
    );
    let login = |access: &str| {
        serde_json::to_vec(&json!({"account":{"id":account,"login":"fixture"},
        "access_token":access,"refresh_token":"synthetic-refresh","expires_in":900}))
    };
    let mut store = AccountStore::open(root)?;
    let first = store.reserve(origin, "fixture", &login("synthetic-access-1")?, None)?;
    assert_eq!(first.profile_id, id);
    assert!(!first.control_private.is_empty());
    assert_eq!(status(root)?["profiles"][0]["enabled"], false);
    assert!(store.set_enabled(&id, first.generation, true).is_err());
    assert!(
        store
            .finish(&first, Uuid::new_v4(), account, &"d".repeat(43))
            .is_err()
    );
    store.finish(&first, first.gateway_id, account, &"d".repeat(43))?;
    drop(store);
    let first_view = status(root)?;
    let generation = first_view["profiles"][0]["connection_generation"]
        .as_u64()
        .unwrap();
    assert_eq!(first_view["profiles"][0]["web_access"]["allowed"], false);
    let credentials = gateway_credential(root, &id, generation)?;
    assert_eq!(credentials.gateway_id, first.gateway_id);
    assert!(credentials.control_private.as_str() == first.control_private.as_str());
    let mut store = AccountStore::open(root)?;
    assert!(
        store
            .reserve(
                origin,
                "fixture",
                &login("wrong-generation")?,
                Some((&id, generation - 1))
            )
            .is_err()
    );
    let second = store.reserve(
        origin,
        "fixture",
        &login("synthetic-access-2")?,
        Some((&id, generation)),
    )?;
    assert_eq!(second.gateway_id, first.gateway_id);
    assert!(second.control_private.as_str() == first.control_private.as_str());
    assert!(second.previous_access.as_str() == "synthetic-access-1");
    assert!(
        store
            .finish(&first, first.gateway_id, account, &"x".repeat(43))
            .is_err()
    );
    store.finish(&second, second.gateway_id, account, &"e".repeat(43))?;
    drop(store);
    let generation = status(root)?["profiles"][0]["connection_generation"]
        .as_u64()
        .unwrap();
    let mut store = AccountStore::open(root)?;
    store.set_enabled(&id, generation, false)?;
    drop(store);
    assert!(gateway_credential(root, &id, generation).is_err());
    let generation = status(root)?["profiles"][0]["connection_generation"]
        .as_u64()
        .unwrap();
    let logout = AccountStore::open(root)?.logout(&id, generation)?;
    assert!(logout.access_token.as_str() == "synthetic-access-2");
    assert!(logout.credential_clear_error.is_none());
    assert_eq!(status(root)?["profiles"], json!([]));
    let raw = session::read_secret(root, &id)?.unwrap();
    let cleared: Value = serde_json::from_str(&raw)?;
    for name in ["access_token", "refresh_token", "device_token"] {
        assert_eq!(cleared[name], "");
    }
    assert_eq!(cleared["control_private"], first.control_private.as_str());
    for name in ["cloud-profiles.json", "cloud-account.lock.lock"] {
        let content = fs::read_to_string(root.join(name))?;
        assert!(
            !content.contains("synthetic-access")
                && !content.contains(first.control_private.as_str())
        );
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
