use super::*;
#[test]
fn overrides() {
    for (target, key) in ["WINDOWS", "MAC_ARM", "MAC_INTEL"].iter().enumerate() {
        for i in 0..5 {
            let def = ("1".into(), "a".repeat(40));
            let choose = |run: &str, s: &str| {
                pick(i, def.clone(), |k| {
                    if k == format!("REUSE_{key}_RUN_ID") {
                        run.into()
                    } else if k == format!("REUSE_{key}_SOURCE_REF") {
                        s.into()
                    } else {
                        String::new()
                    }
                })
            };
            let b = "b".repeat(40);
            assert_eq!(
                choose("2", &b).unwrap(),
                if target == i {
                    ("2".into(), b.clone())
                } else {
                    def.clone()
                }
            );
            for (id, s) in [("2", ""), ("", b.as_str()), ("2", "branch")] {
                assert!(choose(id, s).is_err());
            }
        }
    }
}
#[test]
fn original_jobs() {
    let source = "a".repeat(40);
    let run = json!({"id":123,"path":DESKTOP,"status":"completed","head_sha":source,"conclusion":"cancelled"});
    let changed = [
        "tests/test_bridge.py",
        "tests/test_desktop_idle.py",
        "tests/test_hosted_desktop.py",
        "tests/test_antigravity_reading.py",
        "tests/test_retained_index_history.py",
        "tests/test_history_control_separation.py",
        "tests/test_progressive_loading.py",
        "tests/test_cloud_accounts.py",
        "tests/test_desktop_reuse.py",
        "scripts/prepare-upgrade-acceptance.py",
        "scripts/smoke-windows.cjs",
        "tests/desktop.test.cjs",
    ]
    .map(str::to_string);
    for (i, (name, label, _)) in PLATFORMS.iter().enumerate() {
        let asset = json!({"name":name,"expired":false,"size_in_bytes":1,"workflow_run":{"id":123,"head_sha":source},"digest":format!("sha256:{}","a".repeat(64))});
        let job = json!({"id":1,"name":label,"head_sha":source,"status":"completed","conclusion":"success"});
        let valid = |r: &Value, j: &[Value], a: &[Value], c: &[String]| {
            validate(r, &source, j, a, i, c).is_ok()
        };
        let jobs = [job.clone()];
        let assets = [asset.clone()];
        assert!(valid(&run, &jobs, &assets, &changed));
        assert!(!valid(
            &run,
            &jobs,
            &assets,
            &["bridge/app/service.py".into()]
        ));
        if i == 1 {
            let mut old = job.clone();
            old["name"] = json!("package (macos-15, arm64, mac-arm64)");
            assert!(valid(&run, &[old], &assets, &[]));
        }
        for (k, v) in [
            ("head_sha", "other"),
            ("path", "tests.yml"),
            ("status", "in_progress"),
        ] {
            let mut bad = run.clone();
            bad[k] = json!(v);
            assert!(!valid(&bad, &jobs, &assets, &[]));
        }
        for (k, v) in [
            ("name", "reuse (desktop-macOS-arm64)"),
            ("head_sha", "branch"),
            ("conclusion", "failure"),
            ("conclusion", "skipped"),
            ("conclusion", "cancelled"),
        ] {
            let mut bad = job.clone();
            bad[k] = json!(v);
            bad["id"] = json!(2);
            assert!(!valid(&run, &[bad], &assets, &[]));
        }
        for (k, v) in [
            ("expired", json!(true)),
            ("digest", json!("")),
            ("size_in_bytes", json!(0)),
            ("workflow_run", json!({"head_sha":source,"id":124})),
            ("workflow_run", json!({"head_sha":"x","id":123})),
        ] {
            let mut bad = asset.clone();
            bad[k] = v;
            assert!(!valid(&run, &jobs, &[bad], &[]));
        }
        assert!(!valid(&run, &jobs, &[asset.clone(), asset.clone()], &[]));
        let mut vnt = asset;
        vnt["name"] = json!("vnt-source-Linux-x64");
        assert!(select(&run, &source, &[vnt.clone()], "vnt-source-Linux-x64").is_ok());
        vnt["workflow_run"]["id"] = json!(124);
        assert!(select(&run, &source, &[vnt], "vnt-source-Linux-x64").is_err());
    }
}
#[test]
fn workflow() {
    let workflow = include_str!("../../../../../.github/workflows/desktop.yml");
    for value in [
        "options: [all, intel, mac-windows-reuse, windows-reuse, mac-arm-reuse, linux-reuse, local-mac-reuse]",
        "default: all",
        "Verify exact selected rebuild source",
        "inputs.reuse_mac_arm_source_ref",
        "name: reuse-provenance-${{ matrix.artifact }}",
        "REUSE_WINDOWS_RUN_ID: ${{ inputs.reuse_windows_run_id }}",
        "REUSE_WINDOWS_SOURCE_REF: ${{ inputs.reuse_windows_source_ref }}",
    ] {
        assert!(workflow.contains(value), "{value}");
    }
    assert!(include_str!("../reuse-desktop-artifacts.rs").contains("jobs?filter=all"));
}
#[test]
fn zip_layouts() -> Result<()> {
    fs::create_dir_all("../../.tmp")?;
    for kind in [
        "flat",
        "nested",
        "source",
        "extra",
        "missing",
        "wrong-source",
    ] {
        let dir = tempfile::tempdir_in("../../.tmp")?;
        let root = dir.path().canonicalize()?;
        let zip = root.join("artifact.zip");
        let nested = matches!(kind, "nested" | "missing");
        let platform = (!kind.ends_with("source")).then_some(3);
        let mut names = vec![];
        if platform.is_some() {
            for s in PLATFORMS[3].2 {
                names.push(format!(
                    "{}Codex-Mobile-Bridge-{VERSION}-{s}",
                    if nested { "desktop/" } else { "" }
                ));
            }
        }
        match kind {
            "source" => names.push(VNT.into()),
            "nested" => names.push(format!("vnt/{VNT}")),
            "extra" | "wrong-source" => names.push(format!("unexpected/{VNT}")),
            _ => {}
        }
        for n in &names {
            let file = root.join(n);
            fs::create_dir_all(file.parent().unwrap())?;
            fs::write(file, n)?;
        }
        let mut cmd = if cfg!(windows) {
            let mut cmd = Command::new("tar");
            cmd.args(["-acf", "artifact.zip"]);
            cmd
        } else {
            let mut cmd = Command::new("zip");
            cmd.args(["-q", "artifact.zip"]);
            cmd
        };
        ensure!(
            cmd.current_dir(&root).args(&names).status()?.success(),
            "fixture ZIP"
        );
        let out = root.join("out");
        fs::create_dir(&out)?;
        let a = json!({"digest":format!("sha256:{}",digest(&zip)?)});
        assert!(extract(&zip, &json!({"digest":"sha256:0"}), &out, platform).is_err());
        let res = extract(&zip, &a, &out, platform);
        if matches!(kind, "missing" | "extra" | "wrong-source") {
            assert!(res.is_err());
            continue;
        }
        let hashes = res?;
        if platform.is_some() {
            assert_eq!(hashes.len(), 2);
            for (f, h) in hashes {
                let p = out.join("packages").join(&f);
                assert_eq!(digest(&p)?, h);
                assert_eq!(
                    fs::read_to_string(p)?,
                    format!("{}{f}", if nested { "desktop/" } else { "" })
                );
            }
        }
        if kind == "source" || nested {
            assert_eq!(
                fs::read_to_string(out.join("vnt").join(VNT))?,
                names.last().unwrap().as_str()
            );
        }
        assert!(extract(&zip, &a, &out, platform).is_err());
    }
    Ok(())
}
