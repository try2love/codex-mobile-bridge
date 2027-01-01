use super::*;
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
struct Identity {
    pid: u32,
    created: u64,
    session: u32,
    parent: u32,
    image: String,
}

#[derive(Deserialize)]
struct Observed {
    #[serde(flatten)]
    identity: Identity,
    main: bool,
    app: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Owner {
    main: Identity,
    members: BTreeMap<u32, Identity>,
}

fn processes(app: &Path, pids: &[u32]) -> Result<Vec<Observed>> {
    Ok(serde_json::from_value(powershell(
        include_str!("processes.ps1"),
        &json!({"application":app,"pids":pids}),
    )?)?)
}

pub(super) fn absent(app: &Path) -> Result<bool> {
    Ok(processes(app, &[])?.is_empty())
}

fn select_owner(rows: Vec<Observed>) -> Result<Owner> {
    let mut main = None;
    let mut members = BTreeMap::new();
    for row in rows.into_iter().filter(|r| r.app) {
        let id = row.identity;
        ensure!(
            id.created > 0 && id.pid > 0 && id.session > 0,
            "Missing process identity"
        );
        if row.main {
            ensure!(
                main.replace(id.clone()).is_none(),
                "Multiple desktop owners"
            );
        }
        ensure!(
            members.insert(id.pid, id).is_none(),
            "Duplicate desktop process"
        );
    }
    let main = main.context("No desktop owner")?;
    ensure!(
        members
            .values()
            .all(|id| id.session == main.session && id.image == main.image),
        "Desktop identity mismatch"
    );
    Ok(Owner { main, members })
}

pub(super) fn ready(app: &Path) -> Result<Owner> {
    let until = Instant::now() + Duration::from_secs(60);
    let mut previous = None;
    loop {
        let observed = processes(app, &[]).and_then(select_owner);
        if let Ok(owner) = &observed
            && previous.as_ref() == Some(owner)
        {
            return observed;
        }
        if Instant::now() >= until {
            observed?;
            bail!("Desktop owner did not stabilize");
        }
        previous = observed.ok();
        thread::sleep(Duration::from_millis(650));
    }
}

impl Owner {
    pub fn workbench(&self, app: &Path, helper: &Path, onboarding: bool) -> Result<()> {
        let until = Instant::now() + Duration::from_secs(60);
        let mut input = json!({"application":app,"pid":self.main.pid,"created":self.main.created,
            "helper":helper,"onboarding":onboarding,"continued":false,"skipped":false,"confirmed":false});
        loop {
            let result = powershell(
                concat!(
                    include_str!("onboarding.ps1"),
                    "\n",
                    include_str!("workbench.ps1")
                ),
                &input,
            )?;
            let windows = result.as_array().context("Invalid workbench observation")?;
            if quit_menu_ready(windows) {
                return Ok(());
            }
            match result[0]["advanced"].as_str() {
                Some("Skip role") => input["continued"] = json!(true),
                Some("Skip") => input["skipped"] = json!(true),
                Some("Go to ChatGPT") => input["confirmed"] = json!(true),
                _ => {}
            }
            ensure!(Instant::now() < until, "Official workbench not ready");
            thread::sleep(Duration::from_secs(2));
        }
    }

    pub fn recheck(&self, app: &Path) -> Result<()> {
        ensure!(
            &select_owner(processes(app, &[])?)? == self,
            "Original owner changed before operation"
        );
        Ok(())
    }

    pub fn same_main(&self, other: &Self) -> Result<()> {
        ensure!(
            self.main == other.main,
            "Workbench owner changed during observation"
        );
        Ok(())
    }

    pub fn replacement(&self, next: &Self) -> Result<Value> {
        let mut reused = 0;
        for (pid, id) in &self.members {
            if let Some(new) = next.members.get(pid) {
                ensure!(
                    id.created != new.created,
                    "Original desktop process still running"
                );
                reused += 1;
            }
        }
        Ok(
            json!({"mainIdentityChanged":true,"unchangedNativeProcessCount":0,"reusedPidCount":reused}),
        )
    }

    pub fn normal_quit(&self, app: &Path, helper: &Path) -> Result<()> {
        self.recheck(app)?;
        let mut child = Command::new(helper)
            .arg(self.main.pid.to_string())
            .arg("--quit")
            .arg(app)
            .arg(self.main.created.to_string())
            .env_remove("GH_TOKEN")
            .stdout(std::process::Stdio::null())
            .spawn()?;
        // A helper receipt can be lost even after Quit was dispatched. Observe
        // exact absence instead of repeating the native action.
        let _ = wait_child(&mut child, 25);
        let until = Instant::now() + Duration::from_secs(35);
        loop {
            if absent(app)? {
                return Ok(());
            }
            ensure!(
                Instant::now() < until,
                "Official app did not finish normal quit"
            );
            thread::sleep(Duration::from_millis(500));
        }
    }

    pub fn verify_record(&self, profile: &Profile, official: &Official) -> Result<Value> {
        let active = profile.records.join("active.json");
        let record = read_json(&active)?;
        let settings = read_json(&profile.records.join("settings.json"))?;
        for data in [&record, &settings] {
            ensure!(
                data["version"] == 1
                    && same_file(&profile.home, &data["home"])?
                    && same_file(&official.runtime, &data["cli"])?,
                "Native profile mismatch"
            );
        }
        ensure!(
            record["ready"] == true
                && same_file(&official.application, &settings["application"])?
                && record.get("supervisor").is_none(),
            "Missing ready Windows adapter"
        );
        let chain = ancestry(&record)?;
        ensure!(
            chain.first() == Some(&self.main)
                && same_file(&official.runtime, &record["runtime"]["image"])?
                && same_file(
                    Path::new(
                        settings["launcher"]
                            .as_str()
                            .context("Missing adapter launcher")?
                    ),
                    &record["adapter"]["image"]
                )?,
            "Mismatched native owner or launcher"
        );
        if record.get("host").is_some() {
            ensure!(
                same_file(&official.application, &record["host"]["image"])?,
                "Foreign utility host"
            );
        }
        let pids = chain.iter().map(|id| id.pid).collect::<Vec<_>>();
        let observed = processes(&official.application, &pids)?;
        ensure!(
            chain
                .iter()
                .all(|id| observed.iter().any(|row| &row.identity == id)),
            "Native process generation changed"
        );
        self.same_main(&select_owner(observed)?)?;
        ensure!(
            read_json(&active)? == record,
            "Active record changed during verification"
        );
        Ok(record)
    }
}

fn ancestry(record: &Value) -> Result<Vec<Identity>> {
    let mut chain: Vec<Identity> = Vec::new();
    let mut pids = BTreeSet::new();
    for key in ["app", "host", "dispatcher", "adapter", "runtime"] {
        if matches!(key, "host" | "dispatcher") && record.get(key).is_none() {
            continue;
        }
        let id: Identity = serde_json::from_value(record[key].clone())?;
        ensure!(
            id.pid != 0 && id.session != 0 && id.created != 0 && pids.insert(id.pid),
            "Invalid runtime identity"
        );
        if let Some(parent) = chain.last() {
            ensure!(
                parent.pid == id.parent
                    && parent.session == id.session
                    && parent.created <= id.created,
                "Native runtime ancestry changed"
            );
        }
        chain.push(id);
    }
    Ok(chain)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(pid: u32, created: u64, main: bool) -> Observed {
        Observed {
            identity: Identity {
                pid,
                created,
                session: 1,
                parent: 1,
                image: "app.exe".into(),
            },
            main,
            app: true,
        }
    }
    #[test]
    fn require_unique_owner_and_full_process_turnover_even_on_pid_reuse() -> Result<()> {
        assert!(select_owner(vec![row(10, 1, true), row(11, 2, true)]).is_err());
        let old = select_owner(vec![row(10, 1, true), row(11, 2, false)])?;
        let retained = select_owner(vec![row(12, 3, true), row(11, 2, false)])?;
        assert!(old.replacement(&retained).is_err());
        let new = select_owner(vec![row(10, 4, true), row(11, 5, false)])?;
        assert_eq!(old.replacement(&new)?["reusedPidCount"], 2);
        Ok(())
    }
    #[test]
    fn reject_broken_ancestry_across_all_roles() -> Result<()> {
        let mut record = json!({});
        for (i, key) in ["app", "host", "dispatcher", "adapter", "runtime"]
            .into_iter()
            .enumerate()
        {
            record[key] =
                json!({"pid":i+1,"session":1,"created":i+100,"parent":i,"image":"fixture"});
        }
        assert_eq!(ancestry(&record)?.len(), 5);
        for key in ["host", "dispatcher", "adapter", "runtime"] {
            for field in ["parent", "session", "created", "pid"] {
                let mut invalid = record.clone();
                invalid[key][field] = json!(0);
                assert!(ancestry(&invalid).is_err());
            }
        }
        record.as_object_mut().unwrap().remove("host");
        record.as_object_mut().unwrap().remove("dispatcher");
        record["adapter"]["parent"] = json!(1);
        assert_eq!(ancestry(&record)?.len(), 3);
        Ok(())
    }
}
