use super::*;
use serde_json::json;
use std::fs;

fn current_receipt() -> Result<Vec<u8>> {
    let process = crate::process_snapshot::process_snapshot_for_pid(std::process::id())?
        .context("missing fixture process")?;
    let identity = json!({"pid":process.pid,"created":process.creation_time_100ns,
        "session":1,"image":process.image_path});
    Ok(serde_json::to_vec(
        &json!({"version":1,"phase":"submitted","target":{
            "executable":process.image_path,"home":"C:/Fixture/Codex",
            "app":identity,"processes":{process.pid.to_string():identity}
        }}),
    )?)
}

fn write_receipt(guard: &CodexDesktopLifecycle, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut file = guard.user.create_private(&guard.receipt, false)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

#[test]
fn passive_check_does_not_create_a_runtime_directory() -> Result<()> {
    let home = tempfile::tempdir()?;
    check_codex_desktop_quit(home.path())?;
    assert!(!home.path().join("bridge-desktop-runtime").exists());
    Ok(())
}

#[test]
fn a_live_submitted_generation_blocks_both_checks_without_modifying_the_record() -> Result<()> {
    let home = tempfile::tempdir()?;
    let guard = CodexDesktopLifecycle::acquire(home.path())?;
    let bytes = current_receipt()?;
    write_receipt(&guard, &bytes)?;
    assert!(guard.check().is_err());
    drop(guard);
    assert!(check_codex_desktop_quit(home.path()).is_err());
    assert!(CodexDesktopLifecycle::acquire(home.path()).is_err());
    assert_eq!(
        fs::read(
            home.path()
                .join("bridge-desktop-runtime/records/normal-quit.json")
        )?,
        bytes
    );
    Ok(())
}

#[test]
fn a_reused_pid_with_a_different_generation_leaves_a_settled_receipt_intact() -> Result<()> {
    let home = tempfile::tempdir()?;
    let guard = CodexDesktopLifecycle::acquire(home.path())?;
    let mut value: serde_json::Value = serde_json::from_slice(&current_receipt()?)?;
    value["target"]["app"]["created"] = json!(1);
    value["target"]["processes"][std::process::id().to_string()]["created"] = json!(1);
    let bytes = serde_json::to_vec(&value)?;
    write_receipt(&guard, &bytes)?;
    guard.check()?;
    drop(guard);
    check_codex_desktop_quit(home.path())?;
    let guard = CodexDesktopLifecycle::acquire(home.path())?;
    assert_eq!(fs::read(&guard.receipt)?, bytes);
    Ok(())
}

#[test]
fn the_shared_initialization_byte_lock_excludes_another_account_worker() -> Result<()> {
    let home = tempfile::tempdir()?;
    let first = CodexDesktopLifecycle::acquire(home.path())?;
    assert!(CodexDesktopLifecycle::acquire(home.path()).is_err());
    drop(first);
    CodexDesktopLifecycle::acquire(home.path())?;
    Ok(())
}

#[test]
fn inherited_acl_hard_links_and_malformed_receipts_do_not_authorize_writes() -> Result<()> {
    let home = tempfile::tempdir()?;
    let guard = CodexDesktopLifecycle::acquire(home.path())?;
    let path = guard.receipt.clone();
    let bytes = current_receipt()?;
    fs::write(&path, &bytes)?;
    assert!(
        guard.check().is_err(),
        "an inherited ACL is not the private record ACL"
    );
    fs::remove_file(&path)?;
    write_receipt(&guard, &bytes)?;
    let linked = home.path().join("linked");
    fs::hard_link(&path, &linked)?;
    assert!(guard.check().is_err());
    fs::remove_file(linked)?;
    fs::remove_file(&path)?;
    write_receipt(&guard, b"{}")?;
    assert!(guard.check().is_err());
    Ok(())
}
