use anyhow::{Context, Result, bail, ensure};
use bridge_dsh_package::export;
use std::{env, path::PathBuf};

fn main() -> Result<()> {
    let usage = "Usage: package-dsh-plugin --output-directory PATH";
    let mut args = env::args().skip(1);
    let first = args.next().context(usage)?;
    let dir = match first.as_str() {
        "--help" | "-h" => {
            println!("{usage}");
            return Ok(());
        }
        "--output-directory" => args.next().context(usage)?,
        other => match other.strip_prefix("--output-directory=") {
            Some(d) => d.to_owned(),
            None => bail!("{usage}"),
        },
    };
    ensure!(args.next().is_none() && !dir.trim().is_empty(), "{usage}");
    let mut path = PathBuf::from(&dir);
    if let Ok(rest) = path.strip_prefix("~") {
        path = env::home_dir()
            .context("missing home directory")?
            .join(rest);
    }
    let dest = path.canonicalize().context("请选择插件包保存目录")?;
    #[cfg(windows)]
    let dest = dest
        .to_str()
        .and_then(|s| s.strip_prefix(r"\\?\"))
        .filter(|s| !s.starts_with("UNC"))
        .map(PathBuf::from)
        .unwrap_or(dest);
    println!("{}", export(&dest)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bridge_dsh_package::PACKAGE;
    use sha2::{Digest, Sha256};
    use std::{fs, path::Path, process::Command};

    #[test]
    fn exact_payload_and_no_overwrite() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let fixture = tempfile::tempdir()?;
        let dest = fixture.path().join("user output");
        assert!(export(&dest).is_err());
        fs::create_dir(&dest)?;
        let result = export(&dest)?;
        let files = [
            (
                "package.json",
                "bridge/clients/deepseek/plugin/package.json",
            ),
            (
                "cordis.patch.yml",
                "bridge/clients/deepseek/plugin/cordis.patch.yml",
            ),
            ("index.mjs", "bridge/clients/deepseek/plugin/index.mjs"),
            ("README.md", "bridge/clients/deepseek/plugin/README.md"),
            ("host.mjs", "bridge/clients/deepseek/host.mjs"),
            ("LICENSE", "LICENSE"),
            ("NOTICE", "NOTICE"),
            (
                "LICENSE.coding-mobile",
                "bridge/clients/LICENSE.coding-mobile",
            ),
        ];
        for (key, digest, prefix) in [
            ("path", "sha256", PACKAGE),
            ("tarPath", "tarSha256", "package"),
        ] {
            let path = Path::new(result[key].as_str().unwrap());
            assert_eq!(result[digest], hex::encode(Sha256::digest(fs::read(path)?)));
            let mut extract = if key == "path" && cfg!(target_os = "linux") {
                Command::new("unzip")
            } else {
                let mut cmd = Command::new("tar");
                cmd.arg("-xf");
                cmd
            };
            let extracted = fixture.path().join(key);
            fs::create_dir(&extracted)?;
            ensure!(
                extract
                    .current_dir(&extracted)
                    .arg(path)
                    .output()?
                    .status
                    .success(),
                "unpack failed"
            );
            assert_eq!(fs::read_dir(&extracted)?.count(), 1);
            let payload = extracted.join(prefix);
            assert_eq!(fs::read_dir(&payload)?.count(), files.len());
            for (name, source) in files {
                ensure!(
                    fs::read(payload.join(name))? == fs::read(root.join(source))?,
                    "plugin payload mismatch: {name}"
                );
            }
        }
        assert!(export(&dest).is_err());
        fs::remove_file(result["path"].as_str().unwrap())?;
        assert!(export(&dest).is_err());
        assert_eq!(fs::read_dir(&dest)?.count(), 1);
        Ok(())
    }
}
