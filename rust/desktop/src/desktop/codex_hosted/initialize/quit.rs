//! An unavailable task inventory requires a bound, one-use review. Never infer
//! an idle App from the absence of a Hosted endpoint or from rollout files.
use super::*;
use bridge_platform::{CodexDesktopQuitTarget, CodexQuitOutcome, verified_path};
use std::{
    sync::{Arc, Mutex},
    time::Instant as StdInstant,
};

const CHANGED: &str = "Codex 退出目标或配置已变化，请重新检查后再确认退出";
const MISSING: &str = "当前 App 尚未接入，无法读取其全部本机与远端任务。请在电脑端检查并保存工作，再确认正常退出和重新启动；无法核验的任务可能中断。";
#[cfg(test)]
mod tests;

#[derive(PartialEq, Eq)]
struct Snapshot {
    target: CodexDesktopQuitTarget,
    native: PathBuf,
    binding: [u8; 32],
    files: Vec<Option<[u8; 32]>>,
}

impl Snapshot {
    fn read(
        profiles: &ClientProfiles,
        app: &CodexDesktopApplication,
        binding: [u8; 32],
    ) -> Result<Self> {
        let home = PathBuf::from(profiles.account_home("desktop")?.canonical_path);
        let identity = verified_path::directory_identity(&home)?;
        // Old Hosted writers have a different ownership record. Do not close
        // just their GUI or guess that the bundled CLI owns their entire tree.
        for record in [
            "bridge-desktop-runtime/records/active.json",
            "bridge-desktop-runtime/active.json",
        ] {
            ensure!(
                verified_path::directory_metadata(&home.join(record))?.is_none(),
                "检测到原桌面运行记录，请先在电脑端正常退出 Codex，再重新初始化"
            );
        }
        let mut files = Vec::new();
        for name in ["config.toml", "auth.json"] {
            files.push(
                verified_path::read_verified_file(
                    &home.join(name),
                    Some(&identity),
                    8 * 1024 * 1024,
                    "Codex 配置",
                )?
                .map(|bytes| Sha256::digest(bytes).into()),
            );
        }
        ensure!(
            paths::codex_application(&profiles.directory, profiles.legacy.as_deref())?
                == app.application(),
            CHANGED
        );
        Ok(Self {
            target: app.quit_target(&home)?.context(CHANGED)?,
            native: app.native().into(),
            binding,
            files,
        })
    }
}

struct Review {
    token: Uuid,
    operation: Uuid,
    expires: StdInstant,
    snapshot: Snapshot,
}
#[derive(Default)]
pub(in crate::desktop) struct Confirmations(Option<Review>);

impl Confirmations {
    pub(in crate::desktop) fn cancel(&mut self, operation: Uuid, token: Uuid) -> Result<()> {
        if let Some(review) = self.0.as_ref() {
            ensure!(
                review.operation == operation && review.token == token,
                CHANGED
            );
            self.0 = None;
        }
        Ok(())
    }
    pub(in crate::desktop) fn project(&self, runtime: &mut Value) {
        if runtime["localDesktop"] != true || runtime["canManage"] != true {
            return;
        }
        if let Some(review) = self
            .0
            .as_ref()
            .filter(|review| StdInstant::now() < review.expires)
        {
            runtime["initializationConfirmation"] =
                json!({"token":review.token,"requestId":review.operation,"reason":MISSING});
            runtime["preparation"] = json!({"state":"waiting","taskStateUnavailable":true});
            runtime["statusText"] = json!(MISSING);
        }
    }
    fn prepare(&mut self, operation: Uuid, snapshot: Snapshot) -> Uuid {
        let token = Uuid::new_v4();
        self.0 = Some(Review {
            token,
            operation,
            expires: StdInstant::now() + Duration::from_secs(300),
            snapshot,
        });
        token
    }
    fn take(&mut self, token: Uuid, operation: Uuid) -> Result<Review> {
        let review = self
            .0
            .take()
            .context("Codex 退出确认已过期或已使用，请重新检查")?;
        ensure!(
            review.token == token
                && review.operation == operation
                && StdInstant::now() < review.expires,
            CHANGED
        );
        Ok(review)
    }
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Cancel {
    CancelDesktopRuntimeInitialization {
        #[serde(default = "desktop_entry")]
        entry: String,
        request_id: Uuid,
        quit_confirmation: Uuid,
    },
}

impl Console {
    pub(in crate::desktop) async fn codex_hosted_cancel_initialize(
        &self,
        value: Value,
    ) -> Result<Value> {
        let Cancel::CancelDesktopRuntimeInitialization {
            entry,
            request_id,
            quit_confirmation,
        } = serde_json::from_value(value).context("取消初始化请求无效")?;
        ensure!(
            entry == "desktop" && !request_id.is_nil() && !quit_confirmation.is_nil(),
            CHANGED
        );
        let _write = self.acquire_write_gate().await;
        self.codex_initialization
            .lock()
            .map_err(|_| anyhow::anyhow!(CHANGED))?
            .cancel(request_id, quit_confirmation)?;
        drop(_write);
        self.account_list_snapshot(json!({"action":"list","entry":"desktop"}))
            .await
    }
}

pub(super) fn prepare_or_quit(
    initialization: &Initialization<'_>,
    confirmation: Option<Uuid>,
    reviews: &Arc<Mutex<Confirmations>>,
    known_idle: impl Fn() -> Result<()>,
) -> Result<Option<Value>> {
    prepare_or_quit_with(
        initialization,
        confirmation,
        reviews,
        known_idle,
        Duration::from_secs(25),
        |process, before| bridge_platform::request_codex_normal_quit_checked(process, before),
    )
}

fn prepare_or_quit_with(
    initialization: &Initialization<'_>,
    confirmation: Option<Uuid>,
    reviews: &Arc<Mutex<Confirmations>>,
    known_idle: impl Fn() -> Result<()>,
    observation_timeout: Duration,
    dispatch: impl FnOnce(
        &bridge_platform::ProcessSnapshot,
        &mut dyn FnMut() -> Result<(), String>,
    ) -> CodexQuitOutcome,
) -> Result<Option<Value>> {
    let Initialization {
        profiles,
        receipts,
        operation,
        application,
        consumer,
        component_digest,
        ..
    } = initialization;
    // Consume before any re-observation. Restoring changed files or ending a
    // busy task cannot make an already-rejected confirmation reusable.
    let review = {
        let mut reviews = reviews.lock().map_err(|_| anyhow::anyhow!(CHANGED))?;
        match confirmation {
            Some(token) => Some(reviews.take(token, *operation)?),
            None => {
                reviews.0 = None;
                None
            }
        }
    };
    let home = PathBuf::from(profiles.account_home("desktop")?.canonical_path);
    if application.stopped()? {
        let mut reviews = reviews.lock().map_err(|_| anyhow::anyhow!(CHANGED))?;
        reviews.0 = None;
        ensure!(confirmation.is_none(), CHANGED);
        return Ok(None);
    }
    if tokio::runtime::Handle::current().block_on(same_writer(&home, application, None))? {
        reviews.lock().map_err(|_| anyhow::anyhow!(CHANGED))?.0 = None;
        ensure!(confirmation.is_none(), CHANGED);
        return Ok(None);
    }
    let lifecycle = CodexDesktopLifecycle::acquire(&home)?;
    ensure!(
        !receipts.has_pending_codex_desktop_quit()?,
        "请先核对未完成的 Codex 操作"
    );
    known_idle()?;
    let binding: [u8; 32] = Sha256::digest(serde_json::to_vec(&(
        profiles.account_home("desktop")?,
        consumer,
        component_digest,
    ))?)
    .into();
    let snapshot = Snapshot::read(profiles, application, binding)?;
    let Some(review) = review else {
        let token = reviews
            .lock()
            .map_err(|_| anyhow::anyhow!(CHANGED))?
            .prepare(*operation, snapshot);
        return Ok(Some(
            json!({"token":token,"requestId":operation,"reason":MISSING}),
        ));
    };
    ensure!(review.snapshot == snapshot, CHANGED);
    let mut receipt = None;
    let outcome = dispatch(snapshot.target.main_process(), &mut || {
        let mut check = || {
            ensure!(StdInstant::now() < review.expires, CHANGED);
            known_idle()?;
            ensure!(
                !receipts.has_pending_codex_desktop_quit()?,
                "请先核对未完成的 Codex 操作"
            );
            ensure!(
                Snapshot::read(profiles, application, binding)? == snapshot,
                CHANGED
            );
            ensure!(StdInstant::now() < review.expires, CHANGED);
            receipt = Some(lifecycle.submit_quit(&snapshot.target)?);
            Ok::<_, anyhow::Error>(())
        };
        check().map_err(|error| error.to_string())
    });
    if let CodexQuitOutcome::NotSubmitted { reason } = outcome {
        if let Some(receipt) = receipt {
            lifecycle.withdraw_unsubmitted_quit(&receipt)?;
        }
        anyhow::bail!("Codex 尚未提交正常退出：{reason}");
    }
    ensure!(
        receipt.is_some(),
        bridge_platform::CODEX_DESKTOP_QUIT_PENDING
    );
    let deadline = StdInstant::now() + observation_timeout;
    loop {
        if snapshot.target.exited()? && application.completely_stopped()? {
            lifecycle.check()?;
            return Ok(None);
        }
        ensure!(
            StdInstant::now() < deadline,
            bridge_platform::CODEX_DESKTOP_QUIT_PENDING
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}
