use super::{CliVersion, matches_folder};
use crate::{
    open_readonly_file_nofollow, process_generation::process_start_token, secure_fs::effective_uid,
    verified_path::read_verified_file,
};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha512};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, Metadata},
    io::{self, Read},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Mutex,
    time::UNIX_EPOCH,
};

#[derive(Clone, PartialEq, Eq)]
struct FileIdentity {
    device: u64,
    inode: u64,
    size: u64,
    changed: (i64, i64),
}

impl From<Metadata> for FileIdentity {
    fn from(metadata: Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            size: metadata.len(),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Owner {
    pid: u32,
    start: String,
    path: PathBuf,
    image: FileIdentity,
}

fn verify_cli(path: &Path, mut file: File, image: &FileIdentity) -> Result<()> {
    static VERIFIED: Mutex<Option<(FileIdentity, String)>> = Mutex::new(None);
    let raw = read_verified_file(
        &path.with_file_name("agy.version.json"),
        None,
        1024 * 1024,
        "CLI 版本",
    )?
    .context("缺少 CLI 版本")?;
    let version: CliVersion = serde_json::from_slice(&raw)?;
    let modified = file.metadata()?.modified()?.duration_since(UNIX_EPOCH)?;
    let digest = version
        .expected_digest(image.size, image.inode, modified)
        .context("CLI 版本无效")?;
    if VERIFIED
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|(info, hash)| info == image && *hash == digest)
    {
        return Ok(());
    }
    let mut hasher = Sha512::new();
    ensure!(io::copy(&mut file, &mut hasher)? == image.size);
    ensure!(
        format!("{:x}", hasher.finalize()) == digest
            && FileIdentity::from(file.metadata()?) == *image
    );
    *VERIFIED.lock().unwrap() = Some((image.clone(), digest));
    Ok(())
}

fn verify_gui(path: &Path) -> Result<()> {
    let resources = path
        .ancestors()
        .find(|item| item.file_name().is_some_and(|n| n == "resources"))
        .context("缺少应用资源")?;
    let bytes = read_verified_file(
        &resources.join("app/product.json"),
        None,
        1024 * 1024,
        "应用信息",
    )?
    .context("缺少应用信息")?;
    let product: serde_json::Value = serde_json::from_slice(&bytes)?;
    ensure!(matches!(
        product["applicationName"].as_str(),
        Some("antigravity" | "antigravity-ide")
    ));
    Ok(())
}

pub(super) fn owner(pid: u32, folder: &str) -> Result<(Owner, bool)> {
    let root = PathBuf::from(format!("/proc/{pid}"));
    let start = process_start_token(pid)?;
    let status = fs::read_to_string(root.join("status"))?;
    let line = status
        .lines()
        .find_map(|s| s.strip_prefix("Uid:"))
        .context("缺少进程用户")?;
    let users = line
        .split_ascii_whitespace()
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()?;
    ensure!(users == [effective_uid(); 4], "原生进程用户不匹配");
    let exe = root.join("exe");
    let path = fs::read_link(&exe)?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .context("应用路径无效")?;
    let cli = name == "agy";
    ensure!(cli || name.starts_with("language_server"));
    let file = open_readonly_file_nofollow(&path)?;
    let image = FileIdentity::from(file.metadata()?);
    ensure!(image == FileIdentity::from(exe.metadata()?));
    if cli {
        verify_cli(&path, file, &image)?;
    } else {
        verify_gui(&path)?;
    }
    let mut command = String::new();
    File::open(root.join("cmdline"))?
        .take(65537)
        .read_to_string(&mut command)?;
    ensure!(command.len() <= 65536 && command.ends_with('\0'));
    let args = command
        .split_terminator('\0')
        .map(String::from)
        .collect::<Vec<_>>();
    ensure!(matches_folder(&args, folder) && process_start_token(pid)? == start);
    Ok((
        Owner {
            pid,
            start,
            path,
            image,
        },
        cli,
    ))
}

pub(super) fn owned_ports(pid: u32, candidates: &BTreeSet<u16>) -> Result<Vec<u16>> {
    let mut listeners = BTreeMap::new();
    for family in ["tcp", "tcp6"] {
        let mut table = String::new();
        File::open(format!("/proc/net/{family}"))?
            .take(8 * 1024 * 1024 + 1)
            .read_to_string(&mut table)?;
        ensure!(
            table.len() <= 8 * 1024 * 1024
                && table
                    .lines()
                    .next()
                    .is_some_and(|header| header.contains("local_address"))
        );
        for line in table.lines().skip(1) {
            let fields = line.split_ascii_whitespace().take(10).collect::<Vec<_>>();
            ensure!(fields.len() == 10);
            if fields[3] != "0A" {
                continue;
            }
            let (address, number) = fields[1].split_once(':').context("监听记录无效")?;
            let port = u16::from_str_radix(number, 16)?;
            if candidates.contains(&port) {
                let inode = (address == "0100007F").then(|| format!("socket:[{}]", fields[9]));
                listeners
                    .entry(port)
                    .and_modify(|e| *e = None)
                    .or_insert(inode);
            }
        }
    }
    let sockets = fs::read_dir(format!("/proc/{pid}/fd"))?
        .filter_map(|entry| fs::read_link(entry.ok()?.path()).ok())
        .collect::<BTreeSet<_>>();
    Ok(listeners
        .into_iter()
        .filter_map(|(port, inode)| sockets.contains(Path::new(&inode?)).then_some(port))
        .collect())
}
