//! Short-lived approvals for the original Windows account panel. The UI sees
//! a random ticket, not a path, native document, fingerprint or credential.
use super::{
    ApiArchive, ClientFamily, ClientProfiles, Target, claude, claude_cli, deepseek, summary,
    take_string,
};
use crate::{
    client_inventory,
    client_profiles::directory_identity,
    verified_path::{
        FileIdentity, directory_metadata, file_identity, is_reparse, read_verified_file,
    },
};
use anyhow::{Context, Result, bail, ensure};
use bridge_platform::{
    ClientInstallId, LocalDirectoryIdentity, client_install_snapshot,
    snapshot_processes_for_executable,
};
use bridge_storage::unique_json_object;
use bridge_storage::{
    AccountSwitchJournal as Journal, AccountSwitchPhase as Phase, AccountSwitchSnapshot,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    fs::File,
    io::Write,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;
use uuid::Uuid;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
    ReplaceFileW,
};
use zeroize::Zeroizing;

pub(in crate::desktop) mod codex;

const CHANGED: &str = "客户端接入已变化，请刷新列表后重新确认";
pub(super) const UNKNOWN: &str = "接入写入结果未确认，请重新读取当前接入";

pub(in crate::desktop) struct InstalledImages {
    pub(in crate::desktop) paths: Vec<PathBuf>,
    pub(in crate::desktop) selected: Option<PathBuf>,
}

pub(in crate::desktop) fn installed_images(
    profiles: &ClientProfiles,
    family: ClientFamily,
) -> Result<InstalledImages> {
    let installation = match family {
        ClientFamily::Claude => ClientInstallId::Claude,
        ClientFamily::Deepseek => ClientInstallId::Deepseek,
        ClientFamily::Codex => bail!(CHANGED),
    };
    let inventory = client_install_snapshot()?;
    ensure!(inventory.available, "无法核验客户端安装");
    let installed = inventory
        .clients
        .into_iter()
        .find(|client| client.id == installation && client.installed)
        .context("未检测到桌面应用")?;
    let settings = client_inventory::legacy_settings(profiles.legacy.as_deref())?;
    let selected = &settings["discovered"][family.name()]["executable"];
    let selected = if !selected.is_null() && selected != "" {
        let path = Path::new(selected.as_str().context(CHANGED)?);
        ensure!(path.is_absolute(), CHANGED);
        let canonical = path.canonicalize()?;
        ensure!(
            installed
                .executables
                .iter()
                .any(|exe| canonical == Path::new(exe)),
            "客户端安装位置已变化"
        );
        Some(canonical)
    } else {
        None
    };
    ensure!(!installed.executables.is_empty(), CHANGED);
    Ok(InstalledImages {
        paths: installed
            .executables
            .into_iter()
            .map(PathBuf::from)
            .collect(),
        selected,
    })
}

pub(super) fn stopped_images(
    profiles: &ClientProfiles,
    family: ClientFamily,
) -> Result<Vec<(PathBuf, FileIdentity)>> {
    let running = match family {
        ClientFamily::Claude => "请先正常退出 Claude Desktop",
        ClientFamily::Deepseek => "请先正常退出 Harness 桌面应用",
        ClientFamily::Codex => bail!(CHANGED),
    };
    let mut images = Vec::new();
    for path in installed_images(profiles, family)?.paths {
        let before = identity(&path)?.context(CHANGED)?;
        ensure!(
            snapshot_processes_for_executable(&path)?.is_empty(),
            running
        );
        ensure!(identity(&path)? == Some(before), CHANGED);
        images.push((path, before));
    }

    Ok(images)
}

pub(in crate::desktop) fn identity(path: &Path) -> Result<Option<FileIdentity>> {
    let Some(metadata) = directory_metadata(path)? else {
        return Ok(None);
    };
    ensure!(
        metadata.is_file() && !is_reparse(&metadata),
        "客户端文件类型无效"
    );
    let id = file_identity(path, &metadata)?;
    ensure!(id.links == 1, "拒绝多重链接的客户端文件");
    Ok(Some(id))
}

pub(in crate::desktop) fn pin_directory(expected: &LocalDirectoryIdentity) -> Result<File> {
    let home = Path::new(&expected.canonical_path);
    ensure!(directory_identity(home)? == *expected, CHANGED);
    let directory = File::options()
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(home)?;
    ensure!(
        !is_reparse(&directory.metadata()?) && directory_identity(home)? == *expected,
        CHANGED
    );

    Ok(directory)
}

pub(super) struct Document {
    pub(super) file: Option<FileIdentity>,
    pub(super) bytes: Zeroizing<Vec<u8>>,
}

impl Document {
    pub(super) fn read(path: &Path, limit: u64) -> Result<Self> {
        let file = identity(path)?;
        let bytes = if file.is_some() {
            Zeroizing::new(read_verified_file(path, None, limit, "客户端配置")?.context(CHANGED)?)
        } else {
            Zeroizing::new(Vec::new())
        };
        ensure!(file == identity(path)?, CHANGED);
        Ok(Self { file, bytes })
    }
    pub(super) fn text(&self) -> Result<&str> {
        if self.file.is_none() {
            return Ok("{}");
        }
        let text = std::str::from_utf8(&self.bytes)?
            .strip_prefix('\u{feff}')
            .unwrap_or(std::str::from_utf8(&self.bytes)?);
        unique_json_object(text).context("Claude 配置来源不明确")?;
        Ok(text)
    }
    pub(super) fn digest(&self) -> Option<[u8; 32]> {
        self.file.map(|_| Sha256::digest(&*self.bytes).into())
    }
}

pub(super) fn set_field(text: &str, key: &str, value: &str) -> Result<String> {
    let fields = unique_json_object(text)?;
    let mut output = text.to_owned();
    if let Some(raw) = fields.get(key) {
        let field = raw.get();
        let start = field.as_ptr() as usize - text.as_ptr() as usize;
        output.replace_range(start..start + field.len(), value);
    } else {
        let comma = if fields.is_empty() { "" } else { "," };
        output.insert_str(
            text.trim_end().len() - 1,
            &format!(r#"{comma}"{key}":{value}"#),
        );
    }
    Ok(output)
}

pub(super) struct Staged {
    file: NamedTempFile,
    identity: FileIdentity,
}

impl Staged {
    pub(super) fn new(directory: &Path, data: &[u8]) -> Result<Self> {
        let mut file = NamedTempFile::new_in(directory)?;
        file.write_all(data)?;
        file.as_file().sync_all()?;
        let identity = crate::verified_path::file_identity_from_handle(
            file.as_file(),
            &file.as_file().metadata()?,
        )?;
        let staged = Self { file, identity };
        staged.verify()?;
        Ok(staged)
    }
    pub(super) fn verify(&self) -> Result<()> {
        ensure!(
            self.identity.links == 1 && identity(self.file.path())? == Some(self.identity),
            CHANGED
        );
        Ok(())
    }
    pub(super) fn install(self, path: &Path, existing: bool) -> Result<()> {
        self.verify()?;
        let temporary = self.file;
        if !existing {
            temporary
                .persist_noclobber(path)
                .map_err(|error| error.error)?;
            return Ok(());
        }
        let temporary = temporary.into_temp_path();
        let wide = |path: &Path| {
            path.as_os_str()
                .encode_wide()
                .chain([0])
                .collect::<Vec<_>>()
        };
        let target = wide(path);
        let source = wide(&temporary);
        // SAFETY: both buffers are NUL terminated and live for this synchronous
        // call. No backup path or optional pointers. Preserve the native ACL.
        let result = unsafe {
            ReplaceFileW(
                target.as_ptr(),
                source.as_ptr(),
                std::ptr::null(),
                0,
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        if result == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(())
    }
}

fn advance(journal: &Journal, current: &AccountSwitchSnapshot, phase: Phase) -> Result<()> {
    journal.advance(
        current.request_id(),
        current.target_id(),
        current.source_fingerprint(),
        current.target_fingerprint(),
        current.phase(),
        phase,
    )
}

pub(super) fn observed_phase(current: &AccountSwitchSnapshot, observed: [u8; 32]) -> Result<Phase> {
    let phase = current.phase();
    let next = if observed == current.target_fingerprint() {
        match phase {
            Phase::Applying => Phase::Verifying,
            Phase::Verifying => Phase::Complete,
            _ => bail!(UNKNOWN),
        }
    } else if observed == current.source_fingerprint() {
        match phase {
            Phase::Reserved | Phase::Preflighted => Phase::Failed,
            Phase::Applying => Phase::Restoring,
            Phase::Restoring => Phase::Restored,
            _ => bail!(UNKNOWN),
        }
    } else {
        bail!(UNKNOWN)
    };
    Ok(next)
}

// Only record the observed state. Never issue another native switch.
pub(super) fn reconcile(
    journal: &Journal,
    current: &AccountSwitchSnapshot,
    observed: [u8; 32],
) -> Result<()> {
    let next = observed_phase(current, observed)?;
    advance(journal, current, next)?;
    if matches!(next, Phase::Verifying | Phase::Restoring) {
        let pending = journal.current(current.request_id())?.context(UNKNOWN)?;
        let terminal = if next == Phase::Verifying {
            Phase::Complete
        } else {
            Phase::Restored
        };
        advance(journal, &pending, terminal)?;
    }
    Ok(())
}

#[derive(Clone)]
pub(in crate::desktop) struct Reviews {
    tickets: Arc<Mutex<VecDeque<Ticket>>>,
    journal: Arc<Journal>,
    #[cfg(test)]
    codex_stopped: fn() -> std::io::Result<bool>,
    #[cfg(test)]
    other_codex_stopped: fn(&[u32]) -> std::io::Result<bool>,
}

struct Ticket {
    request: Uuid,
    recovery: Option<Uuid>,
    created: Instant,
    revision: String,
    scope: [u8; 32],
    source: Source,
}

enum Source {
    Codex(codex::Review),
    Harness(deepseek::Review),
    Claude(claude::Review, Option<Box<claude_cli::SyncTarget>>),
    Cli(claude_cli::Review),
}

pub(super) struct Inspection<T> {
    pub review: T,
    pub active: Vec<String>,
    pub configured: bool,
}

pub(super) struct Action {
    request: Uuid,
    kind: Change,
}

pub(super) enum Change {
    Import { name: String },
    Switch { id: String },
    Recover,
}

impl Action {
    pub(super) fn parse(family: ClientFamily, operation: &str, mut value: Value) -> Result<Self> {
        let request =
            Uuid::parse_str(&take_string(&mut value, "nativeRequestId")?).context(CHANGED)?;
        let kind = match operation {
            "recover" => Change::Recover,
            "switch" => Change::Switch {
                id: take_string(&mut value, "id")?,
            },
            "import-current" => {
                if family == ClientFamily::Deepseek {
                    ensure!(
                        take_string(&mut value, "kind")? == "api",
                        "仅支持保存当前 API 接入"
                    );
                }
                let name = if value.get("name").is_some() {
                    take_string(&mut value, "name")?
                } else if family == ClientFamily::Claude {
                    "Claude API".into()
                } else {
                    "DeepSeek API".into()
                };
                Change::Import { name }
            }
            _ => anyhow::bail!("无效的账号操作"),
        };
        ensure!(value == json!({}) && !request.is_nil(), "无效的账号操作");
        Ok(Self { request, kind })
    }
}

struct Status {
    request: Uuid,
    recovering: bool,
    can_sync: bool,
    active: Vec<String>,
    configured: bool,
}

pub(super) struct ClaudeSwitch {
    reviews: Reviews,
    target: Target,
    profiles: ClientProfiles,
    revision: String,
    request: Uuid,
    id: String,
    desktop: claude::Review,
    cli: Box<claude_cli::SyncTarget>,
}

impl ClaudeSwitch {
    fn verify_applied(&self) -> Result<()> {
        let receipt = self
            .reviews
            .journal
            .current(self.request)?
            .context(UNKNOWN)?;
        let (archive, id, digest) = self
            .reviews
            .claude_import_source(&self.profiles)?
            .context(CHANGED)?;
        archive.require_revision(&self.revision)?;
        ensure!(
            receipt.phase() == Phase::Complete
                && receipt.target_id() == self.id
                && id == self.id
                && digest == receipt.target_fingerprint(),
            CHANGED
        );
        Ok(())
    }

    pub(super) fn apply(self) -> Result<Value> {
        self.cli
            .require_idle(&self.profiles.directory)
            .context("请核对本机 Claude Code 接入并结束正在运行的任务")?;
        let archive = self
            .desktop
            .apply(
                &self.target,
                &self.profiles,
                &self.revision,
                self.request,
                Change::Switch {
                    id: self.id.clone(),
                },
            )
            .context("无法确认接入状态，请刷新后核对上次操作")?;
        // Desktop is committed. A CLI error must never repeat or undo that switch.
        let synced = self
            .cli
            .apply(&self.profiles.directory, &archive, &self.id, || {
                self.verify_applied()
            });
        let mut value = self.reviews.summary(&self.target, &self.profiles, archive);
        value["cliSync"] = if synced.is_ok() {
            json!({"status":"verified"})
        } else {
            json!({"status":"failed", "desktopStatus":"verified", "error":"请在本机 Claude Code 接入页核对当前状态"})
        };
        Ok(value)
    }
}

impl Reviews {
    pub(in crate::desktop) fn check_codex_selection(&self) -> Result<()> {
        ensure!(
            !self.journal.has_pending_codex_switch()?,
            "请先核对上次 Codex 切换"
        );
        Ok(())
    }

    pub(in crate::desktop) fn before_manual_binding(&self) -> Result<()> {
        ensure!(self.pending()?.is_none(), UNKNOWN);
        self.tickets
            .lock()
            .map_err(|_| anyhow::anyhow!(CHANGED))?
            .retain(|ticket| !matches!(ticket.source, Source::Harness(_)));
        Ok(())
    }

    pub(in crate::desktop) fn open(directory: &bridge_storage::Directory) -> Result<Self> {
        Ok(Self {
            tickets: Arc::default(),
            journal: Arc::new(Journal::open(directory)?),
            #[cfg(test)]
            codex_stopped: bridge_platform::codex_processes_stopped,
            #[cfg(test)]
            other_codex_stopped: bridge_platform::other_codex_processes_stopped,
        })
    }

    pub(in crate::desktop) fn pending(&self) -> Result<Option<AccountSwitchSnapshot>> {
        let unresolved = self.journal.unresolved()?;
        let [pending] = unresolved.as_slice() else {
            ensure!(unresolved.is_empty(), UNKNOWN);
            return Ok(None);
        };
        let receipt = self
            .journal
            .current(pending.request_id())?
            .context(UNKNOWN)?;
        ensure!(receipt.phase() == pending.phase(), CHANGED);
        Ok(Some(receipt))
    }

    fn issue(
        &self,
        scope: [u8; 32],
        revision: &str,
        recovery: Option<Uuid>,
        source: Source,
    ) -> Result<Uuid> {
        let request = Uuid::new_v4();
        let review = Ticket {
            request,
            recovery,
            created: Instant::now(),
            scope,
            revision: revision.to_owned(),
            source,
        };
        let mut reviews = self.tickets.lock().map_err(|_| anyhow::anyhow!(CHANGED))?;
        if reviews.len() >= 64 {
            reviews.pop_front();
        }
        reviews.push_back(review);
        Ok(request)
    }

    fn consume(&self, scope: [u8; 32], revision: &str, action: &Action) -> Result<(Source, Uuid)> {
        let review = {
            let mut reviews = self.tickets.lock().map_err(|_| anyhow::anyhow!(CHANGED))?;
            let index = reviews
                .iter()
                .position(|r| r.request == action.request)
                .context(CHANGED)?;
            reviews.remove(index).context(CHANGED)?
        };
        ensure!(
            review.created.elapsed() < Duration::from_secs(300)
                && review.revision == revision
                && review.scope == scope
                && review.recovery.is_some() == matches!(action.kind, Change::Recover)
                && review.recovery == self.pending()?.map(|receipt| receipt.request_id()),
            CHANGED
        );
        // A recovery ticket names one existing receipt on the host. The renderer
        // cannot supply a receipt ID or reuse a switch ticket to roll files back.
        let request = review.recovery.unwrap_or(action.request);
        Ok((review.source, request))
    }

    pub(super) fn review_cli(
        &self,
        home: &Path,
        scope: [u8; 32],
        archive: &ApiArchive,
        data: &mut Value,
    ) -> Result<()> {
        let pending = self.pending()?;
        let review = claude_cli::Review::inspect(home, scope, archive, pending.as_ref(), data)?;
        let ticket = self.issue(
            scope,
            archive.revision(),
            pending.as_ref().map(AccountSwitchSnapshot::request_id),
            Source::Cli(review),
        )?;
        data["nativeRequestId"] = json!(ticket);
        Ok(())
    }

    pub(super) fn take_cli(
        &self,
        scope: [u8; 32],
        revision: &str,
        action: Action,
    ) -> Result<(claude_cli::Review, Uuid, Change)> {
        let (source, request) = self.consume(scope, revision, &action)?;
        let Source::Cli(review) = source else {
            bail!(CHANGED)
        };
        Ok((review, request, action.kind))
    }

    // An import may copy only the unique saved API currently applied to
    // the default Desktop instance. It cannot issue a switch ticket.
    pub(in crate::desktop) fn claude_import_source(
        &self,
        profiles: &ClientProfiles,
    ) -> Result<Option<(ApiArchive, String, [u8; 32])>> {
        let target = Target {
            family: ClientFamily::Claude,
            entry: None,
        };
        let archive = ApiArchive::read(&profiles.directory, target.scope(profiles)?)?;
        ensure!(self.pending()?.is_none(), UNKNOWN);
        let check = claude::Review::inspect(&target, profiles, &archive, &self.journal, None)?;
        let [id] = check.active.as_slice() else {
            return Ok(None);
        };
        Ok(Some((archive, id.clone(), check.review.digest())))
    }

    fn inspect(
        &self,
        target: &Target,
        profiles: &ClientProfiles,
        archive: &ApiArchive,
    ) -> Result<Status> {
        let scope = target.scope(profiles)?;
        let pending = self.pending()?;
        let (source, active, configured) = match target.family {
            ClientFamily::Deepseek => {
                let check = deepseek::Review::inspect(target, profiles, archive, pending.as_ref())?;
                (
                    Source::Harness(check.review),
                    check.active,
                    check.configured,
                )
            }
            ClientFamily::Claude => {
                let check = claude::Review::inspect(
                    target,
                    profiles,
                    archive,
                    &self.journal,
                    pending.as_ref(),
                )?;
                let cli = if target.default_claude() && pending.is_none() {
                    claude_cli::SyncTarget::inspect(&profiles.directory)
                        .ok()
                        .map(Box::new)
                } else {
                    None
                };
                (
                    Source::Claude(check.review, cli),
                    check.active,
                    check.configured,
                )
            }
            ClientFamily::Codex => bail!(CHANGED),
        };
        ensure!(scope == target.scope(profiles)?, CHANGED);
        let can_sync = matches!(source, Source::Claude(_, Some(_)));
        let request = self.issue(
            scope,
            archive.revision(),
            pending.as_ref().map(AccountSwitchSnapshot::request_id),
            source,
        )?;
        Ok(Status {
            request,
            recovering: pending.is_some(),
            can_sync,
            active,
            configured,
        })
    }

    pub(super) fn summary(
        &self,
        target: &Target,
        profiles: &ClientProfiles,
        archive: ApiArchive,
    ) -> Value {
        let status = self.inspect(target, profiles, &archive);
        let mut value = summary(target.family, archive);
        let Status {
            request,
            recovering,
            can_sync,
            mut active,
            configured,
        } = match status {
            Ok(verified) => verified,
            Err(error) => {
                // Project only the small set of actionable, fixed labels.
                // System errors may refer to local paths or native data.
                let message = error.to_string();
                if matches!(
                    message.as_str(),
                    "请先正常退出 Harness 桌面应用"
                        | "请先正常退出 Claude Desktop"
                        | "Claude Desktop 配置来源不明确，请检查接入后刷新"
                        | "Harness API 由启动环境指定"
                        | "Harness 正在写入账号"
                        | "Harness 凭据格式无法识别"
                        | UNKNOWN
                ) {
                    value["message"] = json!(message);
                }
                return value;
            }
        };
        value["nativeRequestId"] = json!(request);
        if recovering {
            value["canRecover"] = json!(true);
            value["capabilities"]["models"] = json!(false);
            value["message"] = json!("上次切换尚未确认，请先核对接入。");
            return value;
        }
        value["canSwitch"] = json!(true);
        value["canSyncLocalCli"] = json!(can_sync);
        value["canImport"] = json!(configured);
        value["capabilities"]["importAccount"] = json!(target.family == ClientFamily::Claude);
        value["capabilities"]["switchRequiresStopped"] = json!(true);
        value["enrollmentHint"] = json!("保存当前 API 会将接入复制到本机档案。");
        value["switchConfirmation"] = json!(if target.family == ClientFamily::Claude {
            "请先正常退出 Claude Desktop。重新打开后将使用所选 API。确认应用？"
        } else {
            "请先正常退出 Harness。应用所选 API 后，重新打开 Harness 即可使用。确认应用？"
        });
        let rows = value["accounts"].as_array_mut().unwrap();
        for row in rows.iter_mut() {
            row["canSwitch"] = json!(!active.iter().any(|id| row["id"] == *id));
        }
        if configured && active.is_empty() {
            active.push("current-api".into());
            rows.push(json!({"id":"current-api","name":"当前 API","kind":"api","saved":false,"canSwitch":false,"canReadQuota":false}));
        }
        value["activeId"] = json!(active.first());
        value["activeIds"] = json!(active);
        value
    }

    pub(super) fn prepare_cli_sync(
        self,
        target: Target,
        profiles: ClientProfiles,
        revision: String,
        action: Action,
    ) -> Result<ClaudeSwitch> {
        ensure!(target.default_claude(), CHANGED);
        let (source, request) = self.consume(target.scope(&profiles)?, &revision, &action)?;
        let (Source::Claude(desktop, Some(cli)), Change::Switch { id }) = (source, action.kind)
        else {
            bail!(CHANGED)
        };
        desktop
            .check_sync_source(&target, &profiles, &revision, &id)
            .context(CHANGED)?;
        cli.verify(&profiles.directory).context(CHANGED)?;
        Ok(ClaudeSwitch {
            reviews: self,
            target,
            profiles,
            revision,
            request,
            id,
            desktop,
            cli,
        })
    }

    pub(super) fn apply(
        &self,
        target: &Target,
        profiles: &ClientProfiles,
        revision: &str,
        action: Action,
    ) -> Result<ApiArchive> {
        let (source, request) = self.consume(target.scope(profiles)?, revision, &action)?;
        match source {
            Source::Cli(_) | Source::Codex(_) => bail!(CHANGED),
            Source::Harness(saved) => saved.apply(target, profiles, revision, request, action.kind),
            Source::Claude(saved, _) => {
                saved.apply(target, profiles, revision, request, action.kind)
            }
        }
    }
}
