use super::super::native::{Staged, UNKNOWN, pin_directory, reconcile};
use super::{
    ApiArchive, ApiDraft, ApiSlot, CHANGED, ClientApiProtocol, ClientProfiles, DEEPSEEK_API_URL,
    FILE, LOCK, Owner, Review, Target,
};
use anyhow::{Context, Result, bail, ensure};
use bridge_storage::{
    AccountSwitchJournal as Journal, AccountSwitchPhase as Phase, AccountSwitchReservation,
};
use std::{fs::File, io::Write, os::windows::fs::OpenOptionsExt, path::Path};
use uuid::Uuid;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_OPEN_REPARSE_POINT,
};

pub(super) struct NativeLock {
    _writer: File,
    _directory: File,
}

pub(super) fn lock(owner: &Owner) -> Result<NativeLock> {
    let directory = pin_directory(&owner.home)?;
    // The native credentials-local writer uses this same exclusive sibling.
    // Windows drops the lock even if the console exits before the destructor.
    let mut writer = File::options()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_DELETE_ON_CLOSE)
        .open(owner.path(LOCK))
        .context("Harness 正在写入账号，请稍后刷新")?;
    writeln!(writer, "{}", std::process::id())?;
    Ok(NativeLock {
        _writer: writer,
        _directory: directory,
    })
}

pub(super) fn recover(
    review: &Review,
    target: &Target,
    profiles: &ClientProfiles,
    revision: &str,
    request: Uuid,
) -> Result<ApiArchive> {
    let _lock = profiles.directory.lock()?;
    let journal = Journal::open(&profiles.directory)?;
    let receipt = journal.current(request)?.context(UNKNOWN)?;
    let archive = ApiArchive::read(&profiles.directory, review.owner.scope)?;
    archive.require_revision(revision)?;
    let document = review.verify(target, profiles)?;
    reconcile(&journal, &receipt, document.digest)?;
    Ok(archive)
}

pub(super) fn switch(
    review: &Review,
    target: &Target,
    profiles: &ClientProfiles,
    id: &str,
    revision: &str,
    request: Uuid,
) -> Result<ApiArchive> {
    let _lock = profiles.directory.lock()?;
    let owner = &review.owner;
    let document = review.verify(target, profiles)?;
    let journal = Journal::open(&profiles.directory)?;
    ensure!(!journal.has_unresolved()?, UNKNOWN);
    let archive = ApiArchive::read(&profiles.directory, owner.scope)?;
    archive.require_revision(revision)?;
    let connection = archive.client_connection(
        ApiDraft {
            id: Some(id.to_owned()),
            base_url: DEEPSEEK_API_URL.into(),
            api_key: Default::default(),
        },
        ClientApiProtocol::Deepseek,
    )?;
    let slot = ApiSlot::read(&document.bytes)?;
    ensure!(
        slot.key.as_ref() != Some(&connection.key),
        "此 API 已在使用"
    );
    let next = slot.with_key(&connection.key)?;
    let expected = owner.fingerprint(true, &next)?;
    let staged = Staged::new(Path::new(&owner.home.canonical_path), &next)?;
    let verify = || -> Result<()> {
        review.verify(target, profiles)?;
        ApiArchive::read(&profiles.directory, owner.scope)?.require_revision(revision)?;
        staged.verify()
    };
    verify()?;
    ensure!(
        matches!(
            journal.reserve(request, id, document.digest, expected)?,
            AccountSwitchReservation::Reserved
        ),
        "此操作已提交，请刷新状态"
    );
    let transition = |from, to| journal.advance(request, id, document.digest, expected, from, to);
    transition(Phase::Reserved, Phase::Preflighted)?;
    if verify().is_err() {
        transition(Phase::Preflighted, Phase::Failed)?;
        bail!(CHANGED)
    }
    transition(Phase::Preflighted, Phase::Applying)?;
    let result = staged.install(&owner.path(FILE), document.file.is_some());
    ensure!(
        Owner::stopped(target, profiles).context(UNKNOWN)? == *owner,
        UNKNOWN
    );
    let observed = owner.load().context(UNKNOWN)?;
    let receipt = journal.current(request)?.context(UNKNOWN)?;
    reconcile(&journal, &receipt, observed.digest)?;
    if observed.digest != expected {
        result.context("未能更新 Harness 凭据")?;
        bail!(UNKNOWN)
    }
    let verified = ApiArchive::read(&profiles.directory, owner.scope)?;
    verified.require_revision(revision)?;
    Ok(verified)
}
