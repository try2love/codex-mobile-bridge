//! Inspect nested archives without allowing member paths to become filesystem paths.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{env, fs, io::Write, path::Path, process::Command};
struct Needle {
    kind: String,
    bytes: Vec<u8>,
    public: bool,
}
fn public_path(s: &str, hosted: bool) -> bool {
    let normalized = s.replace('\\', "/").to_ascii_lowercase();
    let path = normalized.trim_end_matches('/');
    hosted
        && [
            "/home/runner",
            "/users/runner",
            "c:/users/runneradmin",
            "c:/users/runner~1",
            "d:/a/_temp",
        ]
        .iter()
        .any(|root| path == *root || path.strip_prefix(root).is_some_and(|s| s.starts_with('/')))
}
fn needles(paths: Vec<(String, String)>, hosted: bool) -> Vec<Needle> {
    let mut out = vec![];
    for (kind, s) in paths {
        let public = matches!(
            kind.as_str(),
            "builder-home" | "runner_temp" | "cargo_home" | "rustup_home"
        ) && public_path(&s, hosted);
        let native = format!(
            "{}{}",
            s.trim_end_matches(['/', '\\']),
            std::path::MAIN_SEPARATOR
        );
        let posix = format!("{}/", s.replace('\\', "/").trim_end_matches('/'));
        let mut variants = vec![native];
        if variants[0] != posix {
            variants.push(posix);
        }
        for path in variants {
            for bytes in [
                path.as_bytes().to_vec(),
                path.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            ] {
                out.push(Needle {
                    kind: kind.clone(),
                    bytes,
                    public,
                });
            }
        }
    }
    out
}
#[derive(Default)]
struct Scan {
    files: usize,
    findings: Vec<Value>,
    public: Vec<Value>,
}
fn contains(data: &[u8], pattern: &[u8]) -> bool {
    if pattern.is_empty() || data.len() < pattern.len() {
        return false;
    }
    let mut shift = [pattern.len(); 256];
    let end = pattern.len() - 1;
    for (i, &byte) in pattern[..end].iter().enumerate() {
        shift[byte as usize] = end - i;
    }
    let mut i = end;
    while i < data.len() {
        if data[i] == pattern[end] && &data[i - end..=i] == pattern {
            return true;
        }
        i += shift[data[i] as usize];
    }
    false
}
fn zip(data: &[u8]) -> bool {
    data.starts_with(b"PK\x03\x04")
        || data[data.len().saturating_sub(65557)..]
            .windows(4)
            .any(|w| w == b"PK\x05\x06")
}
fn archive_read(file: &Path, is_zip: bool, member: Option<&str>) -> Result<Vec<u8>> {
    let mut cmd = if is_zip && !cfg!(windows) {
        let mut c = Command::new("unzip");
        c.arg(if member.is_some() { "-p" } else { "-Z1" });
        c
    } else {
        let mut c = Command::new("tar");
        c.arg(if member.is_some() { "-xOf" } else { "-tf" });
        c
    };
    cmd.arg(file);
    if let Some(n) = member {
        ensure!(!n.contains(['\r', '\n', '\0']), "Unsafe archive member");
        if is_zip && !cfg!(windows) {
            ensure!(!n.starts_with('-'), "Unsafe archive member");
            let mut escaped = String::with_capacity(n.len());
            for ch in n.chars() {
                if matches!(ch, '[' | ']' | '*' | '?' | '\\') {
                    escaped.push('\\');
                }
                escaped.push(ch);
            }
            cmd.arg(escaped);
        } else {
            cmd.arg("--").arg(n);
        }
    }
    let output = cmd.output()?;
    ensure!(output.status.success(), "Failed to inspect archive");
    Ok(output.stdout)
}
impl Scan {
    fn inspect(
        &mut self,
        data: &[u8],
        name: &str,
        patterns: &[Needle],
        depth: usize,
        existing: Option<&Path>,
    ) -> Result<()> {
        ensure!(depth <= 8, "Artifact archive nesting is too deep");
        for p in patterns {
            if contains(data, &p.bytes) {
                let dest = if p.public {
                    &mut self.public
                } else {
                    &mut self.findings
                };
                dest.push(json!({"file":name,"kind":p.kind}));
            }
        }
        let is_zip = zip(data);
        if !is_zip
            && ![".tar.gz", ".tgz", ".tar"]
                .iter()
                .any(|suffix| name.ends_with(suffix))
        {
            return Ok(());
        }
        let temp;
        let file = if let Some(f) = existing {
            f.to_owned()
        } else {
            fs::create_dir_all(".tmp")?;
            temp = tempfile::tempdir_in(".tmp")?;
            let f = temp
                .path()
                .join(if is_zip { "payload.zip" } else { "payload.tar" });
            fs::write(&f, data)?;
            f
        };
        let listing = String::from_utf8(archive_read(&file, is_zip, None)?)?;
        for member in listing.lines().filter(|n| !n.ends_with('/')) {
            let bytes = archive_read(&file, is_zip, Some(member))?;
            self.inspect(
                &bytes,
                &format!("{name}!{member}"),
                patterns,
                depth + 1,
                None,
            )?;
        }
        Ok(())
    }
    fn walk(&mut self, path: &Path, name: &str, patterns: &[Needle]) -> Result<()> {
        let kind = path.symlink_metadata()?.file_type();
        if kind.is_dir() {
            let mut entries = fs::read_dir(path)?.collect::<std::io::Result<Vec<_>>>()?;
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                self.walk(
                    &entry.path(),
                    &format!("{name}/{}", entry.file_name().to_string_lossy()),
                    patterns,
                )?;
            }
        } else if kind.is_file() {
            self.inspect(&fs::read(path)?, name, patterns, 0, Some(path))?;
            self.files += 1;
        }
        Ok(())
    }
    fn report(&self) -> Value {
        json!({"ok":self.files>0 && self.findings.is_empty(),"files":self.files,"findings":self.findings,"publicRunnerPaths":self.public})
    }
}
fn main() -> Result<std::process::ExitCode> {
    let mut args = env::args().skip(1);
    let mut report = None;
    let mut roots = vec![];
    while let Some(arg) = args.next() {
        if arg == "--report" {
            report = Some(args.next().context("Missing report path")?);
        } else {
            ensure!(!arg.starts_with('-'), "Unknown option");
            roots.push(arg);
        }
    }
    ensure!(!roots.is_empty(), "Expected scan paths");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let checkout = root.to_string_lossy();
    let mut paths = vec![
        (
            "checkout".into(),
            checkout.trim_start_matches(r"\\?\").to_owned(),
        ),
        (
            "builder-home".into(),
            env::home_dir()
                .context("Missing home")?
                .to_string_lossy()
                .into_owned(),
        ),
    ];
    for key in [
        "GITHUB_WORKSPACE",
        "RUNNER_TEMP",
        "CARGO_HOME",
        "RUSTUP_HOME",
        "CMB_CLOUD_RUST_SYSROOT",
        "CARGO_TARGET_DIR",
    ] {
        if let Ok(v) = env::var(key)
            && !v.is_empty()
        {
            paths.push((key.to_ascii_lowercase(), v));
        }
    }
    let patterns = needles(
        paths,
        env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
            && env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted"),
    );
    let mut scan = Scan::default();
    for arg in roots {
        let path = Path::new(&arg);
        ensure!(path.exists(), "Artifact scan input is missing");
        let name = path
            .file_name()
            .context("Missing file name")?
            .to_string_lossy();
        scan.walk(path, &name, &patterns)?;
    }
    let result = scan.report();
    if let Some(p) = report {
        let path = Path::new(&p);
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        writeln!(fs::File::create(path)?, "{result:#}")?;
    }
    println!("{result}");
    Ok(if result["ok"] == true {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hosted_only() {
        for s in [
            "/home/runner/.cargo",
            "C:\\Users\\runneradmin\\.cargo",
            "/Users/runner/work/_temp",
            "d:/a/_temp",
        ] {
            assert!(public_path(s, true));
            assert!(!public_path(s, false));
        }
        for s in ["/Users/private-builder/.cargo", "/home/runner-private"] {
            assert!(!public_path(s, true));
        }
    }
    #[test]
    fn exact_paths_and_wide_strings() -> Result<()> {
        let mut scan = Scan::default();
        let n = needles(
            vec![
                (
                    "github_workspace".into(),
                    "/home/runner/work/private-project".into(),
                ),
                ("cargo_target_dir".into(), "/home/runner/target".into()),
                ("builder-home".into(), "/home/runner".into()),
            ],
            true,
        );
        scan.inspect(
            b"/bridge/cargo/file.rs /home/user/example",
            "runtime",
            &n,
            0,
            None,
        )?;
        assert!(scan.findings.is_empty());
        assert_eq!(scan.report()["ok"], false);
        scan.inspect(
            b"/home/runner/work/private-project/source.rs /home/runner/target/generated.rs",
            "native",
            &n,
            0,
            None,
        )?;
        assert_eq!(scan.findings.len(), 2);
        assert_eq!(scan.public.len(), 1);
        let wide = "/home/runner/target/file"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        scan.inspect(&wide, "other", &n, 0, None)?;
        assert_eq!(scan.findings[2]["kind"], "cargo_target_dir");
        assert!(scan.inspect(b"", "file", &n, 9, None).is_err());
        Ok(())
    }
    #[test]
    fn compressed_native() -> Result<()> {
        fs::create_dir_all("../../.tmp")?;
        let dir = tempfile::tempdir_in("../../.tmp")?;
        let root = dir.path();
        fs::create_dir_all(root.join("lib/arm64"))?;
        // Info-ZIP stores tiny members verbatim. Give it a compressible ELF
        // payload so this exercises the nested scan independently of raw bytes.
        let mut elf = b"\x7fELF".to_vec();
        elf.extend(b"/fixture/private/.cargo/file.rs".repeat(512));
        fs::write(root.join("lib/arm64/libcloud.so"), elf)?;
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("tar");
            c.args(["-acf", "client.zip"]);
            c
        } else {
            let mut c = Command::new("zip");
            c.args(["-q", "client.zip"]);
            c
        };
        ensure!(
            cmd.current_dir(root)
                .arg("lib/arm64/libcloud.so")
                .status()?
                .success()
        );
        ensure!(
            Command::new("tar")
                .current_dir(root)
                .args(["-czf", "inner.tgz", "client.zip"])
                .status()?
                .success()
        );
        let mut scan = Scan::default();
        let n = needles(vec![("home".into(), "/fixture/private".into())], false);
        scan.walk(&root.join("client.zip"), "client.apk", &n)?;
        assert_eq!(
            scan.findings,
            [json!({"file":"client.apk!lib/arm64/libcloud.so","kind":"home"})]
        );
        scan.walk(&root.join("inner.tgz"), "client.tar.gz", &n)?;
        assert_eq!(
            scan.findings[1]["file"],
            "client.tar.gz!client.zip!lib/arm64/libcloud.so"
        );
        assert!(!scan.report().to_string().contains("private"));
        Ok(())
    }
}
