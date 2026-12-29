use super::*;
use sha2::{Digest, Sha256};
#[test]
fn immutable_history_first() {
    let a = "a".repeat(40);
    for bad in [
        "main".into(),
        "a".repeat(39),
        "b".repeat(41),
        "A".repeat(40),
    ] {
        assert!(guard(&bad, |_| panic!()).is_err());
        assert!(intel(&bad, &a, &json!({"version":VERSION})).is_err());
    }
    assert_eq!(BASE, "ae665c0718755ae1fae297682079445f13f6fbf3");
    assert!(
        guard(&a, |args| {
            assert_eq!(args, ["merge-base", "--is-ancestor", BASE, &a]);
            bail!("unrelated")
        })
        .is_err()
    );
    let product = serde_json::from_str(include_str!("../../../../../package.json")).unwrap();
    intel(&a, &a, &product).unwrap();
    assert!(intel(&a, &"b".repeat(40), &product).is_err());
    assert_eq!(VERSION, "2.2.4");
    for (v, _, _) in BASELINES {
        if v != VERSION {
            assert!(intel(&a, &a, &json!({"version":v})).is_err());
        }
    }
}
#[test]
fn restricted_paths() {
    for path in [
        "desktop/main.cjs",
        "bridge/app/service.py",
        "rust/desktop/src/main.rs",
        "rust/gateway/src/lib.rs",
        "tests/browser/unreviewed-fixture.spec.cjs",
        "README.md\n",
    ] {
        assert!(source::allowed(&[path.into()], true).is_err());
    }
    assert!(source::allowed(&["RELEASE_NOTES.md".into()], false).is_err());
    source::allowed(&["RELEASE_NOTES.md".into()], true).unwrap();
    source::allowed(
        &[
            DESKTOP.into(),
            "tests/browser/codex-initialization.browser.js".into(),
            "tests/test_windows_processes.py".into(),
        ],
        false,
    )
    .unwrap();
}
#[test]
fn native_exception() {
    let mut run = json!({"status":"completed","path":DESKTOP,"conclusion":"failure"});
    let job = json!({"name":WINDOWS,"status":"completed","conclusion":"success"});
    assert!(candidate(&run, false, true, || panic!()).is_err());
    assert!(candidate(&run, true, false, || panic!()).is_err());
    for jobs in [
        json!([]),
        json!([job, job]),
        json!([{"name":WINDOWS,"status":"completed","conclusion":"failure"}]),
        json!([{"name":"macOS","status":"completed","conclusion":"success"}]),
    ] {
        assert!(candidate(&run, true, true, || Ok(json!({"jobs":jobs}))).is_err());
    }
    candidate(&run, true, true, || Ok(json!({"jobs":[job]}))).unwrap();
    run["conclusion"] = json!("success");
    candidate(&run, false, false, || panic!()).unwrap();
}
#[test]
fn platform_selector() {
    for (target, indices) in [
        ("all", vec![0, 1, 2, 3, 4]),
        ("Windows", vec![2]),
        ("remaining", vec![0, 2]),
        ("hosted-without-mac-arm", vec![1, 2, 3, 4]),
    ] {
        let m = matrix(target).unwrap();
        assert_eq!(
            rows(&m["include"])
                .unwrap()
                .iter()
                .map(|r| r["artifact"].as_str().unwrap())
                .collect::<Vec<_>>(),
            indices.iter().map(|&i| MATRIX[i].2).collect::<Vec<_>>()
        );
    }
    assert!(matrix("bad").is_err());
    assert!(
        include_str!("../../../../../.github/workflows/upgrade-acceptance.yml")
            .contains("fetch-depth: 0")
    );
}
#[test]
fn original_packages_and_hashes() -> Result<()> {
    fs::create_dir_all("../../.tmp")?;
    for fault in ["none", "url", "digest", "draft", "channel"] {
        let temp = tempfile::tempdir_in("../../.tmp")?;
        let mut downloads = 0;
        let mut sums = String::new();
        let mut fixtures = BTreeMap::new();
        for (v, _, preview) in BASELINES {
            let prefix = format!("https://github.com/fixture/repo/releases/download/v{v}/");
            let names = filenames(v, MATRIX[2].3);
            sums.clear();
            for n in &names[1..] {
                sums += &format!("{}  {n}\n", hex::encode(Sha256::digest(n.as_bytes())));
            }
            fixtures.insert(format!("/releases/tags/v{v}"),(json!({"draft":fault=="draft","prerelease":preview^(fault=="channel"),"assets":names.iter().map(|n|json!({"name":n,"browser_download_url":if fault=="url"{"https://example.invalid".into()}else{format!("{prefix}{n}")}})).collect::<Vec<_>>()}),sums.clone()));
        }
        let result = baselines(
            temp.path(),
            "fixture/repo",
            MATRIX[2].3,
            |route| Ok(fixtures[route].0.clone()),
            |url, dest| {
                downloads += 1;
                let name = dest.file_name().unwrap().to_str().unwrap();
                assert!(url.ends_with(name));
                let data = if name == "SHA256SUMS.txt" {
                    &fixtures[&format!("/releases/tags/{}", url.split('/').rev().nth(1).unwrap())].1
                } else if fault == "digest" {
                    "wrong"
                } else {
                    name
                };
                fs::write(dest, data)?;
                Ok(())
            },
        );
        if fault != "none" {
            assert!(result.is_err());
            continue;
        }
        let list = result?;
        assert_eq!(downloads, 49);
        assert_eq!(list.len(), 13);
        assert_eq!(
            list.iter()
                .map(|v| v["version"].as_str().unwrap())
                .collect::<Vec<_>>(),
            [
                "2.2.1",
                "2.2.2-preview.1",
                "2.2.2-preview.2",
                "2.2.2-preview.3",
                "2.2.2-preview.4",
                "2.2.3",
                "2.2.3-preview.3",
                "2.2.3-preview.4",
                "2.2.4-preview.1",
                "2.2.4-preview.2",
                "2.2.4-preview.3",
                "2.2.4-preview.4",
                "2.2.4-preview.5"
            ]
        );
        for (i, (v, folder, _)) in BASELINES.iter().enumerate() {
            let dir = temp.path().join(folder);
            assert!(dir.join("release.json").exists());
            for n in filenames(v, MATRIX[2].3).iter().skip(1) {
                assert_eq!(fs::read(dir.join(n))?, n.as_bytes());
                assert_eq!(list[i]["sha256"][n], digest(&dir.join(n))?);
            }
        }
    }
    Ok(())
}
