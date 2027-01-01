use super::*;
use serde_json::{Value, json};

fn receipt() -> Value {
    let app = json!({"pid":10,"created":12345,"session":1,"image":"C:/Codex/Codex.exe","parent":9});
    let writer = json!({"pid":20,"created":45678,"session":1,"image":"C:/Codex/adapter.exe"});
    json!({"version":1,"phase":"submitted","target":{
        "executable":"C:/Codex/Codex.exe","home":"C:/Profile/Codex",
        "app":app,"processes":{"10":app,"20":writer}
    }})
}

#[test]
fn app_exit_does_not_settle_a_live_recorded_writer() -> Result<()> {
    let receipt = Receipt::parse(&serde_json::to_vec(&receipt())?)?;
    let mut checked = Vec::new();
    let error = receipt
        .check(|pid, created| {
            checked.push((pid, created.to_owned()));
            Ok(pid == 20)
        })
        .expect_err("the writer is still alive");
    assert_eq!(checked, [(10, "12345".into()), (20, "45678".into())]);
    assert_eq!(error.to_string(), CODEX_DESKTOP_QUIT_PENDING);
    receipt.check(|_, _| Ok(false))?;
    Ok(())
}

#[test]
fn inaccessible_process_is_not_evidence_of_exit() -> Result<()> {
    let receipt = Receipt::parse(&serde_json::to_vec(&receipt())?)?;
    let error = receipt
        .check(|_, _| {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "private detail",
            ))
        })
        .expect_err("an unknown process must block writes");
    assert_eq!(error.to_string(), CODEX_DESKTOP_QUIT_PENDING);
    Ok(())
}

#[test]
fn receipt_requires_the_current_phase_and_a_complete_identity_map() -> Result<()> {
    let baseline = receipt();
    for (pointer, replacement) in [
        ("/version", json!(2)),
        ("/phase", json!("complete")),
        ("/target/processes", json!({})),
        ("/target/app/pid", json!(99)),
        ("/target/processes/20/pid", json!(21)),
        ("/target/processes/20/created", json!(0)),
        ("/target/processes/20/session", json!(null)),
        ("/target/processes/20/image", json!("")),
    ] {
        let mut value = baseline.clone();
        *value.pointer_mut(pointer).unwrap() = replacement;
        assert!(
            Receipt::parse(&serde_json::to_vec(&value)?).is_err(),
            "{pointer}"
        );
    }
    assert!(Receipt::parse(&vec![b' '; LIMIT as usize + 1]).is_err());
    Ok(())
}

#[test]
fn duplicate_or_aliased_process_keys_are_rejected() -> Result<()> {
    let value = receipt();
    let process = serde_json::to_string(&value["target"]["app"])?;
    let target = &value["target"];
    for key in ["10", "010"] {
        let raw = format!(
            r#"{{"version":1,"phase":"submitted","target":{{"executable":{},"home":{},"app":{process},"processes":{{"10":{process},"{key}":{process}}}}}}}"#,
            target["executable"], target["home"]
        );
        assert!(Receipt::parse(raw.as_bytes()).is_err());
    }
    Ok(())
}

#[test]
fn a_large_renderer_inventory_uses_the_full_record_limit() -> Result<()> {
    let mut value = receipt();
    let mut processes = serde_json::Map::new();
    for pid in 1..=350 {
        let mut process = value["target"]["app"].clone();
        process["pid"] = json!(pid);
        processes.insert(pid.to_string(), process);
    }
    value["target"]["app"] = processes["1"].clone();
    value["target"]["processes"] = Value::Object(processes);
    let bytes = serde_json::to_vec(&value)?;
    assert!(bytes.len() < LIMIT as usize);
    let record = Receipt::parse(&bytes)?;
    let mut count = 0;
    record.check(|_, _| {
        count += 1;
        Ok(false)
    })?;
    assert_eq!(count, 350);
    Ok(())
}
