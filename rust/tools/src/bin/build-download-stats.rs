#[path = "release_guard/github.rs"]
mod github;
use anyhow::{Context, Result, bail};
use github::rows;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    env, fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
const PLATFORMS: [(&str, &str); 6] = [
    ("android", "Android"),
    ("ios", "iOS"),
    ("harmonyos", "HarmonyOS"),
    ("linux", "Linux"),
    ("macos", "macOS"),
    ("windows", "Windows"),
];
fn platform(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    let tail = lower.strip_prefix("codex-mobile-bridge-")?;
    if tail.contains('\n') {
        return None;
    }
    for (key, _) in PLATFORMS {
        let Some((version, suffix)) = tail.rsplit_once(&format!("-{key}")) else {
            continue;
        };
        if version.is_empty() {
            continue;
        }
        let valid = match key {
            "android" => suffix == ".apk",
            "ios" => matches!(suffix, "-source.zip" | "-unsigned.ipa" | ".ipa"),
            "harmonyos" => matches!(suffix, "-source.zip" | "-unsigned.hap" | ".hap"),
            _ => suffix
                .strip_prefix('-')
                .and_then(|s| s.rsplit_once('.'))
                .is_some_and(|(arch, ext)| {
                    !arch.is_empty()
                        && arch
                            .chars()
                            .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
                        && matches!(
                            (key, ext),
                            ("linux", "deb" | "appimage")
                                | ("macos", "dmg" | "zip")
                                | ("windows", "exe" | "zip")
                        )
                }),
        };
        if valid {
            return Some(key);
        }
    }
    None
}
fn totals(releases: &[Value]) -> Result<BTreeMap<&'static str, u64>> {
    let mut seen = HashSet::new();
    let mut counts = BTreeMap::from(PLATFORMS.map(|(key, _)| (key, 0u64)));
    for release in releases {
        if release["draft"] == true || release["published_at"].as_str().is_none_or(str::is_empty) {
            continue;
        }
        for asset in rows(&release["assets"])? {
            let id = asset["id"].as_u64().context("Invalid asset ID")?;
            if asset["state"] != "uploaded" || !seen.insert(id) {
                continue;
            }
            if let Some(key) = platform(asset["name"].as_str().context("Missing asset name")?) {
                let n = asset["download_count"]
                    .as_u64()
                    .context("Invalid asset download count")?;
                counts.insert(
                    key,
                    counts[key]
                        .checked_add(n)
                        .context("Download count overflow")?,
                );
            }
        }
    }
    Ok(counts)
}
fn fetch(path: &str, get: &mut impl FnMut(&str) -> Result<Value>) -> Result<Vec<Value>> {
    let mut all = vec![];
    for page in 1u64.. {
        let data = get(&format!("{path}?per_page=100&page={page}"))?;
        let batch = rows(&data)?;
        all.extend_from_slice(batch);
        if batch.len() < 100 {
            break;
        }
    }
    Ok(all)
}
fn releases(mut get: impl FnMut(&str) -> Result<Value>) -> Result<Vec<Value>> {
    let mut list = fetch("/releases", &mut get)?;
    for r in &mut list {
        if r["draft"] != true && rows(&r["assets"])?.len() >= 100 {
            let id = r["id"].as_u64().context("Invalid release ID")?;
            r["assets"] = Value::Array(fetch(&format!("/releases/{id}/assets"), &mut get)?);
        }
    }
    Ok(list)
}
fn utc(seconds: u64) -> String {
    let mut days = seconds / 86400;
    let mut year = 1970;
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    loop {
        let length = 365 + u64::from(leap(year));
        if days < length {
            break;
        }
        days -= length;
        year += 1;
    }
    let mut month = 1;
    for length in [
        31,
        28 + u64::from(leap(year)),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    format!(
        "{year:04}-{month:02}-{:02}T{:02}:{:02}:{:02}+00:00",
        days + 1,
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}
fn badges(list: &[Value], output: &Path) -> Result<Value> {
    let counts = totals(list)?;
    fs::create_dir_all(output)?;
    for (key, label) in PLATFORMS {
        github::write_json(
            &output.join(format!("{key}.json")),
            &json!({"schemaVersion":1,"label":format!("{label} downloads"),"message":counts[key].to_string(),"color":"blue"}),
        )?;
    }
    github::write_json(
        &output.join("summary.json"),
        &json!({"updatedAt":utc(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs()),"scope":"Published release assets, including prereleases; download requests, not users.","platforms":counts}),
    )?;
    Ok(json!(counts))
}
fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let mut repo = "try2love/codex-mobile-bridge".to_string();
    let (mut input, mut output) = (None, None);
    while let Some(arg) = args.next() {
        let value = args.next().context("Missing option value")?;
        match arg.as_str() {
            "--repository" => repo = value,
            "--input" => input = Some(value),
            "--output" => output = Some(value),
            _ => bail!("Unexpected option"),
        }
    }
    github::repository(&repo)?;
    let dir = output.context("Missing --output")?;
    let list = if let Some(file) = input {
        serde_json::from_slice(&fs::read(file)?)?
    } else {
        releases(|route| github::api(&repo, route, true))?
    };
    println!("{}", badges(&list, Path::new(&dir))?);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn release(names: &[&str]) -> Value {
        json!({"published_at":"today","prerelease":true,"assets":names.iter().enumerate().map(|(i,name)|json!({"id":i,"state":"uploaded","name":format!("Codex-Mobile-Bridge-2.2.3-preview.1-{name}"),"download_count":i+1})).collect::<Vec<_>>()})
    }
    #[test]
    fn packages_only() {
        let r = release(&[
            "Android.apk",
            "iOS-source.zip",
            "iOS-unsigned.ipa",
            "Linux-amd64.deb",
            "Linux-arm64.AppImage",
            "macOS-arm64.dmg",
            "macOS-x64.zip",
            "Windows-x64-Setup.exe",
            "Windows-x64.zip",
            "Windows-x64.zip.blockmap",
            "Android.apk.sha256",
            "source.zip",
            "bridge-update.json",
            "SHA256SUMS.txt",
            "latest.yml",
        ]);
        assert_eq!(
            json!(totals(&[r]).unwrap()),
            json!({"android":1,"ios":5,"linux":9,"macos":13,"windows":17,"harmonyos":0})
        );
        assert_eq!(
            totals(&[release(&[
                "HarmonyOS-unsigned.hap",
                "HarmonyOS-source.zip",
                "HarmonyOS-unsigned.hap.sha256"
            ])])
            .unwrap()["harmonyos"],
            3
        );
    }
    #[test]
    fn filters() {
        let mut r = release(&["Android.apk"]);
        assert_eq!(totals(&[r.clone(), r.clone()]).unwrap()["android"], 1);
        r["draft"] = json!(true);
        assert_eq!(totals(&[r.clone()]).unwrap()["android"], 0);
        r["draft"] = json!(false);
        r["published_at"] = Value::Null;
        assert_eq!(totals(&[r]).unwrap()["android"], 0);
        let mut r = release(&["Android.apk"]);
        r["assets"][0]["state"] = json!("starter");
        assert_eq!(totals(&[r]).unwrap()["android"], 0);
    }
    #[test]
    fn bad_counts() {
        for n in [json!(-1), json!(true), json!(1.2)] {
            let mut r = release(&["Android.apk"]);
            r["assets"][0]["download_count"] = n;
            assert!(totals(&[r]).is_err());
        }
    }
    #[test]
    fn public_only() {
        let mut r = release(&["iOS.ipa"]);
        r["body"] = json!("private diagnostic");
        fs::create_dir_all("../../.tmp").unwrap();
        let dir = tempfile::tempdir_in("../../.tmp").unwrap();
        badges(&[r], dir.path()).unwrap();
        let files = fs::read_dir(dir.path()).unwrap().collect::<Vec<_>>();
        assert_eq!(files.len(), 7);
        for f in files {
            let file = f.unwrap();
            let s = fs::read_to_string(file.path()).unwrap();
            assert!(!s.contains("diagnostic"));
            if file.file_name() == "ios.json" {
                assert_eq!(serde_json::from_str::<Value>(&s).unwrap()["message"], "1");
            }
        }
        assert_eq!(utc(951782400), "2000-02-29T00:00:00+00:00");
    }
    #[test]
    fn pagination() {
        let mut calls = vec![];
        let mut r = release(&["iOS.ipa"; 100]);
        r["id"] = json!(17);
        let data = releases(|route| {
            calls.push(route.to_owned());
            Ok(match calls.len() {
                1 => json!([r]),
                2 => json!(vec![0; 100]),
                _ => json!([1]),
            })
        })
        .unwrap();
        assert_eq!(calls[2], "/releases/17/assets?per_page=100&page=2");
        assert_eq!(rows(&data[0]["assets"]).unwrap().len(), 101);
        assert!(releases(|_| bail!("offline")).is_err());
        assert!(releases(|_| Ok(json!({}))).is_err());
    }
}
