use super::Endpoint;
use anyhow::{Context, Result, ensure};
use bridge_platform::{
    antigravity, open_readonly_file_nofollow, opened_file_path,
    verified_path::{directory_identity, read_verified_file},
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hub {
    pid: u32,
    csrf_token: Zeroizing<String>,
}

fn candidates(root: &Path) -> Result<BTreeMap<u32, Zeroizing<String>>> {
    let dir = root.join("daemon");
    let identity = directory_identity(&dir)?;
    let mut files = vec![];
    for (index, entry) in fs::read_dir(&dir)?.enumerate() {
        ensure!(index < 1024, "原生服务记录过多");
        let path = entry?.path();
        if !path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|name| name.starts_with("hub_") && name.ends_with(".json"))
        {
            continue;
        }
        let meta = path.symlink_metadata()?;
        if !meta.is_file() || meta.len() > 16384 || crate::workspace::is_link_or_reparse(&meta) {
            continue;
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.uid() != bridge_platform::secure_fs::effective_uid() {
                continue;
            }
        }
        files.push((meta.modified()?, path));
    }
    files.sort_unstable_by(|a, b| b.cmp(a));
    let mut hubs = BTreeMap::new();
    for (_, path) in files.into_iter().take(16) {
        let Some(bytes) = read_verified_file(&path, Some(&identity), 16384, "原生服务记录")?
        else {
            continue;
        };
        let Ok(hub) = serde_json::from_slice::<Hub>(&Zeroizing::new(bytes)) else {
            continue;
        };
        if hub.pid == 0
            || !(16..=256).contains(&hub.csrf_token.len())
            || !hub
                .csrf_token
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            continue;
        }
        if let Some(previous) = hubs.insert(hub.pid, hub.csrf_token) {
            ensure!(previous == hubs[&hub.pid], "原生服务记录冲突");
        }
    }
    ensure!(!hubs.is_empty(), "原生服务未就绪");
    Ok(hubs)
}

fn log_ports(path: &Path, ports: &mut BTreeSet<u16>) -> Result<()> {
    const HEAD: u64 = 64 * 1024;
    const TAIL: u64 = 256 * 1024;
    if !path.try_exists()? {
        return Ok(());
    }
    let parent = path.parent().context("日志目录无效")?;
    let identity = directory_identity(parent)?;
    ensure!(path.symlink_metadata()?.is_file());
    let mut file = open_readonly_file_nofollow(path)?;
    let opened = opened_file_path(&file)?;
    ensure!(
        opened.file_name() == path.file_name()
            && directory_identity(opened.parent().context("无效日志")?)? == identity
    );
    let size = file.metadata()?.len();
    let mut bytes = Vec::new();
    if size > HEAD + TAIL {
        (&mut file).take(HEAD + 4096).read_to_end(&mut bytes)?;
        bytes.push(b'\n');
        file.seek(SeekFrom::Start(size - TAIL))?;
    }
    file.take(HEAD + TAIL).read_to_end(&mut bytes)?;
    for line in String::from_utf8_lossy(&bytes).lines() {
        let Some((_, suffix)) = line.split_once("Language server listening on ") else {
            continue;
        };
        let Some((kind, rest)) = suffix.split_once(" port at ") else {
            continue;
        };
        let Some((number, transport)) = rest.split_once(" for ") else {
            continue;
        };
        let transport = transport.strip_prefix("local ").unwrap_or(transport);
        if !kind.is_empty()
            && kind.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            && transport
                .strip_prefix("HTTP")
                .is_some_and(|s| !s.starts_with(char::is_alphanumeric))
            && let Ok(port) = number.parse::<u16>()
            && port >= 1024
        {
            ports.insert(port);
        }
    }
    Ok(())
}

fn cli_logs(root: &Path) -> Result<Vec<PathBuf>> {
    let dir = root.join("log");
    let mut logs = Vec::new();
    if dir.try_exists()? {
        directory_identity(&dir)?;
        for (index, entry) in fs::read_dir(dir)?.enumerate() {
            ensure!(index < 4096, "原生日志过多");
            let path = entry?.path();
            if path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("cli-") && name.ends_with(".log"))
            {
                logs.push(path);
            }
        }
        logs.sort_unstable_by(|a, b| b.cmp(a));
        logs.truncate(3);
    }
    logs.push(root.join("cli.log"));
    Ok(logs)
}

pub(super) fn endpoint(gemini: &Path, folder: &str) -> Result<Endpoint> {
    let home = std::env::home_dir().context("用户目录不可用")?;
    ensure!(
        directory_identity(gemini.parent().context("用户目录不可用")?)?
            == directory_identity(&home)?,
        "仅支持当前用户资料"
    );
    let root = gemini.join(folder);
    let hubs = candidates(&root)?;
    let mut cli = BTreeSet::new();
    for path in cli_logs(&root)? {
        log_ports(&path, &mut cli)?;
    }
    let mut gui = BTreeSet::new();
    #[cfg(windows)]
    let config = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    #[cfg(target_os = "linux")]
    let config = Some(home.join(".config"));
    if let Some(config) = config {
        let app = if folder == "antigravity" {
            "Antigravity"
        } else {
            "Antigravity IDE"
        };
        log_ports(&config.join(app).join("logs/language_server.log"), &mut gui)?;
    }
    let mut found = None;
    for (pid, token) in hubs {
        if let Ok(server) = antigravity::inspect(pid, folder, &cli, &gui) {
            ensure!(found.is_none(), "原生服务不唯一");
            found = Some(Endpoint {
                port: server.port(),
                server,
                token,
            });
        }
    }
    found.context("未找到可核验的原生服务")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uses_native_http_log_head_and_tail_and_rejects_conflicting_hubs() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("cli.log");
        fs::write(
            &file,
            format!(
                "[ls] Language server listening on random port at 2001 for local HTTP\nLanguage server listening on random port at 2002 for HTTPS\n{}\nLanguage server listening on fixed port at 2003 for HTTP\n",
                "x".repeat(500000)
            ),
        )?;
        let mut ports = BTreeSet::new();
        log_ports(&file, &mut ports)?;
        assert_eq!(ports, BTreeSet::from([2001, 2003]));
        let daemon = dir.path().join("daemon");
        fs::create_dir(&daemon)?;
        fs::write(
            daemon.join("hub_a.json"),
            br#"{"pid":12,"csrfToken":"synthetic-hub-aaa","httpPort":2002}"#,
        )?;
        assert!(candidates(dir.path())?.contains_key(&12));
        fs::write(
            daemon.join("hub_b.json"),
            br#"{"pid":12,"csrfToken":"synthetic-hub-bbb"}"#,
        )?;
        assert!(candidates(dir.path()).is_err());
        Ok(())
    }
}
