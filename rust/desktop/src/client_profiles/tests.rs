use super::*;

fn fixture() -> Result<(tempfile::TempDir, ClientProfiles)> {
    let temp = tempfile::tempdir()?;
    let directory = Directory::open(temp.path().join("profile"))?;
    let default_home = temp.path().join(".codex");
    fs::create_dir_all(default_home.join("sessions"))?;
    Ok((
        temp,
        ClientProfiles {
            directory,
            default_home,
            legacy: None,
            wsl_supported: false,
        },
    ))
}

fn save(family: ClientFamily, path: &Path) -> Value {
    json!({"action":"client-profiles","operation":"save","family":family,"kind":family.kind(),"label":"Personal","home":path})
}

#[test]
fn independent_directories_cannot_overlap_defaults_profiles_or_private_storage() -> Result<()> {
    let (temp, profiles) = fixture()?;
    let root = temp.path();
    let private = root.join("profile");
    let home = root.join("custom");
    let dsh = ClientFamily::Deepseek;
    fs::create_dir_all(home.join("sessions"))?;
    for path in [
        root,
        &private,
        &profiles.default_home,
        &root.join(".dsh"),
        &root.join(".claude"),
    ] {
        fs::create_dir_all(path)?;
        assert!(
            profiles.handle(save(dsh, path), false).is_err(),
            "unexpected registration: {path:?}"
        );
    }
    let options = profiles.handle(
        json!({"action":"client-profiles","operation":"list"}),
        false,
    )?;
    assert!(
        options["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["family"] == "claude" && row["supported"] == !cfg!(target_os = "linux"))
    );
    let before = profiles.directory.lock()?;
    assert!(profiles.handle(save(dsh, &home), false).is_err());
    drop(before);
    let result = profiles.handle(save(dsh, &home), false)?;
    assert_eq!(result["instance"]["enabled"], false);
    assert_eq!(result["instance"]["selectable"], false);
    assert_eq!(result["instance"]["family"], "deepseek");
    assert_eq!(result["instance"]["kind"], "desktop-profile");
    assert!(!home.join("desktop-user-data").exists());
    assert!(
        profiles
            .handle(save(ClientFamily::Codex, &home), false)
            .is_err()
    );
    assert!(
        profiles
            .handle(save(dsh, &home.join("sessions")), false)
            .is_err()
    );
    assert!(check_default_home(&profiles.directory, None, &home.join("sessions")).is_err());
    assert!(
        profiles
            .resolve_codex(result["entry"].as_str().unwrap())
            .is_err()
    );
    let claude = root.join("claude2");
    fs::create_dir_all(&claude)?;
    let registered = profiles.handle(save(ClientFamily::Claude, &claude), false);
    assert_eq!(registered.is_ok(), !cfg!(target_os = "linux"));
    assert_eq!(fs::read_dir(claude)?.count(), 0);
    Ok(())
}

#[test]
fn independent_codex_checks_markers_and_sqlite_scope_without_opening_credentials() -> Result<()> {
    let (temp, profiles) = fixture()?;
    let home = temp.path().join(".codex-work");
    fs::create_dir(&home)?;
    let request = save(ClientFamily::Codex, &home);
    assert!(profiles.handle(request.clone(), false).is_err());
    for (key, value) in [
        ("home", json!("//wsl.localhost/test/home/user")),
        ("label", json!("\nunsafe")),
        ("label", json!("x".repeat(81))),
        ("home", json!("relative")),
        ("kind", json!("desktop-profile")),
        ("action", json!("clients")),
        ("enabled", json!(true)),
    ] {
        let mut invalid = request.clone();
        invalid[key] = value;
        assert!(profiles.handle(invalid, false).is_err());
    }
    let config = home.join("config.toml");
    fs::write(home.join("auth.json"), b"not readable as JSON")?;
    for text in ["bad toml", "sqlite_home = '~/.codex'", "sqlite_home = 1"] {
        fs::write(&config, text)?;
        assert!(profiles.handle(request.clone(), false).is_err());
    }
    fs::write(
        &config,
        "sqlite_home = '~/.codex-work'\n[profiles.work]\nmodel='fixture'",
    )?;
    let id = profiles.handle(request, false)?["entry"]
        .as_str()
        .unwrap()
        .to_owned();
    fs::remove_file(&config)?;
    assert_eq!(profiles.resolve_codex(&id)?.id, id);
    fs::write(config, "sqlite_home = '~/.codex'")?;
    assert!(profiles.resolve_codex(&id).is_err());
    Ok(())
}

#[test]
fn legacy_local_and_desktop_entries_are_preserved_on_first_write_without_changing_old_files()
-> Result<()> {
    let (temp, mut profiles) = fixture()?;
    let legacy = temp.path().join("legacy");
    fs::create_dir_all(legacy.join("codex-entries"))?;
    fs::create_dir_all(legacy.join("client-instances"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&legacy, fs::Permissions::from_mode(0o700))?;
    }
    let home = temp.path().join(".codex-legacy");
    fs::create_dir_all(home.join("sessions"))?;
    let identity = directory_identity(&home)?;
    // The previous client resolves short Windows names before hashing the path.
    let home = PathBuf::from(&identity.canonical_path);
    #[cfg(windows)]
    let device_inode = bridge_platform::windows_directory_file_id(&home)?;
    #[cfg(not(windows))]
    let device_inode = identity
        .object_id
        .split(':')
        .skip(1)
        .map(|part| u64::from_str_radix(part, 16))
        .collect::<Result<Vec<_>, _>>()?;
    let id = ClientFamily::Codex.registration_id(&home)?;
    let source = json!({"version":1,"entries":[
        {"id":id,"kind":"codex-local","home":home,"label":"Legacy","directoryIdentity":device_inode,"enabled":true},
        {"id":"wsl:other","distribution":"Fixture","home":"/home/test"}
    ]}).to_string();
    let file = legacy.join("codex-entries/entries.json");
    fs::write(&file, &source)?;
    let stale = temp.path().join("moved-dsh");
    let dsh = ClientFamily::Deepseek.registration_id(&stale)?;
    let native = json!({"version":1,"entries":[{"id":dsh,"family":"deepseek","kind":"desktop-profile","home":stale,"label":"Original","roots":{"home":{"path":stale,"identity":[23,42]}}}]}).to_string();
    let desktop = legacy.join("client-instances/entries.json");
    fs::write(&desktop, &native)?;
    profiles.legacy = Some(legacy);
    assert_eq!(profiles.entries()?.len(), 2);
    assert_eq!(profiles.resolve_codex(&id)?.object_id, identity.object_id);
    assert!(!matches_directory("windows:0:0", &identity));
    assert!(
        !profiles
            .directory
            .root()
            .join("client-profiles.json")
            .exists()
    );
    let remove = json!({"action":"client-profiles","operation":"remove","confirmed":true,"entry":dsh,"family":"deepseek"});
    profiles.handle(remove, false)?;
    let entries = profiles.entries()?;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, id);
    assert_eq!(fs::read_to_string(file)?, source);
    assert_eq!(fs::read_to_string(desktop)?, native);
    let current = profiles.directory.root().join("client-profiles.json");
    fs::write(&current, b"corrupt")?;
    assert!(
        profiles
            .handle(save(ClientFamily::Codex, &home), false)
            .is_err()
    );
    assert_eq!(fs::read(&current)?, b"corrupt");
    Ok(())
}

#[cfg(unix)]
#[test]
fn linked_parents_and_linked_configuration_files_are_rejected() -> Result<()> {
    use std::os::unix::fs::symlink;
    let (temp, profiles) = fixture()?;
    let root = temp.path();
    let home = root.join("source/work");
    fs::create_dir_all(home.join("sessions"))?;
    symlink(root.join("source"), root.join("alias"))?;
    assert!(
        profiles
            .handle(save(ClientFamily::Codex, &root.join("alias/work")), false)
            .is_err()
    );
    fs::write(root.join("external"), b"")?;
    symlink(root.join("external"), home.join("config.toml"))?;
    assert!(
        profiles
            .handle(save(ClientFamily::Codex, &home), false)
            .is_err()
    );
    symlink(root.join("source"), home.join("desktop-user-data"))?;
    assert!(
        profiles
            .handle(save(ClientFamily::Deepseek, &home), false)
            .is_err()
    );
    Ok(())
}
