//! Upload IDs are local to an explicit Continue. A new login, account,
//! enablement or native owner cannot reuse an earlier connection's uploads.
use super::*;
use crate::uploads::UploadStore;
use bridge_platform::{LocalDirectoryIdentity, verified_path::directory_identity};
use bridge_providers::{antigravity::MessageFiles, workspace::resolve_references};

impl Binding {
    async fn check_upload(&self, service: &Gateway) -> Result<()> {
        self.verify(service).await?;
        ensure!(self.native.account_identity().await? == self.account);
        self.verify(service).await?;
        ensure!(service.auth.active_owner(&self.login));
        Ok(())
    }
}

pub(in crate::api) async fn scoped<T: Send + 'static>(
    service: &Gateway,
    headers: &HeaderMap,
    session: &str,
    operation: impl FnOnce(UploadStore, Uuid) -> Result<T, String> + Send + 'static,
) -> Result<T, Response> {
    if !service.local_management || !valid_id(session) {
        return Err(disabled());
    }
    let login = service.auth.session_owner(headers).ok_or_else(disabled)?;
    let entry = service.antigravity.current().ok_or_else(disabled)?;
    let binding = service
        .antigravity_controls
        .find(entry.generation, &login, session)
        .ok_or_else(disabled)?;
    let _dispatch = service.antigravity_controls.dispatch.read().await;
    binding
        .check_upload(service)
        .await
        .map_err(|_| conflict())?;
    let scope = binding.id;
    let uploads = service.uploads.antigravity();
    let result = tokio::task::spawn_blocking(move || operation(uploads, scope))
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "暂时无法读取附件"))?;
    binding
        .check_upload(service)
        .await
        .map_err(|_| conflict())?;
    result.map_err(|message| error(StatusCode::BAD_REQUEST, &message))
}

pub(super) async fn project(
    service: &Gateway,
    session: String,
    generation: Uuid,
) -> Option<LocalDirectoryIdentity> {
    service
        .antigravity
        .read(generation, move |store| {
            let root = store.project(&session).map_err(|_| Failure::Missing)?;
            directory_identity(&root).map_err(|_| Failure::Missing)
        })
        .await
        .ok()
}

pub(super) async fn resolve(
    service: &Gateway,
    binding: &Arc<Binding>,
    message: &Message,
    inline: bool,
) -> Result<MessageFiles> {
    let mut files = MessageFiles::default();
    if !message.references.is_empty() {
        let references = message.references.clone();
        let owner = binding.clone();
        files.references = service
            .antigravity
            .read(binding.generation, move |store| {
                let project = owner.project.as_ref().ok_or(Failure::Missing)?;
                let path = store
                    .project(&owner.session)
                    .map_err(|_| Failure::Missing)?;
                if directory_identity(&path).ok().as_ref() != Some(project) {
                    return Err(Failure::Missing);
                }
                let result = resolve_references(&path, references).map_err(|_| Failure::Missing)?;
                if directory_identity(&path).ok().as_ref() != Some(project) {
                    return Err(Failure::Missing);
                }
                Ok(result)
            })
            .await
            .map_err(|_| anyhow::anyhow!("项目引用已变化"))?;
    }
    if message.attachments.is_empty() {
        return Ok(files);
    }
    let ids = message.attachments.clone();
    let store = service.uploads.antigravity();
    let scope = binding.id;
    tokio::task::spawn_blocking(move || {
        files.uploads = store
            .resolve_with(scope, &ids, |file, bytes| {
                if inline {
                    files.inline_image(file, bytes);
                }
                Ok(())
            })
            .map_err(anyhow::Error::msg)?;
        Ok(files)
    })
    .await?
}
