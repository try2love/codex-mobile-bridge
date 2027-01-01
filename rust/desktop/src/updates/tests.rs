use super::*;
use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
use base64::{Engine, engine::general_purpose::STANDARD};
use bridge_providers::updates::{RELEASES_API, REPOSITORY};
use catalog::MANIFEST;
use sha2::{Digest, Sha256};
use std::fs;

mod release;

const ARCHIVE: &[u8] = b"Tauri test archive";
const STABLE: &str = "90.10.0";
const PREVIEW: &str = "91.0.0-preview.1";

#[tokio::test]
#[ignore = "requires access to the official GitHub Releases API"]
async fn live_release_index_uses_the_pinned_repository_without_creating_cache() -> Result<()> {
    let root = tempfile::tempdir()?;
    let directory = Directory::open(root.path().join("profile"))?;
    let mut updates = Updates::new()?;
    updates.source.live = true;
    let list = updates
        .run(&directory, "updateVersions", json!({"action":"list"}))
        .await?;
    let releases = list["releases"].as_array().unwrap();
    println!(
        "{} Rust releases for {} / {}",
        releases.len(),
        list["platform"],
        list["arch"]
    );
    let update = updates
        .run(&directory, "checkUpdate", json!({"channel":"stable"}))
        .await?;
    if releases.is_empty() {
        assert_eq!(update["state"], "idle");
        assert_eq!(update["message"], "此渠道暂无适用于此电脑的安装包。");
    }
    assert_eq!(update["canInstall"], false);
    assert!(!directory.root().join("desktop-updates").exists());
    Ok(())
}

#[tokio::test]
async fn interrupted_selection_and_parallel_actions_cannot_reuse_old_candidates() -> Result<()> {
    let (_root, directory, updates, key) = fixture()?;
    let selected = updates.select(&directory, &key).await?;
    let busy = updates.session.lock().await;
    assert!(
        updates
            .run(&directory, "updateCache", json!({"action":"list"}))
            .await
            .is_ok()
    );
    for (action, value) in [
        ("checkUpdate", json!({"channel":"stable"})),
        ("updateVersions", json!({"action":"list"})),
        (
            "downloadUpdate",
            json!({"candidateId":selected["candidateId"]}),
        ),
        ("updateCache", json!({"action":"delete", "ids":[]})),
    ] {
        assert_eq!(
            updates
                .run(&directory, action, value)
                .await
                .unwrap_err()
                .to_string(),
            BUSY
        );
    }
    drop(busy);
    updates.page(1, json!([]));
    let empty = updates
        .run(&directory, "checkUpdate", json!({"channel":"stable"}))
        .await?;
    assert_eq!(empty["state"], "idle");
    assert!(
        updates
            .run(
                &directory,
                "downloadUpdate",
                json!({"candidateId":selected["candidateId"]})
            )
            .await
            .is_err()
    );
    Ok(())
}

fn url(version: &str, name: &str) -> String {
    format!("{REPOSITORY}/releases/download/v{version}/{name}")
}

fn row(version: &str) -> Value {
    let name = Target::host().unwrap().name();
    json!({"tag_name":format!("v{version}"),"draft":false,"prerelease":version.contains('-'),"assets":[
        {"name":name,"browser_download_url":url(version,&name),"size":ARCHIVE.len(),"digest":format!("sha256:{}", hex::encode(Sha256::digest(ARCHIVE)))},
        {"name":MANIFEST,"browser_download_url":url(version,MANIFEST),"size":1000}
    ]})
}

fn manifest(version: &str) -> Value {
    let target = Target::host().unwrap();
    let id = format!("{}-{}", target.os, target.arch);
    json!({"schema":1,"identifier":env!("BRIDGE_PRODUCT_IDENTIFIER"),"runtime":"rust-tauri",
    "purpose":"download","version":version,"notes":"release notes", "assets":{id:{
        "platform":target.os,"architecture":target.arch,"name":target.name(),"format":target.format,
        "size":ARCHIVE.len(),"sha256":hex::encode(Sha256::digest(ARCHIVE))
    }}})
}

fn envelope(key: &Ed25519KeyPair, value: &Value) -> Vec<u8> {
    let payload = serde_json::to_vec_pretty(value).unwrap();
    let signature = key.sign(&payload);
    serde_json::to_vec(
        &json!({"payload":STANDARD.encode(payload), "signature":STANDARD.encode(signature)}),
    )
    .unwrap()
}

fn fixture() -> Result<(tempfile::TempDir, Directory, Updates, Ed25519KeyPair)> {
    let root = tempfile::tempdir()?;
    let directory = Directory::open(root.path().join("profile"))?;
    let mut updates = Updates::new()?;
    let key = Ed25519KeyPair::generate().unwrap();
    updates.key = key.public_key().as_ref().to_vec();
    Ok((root, directory, updates, key))
}

impl Updates {
    fn respond(&self, url: String, body: Vec<u8>) {
        let response = http::Response::new(body);
        self.source
            .responses
            .lock()
            .unwrap()
            .push_back((url, response.into()));
    }

    fn page(&self, page: u32, rows: Value) {
        self.respond(
            format!("{RELEASES_API}&page={page}"),
            serde_json::to_vec(&rows).unwrap(),
        );
    }

    fn redirect(&self, url: String, location: &str) {
        let response = http::Response::builder()
            .status(302)
            .header("location", location)
            .body(Vec::<u8>::new())
            .unwrap();
        self.source
            .responses
            .lock()
            .unwrap()
            .push_back((url, response.into()));
    }

    async fn run(&self, directory: &Directory, action: &str, value: Value) -> Result<Value> {
        self.action(directory, None, action, value).await
    }

    async fn select(&self, directory: &Directory, key: &Ed25519KeyPair) -> Result<Value> {
        self.page(1, json!([row(STABLE)]));
        let list = self
            .run(directory, "updateVersions", json!({"action":"list"}))
            .await?;
        let id = &list["releases"][0]["assets"][0]["id"];
        self.respond(url(STABLE, MANIFEST), envelope(key, &manifest(STABLE)));
        self.run(
            directory,
            "updateVersions",
            json!({"action":"select","id":id}),
        )
        .await
    }
}

#[test]
fn only_publisher_authenticated_bytes_matching_the_exact_host_asset_are_accepted() -> Result<()> {
    let target = Target::host().unwrap();
    let (_, release) = Release::parse(&row(STABLE), target)?.unwrap();
    let key = Ed25519KeyPair::generate().unwrap();
    let public_key = key.public_key().as_ref();
    let mut signed = manifest(STABLE);
    let bytes = envelope(&key, &signed);
    assert_eq!(release.verify(&bytes, public_key)?, "release notes");
    let mut spki = catalog::release_key()?;
    assert!(release.verify(&bytes, &spki).is_err());
    assert_eq!(spki.len(), 44);
    spki[12..].copy_from_slice(public_key);
    assert_eq!(release.verify(&bytes, &spki)?, "release notes");
    assert!(
        release
            .verify(&serde_json::to_vec(&signed)?, public_key)
            .is_err()
    );
    for (field, value) in [
        ("version", PREVIEW),
        ("identifier", "other.app"),
        ("runtime", "electron"),
        ("purpose", "install"),
    ] {
        let mut changed = signed.clone();
        changed[field] = json!(value);
        assert!(
            release
                .verify(&envelope(&key, &changed), public_key)
                .is_err()
        );
    }
    let asset = signed["assets"]
        .as_object_mut()
        .unwrap()
        .values_mut()
        .next()
        .unwrap();
    asset["sha256"] = json!("a".repeat(64));
    assert!(
        release
            .verify(&envelope(&key, &signed), public_key)
            .is_err()
    );
    let mut changed: Value = serde_json::from_slice(&bytes)?;
    changed["payload"] = json!(STANDARD.encode(serde_json::to_vec(&manifest(STABLE))?));
    assert!(
        release
            .verify(&serde_json::to_vec(&changed)?, public_key)
            .is_err()
    );
    Ok(())
}

#[tokio::test]
async fn windows_setup_requires_a_separate_signature_bound_to_the_exact_download() -> Result<()> {
    let (_root, directory, updates, key) = fixture()?;
    let target = Target {
        os: "windows",
        platform: "win32",
        arch: "x64",
        format: "zip",
    };
    let version = PREVIEW;
    let archive = target.name();
    let name = catalog::setup_name(version);
    let signature = catalog::INSTALL_MANIFEST;
    let setup = b"isolated setup bytes";
    let listing = |name: &str, bytes: &[u8]| {
        json!({"name":name, "browser_download_url":url(version,name),
        "size":bytes.len(), "digest":format!("sha256:{}", hex::encode(Sha256::digest(bytes)))})
    };
    let mut index = json!({"draft":false,"prerelease":true,"tag_name":format!("v{version}"),"assets":[
        listing(&archive, ARCHIVE),listing(MANIFEST,b"signed download"),listing(&name,setup)
    ]});
    let (_, unsigned) = Release::parse(&index, target)?.unwrap();
    assert!(unsigned.installer.is_none());
    index["assets"]
        .as_array_mut()
        .unwrap()
        .push(listing(signature, b"signed installer"));
    let (_, release) = Release::parse(&index, target)?.unwrap();
    let data = json!({"schema":1,"identifier":env!("BRIDGE_PRODUCT_IDENTIFIER"),"runtime":"rust-tauri",
        "version":version,"purpose":"windows-install","protocol":"nsis-user-swap-v1","profile":"rust-gateway-v1",
        "archive":{"name":archive,"format":"zip","platform":"windows","architecture":"x64",
            "size":ARCHIVE.len(),"sha256":hex::encode(Sha256::digest(ARCHIVE))},
        "installer":{"name":name,"format":"exe","platform":"windows","architecture":"x64",
            "size":setup.len(),"sha256":hex::encode(Sha256::digest(setup))}});
    let signed = envelope(&key, &data);
    assert!(unsigned.verify_installer(&signed, &updates.key).is_err());
    assert!(release.verify(&signed, &updates.key).is_err());
    assert!(
        release
            .verify_installer(&envelope(&key, &manifest(version)), &updates.key)
            .is_err()
    );
    for path in [
        "/version",
        "/identifier",
        "/purpose",
        "/protocol",
        "/profile",
        "/archive/sha256",
        "/installer/sha256",
        "/installer/name",
        "/installer/architecture",
        "/installer/format",
    ] {
        let mut changed = data.clone();
        *changed.pointer_mut(path).unwrap() = json!("other");
        assert!(
            release
                .verify_installer(&envelope(&key, &changed), &updates.key)
                .is_err()
        );
    }
    updates.respond(url(version, signature), signed);
    let authorized = updates
        .source
        .verify_installer(&release, &updates.key)
        .await?;
    updates.respond(url(version, &name), setup.to_vec());
    let cached = updates
        .download(&directory, None, target, &authorized)
        .await?;
    let path = Path::new(cached["path"].as_str().unwrap());
    assert_eq!(fs::read(path)?, setup);
    let cache = Cache::open(directory.root(), target, false)?.unwrap();
    assert_eq!(cache.list()?["entries"][0]["format"], "exe");
    assert!(cache.reuse(&release)?.is_none());
    fs::write(path, b"modified")?;
    assert!(cache.reuse(&authorized).is_err());
    let selection = cache.select(vec![Cache::id(&authorized)])?;
    cache.delete(&selection)?;
    assert!(!path.exists());
    let duplicate = index["assets"][2].clone();
    index["assets"].as_array_mut().unwrap().push(duplicate);
    assert!(Release::parse(&index, target).is_err());
    Ok(())
}

#[tokio::test]
async fn history_paginates_and_invalidates_both_selection_and_download_ids() -> Result<()> {
    let (_root, directory, updates, key) = fixture()?;
    let candidate = updates.select(&directory, &key).await?;
    let old_id = updates.session.lock().await.history[0].id;
    let mut draft = row("99.0.0");
    draft["draft"] = json!(true);
    let mut first = vec![draft; 99];
    first.push(row("90.2.0"));
    updates.page(1, json!(first));
    updates.page(2, json!([row(STABLE), row(PREVIEW)]));
    let list = updates
        .run(&directory, "updateVersions", json!({"action":"list"}))
        .await?;
    assert_eq!(list["releases"].as_array().unwrap().len(), 3);
    assert_eq!(list["releases"][0]["version"], PREVIEW);
    assert_eq!(list["releases"][1]["version"], STABLE);
    assert!(!list.to_string().contains("https://"));
    assert!(
        updates
            .run(
                &directory,
                "updateVersions",
                json!({"action":"select","id":old_id})
            )
            .await
            .is_err()
    );
    assert!(
        updates
            .run(
                &directory,
                "downloadUpdate",
                json!({"candidateId":candidate["candidateId"]})
            )
            .await
            .is_err()
    );
    assert_eq!(updates.snapshot()["state"], "idle");
    assert!(updates.source.responses.lock().unwrap().is_empty());
    Ok(())
}

#[tokio::test]
async fn manual_checks_require_a_signed_channel_match_and_persist_skips_separately() -> Result<()> {
    let (_root, directory, updates, key) = fixture()?;
    for (channel, version, skipped) in [
        ("stable", STABLE, false),
        ("preview", PREVIEW, false),
        ("stable", STABLE, true),
    ] {
        updates.page(1, json!([row(PREVIEW), row(STABLE)]));
        updates.respond(url(version, MANIFEST), envelope(&key, &manifest(version)));
        let update = updates
            .run(&directory, "checkUpdate", json!({"channel":channel}))
            .await?;
        assert_eq!(update["version"], version);
        assert_eq!(update["skipped"], skipped);
        assert_eq!(update["canInstall"], false);
        assert_eq!(update["notes"], "release notes");
        assert_eq!(update["canDownload"], true);
        let download = json!({"candidateId":update["candidateId"]});
        assert!(
            updates
                .run(&directory, "installUpdate", download.clone())
                .await
                .is_err()
        );
        assert!(updates.source.responses.lock().unwrap().is_empty());
        if !skipped {
            updates.respond(
                url(version, &Target::host().unwrap().name()),
                ARCHIVE.into(),
            );
        }
        let downloaded = updates
            .run(&directory, "downloadUpdate", download.clone())
            .await?;
        assert_eq!(downloaded["state"], "downloaded");
        assert_eq!(downloaded["canInstall"], false);
        assert_eq!(fs::read(downloaded["path"].as_str().unwrap())?, ARCHIVE);
        updates.run(&directory, "skipUpdate", Value::Null).await?;
        assert!(
            updates
                .run(&directory, "downloadUpdate", download)
                .await
                .is_err()
        );
    }
    updates.page(1, json!([row(STABLE)]));
    updates.respond(url(STABLE, MANIFEST), b"{}".to_vec());
    assert!(
        updates
            .run(&directory, "checkUpdate", json!({"channel":"stable"}))
            .await
            .is_err()
    );
    assert_eq!(updates.snapshot()["state"], "error");
    assert!(
        updates
            .run(&directory, "skipUpdate", Value::Null)
            .await
            .is_err()
    );
    Ok(())
}

#[tokio::test]
async fn invalid_assets_and_redirects_are_rejected_before_download() -> Result<()> {
    let target = Target::host().unwrap();
    let (_root, directory, updates, _) = fixture()?;
    let mut bad = row(STABLE);
    bad["assets"][0]["browser_download_url"] = json!("https://example.org/package");
    assert!(Release::parse(&bad, target).is_err());
    let mut oversized = row(STABLE);
    oversized["assets"][0]["size"] = json!(catalog::MAX_ARCHIVE + 1);
    assert!(Release::parse(&oversized, target).is_err());
    let mut duplicate = row(STABLE);
    let repeated = duplicate["assets"][0].clone();
    duplicate["assets"].as_array_mut().unwrap().push(repeated);
    assert!(Release::parse(&duplicate, target).is_err());
    let mut unsigned = row(STABLE);
    unsigned["assets"][1]["name"] = json!("rust-update-candidate.json");
    assert!(Release::parse(&unsigned, target).is_err());
    updates.redirect(
        format!("{RELEASES_API}&page=1"),
        "https://release-assets.githubusercontent.com/ok",
    );
    assert!(
        updates
            .run(&directory, "updateVersions", json!({"action":"list"}))
            .await
            .is_err()
    );
    for bad in [
        "http://objects.githubusercontent.com/a",
        "https://github.com/unrelated",
        "https://objects.githubusercontent.com.example.org",
        "https://user@objects.githubusercontent.com/a",
        "https://release-assets.githubusercontent.com:8081/file",
    ] {
        updates.page(1, json!([row(STABLE)]));
        updates.redirect(url(STABLE, MANIFEST), bad);
        let error = updates
            .run(&directory, "checkUpdate", json!({"channel":"stable"}))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("来源检查"));
    }
    Ok(())
}

#[tokio::test]
async fn downloads_verify_size_hash_and_cache_on_every_use_and_never_overwrite() -> Result<()> {
    let (_root, directory, updates, key) = fixture()?;
    let selected = updates.select(&directory, &key).await?;
    let download = json!({"candidateId":selected["candidateId"]});
    let archive = url(STABLE, &Target::host().unwrap().name());
    let folder = directory.root().join("desktop-updates");
    for bad in [
        vec![1; ARCHIVE.len()],
        vec![1; ARCHIVE.len() + 1],
        vec![1; 3],
    ] {
        updates.respond(archive.clone(), bad);
        assert!(
            updates
                .run(&directory, "downloadUpdate", download.clone())
                .await
                .is_err()
        );
        assert_eq!(fs::read_dir(&folder)?.count(), 0);
        assert_eq!(updates.snapshot()["state"], "error");
    }
    let cdn = "https://release-assets.githubusercontent.com/fixture";
    updates.redirect(archive, cdn);
    updates.respond(cdn.into(), ARCHIVE.into());
    let result = updates
        .run(&directory, "downloadUpdate", download.clone())
        .await?;
    assert_eq!(result["state"], "downloaded");
    let path = Path::new(result["path"].as_str().unwrap());
    assert_eq!(fs::read(path)?, ARCHIVE);
    let listed = updates
        .run(&directory, "updateCache", json!({"action":"list"}))
        .await?;
    assert_eq!(listed["totalBytes"], ARCHIVE.len());
    assert_eq!(listed["entries"][0]["version"], STABLE);
    assert_eq!(
        updates
            .run(&directory, "downloadUpdate", download.clone())
            .await?,
        result
    );
    assert!(updates.source.responses.lock().unwrap().is_empty());
    let id = &listed["entries"][0]["id"];
    assert!(
        updates
            .run(
                &directory,
                "updateCache",
                json!({"action":"delete","ids":[id]})
            )
            .await
            .is_err()
    );
    assert!(path.is_file());
    fs::write(path, vec![0; ARCHIVE.len()])?;
    assert!(
        updates
            .run(&directory, "downloadUpdate", download)
            .await
            .is_err()
    );
    assert_eq!(fs::read(path)?, vec![0; ARCHIVE.len()]);
    Ok(())
}

#[test]
fn cache_delete_rechecks_the_entire_batch_and_refuses_changed_parents() -> Result<()> {
    let (_root, directory, _, _) = fixture()?;
    let target = Target::host().unwrap();
    let cache = Cache::open(directory.root(), target, true)?.unwrap();
    let folder = directory.root().join("desktop-updates");
    let first = Cache::id(&Release::parse(&row(STABLE), target)?.unwrap().1);
    let second = Cache::id(&Release::parse(&row(PREVIEW), target)?.unwrap().1);
    fs::write(folder.join(&first), ARCHIVE)?;
    fs::write(folder.join(&second), ARCHIVE)?;
    fs::write(folder.join("other.txt"), "keep")?;
    let ids = vec![first.clone(), second.clone()];
    assert!(cache.select(vec!["../profile.json".to_owned()]).is_err());
    assert!(cache.select(vec![first.clone(); 2]).is_err());
    let selected = cache.select(ids.clone())?;
    fs::rename(folder.join(&second), folder.join("changed"))?;
    fs::write(folder.join(&second), ARCHIVE)?;
    assert!(cache.delete(&selected).is_err());
    assert!(folder.join(&first).is_file());
    let selected = cache.select(ids.clone())?;
    fs::rename(&folder, directory.root().join("before"))?;
    fs::create_dir(&folder)?;
    assert!(cache.delete(&selected).is_err());
    fs::remove_dir(&folder)?;
    fs::rename(directory.root().join("before"), &folder)?;
    let selected = cache.select(ids)?;
    cache.delete(&selected)?;
    assert_eq!(cache.list()?["totalBytes"], 0);
    assert!(folder.join("other.txt").exists());
    Ok(())
}
