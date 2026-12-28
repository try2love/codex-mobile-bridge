//! Explicit, offline native Claude picker acceptance using synthetic chats only.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
#[cfg(unix)]
use std::io::Write;
use std::{
    collections::BTreeMap,
    env, fs,
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use uuid::Uuid;

const ARCHIVE_VALIDATOR_REVISION: u64 = 1;
// Host tools and fixtures often live under the user's home. Recreating the
// same paths inside the mount namespace would make that directory listable.
const GUEST_WORK: &str = "/run/bridge-archive/work";
const GUEST_BINARY: &str = "/run/bridge-archive/claude";
const GUEST_PROBE: &str = "/run/bridge-archive/probe";
const ARCHIVE_CHECKS: [&str; 8] = [
    "isolated",
    "visibleCurrent",
    "visibleAll",
    "hiddenCurrent",
    "hiddenAll",
    "restoredCurrent",
    "restoredAll",
    "bytesPreserved",
];

#[allow(dead_code)]
struct Screen {
    height: usize,
    width: usize,
    rows: Vec<Vec<char>>,
    y: usize,
    x: usize,
    saved: (usize, usize),
    pending: String,
}

#[allow(dead_code)]
impl Screen {
    fn new(height: usize, width: usize) -> Self {
        Self {
            height,
            width,
            rows: vec![vec![' '; width]; height],
            y: 0,
            x: 0,
            saved: (0, 0),
            pending: String::new(),
        }
    }

    fn parse_escape(s: &str) -> Option<usize> {
        let bytes = s.as_bytes();
        if bytes.first().copied() != Some(0x1b) {
            return None;
        }
        if bytes.len() < 2 {
            return None;
        }
        match bytes[1] {
            b'7' | b'8' => Some(2),
            b'[' => {
                let mut i = 2;
                while i < bytes.len() && (0x30..=0x3f).contains(&bytes[i]) {
                    i += 1;
                }
                while i < bytes.len() && (0x20..=0x2f).contains(&bytes[i]) {
                    i += 1;
                }
                if i < bytes.len() && (0x40..=0x7e).contains(&bytes[i]) {
                    Some(i + 1)
                } else {
                    None
                }
            }
            b']' => {
                let mut i = 2;
                while i < bytes.len() {
                    if bytes[i] == 0x07 {
                        return Some(i + 1);
                    }
                    if bytes[i] == 0x1b {
                        if i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                            return Some(i + 2);
                        }
                        return None;
                    }
                    i += 1;
                }
                None
            }
            _ => Some(2),
        }
    }

    fn feed(&mut self, text: &str) {
        self.pending.push_str(text);
        while let Some(first) = self.pending.chars().next() {
            if first == '\x1b' {
                let Some(len) = Self::parse_escape(&self.pending) else {
                    return;
                };
                let code = self.pending[..len].to_owned();
                self.pending.drain(..len);
                if code == "\x1b7" {
                    self.saved = (self.y, self.x);
                } else if code == "\x1b8" {
                    (self.y, self.x) = self.saved;
                } else if let Some(rest) = code.strip_prefix("\x1b[") {
                    let final_ch = rest.chars().last().unwrap_or('\0');
                    let params = &rest[..rest.len() - final_ch.len_utf8()];
                    if params.starts_with(['?', '>']) {
                        continue;
                    }
                    let args: Vec<usize> = if params
                        .split(';')
                        .all(|p| p.is_empty() || p.bytes().all(|b| b.is_ascii_digit()))
                    {
                        params
                            .split(';')
                            .map(|p| p.parse::<usize>().unwrap_or(0))
                            .collect()
                    } else {
                        vec![0]
                    };
                    let n = if args[0] == 0 { 1 } else { args[0] };
                    match final_ch {
                        'H' | 'f' => {
                            self.y = n.saturating_sub(1);
                            let col = args.get(1).copied().unwrap_or(0);
                            self.x = (if col == 0 { 1 } else { col }).saturating_sub(1);
                        }
                        'A' => self.y = self.y.saturating_sub(n),
                        'B' => self.y = self.y.saturating_add(n),
                        'C' => self.x = self.x.saturating_add(n),
                        'D' => self.x = self.x.saturating_sub(n),
                        'G' => self.x = n.saturating_sub(1),
                        'd' => self.y = n.saturating_sub(1),
                        'J' if matches!(args[0], 2 | 3) => {
                            self.rows = vec![vec![' '; self.width]; self.height];
                        }
                        'K' => {
                            let (start, end) = match args[0] {
                                2 => (0, self.width),
                                1 => (0, (self.x + 1).min(self.width)),
                                _ => (self.x, self.width),
                            };
                            for cell in &mut self.rows[self.y][start..end] {
                                *cell = ' ';
                            }
                        }
                        _ => {}
                    }
                    self.x = self.x.min(self.width.saturating_sub(1));
                    self.y = self.y.min(self.height.saturating_sub(1));
                }
                continue;
            }
            self.pending.drain(..first.len_utf8());
            match first {
                '\r' => self.x = 0,
                '\n' => self.y = (self.y + 1).min(self.height.saturating_sub(1)),
                '\x08' => self.x = self.x.saturating_sub(1),
                ch if ch >= ' ' => {
                    self.rows[self.y][self.x] = ch;
                    self.x = (self.x + 1).min(self.width.saturating_sub(1));
                }
                _ => {}
            }
        }
    }

    fn text(&self) -> String {
        self.rows
            .iter()
            .map(|row| row.iter().collect::<String>().trim_end().to_owned())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[cfg(any(unix, test))]
fn picker_ready(screen: &str, label: &str) -> bool {
    let ui = screen.to_ascii_lowercase();
    screen.contains("Resume session")
        && screen.contains(label)
        && (ui.contains("esc to cancel") || ui.contains("esc to close"))
        && !ui.contains("loading conversations")
        && !ui.contains("loading sessions")
}

fn find_in_path(binary_name: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(binary_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn sandbox_command_for(
    os: &str,
    work: &Path,
    binary: &Path,
    self_exe: &Path,
    bwrap: Option<PathBuf>,
) -> Result<Vec<String>> {
    if os == "macos" {
        let q = |p: &Path| serde_json::to_string(&p.to_string_lossy()).unwrap();
        let policy = format!(
            "(version 1)\n(deny default)\n(import \"system.sb\")\n(allow signal (target self))\n(allow file-map-executable)\n(allow file-ioctl (subpath \"/dev\"))\n(allow ipc-posix-shm (ipc-posix-name \"apple.shm.notification_center\"))\n(deny mach-lookup (global-name \"com.apple.securityd\") (global-name \"com.apple.securityd.xpc\"))\n(allow process-exec process-fork process-info* sysctl-read)\n(allow file-read-metadata)\n(allow file-read* (subpath \"/System\") (subpath \"/usr\") (subpath \"/bin\") (subpath \"/sbin\") (subpath \"/dev\"))\n(allow file-read* (literal {}) (literal {}) (subpath {}))\n(allow file-write* (subpath {}) (subpath \"/dev\"))\n",
            q(binary),
            q(self_exe),
            q(work),
            q(work)
        );
        let file = work.join("isolation.sb");
        fs::write(&file, policy)?;
        return Ok(vec![
            "/usr/bin/sandbox-exec".into(),
            "-f".into(),
            file.to_string_lossy().into_owned(),
        ]);
    }
    if os == "linux" {
        let bwrap = bwrap.context(
            "Linux acceptance requires an existing bubblewrap; no software will be installed.",
        )?;
        let mut command: Vec<String> = vec![
            bwrap.to_string_lossy().into_owned(),
            "--unshare-user".into(),
            "--unshare-pid".into(),
            "--unshare-net".into(),
            "--unshare-ipc".into(),
            "--unshare-uts".into(),
            "--new-session".into(),
            "--die-with-parent".into(),
            "--cap-drop".into(),
            "ALL".into(),
            "--proc".into(),
            "/proc".into(),
            "--dev".into(),
            "/dev".into(),
            "--tmpfs".into(),
            "/tmp".into(),
        ];
        for sys_path in [
            "/usr",
            "/bin",
            "/sbin",
            "/lib",
            "/lib64",
            "/etc/ld.so.cache",
            "/etc/localtime",
            "/etc/passwd",
            "/etc/group",
            "/etc/nsswitch.conf",
        ] {
            if Path::new(sys_path).exists() {
                command.extend(["--ro-bind".into(), sys_path.into(), sys_path.into()]);
            }
        }
        command.extend([
            "--ro-bind".into(),
            self_exe.to_string_lossy().into_owned(),
            GUEST_PROBE.into(),
            "--ro-bind".into(),
            binary.to_string_lossy().into_owned(),
            GUEST_BINARY.into(),
            "--bind".into(),
            work.to_string_lossy().into_owned(),
            GUEST_WORK.into(),
            "--chdir".into(),
            format!("{GUEST_WORK}/project"),
        ]);
        return Ok(command);
    }
    bail!("Native archive acceptance is not implemented for this platform.")
}

fn run_isolation_probe(outside: &Path, home: &Path, port: u16) -> Result<()> {
    let outside_blocked = match fs::File::open(outside) {
        Ok(_) => false,
        Err(err) => matches!(
            err.kind(),
            std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::NotFound
        ),
    };
    let home_blocked = match fs::read_dir(home) {
        Ok(_) => false,
        Err(err) => matches!(
            err.kind(),
            std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::NotFound
        ),
    };
    let network_blocked = std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        std::time::Duration::from_secs(2),
    )
    .is_err_and(|error| {
        matches!(
            error.kind(),
            std::io::ErrorKind::PermissionDenied
                | std::io::ErrorKind::ConnectionRefused
                | std::io::ErrorKind::NetworkUnreachable
                | std::io::ErrorKind::HostUnreachable
        )
    });
    println!(
        "{}",
        json!({
            "outside": outside_blocked,
            "home": home_blocked,
            "network": network_blocked,
        })
    );
    Ok(())
}

fn check_isolation_with(
    command: &[String],
    work: &Path,
    env_map: &BTreeMap<String, String>,
    mut invoke: impl FnMut(&[String], &Path, &BTreeMap<String, String>) -> Result<Output>,
) -> Result<()> {
    let parent = work.parent().context("missing work parent")?;
    let name = work
        .file_name()
        .context("missing work name")?
        .to_string_lossy();
    let sentinel = parent.join(format!("{name}-outside"));
    fs::write(&sentinel, "synthetic isolation sentinel")?;
    let outcome = (|| -> Result<()> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let home = env::home_dir().context("missing home directory for isolation check")?;
        let self_exe = if cfg!(target_os = "linux") {
            PathBuf::from(GUEST_PROBE)
        } else {
            env::current_exe()?
        };
        let mut full = command.to_vec();
        full.extend([
            self_exe.to_string_lossy().into_owned(),
            "--internal-isolation-probe".into(),
            sentinel.to_string_lossy().into_owned(),
            home.to_string_lossy().into_owned(),
            port.to_string(),
        ]);
        let output = invoke(&full, work, env_map)?;
        let parsed: Value = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
        let expected = json!({"outside": true, "home": true, "network": true});
        if !output.status.success() || parsed != expected {
            bail!(
                "Isolation preflight failed: exit {}, outside={:?}, home={:?}, network={:?}",
                output.status,
                parsed["outside"].as_bool(),
                parsed["home"].as_bool(),
                parsed["network"].as_bool()
            );
        }
        Ok(())
    })();
    let _ = fs::remove_file(&sentinel);
    outcome
}

fn seed_chat(profile: &Path, project: &Path, title: &str) -> Result<(String, PathBuf)> {
    let native = Uuid::new_v4().to_string();
    let user = Uuid::new_v4().to_string();
    let assistant = Uuid::new_v4().to_string();
    let sanitized: String = project
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let dir = profile.join("projects").join(sanitized);
    fs::create_dir_all(&dir)?;
    let rows = [
        json!({
            "cwd": project.to_string_lossy(),
            "sessionId": native,
            "isSidechain": false,
            "userType": "external",
            "timestamp": "2026-01-01T00:00:00.000Z",
            "type": "user",
            "uuid": user,
            "parentUuid": Value::Null,
            "message": {"role": "user", "content": title},
        }),
        json!({
            "cwd": project.to_string_lossy(),
            "sessionId": native,
            "isSidechain": false,
            "userType": "external",
            "timestamp": "2026-01-01T00:00:00.000Z",
            "type": "assistant",
            "uuid": assistant,
            "parentUuid": user,
            "message": {
                "id": "fixture",
                "type": "message",
                "role": "assistant",
                "content": [{"type": "text", "text": "Synthetic archive fixture."}],
                "model": "synthetic",
                "stop_reason": "end_turn",
                "usage": {"input_tokens": 1, "output_tokens": 1},
            }
        }),
    ];
    let path = dir.join(format!("{native}.jsonl"));
    let mut text = String::new();
    for row in rows {
        text.push_str(&row.to_string());
        text.push('\n');
    }
    fs::write(&path, text)?;
    Ok((native, path))
}

#[cfg(unix)]
fn binary_stamp(m: &fs::Metadata) -> Value {
    use std::os::unix::fs::MetadataExt;
    let nanos =
        |seconds: i64, fraction: i64| i128::from(seconds) * 1_000_000_000 + i128::from(fraction);
    json!([
        m.dev(),
        m.ino(),
        m.size(),
        nanos(m.mtime(), m.mtime_nsec()),
        nanos(m.ctime(), m.ctime_nsec())
    ])
}

fn binary_identity(binary: &Path) -> Result<Value> {
    let resolved = fs::canonicalize(binary)?;
    let mut file = fs::File::open(&resolved)?;
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "Invalid Claude executable");
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash)?;
    let digest = hex::encode(hash.finalize());
    #[cfg(unix)]
    let stamp = {
        let before = binary_stamp(&metadata);
        ensure!(
            binary_stamp(&fs::metadata(&resolved)?) == before,
            "Claude 原生程序在核验期间变化"
        );
        before
    };
    #[cfg(not(unix))]
    let stamp = json!([0, 0, metadata.len(), 0, 0]);
    let platform = match env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    Ok(json!({
        "platform": platform,
        "path": resolved.to_string_lossy(),
        "stamp": stamp,
        "sha256": digest,
    }))
}

#[cfg(unix)]
fn host_domain() -> Result<String> {
    if cfg!(target_os = "linux") {
        let machine = fs::read_to_string("/etc/machine-id")?.trim().to_owned();
        ensure!(
            machine.len() == 32 && machine.bytes().all(|b| b.is_ascii_hexdigit()),
            "Claude 归档主机身份不可验证"
        );
        return Ok(format!("linux:{machine}"));
    }
    if cfg!(target_os = "macos") {
        let out = Command::new("/usr/sbin/ioreg")
            .args(["-rd1", "-c", "IOPlatformExpertDevice"])
            .output()?;
        ensure!(out.status.success(), "Claude 归档主机身份不可验证");
        let text = String::from_utf8(out.stdout)?;
        let uuid = text
            .lines()
            .find_map(|line| {
                let (_, rhs) = line.split_once("\"IOPlatformUUID\"")?;
                let quoted = rhs.split('"').nth(1)?;
                Some(quoted.to_owned())
            })
            .context("Claude 归档主机身份不可验证")?;
        return Ok(format!(
            "darwin:{}",
            hex::encode(Sha256::digest(uuid.as_bytes()))
        ));
    }
    bail!("当前系统的 Claude 文件归档未验证")
}

#[cfg(unix)]
fn profile_identity(directory: &Path) -> Result<Value> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::symlink_metadata(directory)?;
    let uid = effective_uid()?;
    ensure!(
        !meta.file_type().is_symlink() && meta.uid() == uid,
        "Claude 归档文件归属不可验证"
    );
    let canon = fs::canonicalize(directory)?;
    Ok(json!({
        "configDir": canon.to_string_lossy(),
        "uid": uid,
        "device": meta.dev(),
        "inode": meta.ino(),
        "domain": host_domain()?,
    }))
}

#[cfg(unix)]
fn effective_uid() -> Result<u32> {
    let out = Command::new("/usr/bin/id").arg("-u").output()?;
    ensure!(out.status.success(), "无法核验当前用户身份");
    Ok(std::str::from_utf8(&out.stdout)?.trim().parse()?)
}

fn synthetic_archive_toggle(
    profile: &Path,
    project_transcript: &Path,
    native: &str,
    archived: bool,
) -> Result<()> {
    let bundle = profile.join("bridge-archives").join(native);
    fs::create_dir_all(&bundle)?;
    let stored = bundle.join(format!("{native}.jsonl"));
    if archived {
        ensure!(!stored.exists(), "archive destination already exists");
        fs::hard_link(project_transcript, &stored)?;
        fs::remove_file(project_transcript)?;
    } else {
        ensure!(
            !project_transcript.exists(),
            "restore destination already exists"
        );
        fs::hard_link(&stored, project_transcript)?;
        fs::remove_file(&stored)?;
    }
    Ok(())
}

struct Picker<'a> {
    command: &'a [String],
    work: &'a Path,
    env_map: &'a BTreeMap<String, String>,
    project: &'a Path,
    binary: &'a Path,
    phase: &'a str,
    target: &'a str,
    control: &'a str,
    other: &'a str,
    expected: bool,
}

fn validate_with(
    binary: &Path,
    work: &Path,
    sandbox_fn: impl FnOnce(&Path, &Path) -> Result<Vec<String>>,
    isolation_fn: impl FnOnce(&[String], &Path, &BTreeMap<String, String>) -> Result<()>,
    mut picker_fn: impl FnMut(Picker<'_>) -> Result<()>,
) -> Result<Value> {
    let identity = binary_identity(binary)?;
    let profile = work.join("config");
    let project = work.join("project");
    let other_project = work.join("other-project");
    let guest = if cfg!(target_os = "linux") {
        Path::new(GUEST_WORK)
    } else {
        work
    };
    let guest_project = guest.join("project");
    for dir in [
        &profile,
        &project,
        &other_project,
        &work.join("home"),
        &work.join("tmp"),
    ] {
        fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
    }
    let key = "sk-ant-api03-invalid-offline-fixture";
    let approved = &key[key.len() - 20..];
    let state = json!({
        "hasCompletedOnboarding": true,
        "theme": "light",
        "customApiKeyResponses": {"approved": [approved], "rejected": []},
        "projects": {
            guest_project.to_string_lossy().into_owned(): {
                "hasTrustDialogAccepted": true,
                "allowedTools": [],
                "hasCompletedProjectOnboarding": true,
                "mcpServers": {},
            }
        }
    });
    fs::write(profile.join(".claude.json"), state.to_string())?;
    fs::write(profile.join("settings.json"), "{}")?;

    let short = |tag: &str| format!("CMB_{tag}_{}", &Uuid::new_v4().simple().to_string()[..8]);
    let (target, control, other) = (short("TARGET"), short("CONTROL"), short("OTHER"));
    let (native, transcript_path) = seed_chat(&profile, &guest_project, &target)?;
    seed_chat(&profile, &guest_project, &control)?;
    seed_chat(&profile, &guest.join("other-project"), &other)?;
    let original = fs::read(&transcript_path)?;

    let env_map = BTreeMap::from([
        ("PATH".into(), "/usr/bin:/bin:/usr/sbin:/sbin".into()),
        (
            "HOME".into(),
            guest.join("home").to_string_lossy().into_owned(),
        ),
        (
            "TMPDIR".into(),
            guest.join("tmp").to_string_lossy().into_owned(),
        ),
        (
            "CLAUDE_CODE_TMPDIR".into(),
            guest.join("tmp").to_string_lossy().into_owned(),
        ),
        (
            "CLAUDE_CONFIG_DIR".into(),
            guest.join("config").to_string_lossy().into_owned(),
        ),
        ("TERM".into(), "xterm-256color".into()),
        ("LANG".into(), "en_US.UTF-8".into()),
        ("ANTHROPIC_API_KEY".into(), key.into()),
        ("DISABLE_UPDATES".into(), "1".into()),
        ("DISABLE_AUTOUPDATER".into(), "1".into()),
        (
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC".into(),
            "1".into(),
        ),
        ("CLAUDE_CODE_AUTO_CONNECT_IDE".into(), "false".into()),
        (
            "CLAUDE_CODE_DISABLE_OFFICIAL_MARKETPLACE_AUTOINSTALL".into(),
            "1".into(),
        ),
        ("IS_DEMO".into(), "1".into()),
    ]);

    let command = sandbox_fn(work, binary)?;
    isolation_fn(&command, work, &env_map)?;

    let mut checks = serde_json::Map::new();
    checks.insert("isolated".into(), json!(true));
    for (phase, visible) in [("visible", true), ("hidden", false), ("restored", true)] {
        if phase == "hidden" {
            synthetic_archive_toggle(&profile, &transcript_path, &native, true)?;
        } else if phase == "restored" {
            synthetic_archive_toggle(&profile, &transcript_path, &native, false)?;
        }
        picker_fn(Picker {
            command: &command,
            work,
            env_map: &env_map,
            project: &project,
            binary: if cfg!(target_os = "linux") {
                Path::new(GUEST_BINARY)
            } else {
                binary
            },
            phase,
            target: &target,
            control: &control,
            other: &other,
            expected: visible,
        })?;
        checks.insert(format!("{phase}Current"), json!(true));
        checks.insert(format!("{phase}All"), json!(true));
        println!("Verified native picker: {phase}");
    }

    let preserved = fs::read(&transcript_path)? == original;
    checks.insert("bytesPreserved".into(), json!(preserved));
    ensure!(
        preserved
            && binary_identity(binary)? == identity
            && ARCHIVE_CHECKS
                .iter()
                .all(|k| checks.get(*k) == Some(&Value::Bool(true))),
        "Native binary or synthetic transcript changed during acceptance"
    );

    let result = json!({
        "binary": identity,
        "checks": checks,
        "validatorRevision": ARCHIVE_VALIDATOR_REVISION,
    });
    fs::write(
        work.join("acceptance.json"),
        serde_json::to_string_pretty(&result)?,
    )?;
    Ok(result)
}

#[cfg(unix)]
fn record_capability_receipt(
    config_dir: &Path,
    binary: &Path,
    expected_profile: &Value,
    result: &Value,
) -> Result<PathBuf> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let current_profile = profile_identity(config_dir)?;
    ensure!(
        &current_profile == expected_profile,
        "Selected profile changed during native acceptance; no receipt installed"
    );
    ensure!(
        binary_identity(binary)? == result["binary"],
        "Claude 原生归档验收未完成或程序已变化"
    );
    let mut anc = config_dir.parent();
    while let Some(p) = anc {
        ensure!(
            !fs::symlink_metadata(p)?.file_type().is_symlink(),
            "Claude 归档能力记录路径不可验证"
        );
        anc = p.parent();
    }
    let cap_dir = config_dir.join("bridge-capabilities");
    if !cap_dir.try_exists()? {
        fs::create_dir(&cap_dir)?;
        fs::set_permissions(&cap_dir, fs::Permissions::from_mode(0o700))?;
    }
    let uid = effective_uid()?;
    let dir_meta = fs::symlink_metadata(&cap_dir)?;
    ensure!(
        !dir_meta.file_type().is_symlink()
            && dir_meta.uid() == uid
            && (dir_meta.mode() & 0o077) == 0,
        "Claude 归档能力记录必须为当前用户私有"
    );
    let receipt = cap_dir.join("file-archive.json");
    if receipt.try_exists()? || fs::symlink_metadata(&receipt).is_ok() {
        let m = fs::symlink_metadata(&receipt)?;
        ensure!(
            !m.file_type().is_symlink() && m.uid() == uid && (m.mode() & 0o077) == 0,
            "Claude 归档能力记录必须为当前用户私有"
        );
    }
    let payload = json!({
        "schema": 1,
        "validatorRevision": ARCHIVE_VALIDATOR_REVISION,
        "profile": current_profile,
        "binary": result["binary"],
        "checks": result["checks"],
    });
    let mut tmp = tempfile::NamedTempFile::new_in(&cap_dir)?;
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o600))?;
    tmp.write_all(serde_json::to_string(&payload)?.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist(&receipt)?;
    Ok(receipt)
}

#[cfg(unix)]
mod unix_pty {
    use super::*;
    use std::ffi::c_int;
    use std::os::fd::FromRawFd;
    use std::os::unix::process::CommandExt;
    use std::time::{Duration, Instant};

    #[repr(C)]
    struct Winsize {
        ws_row: u16,
        ws_col: u16,
        ws_xpixel: u16,
        ws_ypixel: u16,
    }

    #[repr(C)]
    struct PollFd {
        fd: c_int,
        events: i16,
        revents: i16,
    }

    const POLLIN: i16 = 0x0001;
    #[cfg(target_os = "macos")]
    const TIOCSWINSZ: std::ffi::c_ulong = 0x8008_7467;
    #[cfg(target_os = "linux")]
    const TIOCSWINSZ: std::ffi::c_ulong = 0x5414;

    unsafe extern "C" {
        fn openpty(
            amaster: *mut c_int,
            aslave: *mut c_int,
            name: *mut std::ffi::c_char,
            termp: *const std::ffi::c_void,
            winp: *const Winsize,
        ) -> c_int;
        fn poll(fds: *mut PollFd, nfds: std::ffi::c_ulong, timeout: c_int) -> c_int;
        fn read(fd: c_int, buf: *mut std::ffi::c_void, count: usize) -> isize;
        fn write(fd: c_int, buf: *const std::ffi::c_void, count: usize) -> isize;
        fn close(fd: c_int) -> c_int;
        fn setsid() -> c_int;
        fn ioctl(fd: c_int, request: std::ffi::c_ulong, ...) -> c_int;
        fn killpg(pgrp: c_int, sig: c_int) -> c_int;
    }

    pub(super) fn run(input: Picker<'_>) -> Result<()> {
        let Picker {
            command,
            work,
            env_map,
            project,
            binary,
            phase,
            target,
            control,
            other,
            expected,
        } = input;
        let win = Winsize {
            ws_row: 45,
            ws_col: 120,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let mut master: c_int = -1;
        let mut slave: c_int = -1;
        ensure!(
            unsafe {
                openpty(
                    &mut master,
                    &mut slave,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    &win,
                )
            } == 0,
            "openpty failed"
        );
        unsafe {
            let _ = ioctl(slave, TIOCSWINSZ, &win);
        }

        let mut full = command.to_vec();
        full.extend([
            binary.to_string_lossy().into_owned(),
            "--resume".into(),
            "--setting-sources".into(),
            "user".into(),
            "--strict-mcp-config".into(),
            "--mcp-config".into(),
            r#"{"mcpServers":{}}"#.into(),
        ]);

        let slave_in = unsafe { fs::File::from_raw_fd(slave) };
        let slave_out = slave_in.try_clone()?;
        let slave_err = slave_in.try_clone()?;

        let mut cmd = Command::new(&full[0]);
        cmd.args(&full[1..])
            .current_dir(project)
            .env_clear()
            .envs(env_map)
            .stdin(slave_in)
            .stdout(slave_out)
            .stderr(slave_err);
        unsafe {
            cmd.pre_exec(|| {
                let _ = setsid();
                Ok(())
            });
        }

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(err) => {
                unsafe {
                    let _ = close(master);
                }
                return Err(err.into());
            }
        };

        let mut raw: Vec<u8> = Vec::new();
        let mut pending_utf8: Vec<u8> = Vec::new();
        let mut screen = Screen::new(45, 120);

        let mut wait_for = |label: &str, timeout: Duration| -> Result<String> {
            let deadline = Instant::now() + timeout;
            let mut buf = [0u8; 65536];
            while Instant::now() < deadline {
                if child.try_wait()?.is_some() {
                    break;
                }
                let mut pfd = PollFd {
                    fd: master,
                    events: POLLIN,
                    revents: 0,
                };
                let rc = unsafe { poll(&mut pfd, 1, 200) };
                if rc <= 0 || (pfd.revents & POLLIN) == 0 {
                    continue;
                }
                let n = unsafe { read(master, buf.as_mut_ptr().cast(), buf.len()) };
                if n <= 0 {
                    break;
                }
                let chunk = &buf[..n as usize];
                raw.extend_from_slice(chunk);
                ensure!(
                    raw.len() <= 4 * 1024 * 1024,
                    "Native picker output limit exceeded"
                );
                pending_utf8.extend_from_slice(chunk);
                loop {
                    match std::str::from_utf8(&pending_utf8) {
                        Ok(valid) => {
                            screen.feed(valid);
                            pending_utf8.clear();
                            break;
                        }
                        Err(err) => {
                            let valid_up_to = err.valid_up_to();
                            if valid_up_to > 0 {
                                let valid =
                                    std::str::from_utf8(&pending_utf8[..valid_up_to]).unwrap();
                                screen.feed(valid);
                                pending_utf8.drain(..valid_up_to);
                            }
                            if let Some(error_len) = err.error_len() {
                                screen.feed("\u{FFFD}");
                                pending_utf8.drain(..error_len);
                            } else {
                                break;
                            }
                        }
                    }
                }
                let text = screen.text();
                if picker_ready(&text, label) {
                    return Ok(text);
                }
            }
            bail!("Native picker did not become ready: {phase}")
        };

        let outcome = (|| -> Result<()> {
            let current = wait_for(control, Duration::from_secs(45))?;
            if current.contains(target) != expected || current.contains(other) {
                bail!("Unexpected current-project picker contents: {phase}");
            }
            fs::write(work.join(format!("{phase}-current.txt")), &current)?;
            ensure!(
                current.to_ascii_lowercase().contains("ctrl+a"),
                "All-project picker shortcut was not shown"
            );
            let ctrl_a = [0x01u8];
            let _ = unsafe { write(master, ctrl_a.as_ptr().cast(), 1) };
            let all_projects = wait_for(other, Duration::from_secs(8))?;
            if all_projects.contains(target) != expected || !all_projects.contains(control) {
                bail!("Unexpected all-project picker contents: {phase}");
            }
            fs::write(work.join(format!("{phase}-all.txt")), &all_projects)?;
            Ok(())
        })();

        let _ = fs::write(work.join(format!("{phase}.terminal")), &raw);
        if child.try_wait().ok().flatten().is_none() {
            let esc = [0x1bu8];
            let _ = unsafe { write(master, esc.as_ptr().cast(), 1) };
            let wait_until = |child: &mut std::process::Child, dur: Duration| -> bool {
                let end = Instant::now() + dur;
                while Instant::now() < end {
                    if child.try_wait().ok().flatten().is_some() {
                        return true;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                child.try_wait().ok().flatten().is_some()
            };
            if !wait_until(&mut child, Duration::from_secs(2)) {
                let pgrp = child.id() as c_int;
                unsafe {
                    let _ = killpg(pgrp, 15);
                }
                if !wait_until(&mut child, Duration::from_secs(3)) {
                    unsafe {
                        let _ = killpg(pgrp, 9);
                    }
                    let _ = wait_until(&mut child, Duration::from_secs(3));
                }
            }
        }
        unsafe {
            let _ = close(master);
        }
        outcome
    }
}

#[cfg(unix)]
use unix_pty::run as run_pty_picker;

#[cfg(not(unix))]
fn run_pty_picker(input: Picker<'_>) -> Result<()> {
    let Picker {
        command,
        work,
        env_map,
        project,
        binary,
        phase,
        target,
        control,
        other,
        expected,
    } = input;
    let _ = (
        command, work, env_map, project, binary, phase, target, control, other, expected,
    );
    bail!("This platform has no native acceptance validator")
}

fn main() -> Result<()> {
    let raw_args: Vec<String> = env::args().skip(1).collect();
    if raw_args.first().map(String::as_str) == Some("--internal-isolation-probe") {
        ensure!(raw_args.len() == 4, "invalid internal isolation probe");
        return run_isolation_probe(
            Path::new(&raw_args[1]),
            Path::new(&raw_args[2]),
            raw_args[3].parse()?,
        );
    }

    let usage =
        "Usage: verify-claude-archive --binary PATH --work-dir DIR [--config-dir DIR] [--record]";
    let mut binary: Option<PathBuf> = None;
    let mut work_dir: Option<PathBuf> = None;
    let mut config_dir: Option<PathBuf> = None;
    let mut record = false;
    let mut it = raw_args.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{usage}");
                return Ok(());
            }
            "--binary" => binary = Some(PathBuf::from(it.next().context(usage)?)),
            "--work-dir" => work_dir = Some(PathBuf::from(it.next().context(usage)?)),
            "--config-dir" => config_dir = Some(PathBuf::from(it.next().context(usage)?)),
            "--record" => record = true,
            _ => bail!("{usage}"),
        }
    }
    if record && !config_dir.as_ref().is_some_and(|d| d.is_dir()) {
        bail!("--record requires an existing --config-dir");
    }
    ensure!(
        matches!(env::consts::OS, "macos" | "linux"),
        "This platform has no native acceptance validator"
    );

    let binary = fs::canonicalize(binary.context(usage)?)?;
    let work_parent = work_dir.context(usage)?;
    fs::create_dir_all(&work_parent)?;
    let work_temp = tempfile::Builder::new()
        .prefix("claude-archive-")
        .tempdir_in(fs::canonicalize(&work_parent)?)?;
    let work = work_temp.keep();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&work, fs::Permissions::from_mode(0o700))?;
    }
    let self_exe = fs::canonicalize(env::current_exe()?)?;

    #[cfg(unix)]
    let initial_profile = if record {
        Some(profile_identity(config_dir.as_ref().unwrap())?)
    } else {
        None
    };

    let result = validate_with(
        &binary,
        &work,
        |w, b| sandbox_command_for(env::consts::OS, w, b, &self_exe, find_in_path("bwrap")),
        |cmd, w, env_m| {
            check_isolation_with(cmd, w, env_m, |full, cwd, envs| {
                Ok(Command::new(&full[0])
                    .args(&full[1..])
                    .current_dir(cwd)
                    .env_clear()
                    .envs(envs)
                    .output()?)
            })
        },
        run_pty_picker,
    )?;

    #[cfg(unix)]
    if record {
        let receipt = record_capability_receipt(
            config_dir.as_ref().unwrap(),
            &binary,
            initial_profile.as_ref().unwrap(),
            &result,
        )?;
        println!("Receipt: {}", receipt.display());
    }
    let _ = result;
    println!("Evidence: {}", work.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::ExitStatus;

    fn ok_status() -> ExitStatus {
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            ExitStatus::from_raw(0)
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::ExitStatusExt;
            ExitStatus::from_raw(0)
        }
    }

    fn temp_work() -> Result<(tempfile::TempDir, PathBuf)> {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.tmp");
        fs::create_dir_all(&base)?;
        let temp = tempfile::Builder::new()
            .prefix("native-validator-")
            .tempdir_in(base)?;
        let work = temp.path().join("isolated");
        fs::create_dir(&work)?;
        Ok((temp, work))
    }

    #[test]
    fn picker_requires_the_current_label_a_complete_list_and_an_exit_hint() {
        for hint in ["Esc to cancel", "esc to close"] {
            let view = format!("Resume session\nCMB_CONTROL\nctrl+a to show all projects · {hint}");
            assert!(picker_ready(&view, "CMB_CONTROL"));
            assert!(!picker_ready(&view, "CMB_OTHER"));
            for loading in ["Loading sessions…", "Loading conversations"] {
                assert!(!picker_ready(&format!("{view}\n{loading}"), "CMB_CONTROL"));
            }
        }
        assert!(!picker_ready("Resume session\nCMB_CONTROL", "CMB_CONTROL"));
    }

    #[cfg(unix)]
    #[test]
    fn binary_stamp_includes_seconds_and_fractional_nanoseconds() -> Result<()> {
        let (_tmp, work) = temp_work()?;
        let path = work.join("binary");
        fs::write(&path, b"fixture")?;
        let expected = fs::metadata(&path)?
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        assert_eq!(binary_identity(&path)?["stamp"][3], json!(expected));
        Ok(())
    }

    #[test]
    fn screen_erases_hidden_titles_instead_of_matching_old_terminal_output() {
        let mut screen = Screen::new(45, 120);
        screen.feed("\x1b[2J\x1b[HResume session\r\nTARGET\r\nCONTROL");
        assert!(screen.text().contains("TARGET"));

        screen.feed("\x1b[2;1H\x1b[KOTHER\x1b[3;1H\x1b[KCONTROL");
        assert!(!screen.text().contains("TARGET"));
        assert!(screen.text().contains("OTHER"));
        assert!(screen.text().contains("CONTROL"));

        screen.feed("\x1b[");
        screen.feed("2J\x1b[H\x1b[31mFresh\x1b[0m");
        assert!(!screen.text().contains("CONTROL"));
        assert!(screen.text().contains("Fresh"));
    }

    #[test]
    fn isolation_preflight_rejects_readable_home_or_reachable_network() -> Result<()> {
        let (_tmp, work) = temp_work()?;
        for stdout in [
            "{}",
            r#"{"outside":true,"home":false,"network":true}"#,
            r#"{"outside":true,"home":true,"network":false}"#,
        ] {
            let err = check_isolation_with(
                &["fixture-sandbox".into()],
                &work,
                &BTreeMap::new(),
                |_, _, _| {
                    Ok(Output {
                        status: ok_status(),
                        stdout: stdout.as_bytes().to_vec(),
                        stderr: Vec::new(),
                    })
                },
            )
            .unwrap_err();
            assert!(err.to_string().contains("Isolation preflight failed"));
        }
        assert!(!work.parent().unwrap().join("isolated-outside").exists());
        Ok(())
    }

    #[test]
    fn failed_picker_never_produces_a_successful_acceptance_record() -> Result<()> {
        let (_tmp, work) = temp_work()?;
        let binary = work.parent().unwrap().join("binary");
        fs::write(&binary, b"fixture executable")?;
        let failing_picker = |_: Picker<'_>| -> Result<()> { bail!("No native picker") };

        let err = validate_with(
            &binary,
            &work,
            |_, _| Ok(vec!["fixture-sandbox".into()]),
            |_, _, _| Ok(()),
            failing_picker,
        )
        .unwrap_err();
        assert!(err.to_string().contains("No native picker"));
        assert!(!work.join("acceptance.json").exists());
        Ok(())
    }

    #[test]
    fn linux_missing_isolator_never_falls_back_to_unsandboxed_cli() -> Result<()> {
        let (_tmp, work) = temp_work()?;
        let err = sandbox_command_for(
            "linux",
            &work,
            Path::new("/synthetic/claude"),
            Path::new("/synthetic/validator"),
            None,
        )
        .unwrap_err();
        assert!(err.to_string().contains("existing bubblewrap"));
        Ok(())
    }

    #[test]
    fn complete_three_phase_archive_roundtrip_preserves_bytes_and_writes_evidence() -> Result<()> {
        let (_tmp, work) = temp_work()?;
        let binary = work.parent().unwrap().join("binary");
        fs::write(&binary, b"fixture executable")?;
        let mut phases = Vec::new();
        let simulated_picker = |input: Picker<'_>| -> Result<()> {
            let Picker {
                work: w,
                phase,
                target,
                control,
                other,
                expected: expected_visible,
                ..
            } = input;
            phases.push((phase.to_owned(), expected_visible));
            let projects_dir = w.join("config/projects");
            let mut found_target = false;
            let mut found_control = false;
            let mut found_other = false;
            for entry in fs::read_dir(&projects_dir)? {
                let sub = entry?.path();
                if !sub.is_dir() {
                    continue;
                }
                for file in fs::read_dir(sub)? {
                    let p = file?.path();
                    if p.extension().and_then(|s| s.to_str()) == Some("jsonl") {
                        let body = fs::read_to_string(&p)?;
                        if body.contains(target) {
                            found_target = true;
                        }
                        if body.contains(control) {
                            found_control = true;
                        }
                        if body.contains(other) {
                            found_other = true;
                        }
                    }
                }
            }
            assert_eq!(found_target, expected_visible, "phase={phase}");
            assert!(found_control, "control missing in phase={phase}");
            assert!(found_other, "other missing in phase={phase}");
            Ok(())
        };

        let result = validate_with(
            &binary,
            &work,
            |_, _| Ok(vec!["fixture-sandbox".into()]),
            |_, _, _| Ok(()),
            simulated_picker,
        )?;
        assert_eq!(
            phases,
            vec![
                ("visible".to_owned(), true),
                ("hidden".to_owned(), false),
                ("restored".to_owned(), true),
            ]
        );
        assert_eq!(result["validatorRevision"], ARCHIVE_VALIDATOR_REVISION);
        for key in ARCHIVE_CHECKS {
            assert_eq!(result["checks"][key], Value::Bool(true), "check={key}");
        }
        assert!(work.join("acceptance.json").is_file());
        Ok(())
    }
}
