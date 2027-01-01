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
    assert_eq!(BASE, "d4ed375414c5e90fd78fec6068301cf0f7fdda7b");
    assert!(
        guard(&a, |args| {
            assert_eq!(args, ["merge-base", "--is-ancestor", BASE, &a]);
            bail!("unrelated")
        })
        .is_err()
    );
    let product = json!({"version":VERSION});
    intel(&a, &a, &product).unwrap();
    let current: Value = serde_json::from_str(include_str!("../../../../../package.json")).unwrap();
    if current["version"] != VERSION {
        assert!(intel(&a, &a, &current).is_err());
    }
    assert!(intel(&a, &"b".repeat(40), &product).is_err());
    assert_eq!(VERSION, "2.2.5");
    for (v, _, _) in BASELINES {
        if v != VERSION {
            assert!(intel(&a, &a, &json!({"version":v})).is_err());
        }
    }
}
#[test]
fn restricted_paths() {
    for path in [
        "rust/cli/src/main.rs",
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
    for fault in [
        "none", "url", "digest", "draft", "channel", "target", "size", "pin",
    ] {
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
            let withdrawn = v == "2.2.4";
            let route = if withdrawn {
                format!("/releases/{WITHDRAWN_ID}")
            } else {
                format!("/releases/tags/v{v}")
            };
            let assets = names.iter().enumerate().map(|(i, name)| {
                let body = if i == 0 { &sums } else { name };
                json!({
                    "id":i+1, "name":name,
                    "digest":format!("sha256:{}", hex::encode(Sha256::digest(body.as_bytes()))),
                    "size":body.len() + usize::from(fault == "size"),
                    "browser_download_url":if fault=="url" || withdrawn {"https://example.invalid".into()}else{format!("{prefix}{name}")}
                })
            }).collect::<Vec<_>>();
            fixtures.insert(
                route,
                (
                    json!({
                        "id": WITHDRAWN_ID, "tag_name":format!("v{v}"),
                        "target_commitish":if fault == "target" {"main"} else {BASE},
                        "draft":withdrawn || fault == "draft",
                        "prerelease":preview ^ (!withdrawn && fault == "channel"), "assets":assets
                    }),
                    sums.clone(),
                ),
            );
        }
        let pin = hex::encode(Sha256::digest(sums.as_bytes()));
        let result = baselines(
            temp.path(),
            "fixture/repo",
            MATRIX[2].3,
            if fault == "pin" { "wrong" } else { &pin },
            |route| Ok(fixtures[route].0.clone()),
            |asset, dest| {
                downloads += 1;
                let name = dest.file_name().unwrap().to_str().unwrap();
                let route = match asset {
                    Asset::Public(url) => {
                        assert!(url.ends_with(name));
                        format!("/releases/tags/{}", url.split('/').rev().nth(1).unwrap())
                    }
                    Asset::Withdrawn { repo, id } => {
                        assert_eq!(repo, "fixture/repo");
                        let route = format!("/releases/{WITHDRAWN_ID}");
                        assert_eq!(fixtures[&route].0["assets"][id as usize - 1]["name"], name);
                        route
                    }
                };
                let data = if name == "SHA256SUMS.txt" {
                    &fixtures[&route].1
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
            if fault == "target" {
                assert_eq!(downloads, 0);
            }
            continue;
        }
        let list = result?;
        assert_eq!(downloads, 53);
        assert_eq!(list.len(), 14);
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
                "2.2.4-preview.5",
                "2.2.4"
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
