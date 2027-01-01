//! The NSIS installer runs this tool from its private extraction directory.
//! Never take an install, backup or executable path from the command line.
mod legacy;

use anyhow::{Context, Result, bail, ensure};
use bridge_platform::{
    snapshot_processes_for_executable,
    verified_path::{directory_identity, directory_metadata, read_verified_file},
    windows_install::{
        Build, EXECUTABLE, Exchange, FILES, Receipt, Registration, SavedBuild, UNINSTALLER,
    },
};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const CHANGED: &str = "Windows 安装状态已变化，无法继续交换";

fn slot_path(install: &Path, slot: Uuid) -> PathBuf {
    install.with_file_name(format!(".cmb-install-{slot}"))
}

fn check_tree(build: &Build, root: &Path) -> Result<()> {
    if legacy::original(build) {
        ensure!(legacy::inspect(root, &build.version)? == *build, CHANGED);
        return Ok(());
    }
    build.check(root)
}

fn require_stopped(build: &Build, root: &Path) -> Result<()> {
    let exe = root.join(EXECUTABLE).canonicalize()?;
    ensure!(
        snapshot_processes_for_executable(&exe)?.is_empty(),
        "请先退出桌面应用"
    );
    if legacy::original(build) {
        let gateway = root.join(legacy::GATEWAY).canonicalize()?;
        ensure!(
            snapshot_processes_for_executable(&gateway)?.is_empty(),
            "请先停止旧版网关"
        );
    }
    Ok(())
}

fn stage(install: &Path, source: &Path, build: Build) -> Result<SavedBuild> {
    let parent = install.parent().context(CHANGED)?;
    let identity = directory_identity(parent)?;
    let temp = tempfile::Builder::new()
        .prefix(".cmb-stage-")
        .tempdir_in(parent)?;
    for name in FILES.into_iter().chain([UNINSTALLER]) {
        let bytes = read_verified_file(&source.join(name), None, 256 * 1024 * 1024, "安装文件")?
            .context(CHANGED)?;
        let path = temp.path().join(name);
        fs::create_dir_all(path.parent().context(CHANGED)?)?;
        let mut file = fs::File::create_new(path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }
    build.check(temp.path())?;
    let slot = Uuid::new_v4();
    let saved = slot_path(install, slot);
    ensure!(
        directory_identity(parent)? == identity && directory_metadata(&saved)?.is_none(),
        CHANGED
    );
    fs::rename(temp.path(), saved)?;
    Ok(SavedBuild { slot, build })
}

fn register(registration: &mut Registration, version: &str, payload: &str) -> Result<()> {
    ensure!(
        registration.receipt.is_none() && registration.version == version,
        CHANGED
    );
    let current = Build::inspect(&registration.directory, version)?;
    ensure!(current.payload == payload, CHANGED);
    registration.publish(Receipt {
        directory: registration.directory.clone(),
        current,
        backups: Vec::new(),
        pending: None,
    })
}

fn automatic_receipt(registration: &mut Registration) -> Result<Receipt> {
    if let Ok(receipt) = registration.check_current() {
        return Ok(receipt.clone());
    }
    ensure!(
        matches!(registration.version.as_str(), "2.2.2" | "2.2.3" | "2.2.5"),
        CHANGED
    );
    let baseline: Build = serde_json::from_str(include_str!("baseline-2.2.5.json"))?;
    if baseline.check(&registration.directory).is_ok() {
        require_stopped(&baseline, &registration.directory)?;
        return registration.adopt_verified(&baseline);
    }
    ensure!(registration.receipt.is_none(), CHANGED);
    Ok(Receipt {
        directory: registration.directory.clone(),
        current: legacy::baseline(registration)?,
        backups: Vec::new(),
        pending: None,
    })
}
fn prepare(
    registration: &mut Registration,
    mut receipt: Receipt,
    source: Option<(&Path, &str)>,
    payload: &str,
) -> Result<()> {
    let root = &receipt.directory;
    require_stopped(&receipt.current, root)?;
    let incoming = if let Some((source, version)) = source {
        let build = Build::inspect(source, version)?;
        ensure!(
            build.payload == payload && build.payload != receipt.current.payload,
            CHANGED
        );
        stage(root, source, build)?
    } else {
        // An old installer cannot roll back a different installed release.
        ensure!(receipt.current.payload == payload, CHANGED);
        let saved = receipt.backups.pop().context("没有可用的回滚备份")?;
        check_tree(&saved.build, &slot_path(root, saved.slot))?;
        saved
    };
    let outgoing = Uuid::new_v4();
    ensure!(
        incoming.slot != outgoing && directory_metadata(&slot_path(root, outgoing))?.is_none(),
        CHANGED
    );
    receipt.pending = Some(Exchange { incoming, outgoing });
    registration.publish(receipt)
}

fn exchange(registration: &mut Registration, payload: &str) -> Result<()> {
    let mut receipt = registration.receipt.clone().context(CHANGED)?;
    let pending = receipt.pending.take().context("没有中断的安装事务")?;
    let root = &receipt.directory;
    let incoming = slot_path(root, pending.incoming.slot);
    let outgoing = slot_path(root, pending.outgoing);
    let next = pending.incoming.build;
    ensure!(
        next.payload == payload || receipt.current.payload == payload,
        CHANGED
    );
    ensure!(
        pending.incoming.slot != pending.outgoing && next.payload != receipt.current.payload,
        CHANGED
    );
    let exists = |path: &Path| -> Result<bool> { Ok(directory_metadata(path)?.is_some()) };
    // The durable intent precedes both renames. Only three layouts can
    // result, including a crash before the registry version is published.
    let layout = (exists(root)?, exists(&incoming)?, exists(&outgoing)?);
    match layout {
        (true, true, false) => {
            ensure!(registration.version == receipt.current.version, CHANGED);
            check_tree(&next, &incoming)?;
            check_tree(&receipt.current, root)?;
            require_stopped(&receipt.current, root)?;
            registration.recheck()?;
            fs::rename(root, &outgoing)?;
        }
        (false, true, true) => ensure!(registration.version == receipt.current.version, CHANGED),
        (true, false, true) => ensure!(
            registration.version == receipt.current.version || registration.version == next.version,
            CHANGED
        ),
        _ => bail!(CHANGED),
    }
    check_tree(&receipt.current, &outgoing)?;
    require_stopped(&receipt.current, &outgoing)?;
    if layout.1 {
        check_tree(&next, &incoming)?;
        require_stopped(&next, &incoming)?;
        registration.recheck()?;
        ensure!(!exists(root)?, CHANGED);
        fs::rename(&incoming, root)?;
    }
    check_tree(&next, root)?;
    ensure!(!exists(&incoming)?, CHANGED);
    registration.set_display_version(&next.version)?;
    if legacy::original(&next) {
        return registration.finish_legacy_rollback(&next);
    }
    receipt.backups.push(SavedBuild {
        slot: pending.outgoing,
        build: receipt.current,
    });
    receipt.current = next;
    registration.publish(receipt)
}

pub(super) fn run() -> Result<()> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    let [action, guid, version, payload] = args.as_slice() else {
        bail!("无效的安装请求")
    };
    ensure!(
        payload.len() == 64 && payload.bytes().all(|v| v.is_ascii_hexdigit()),
        CHANGED
    );
    ensure!(
        !version.is_empty()
            && version.len() <= 128
            && version
                .bytes()
                .all(|v| v.is_ascii_alphanumeric() || b".-+".contains(&v)),
        CHANGED
    );
    let mut registration = Registration::open(Uuid::parse_str(guid)?)?;
    // NSIS holds the product mutex for this process's entire lifetime.
    match action.as_str() {
        "register" => return register(&mut registration, version, payload),
        "upgrade" | "migrate" | "auto-upgrade" => {
            if action == "auto-upgrade"
                && registration
                    .receipt
                    .as_ref()
                    .is_some_and(|receipt| receipt.pending.is_some())
            {
                return exchange(&mut registration, payload);
            }
            let receipt = if action == "migrate" {
                Receipt {
                    directory: registration.directory.clone(),
                    current: legacy::baseline(&registration)?,
                    backups: Vec::new(),
                    pending: None,
                }
            } else if action == "auto-upgrade" {
                automatic_receipt(&mut registration)?
            } else {
                registration.check_current()?.clone()
            };
            if action == "auto-upgrade" && receipt.current.payload == *payload {
                ensure!(receipt.current.version == *version, CHANGED);
                return Ok(());
            }
            let exe = env::current_exe()?;
            let source = exe.parent().context(CHANGED)?.join("payload");
            prepare(
                &mut registration,
                receipt,
                Some((&source, version)),
                payload,
            )?;
        }
        "rollback" => {
            let receipt = registration.check_current()?.clone();
            prepare(&mut registration, receipt, None, payload)?;
        }
        "recover" => {}
        _ => bail!("无效的安装操作"),
    }
    exchange(&mut registration, payload)
}
