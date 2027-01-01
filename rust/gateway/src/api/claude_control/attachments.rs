//! The CLI can edit --add-dir contents. Only copies selected for dispatch
//! belong there. In particular it must never see the upload ledger or drafts.
use super::{
    ClaudeCliRuntime, Gateway, HeaderMap, Message, Response, Status, StatusCode, View, allowed,
    error, view,
};
use crate::uploads::{UploadStore, stored_suffix};
use anyhow::{Context, Result, ensure};
use bridge_platform::{LocalDirectoryIdentity, verified_path::directory_identity};
use bridge_providers::{
    ClaudeImage,
    claude_control::validate_message,
    workspace::{append_mentions, resolve_references},
};
use serde_json::json;
use std::{io::Write, path::Path, sync::Arc};
use tempfile::{Builder, TempDir, TempPath};
use uuid::Uuid;

pub(super) struct DeliveryDirectory {
    directory: TempDir,
    identity: LocalDirectoryIdentity,
    uploads: UploadStore,
    _drafts: TempDir,
}

impl DeliveryDirectory {
    pub fn new(service: &Gateway) -> Result<Arc<Self>> {
        let mut builder = Builder::new();
        builder.prefix("claude-input-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let directory = builder.tempdir_in(&service.profile_root)?;
        let identity = directory_identity(directory.path())?;
        let drafts = builder
            .prefix("claude-drafts-")
            .tempdir_in(&service.profile_root)?;
        Ok(Arc::new(Self {
            directory,
            identity,
            uploads: UploadStore::new(drafts.path()),
            _drafts: drafts,
        }))
    }

    pub fn path(&self) -> &Path {
        self.directory.path()
    }

    fn verify(&self) -> Result<()> {
        ensure!(
            directory_identity(self.path())? == self.identity,
            "Claude 附件目录已变化"
        );
        Ok(())
    }
}

pub(in crate::api) async fn scoped_upload<T: Send + 'static>(
    service: &Gateway,
    headers: &HeaderMap,
    session: &str,
    operation: impl FnOnce(UploadStore, Uuid) -> Result<T, String> + Send + 'static,
) -> Result<T, Response> {
    let denied = || {
        error(
            StatusCode::FORBIDDEN,
            "请在本机继续 Claude 会话后再使用附件",
        )
    };
    let login = service.auth.session_owner(headers).ok_or_else(denied)?;
    let native = service.claude.session_uuid(session).ok_or_else(denied)?;
    if !allowed(service, &login) {
        return Err(denied());
    }
    let current = || async {
        let live = view(service, &login, session, native).await?;
        if !matches!(
            live.status,
            Some(Status::Idle | Status::Running | Status::ApprovalRequired)
        ) {
            return None;
        }
        let owner = live.owner?;
        Some((owner.runtime.owner_generation(), owner.files))
    };
    let (scope, files) = current().await.ok_or_else(denied)?;
    let result = tokio::task::spawn_blocking(move || operation(files.uploads.clone(), scope))
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "暂时无法读取附件"))?;
    if current().await.map(|(generation, _)| generation) != Some(scope) {
        return Err(denied());
    }
    result.map_err(|message| error(StatusCode::BAD_REQUEST, &message))
}

pub(super) struct Delivery {
    message: Message,
    images: Vec<ClaudeImage>,
    copies: Vec<TempPath>,
}

impl Delivery {
    pub async fn send(
        mut self,
        runtime: &ClaudeCliRuntime,
        generation: Uuid,
        op: Uuid,
    ) -> Result<bool> {
        let result = runtime
            .send_with_images(
                generation,
                op,
                self.message.text,
                self.message.plugins,
                self.images,
            )
            .await;
        // A confirmed rejection can discard its copies immediately. The CLI may
        // still read accepted or unconfirmed inputs until the owner closes.
        if !matches!(result, Ok(false)) {
            for copy in &mut self.copies {
                copy.disable_cleanup(true);
            }
        }
        result
    }
}

pub(super) async fn prepare(
    service: &Gateway,
    session: &str,
    initial: &View,
    mut message: Message,
) -> Result<Delivery> {
    if message.attachments.is_empty() && message.references.is_empty() {
        return Ok(Delivery {
            message,
            images: Vec::new(),
            copies: Vec::new(),
        });
    }
    let owner = initial.owner.as_ref().context("Claude 执行者已断开")?;
    let project = initial.snapshot.creation_project()?.0.to_owned();
    let files = owner.files.clone();
    let scope = owner.runtime.owner_generation();
    let delivery = tokio::task::spawn_blocking(move || -> Result<_> {
        files.verify()?;
        let references = resolve_references(&project, std::mem::take(&mut message.references))
            .map_err(anyhow::Error::msg)?;
        let mut images = Vec::new();
        let mut copies = Vec::new();
        let mut documents = Vec::new();
        files
            .uploads
            .resolve_with(scope, &message.attachments, |file, bytes| {
                if let Some(mime) = &file.image_mime {
                    images.push(ClaudeImage::from_upload(mime, bytes).map_err(|_| "图片无效")?);
                } else {
                    let mut copy = Builder::new()
                        .suffix(&stored_suffix(&file.name, None))
                        .tempfile_in(files.path())
                        .map_err(|_| "无法创建附件副本")?;
                    copy.write_all(bytes).map_err(|_| "无法保存附件副本")?;
                    let path = copy.path().to_str().ok_or("文件路径无效")?;
                    documents.push(json!({"name":file.name, "path":path}));
                    copies.push(copy.into_temp_path());
                }
                Ok(())
            })
            .map_err(anyhow::Error::msg)?;
        if !documents.is_empty() {
            if !message.text.is_empty() {
                message.text.push_str("\n\n");
            }
            message.text.push_str("请读取并参考这些已上传的本机文件\n");
            message.text.push_str(&serde_json::to_string(&documents)?);
        }
        append_mentions(&mut message.text, references).map_err(anyhow::Error::msg)?;
        if !message.text.is_empty() || !message.plugins.is_empty() {
            validate_message(&message.text, &message.plugins)?;
        }
        files.verify()?;
        Ok(Delivery {
            message,
            images,
            copies,
        })
    })
    .await??;
    let current = view(service, &owner.login, session, owner.runtime.session_id())
        .await
        .context("会话已变化")?;
    ensure!(current.revision == initial.revision && current.status == Some(Status::Idle));
    owner.files.verify()?;
    Ok(delivery)
}
