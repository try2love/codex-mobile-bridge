//! Synthetic-only regression coverage for the private API archive contract.
use super::*;
use std::{cell::Cell, fs};

fn fixture() -> Result<(tempfile::TempDir, Directory, [u8; 32])> {
    let root = tempfile::tempdir()?;
    let directory = Directory::open(root.path().join("profile"))?;
    Ok((root, directory, [73; 32]))
}

fn add(key: &str) -> ApiArchiveChange {
    ApiArchiveChange::AddApi {
        id: None,
        name: "Synthetic API".into(),
        base_url: "https://api.example.test/v1".into(),
        api_key: Zeroizing::new(key.into()),
        model: "供应商/模型-α".into(),
    }
}

fn populated(directory: &Directory, scope: [u8; 32]) -> Result<ApiArchive> {
    let revision = ApiArchive::read(directory, scope)?.revision().to_owned();
    ApiArchive::update(
        directory,
        scope,
        &revision,
        add("synthetic-secret-one"),
        || Ok(()),
    )
}

fn write_fixture(archive: &ApiArchive, bytes: &[u8]) -> Result<()> {
    #[cfg(windows)]
    let encrypted = crate::zcode_login_dpapi::protect_private_data(
        bytes,
        archive.store.scope.as_bytes(),
        MAX_BYTES,
    )?;
    #[cfg(windows)]
    let bytes = encrypted.as_slice();
    replace(&archive.path, bytes)
}

#[test]
fn nonempty_archive_protects_secret_and_metadata_never_serializes_it() -> Result<()> {
    let (_root, directory, scope) = fixture()?;
    let archive = populated(&directory, scope)?;
    let bytes = fs::read(&archive.path)?;
    #[cfg(windows)]
    {
        assert!(
            !bytes
                .windows(b"synthetic-secret-one".len())
                .any(|w| w == b"synthetic-secret-one")
        );
        assert!(serde_json::from_slice::<serde_json::Value>(&bytes).is_err());
        assert!(
            crate::zcode_login_dpapi::unprotect_private_data(&bytes, b"wrong-scope", MAX_BYTES)
                .is_err()
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let metadata = fs::metadata(&archive.path)?;
        assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
        assert_eq!(metadata.uid(), unsafe { libc::geteuid() });
        assert_eq!(
            fs::metadata(directory.root())?.permissions().mode() & 0o077,
            0
        );
    }
    assert!(!bytes.is_empty());
    let reopened = ApiArchive::read(&directory, scope)?;
    assert_eq!(archive.revision(), reopened.revision());
    assert_eq!(reopened.store.accounts.len(), 1);
    assert_eq!(
        reopened
            .saved_connection(&archive.store.accounts[0].id)?
            .key
            .as_str(),
        "synthetic-secret-one"
    );
    let public = serde_json::to_value(reopened.into_rows())?;
    assert_eq!(public[0]["model"], "供应商/模型-α");
    assert_eq!(public[0].as_object().unwrap().len(), 4);
    assert!(!public.to_string().contains("synthetic-secret"));
    assert!(!public.to_string().contains("apiKey"));
    Ok(())
}

#[test]
fn successful_write_checks_target_twice_and_returns_reopened_revision() -> Result<()> {
    let (_root, directory, scope) = fixture()?;
    let initial = ApiArchive::read(&directory, scope)?;
    let calls = Cell::new(0);
    let saved = ApiArchive::update(
        &directory,
        scope,
        initial.revision(),
        add("synthetic-key"),
        || {
            calls.set(calls.get() + 1);
            Ok(())
        },
    )?;
    assert_eq!(calls.get(), 2);
    assert_eq!(
        saved.revision(),
        ApiArchive::read(&directory, scope)?.revision()
    );
    Ok(())
}

#[test]
fn prewrite_failure_preserves_existing_bytes() -> Result<()> {
    let (_root, directory, scope) = fixture()?;
    let archive = populated(&directory, scope)?;
    let before = fs::read(&archive.path)?;
    let calls = Cell::new(0);
    let result = ApiArchive::update(
        &directory,
        scope,
        archive.revision(),
        add("synthetic-key-two"),
        || {
            calls.set(calls.get() + 1);
            anyhow::bail!("synthetic target changed")
        },
    );
    assert!(result.is_err());
    assert_eq!(calls.get(), 1);
    assert_eq!(fs::read(&archive.path)?, before);
    Ok(())
}

#[test]
fn postwrite_failure_keeps_commit_without_replay_or_rollback() -> Result<()> {
    let (_root, directory, scope) = fixture()?;
    let archive = populated(&directory, scope)?;
    let calls = Cell::new(0);
    let result = ApiArchive::update(
        &directory,
        scope,
        archive.revision(),
        add("synthetic-key-two"),
        || {
            calls.set(calls.get() + 1);
            ensure!(calls.get() == 1, "synthetic target changed after write");
            Ok(())
        },
    );
    assert!(result.is_err());
    assert_eq!(calls.get(), 2);
    let reopened = ApiArchive::read(&directory, scope)?;
    assert_ne!(reopened.revision(), archive.revision());
    assert_eq!(reopened.store.accounts.len(), 2);
    assert_eq!(reopened.store.accounts[1].key.as_str(), "synthetic-key-two");
    let after = fs::read(&archive.path)?;
    assert!(
        ApiArchive::update(
            &directory,
            scope,
            archive.revision(),
            add("synthetic-key-two"),
            || { anyhow::bail!("stale request must fail before verification") }
        )
        .is_err()
    );
    assert_eq!(fs::read(&archive.path)?, after);
    Ok(())
}

#[test]
fn competing_write_in_precheck_is_not_overwritten() -> Result<()> {
    let (_root, directory, scope) = fixture()?;
    let archive = populated(&directory, scope)?;
    let mut replacement: serde_json::Value =
        serde_json::from_slice(&serde_json::to_vec(&archive.store)?)?;
    replacement["generation"] = serde_json::json!(Uuid::new_v4());
    let calls = Cell::new(0);
    assert!(
        ApiArchive::update(
            &directory,
            scope,
            archive.revision(),
            add("synthetic-key-two"),
            || {
                calls.set(calls.get() + 1);
                write_fixture(&archive, &serde_json::to_vec(&replacement)?)
            }
        )
        .is_err()
    );
    assert_eq!(calls.get(), 1);
    let reopened = ApiArchive::read(&directory, scope)?;
    assert_eq!(reopened.store.accounts.len(), 1);
    assert_eq!(
        serde_json::to_value(&reopened.store)?["generation"],
        replacement["generation"]
    );
    Ok(())
}

#[test]
fn postwrite_readback_rejects_replaced_bytes_without_restoring_them() -> Result<()> {
    let (_root, directory, scope) = fixture()?;
    let archive = populated(&directory, scope)?;
    let before = fs::read(&archive.path)?;
    let calls = Cell::new(0);
    assert!(
        ApiArchive::update(
            &directory,
            scope,
            archive.revision(),
            add("synthetic-key-two"),
            || {
                calls.set(calls.get() + 1);
                if calls.get() == 2 {
                    replace(&archive.path, &before)?;
                }
                Ok(())
            }
        )
        .is_err()
    );
    assert_eq!(calls.get(), 2);
    assert_eq!(fs::read(&archive.path)?, before);
    Ok(())
}

#[test]
fn malformed_existing_plaintext_has_no_secret_in_full_error_chain() -> Result<()> {
    let (_root, directory, scope) = fixture()?;
    let archive = populated(&directory, scope)?;
    let mut data = serde_json::to_value(&archive.store)?;
    data.as_object_mut().unwrap().insert(
        "synthetic-secret-in-field-name".into(),
        serde_json::json!(true),
    );
    write_fixture(&archive, &serde_json::to_vec(&data)?)?;
    let before = fs::read(&archive.path)?;
    let error = match ApiArchive::read(&directory, scope) {
        Ok(_) => anyhow::bail!("malformed fixture must be rejected"),
        Err(error) => error,
    };
    assert_eq!(format!("{error:#}"), "本机 API 档案格式无效");
    assert!(!format!("{error:?}").contains("synthetic-secret"));
    assert!(
        ApiArchive::update(
            &directory,
            scope,
            archive.revision(),
            add("synthetic-key-two"),
            || Ok(())
        )
        .is_err()
    );
    assert_eq!(fs::read(&archive.path)?, before);
    Ok(())
}

#[test]
fn invalid_keys_fail_before_verification_and_preserve_existing_bytes() -> Result<()> {
    let (_root, directory, scope) = fixture()?;
    let archive = populated(&directory, scope)?;
    let before = fs::read(&archive.path)?;
    for key in [
        "",
        " ",
        "key with space",
        "synthetic\nsecret",
        "synthetic\tsecret",
        "synthetic-é",
        "synthetic-密钥",
    ] {
        let calls = Cell::new(0);
        assert!(
            ApiArchive::update(&directory, scope, archive.revision(), add(key), || {
                calls.set(calls.get() + 1);
                Ok(())
            })
            .is_err()
        );
        assert_eq!(calls.get(), 0);
        assert_eq!(fs::read(&archive.path)?, before);
    }

    for (name, model) in [
        ("bad\u{202e}name", "route/ok"),
        ("ok-name", "route/\u{200b}model"),
    ] {
        let calls = Cell::new(0);
        assert!(
            ApiArchive::update(
                &directory,
                scope,
                archive.revision(),
                ApiArchiveChange::AddApi {
                    id: None,
                    name: name.into(),
                    base_url: "https://api.example.test/v1".into(),
                    api_key: Zeroizing::new("synthetic-key-two".into()),
                    model: model.into(),
                },
                || {
                    calls.set(calls.get() + 1);
                    Ok(())
                },
            )
            .is_err()
        );
        assert_eq!(calls.get(), 0);
        assert_eq!(fs::read(&archive.path)?, before);
    }
    Ok(())
}

#[test]
fn private_archive_rejects_hardlinks_before_mutation() -> Result<()> {
    let (root, directory, scope) = fixture()?;
    let archive = populated(&directory, scope)?;
    let before = fs::read(&archive.path)?;
    let alias = root.path().join("synthetic-alias");
    fs::hard_link(&archive.path, &alias)?;
    assert!(ApiArchive::read(&directory, scope).is_err());
    assert!(
        ApiArchive::update(
            &directory,
            scope,
            archive.revision(),
            add("synthetic-key-two"),
            || Ok(())
        )
        .is_err()
    );
    assert_eq!(fs::read(&alias)?, before);
    assert_eq!(fs::read(&archive.path)?, before);
    Ok(())
}

#[cfg(unix)]
#[test]
fn existing_nonprivate_archive_is_rejected_not_silently_repaired() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let (_root, directory, scope) = fixture()?;
    let archive = populated(&directory, scope)?;
    let before = fs::read(&archive.path)?;
    fs::set_permissions(&archive.path, fs::Permissions::from_mode(0o644))?;
    assert!(ApiArchive::read(&directory, scope).is_err());
    assert!(
        ApiArchive::update(
            &directory,
            scope,
            archive.revision(),
            add("synthetic-key-two"),
            || Ok(())
        )
        .is_err()
    );
    assert_eq!(
        fs::metadata(&archive.path)?.permissions().mode() & 0o777,
        0o644
    );
    assert_eq!(fs::read(&archive.path)?, before);
    Ok(())
}
#[cfg(unix)]
#[test]
fn existing_nonprivate_directory_is_rejected_without_repair() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let (_root, directory, scope) = fixture()?;
    let archive = populated(&directory, scope)?;
    let before = fs::read(&archive.path)?;
    fs::set_permissions(directory.root(), fs::Permissions::from_mode(0o755))?;
    assert!(ApiArchive::read(&directory, scope).is_err());
    assert!(
        ApiArchive::update(
            &directory,
            scope,
            archive.revision(),
            add("synthetic-key-two"),
            || Ok(())
        )
        .is_err()
    );
    assert_eq!(
        fs::metadata(directory.root())?.permissions().mode() & 0o777,
        0o755
    );
    assert_eq!(fs::read(&archive.path)?, before);
    fs::set_permissions(directory.root(), fs::Permissions::from_mode(0o700))?;
    Ok(())
}

#[cfg(windows)]
#[test]
fn existing_plaintext_archive_is_not_imported_or_overwritten() -> Result<()> {
    let (_root, directory, scope) = fixture()?;
    let archive = populated(&directory, scope)?;
    let plaintext = Zeroizing::new(serde_json::to_vec(&archive.store)?);
    replace(&archive.path, &plaintext)?;
    assert!(ApiArchive::read(&directory, scope).is_err());
    assert!(
        ApiArchive::update(
            &directory,
            scope,
            archive.revision(),
            add("synthetic-key-two"),
            || Ok(())
        )
        .is_err()
    );
    assert_eq!(fs::read(&archive.path)?, plaintext.as_slice());
    Ok(())
}
