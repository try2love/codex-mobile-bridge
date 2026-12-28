//! Only verified build inputs can supply the DLL and the three native hosts.
mod locked_asset;
use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::json;
use std::{fs, io::Write, path::Path, process::Command};
#[derive(Deserialize)]
struct Lock {
    version: String,
    url: String,
    sha256: String,
}
const PACKAGE: &str = "Microsoft.Windows.Console.ConPTY";
const MEMBERS: [(&str, &str); 4] = [
    ("conpty.dll", "runtimes/win-x64/native/conpty.dll"),
    (
        "x86/OpenConsole.exe",
        "build/native/runtimes/x86/OpenConsole.exe",
    ),
    (
        "x64/OpenConsole.exe",
        "build/native/runtimes/x64/OpenConsole.exe",
    ),
    (
        "arm64/OpenConsole.exe",
        "build/native/runtimes/arm64/OpenConsole.exe",
    ),
];
// Windows' built-in ZIP and XML readers keep the NuGet namespace and duplicate checks
// without adding an archive dependency. All member names are supplied by this tool.
const EXTRACT: &str = r#"
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip=[IO.Compression.ZipFile]::OpenRead($env:CMB_NUPKG)
try {
  $i=0
  foreach($name in ($env:CMB_ENTRIES -split ';')) {
    $entries=@($zip.Entries | Where-Object { $_.FullName -ceq $name })
    if($entries.Count -ne 1){throw 'ConPTY package is missing or duplicates a required file'}
    if($i -eq 0){
      $stream=$entries[0].Open()
      try {$doc=New-Object System.Xml.XmlDocument; $doc.XmlResolver=$null; $doc.Load($stream)} finally {$stream.Dispose()}
      $ns=New-Object System.Xml.XmlNamespaceManager($doc.NameTable)
      $ns.AddNamespace('n','http://schemas.microsoft.com/packaging/2011/08/nuspec.xsd')
      $meta=$doc.DocumentElement.SelectSingleNode('n:metadata',$ns)
      if($meta.SelectSingleNode('n:id',$ns).InnerText -cne $env:CMB_PACKAGE -or $meta.SelectSingleNode('n:version',$ns).InnerText -cne $env:CMB_VERSION -or $meta.SelectSingleNode('n:license',$ns).InnerText -cne 'MIT'){throw 'Unexpected ConPTY package metadata'}
    }else{[IO.Compression.ZipFileExtensions]::ExtractToFile($entries[0],(Join-Path $env:CMB_OUT "$i"))}
    $i++
  }
} finally {$zip.Dispose()}
"#;
fn bundle(root: &Path, lock: &Lock, download: &locked_asset::Fetch<'_>) -> Result<()> {
    locked_asset::version(&lock.version)?;
    let cache = root.join(".tmp/conpty");
    fs::create_dir_all(&cache)?;
    let data = locked_asset::checked(
        &cache.join(format!("conpty-{}.nupkg", lock.version)),
        &lock.url,
        &lock.sha256,
        16 * 1024 * 1024,
        download,
    )?;
    let tmp = tempfile::tempdir_in(cache)?;
    let file = tmp.path().join("checked.zip");
    fs::File::create(&file)?.write_all(&data)?;
    let names = format!("{PACKAGE}.nuspec;{}", MEMBERS.map(|(_, m)| m).join(";"));
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", EXTRACT])
        .env("CMB_OUT", tmp.path())
        .env("CMB_NUPKG", file)
        .env("CMB_ENTRIES", names)
        .env("CMB_VERSION", &lock.version)
        .env("CMB_PACKAGE", PACKAGE)
        .output()?;
    ensure!(
        out.status.success(),
        "ConPTY ZIP verification failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let staged = tmp.path().join("conpty");
    fs::create_dir(&staged)?;
    for (index, (relative, _)) in MEMBERS.iter().enumerate() {
        let bytes = fs::read(tmp.path().join((index + 1).to_string()))?;
        ensure!(
            bytes.starts_with(b"MZ"),
            "ConPTY package contains an invalid executable"
        );
        let target = staged.join(relative);
        fs::create_dir_all(target.parent().unwrap())?;
        fs::write(target, bytes)?;
    }
    fs::copy(root.join("scripts/conpty-LICENSE"), staged.join("LICENSE"))?;
    fs::write(
        staged.join("version.json"),
        json!({"version":lock.version,"arch":"x64","packageSha256":lock.sha256}).to_string(),
    )?;
    let target = root.join("dist/conpty");
    ensure!(
        !target.is_symlink() && !root.join("dist").is_symlink(),
        "unexpected ConPTY output link"
    );
    fs::create_dir_all(root.join("dist"))?;
    if target.is_dir() {
        fs::remove_dir_all(&target)?;
    }
    fs::rename(staged, &target)?;
    println!("Bundled ConPTY: {} {} x64", target.display(), lock.version);
    Ok(())
}
fn main() -> Result<()> {
    ensure!(
        cfg!(all(windows, target_arch = "x86_64")),
        "ConPTY bundle requires Windows x64"
    );
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lock = serde_json::from_slice(&fs::read(root.join("scripts/conpty-lock.json"))?)?;
    bundle(&root, &lock, &locked_asset::fetch)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use sha2::{Digest, Sha256};

    fn fixture_lock() -> Lock {
        Lock {
            version: "1.25.260930003".into(),
            url: "https://example.invalid".into(),
            sha256: String::new(),
        }
    }

    #[test]
    fn rejects_bad_digest_before_platform_extraction() -> Result<()> {
        let tmp = locked_asset::fixture()?;
        let root = tmp.path();
        let lock = fixture_lock();
        assert!(
            bundle(root, &lock, &|_, _, _| Ok(locked_asset::Response::Http(
                200,
                vec![1]
            )))
            .unwrap_err()
            .to_string()
            .contains("SHA-256")
        );
        assert!(!root.join("dist/conpty").exists());
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn metadata_digest_and_hosts() -> Result<()> {
        let tmp = locked_asset::fixture()?;
        let root = tmp.path();
        fs::create_dir(root.join("scripts"))?;
        fs::write(root.join("scripts/conpty-LICENSE"), "Microsoft MIT fixture")?;
        let mut lock = fixture_lock();
        let src = root.join("src");
        fs::create_dir(&src)?;
        for (name, member) in MEMBERS {
            let path = src.join(member);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, format!("MZ-{name}"))?;
        }
        let target = root.join("dist/conpty");
        for (index, license) in ["MIT", "BSD", "MIT"].into_iter().enumerate() {
            fs::write(
                src.join(format!("{PACKAGE}.nuspec")),
                format!(
                    r#"<package xmlns="http://schemas.microsoft.com/packaging/2011/08/nuspec.xsd"><metadata><id>{PACKAGE}</id><version>{}</version><license type="expression">{license}</license></metadata></package>"#,
                    lock.version
                ),
            )?;
            let file = root.join("test.zip");
            ensure!(
                Command::new("tar")
                    .current_dir(&src)
                    .args(["--format=zip", "-cf"])
                    .arg(&file)
                    .args([&format!("{PACKAGE}.nuspec"), "runtimes", "build"])
                    .status()?
                    .success(),
                "zip creation failed"
            );
            let data = fs::read(file)?;
            lock.sha256 = hex::encode(Sha256::digest(&data));
            let result = bundle(root, &lock, &|_, _, _| {
                Ok(locked_asset::Response::Http(200, data.clone()))
            });
            if license == "BSD" {
                assert!(result.unwrap_err().to_string().contains("metadata"));
                fs::write(src.join(MEMBERS[0].1), "bad")?;
            } else if index == 2 {
                assert!(
                    result
                        .unwrap_err()
                        .to_string()
                        .contains("invalid executable")
                );
            } else {
                result?;
                bundle(root, &lock, &|_, _, _| panic!("cache hit required"))?;
            }
            for (name, _) in MEMBERS {
                assert_eq!(fs::read_to_string(target.join(name))?, format!("MZ-{name}"));
            }
            assert_eq!(
                fs::read_to_string(target.join("LICENSE"))?,
                "Microsoft MIT fixture"
            );
        }
        Ok(())
    }
}
