//! Prepare the pinned cloudflared executable at build time only.
mod locked_asset;
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use locked_asset::{Fetch, Response, body};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path, process::Command};
#[derive(Deserialize)]
struct Lock {
    version: String,
    assets: BTreeMap<String, String>,
}
fn license(version: &str, name: &str, linux: bool, get: &Fetch<'_>) -> Result<Option<Vec<u8>>> {
    let raw = format!("https://raw.githubusercontent.com/cloudflare/cloudflared/{version}/{name}");
    let response = get(&raw, 2 * 1024 * 1024, 30)?;
    let fallback = linux && matches!(response, Response::Transport);
    let response = if fallback {
        get(
            &format!(
                "https://api.github.com/repos/cloudflare/cloudflared/contents/{name}?ref={version}"
            ),
            3 * 1024 * 1024,
            30,
        )?
    } else {
        response
    };
    if name == "NOTICE" && matches!(response, Response::Http(404, _)) {
        return Ok(None);
    }
    let data = body(response)?;
    if !fallback {
        return Ok(Some(data));
    }
    let item: Value = serde_json::from_slice(&data)?;
    ensure!(
        item["name"] == name && item["encoding"] == "base64",
        "Unexpected cloudflared license response"
    );
    Ok(Some(
        STANDARD.decode(
            item["content"]
                .as_str()
                .context("missing content")?
                .replace('\n', ""),
        )?,
    ))
}
fn unpack(data: &[u8], cache: &Path) -> Result<Vec<u8>> {
    let tmp = tempfile::tempdir_in(cache)?;
    let file = tmp.path().join("asset.tgz");
    fs::write(&file, data)?;
    let list = Command::new("tar").arg("-tzf").arg(&file).output()?;
    ensure!(list.status.success(), "invalid cloudflared archive");
    let names = String::from_utf8(list.stdout)?;
    let name = names
        .lines()
        .find(|n| matches!(*n, "cloudflared" | "./cloudflared"))
        .context("missing cloudflared")?;
    let out = Command::new("tar")
        .arg("-xOzf")
        .arg(&file)
        .arg(name)
        .output()?;
    ensure!(
        out.status.success() && !out.stdout.is_empty(),
        "invalid cloudflared member"
    );
    Ok(out.stdout)
}
fn bundle(root: &Path, lock: &Lock, os: &str, cpu: &str, get: &Fetch<'_>) -> Result<()> {
    locked_asset::version(&lock.version)?;
    let (system, suffix, platform) = match os {
        "macos" => ("darwin", ".tgz", "darwin"),
        "windows" => ("windows", ".exe", "win32"),
        "linux" => ("linux", "", "linux"),
        _ => anyhow::bail!("unsupported OS"),
    };
    let arch = match cpu {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        _ => anyhow::bail!("unsupported architecture"),
    };
    let name = format!("cloudflared-{system}-{arch}{suffix}");
    let expected = lock
        .assets
        .get(&name)
        .context("missing locked cloudflared asset")?;
    let cache = root.join(".tmp/cloudflared");
    fs::create_dir_all(&cache)?;
    let url = format!(
        "https://github.com/cloudflare/cloudflared/releases/download/{}/{name}",
        lock.version
    );
    let data = locked_asset::checked(&cache.join(&name), &url, expected, 128 * 1024 * 1024, get)?;
    let data = if os == "macos" {
        unpack(&data, &cache)?
    } else {
        data
    };
    let target = root.join("dist/cloudflared");
    fs::create_dir_all(&target)?;
    let executable = target.join(if os == "windows" {
        "cloudflared.exe"
    } else {
        "cloudflared"
    });
    ensure!(!executable.is_symlink(), "unexpected executable link");
    fs::write(&executable, &data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o755))?;
    }
    for name in ["LICENSE", "NOTICE"] {
        let file = cache.join(format!("{}-{name}", lock.version));
        ensure!(
            !file.is_symlink() && !target.join(name).is_symlink(),
            "unexpected license link"
        );
        if !file.try_exists()? {
            let Some(bytes) = license(&lock.version, name, os == "linux", get)? else {
                continue;
            };
            fs::write(&file, bytes)?;
        }
        fs::copy(file, target.join(name))?;
    }
    fs::write(target.join("version.json"),json!({"version":lock.version,"platform":platform,"arch":arch,"sha256":hex::encode(Sha256::digest(&data))}).to_string())?;
    println!(
        "Bundled cloudflared: {} {} bytes",
        executable.display(),
        data.len()
    );
    Ok(())
}
fn main() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lock = serde_json::from_slice(&fs::read(root.join("scripts/cloudflared-lock.json"))?)?;
    bundle(
        &root,
        &lock,
        std::env::consts::OS,
        std::env::consts::ARCH,
        &locked_asset::fetch,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_hash_and_license_policy() -> Result<()> {
        let tmp = locked_asset::fixture()?;
        let root = tmp.path();
        let asset = "cloudflared-linux-amd64";
        let lock = Lock {
            version: "1.0".into(),
            assets: BTreeMap::from([(asset.into(), hex::encode(Sha256::digest(b"fixture")))]),
        };
        let run = |get: &Fetch<'_>| bundle(root, &lock, "linux", "x86_64", get);
        assert!(
            run(&|_, _, _| Ok(Response::Http(200, vec![])))
                .unwrap_err()
                .to_string()
                .contains("SHA-256")
        );
        assert!(!root.join("dist").exists());
        run(&|url, _, _| {
            Ok(if url.ends_with(asset) {
                Response::Http(200, b"fixture".to_vec())
            } else if url.ends_with("NOTICE") {
                Response::Http(404, vec![])
            } else if url.ends_with("LICENSE") {
                Response::Transport
            } else {
                assert!(url.ends_with("LICENSE?ref=1.0"));
                Response::Http(
                    200,
                    json!({"name":"LICENSE","encoding":"base64","content":"TUlU"})
                        .to_string()
                        .into_bytes(),
                )
            })
        })?;
        run(&|url, _, _| {
            assert!(url.ends_with("NOTICE"));
            Ok(Response::Http(404, vec![]))
        })?;
        assert_eq!(fs::read(root.join("dist/cloudflared/LICENSE"))?, b"MIT");
        assert_eq!(
            fs::read(root.join("dist/cloudflared/cloudflared"))?,
            b"fixture"
        );
        assert!(
            license("1", "LICENSE", true, &|_, _, _| Ok(Response::Http(
                404,
                vec![]
            )))
            .is_err()
        );
        assert!(license("1", "NOTICE", false, &|_, _, _| Ok(Response::Transport)).is_err());
        Ok(())
    }
    #[test]
    fn rejects_http_errors_and_wrong_origin_metadata() -> Result<()> {
        for code in [403, 404, 500] {
            assert!(
                license("1", "LICENSE", true, &|url, _, _| {
                    assert!(url.starts_with("https://raw.githubusercontent.com/"));
                    Ok(Response::Http(code, vec![]))
                })
                .is_err()
            );
        }
        for bad in [
            json!({"name":"NOTICE","encoding":"base64","content":"TUlU"}),
            json!({"name":"LICENSE","encoding":"raw","content":"TUlU"}),
            json!({"name":"LICENSE","encoding":"base64","content":"?"}),
        ] {
            assert!(
                license("1", "LICENSE", true, &|url, _, _| Ok(
                    if url.starts_with("https://raw.") {
                        Response::Transport
                    } else {
                        Response::Http(200, bad.to_string().into_bytes())
                    }
                ))
                .is_err()
            );
        }
        Ok(())
    }
    #[test]
    fn tar_member_only() -> Result<()> {
        let tmp = locked_asset::fixture()?;
        let root = tmp.path();
        fs::write(root.join("cloudflared"), "payload")?;
        fs::write(root.join("extra"), "ignore")?;
        let out = Command::new("tar")
            .current_dir(root)
            .args(["-czf", "-", "extra", "cloudflared"])
            .output()?;
        assert_eq!(unpack(&out.stdout, root)?, b"payload");
        Ok(())
    }
}
