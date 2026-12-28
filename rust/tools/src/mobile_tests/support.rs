use anyhow::{Context, Result, anyhow, bail};
use sha2::{Digest, Sha256};
use std::env;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub enum JavaLookup {
    RequireJavaHome,
    JavaHomeElseLocalTmp,
    JavaHomeElseLocalMobile,
    JavaHomeElsePath,
    LocalTmpElsePath,
    JavaHomeElsePathElseLocalTmp,
    JavaHomeElseLocalTmpElsePath,
}

pub fn repo_root() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("bridge-tools lives under <repo>/rust/tools");
    normalize_path(root)
}

pub fn normalize_path(path: &Path) -> PathBuf {
    path.components().collect()
}

pub fn path_string(path: &Path) -> String {
    normalize_path(path).to_string_lossy().into_owned()
}

pub fn path_sep() -> &'static str {
    if cfg!(windows) { ";" } else { ":" }
}

pub fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

pub fn read_text(path: &Path) -> Result<String> {
    let path = normalize_path(path);
    let bytes = fs::read(&path).with_context(|| format!("read {}", path.display()))?;
    let text =
        String::from_utf8(bytes).with_context(|| format!("UTF-8 text {}", path.display()))?;
    Ok(normalize_newlines(&text))
}

pub fn ensure_dir(path: &Path) -> Result<()> {
    let path = normalize_path(path);
    fs::create_dir_all(&path).with_context(|| format!("create directory {}", path.display()))
}

pub fn write_text(path: &Path, content: &str) -> Result<()> {
    let path = normalize_path(path);
    if let Some(parent) = path.parent() {
        ensure_dir(parent)?;
    }
    fs::write(&path, content).with_context(|| format!("write {}", path.display()))
}

pub fn write_files<S: AsRef<str>>(work: &Path, files: &[(S, String)]) -> Result<()> {
    for (name, source) in files {
        write_text(&work.join(name.as_ref()), source)?;
    }
    Ok(())
}

pub fn section(source: &str, start_marker: &str, end_marker: &str) -> Result<String> {
    let start = source
        .find(start_marker)
        .ok_or_else(|| anyhow!("missing source marker: {start_marker:?}"))?;
    let end = source[start..]
        .find(end_marker)
        .map(|offset| start + offset)
        .ok_or_else(|| anyhow!("missing end marker: {end_marker:?} after {start_marker:?}"))?;
    Ok(source[start..end].to_owned())
}

pub fn method_with_braces(source: &str, signature: &str) -> Result<String> {
    let start = source
        .find(signature)
        .ok_or_else(|| anyhow!("missing method signature: {signature:?}"))?;
    let opening = source[start..]
        .find('{')
        .map(|offset| start + offset)
        .ok_or_else(|| anyhow!("missing method body for: {signature:?}"))?;
    let bytes = source.as_bytes();
    let mut depth = 1_i64;
    let mut index = opening + 1;
    while depth > 0 {
        let Some(byte) = bytes.get(index).copied() else {
            bail!("unterminated method body for: {signature:?}");
        };
        if byte == b'{' {
            depth += 1;
        } else if byte == b'}' {
            depth -= 1;
        }
        index += 1;
    }
    Ok(source[start..index].to_owned())
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

pub fn sha256_file_hex(path: &Path) -> Result<String> {
    let path = normalize_path(path);
    let mut file = File::open(&path).with_context(|| format!("open {}", path.display()))?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0_u8; 1024 * 1024];
    loop {
        let count = file
            .read(&mut buffer)
            .with_context(|| format!("read {}", path.display()))?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Ok(hex::encode(digest.finalize()))
}

pub fn hmac_sha256_hex(key: &[u8], data: &[u8]) -> String {
    let mut normalized = [0_u8; 64];
    if key.len() > normalized.len() {
        normalized[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        normalized[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    let mut outer = Sha256::new();
    let mut inner_pad = [0_u8; 64];
    let mut outer_pad = [0_u8; 64];
    for index in 0..64 {
        inner_pad[index] = normalized[index] ^ 0x36;
        outer_pad[index] = normalized[index] ^ 0x5c;
    }
    inner.update(inner_pad);
    inner.update(data);
    let inner_digest = inner.finalize();
    outer.update(outer_pad);
    outer.update(inner_digest);
    hex::encode(outer.finalize())
}

pub fn json_quote(value: &str) -> String {
    let mut output = String::with_capacity(value.len() + 2);
    output.push('"');
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\u{08}' => output.push_str("\\b"),
            '\u{0c}' => output.push_str("\\f"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            value if (value as u32) < 0x20 || (value as u32) > 0x7e => {
                let mut units = [0_u16; 2];
                for unit in value.encode_utf16(&mut units) {
                    output.push_str(&format!("\\u{unit:04x}"));
                }
            }
            value => output.push(value),
        }
    }
    output.push('"');
    output
}

fn jdk_bin_tool(jdk: &Path, tool: &str) -> PathBuf {
    let base = jdk.join("bin").join(tool);
    if cfg!(windows) {
        let executable = jdk.join("bin").join(format!("{tool}.exe"));
        if executable.is_file() {
            return normalize_path(&executable);
        }
    }
    normalize_path(&base)
}

fn first_glob_jdk(base: &Path) -> Result<Option<PathBuf>> {
    let base = normalize_path(base);
    if !base.is_dir() {
        return Ok(None);
    }
    let mut entries: Vec<PathBuf> = fs::read_dir(&base)
        .with_context(|| format!("read directory {}", base.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path().join("Contents").join("Home"))
        .filter(|candidate| candidate.is_dir())
        .collect();
    entries.sort();
    Ok(entries.into_iter().next())
}

pub fn which(tool: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    let extensions: Vec<String> = if cfg!(windows) {
        env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_owned())
            .split(';')
            .filter(|extension| !extension.is_empty())
            .map(|extension| extension.to_ascii_lowercase())
            .collect()
    } else {
        Vec::new()
    };
    for directory in env::split_paths(&path) {
        let direct = directory.join(tool);
        if direct.is_file() {
            return Some(direct);
        }
        if cfg!(windows) {
            for extension in &extensions {
                let candidate = directory.join(format!("{tool}{extension}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

pub fn resolve_java(root: &Path, tool: &str, lookup: JavaLookup) -> Result<PathBuf> {
    let java_home = env::var_os("JAVA_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let from_home = |home: &Path| jdk_bin_tool(home, tool);
    let local_tmp = || first_glob_jdk(&root.join(".tmp/mobile-tools/jdk"));
    let local_mobile = || first_glob_jdk(&root.join(".local/tools/mobile/jdk"));
    let from_path = || which(tool);

    let selected = match lookup {
        JavaLookup::RequireJavaHome => match java_home {
            Some(home) => Some(from_home(&home)),
            None => bail!("JAVA_HOME is not set"),
        },
        JavaLookup::JavaHomeElseLocalTmp => match java_home {
            Some(home) => Some(from_home(&home)),
            None => local_tmp()?.map(|jdk| from_home(&jdk)),
        },
        JavaLookup::JavaHomeElseLocalMobile => match java_home {
            Some(home) => Some(from_home(&home)),
            None => local_mobile()?.map(|jdk| from_home(&jdk)),
        },
        JavaLookup::JavaHomeElsePath => match java_home {
            Some(home) => Some(from_home(&home)),
            None => from_path(),
        },
        JavaLookup::LocalTmpElsePath => match local_tmp()? {
            Some(jdk) => Some(from_home(&jdk)),
            None => from_path(),
        },
        JavaLookup::JavaHomeElsePathElseLocalTmp => match java_home {
            Some(home) => Some(from_home(&home)),
            None => match from_path() {
                Some(path) => Some(path),
                None => local_tmp()?.map(|jdk| from_home(&jdk)),
            },
        },
        JavaLookup::JavaHomeElseLocalTmpElsePath => match java_home {
            Some(home) => Some(from_home(&home)),
            None => match local_tmp()? {
                Some(jdk) => Some(from_home(&jdk)),
                None => from_path(),
            },
        },
    };
    selected.ok_or_else(|| {
        anyhow!("cannot locate {tool}: JAVA_HOME, bundled JDK and PATH are unavailable")
    })
}

pub fn run_checked(command: &mut Command, label: &str, timeout: Option<Duration>) -> Result<()> {
    let display = format!("{command:?}");
    let mut child = command
        .spawn()
        .with_context(|| format!("failed to start {label}: {display}"))?;
    let status = if let Some(timeout) = timeout {
        let started = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    if started.elapsed() >= timeout {
                        let _ = child.kill();
                        let _ = child.wait();
                        bail!("{label} timed out after {}s: {display}", timeout.as_secs());
                    }
                    thread::sleep(Duration::from_millis(20));
                }
                Err(error) => {
                    return Err(error).with_context(|| format!("wait for {label}: {display}"));
                }
            }
        }
    } else {
        child
            .wait()
            .with_context(|| format!("wait for {label}: {display}"))?
    };
    if !status.success() {
        bail!("{label} failed with {status}: {display}");
    }
    Ok(())
}

pub fn run_path(
    program: &Path,
    root: &Path,
    args: &[String],
    label: &str,
    timeout: Option<Duration>,
) -> Result<()> {
    let mut command = Command::new(normalize_path(program));
    command.current_dir(normalize_path(root));
    for argument in args {
        command.arg(argument);
    }
    run_checked(&mut command, label, timeout)
}

pub fn require_tool(tool: &str) -> Result<PathBuf> {
    which(tool)
        .map(|path| normalize_path(&path))
        .ok_or_else(|| anyhow!("{tool} is not available on PATH"))
}

pub fn run_javac(
    javac: &Path,
    root: &Path,
    work: &Path,
    utf8: bool,
    classpath: Option<&Path>,
    sources: &[PathBuf],
) -> Result<()> {
    let mut command = Command::new(normalize_path(javac));
    command.current_dir(normalize_path(root));
    if utf8 {
        command.args(["-encoding", "UTF-8"]);
    }
    if let Some(classpath) = classpath {
        command.arg("-cp").arg(normalize_path(classpath));
    }
    command.arg("-d").arg(normalize_path(work));
    for source in sources {
        command.arg(normalize_path(source));
    }
    run_checked(&mut command, "javac", None)
}

pub fn run_java(
    java: &Path,
    root: &Path,
    classpath: &[PathBuf],
    main_class: &str,
    jvm_args: &[&str],
    program_args: &[String],
    timeout: Option<Duration>,
) -> Result<()> {
    let classpath = classpath
        .iter()
        .map(|entry| path_string(entry))
        .collect::<Vec<_>>()
        .join(path_sep());
    let mut command = Command::new(normalize_path(java));
    command.current_dir(normalize_path(root));
    for argument in jvm_args {
        command.arg(argument);
    }
    command.arg("-cp").arg(classpath).arg(main_class);
    for argument in program_args {
        command.arg(argument);
    }
    run_checked(&mut command, &format!("java {main_class}"), timeout)
}

pub fn json_dependency(root: &Path, name: &str) -> Result<(String, String)> {
    let manifest_path = root.join("scripts/build-dependencies.json");
    let manifest = read_text(&manifest_path)?;
    let parsed: serde_json::Value = serde_json::from_str(&manifest)
        .with_context(|| format!("parse {}", manifest_path.display()))?;
    let entry = parsed
        .get(name)
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| anyhow!("missing dependency {name}"))?;
    let url = entry
        .get("url")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| anyhow!("dependency {name} has no url"))?
        .to_owned();
    let checksum = entry
        .get("sha256")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| anyhow!("dependency {name} has no sha256"))?
        .to_owned();
    Ok((url, checksum))
}

pub fn verify_json_dependency(root: &Path, jar: &Path) -> Result<()> {
    let (_, expected) = json_dependency(root, "android-test-json")?;
    let actual = sha256_file_hex(jar)?;
    if actual != expected {
        bail!("Dependency checksum mismatch: android-test-json");
    }
    Ok(())
}

pub fn prepare_json_dependency(root: &Path, jar: &Path, download_if_missing: bool) -> Result<()> {
    if !jar.is_file() {
        if !download_if_missing {
            bail!("Set BRIDGE_MOBILE_JSON_JAR to the existing pinned org.json test fixture.");
        }
        let (url, _) = json_dependency(root, "android-test-json")?;
        if let Some(parent) = jar.parent() {
            ensure_dir(parent)?;
        }
        let curl = require_tool("curl")?;
        let args = vec![
            "--fail".to_owned(),
            "--location".to_owned(),
            "--silent".to_owned(),
            "--show-error".to_owned(),
            "--output".to_owned(),
            path_string(jar),
            url,
        ];
        run_path(&curl, root, &args, "curl android-test-json", None)?;
    }
    verify_json_dependency(root, jar)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_and_hmac_match_standard_vectors() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hmac_sha256_hex(&[0x0b; 20], b"Hi There"),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }

    #[test]
    fn json_quote_escapes_control_and_non_ascii_like_python() {
        assert_eq!(json_quote("line\nbreak"), "\"line\\nbreak\"");
        assert_eq!(json_quote("control\u{7f}"), "\"control\\u007f\"");
        assert_eq!(json_quote("中文"), "\"\\u4e2d\\u6587\"");
        assert_eq!(json_quote("a\"b\\c"), "\"a\\\"b\\\\c\"");
    }

    #[test]
    fn extracts_sections_and_balanced_methods() {
        let source = "class T {\n void a(){if(x){y();}}\n void b(){}\n}";
        assert_eq!(
            section(source, " void a(", " void b(").unwrap(),
            " void a(){if(x){y();}}\n"
        );
        assert_eq!(
            method_with_braces(source, " void a(").unwrap(),
            " void a(){if(x){y();}}"
        );
    }

    #[test]
    fn normalizes_crlf_and_lone_cr() {
        assert_eq!(normalize_newlines("a\r\nb\rc\n"), "a\nb\nc\n");
    }
}
